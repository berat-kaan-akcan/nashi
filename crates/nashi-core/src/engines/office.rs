//! Documents, presentations, spreadsheets and text via LibreOffice (headless,
//! private per-job profile so it works while LibreOffice is open), pandoc for
//! EPUB when present, and native handling for txt/md/textclipping/epub.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::{delimited, epub, htmlsafe, pdf, sheetfit, sheets, textclip, Ctx, Input, Produced};
use crate::catalog::{category_of, Category};
use crate::deps::require;
use crate::events::{ErrorCode, JobError, JobResult};
use crate::fsops::{single_file_in, unique_path, WorkDir};
use crate::process::{Cmd, RunOut};

/// `file://` URL for a local path (percent-encoding unsafe bytes).
pub fn file_url(p: &Path) -> String {
    let mut s = String::from("file://");
    for b in p.to_string_lossy().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                s.push(*b as char)
            }
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

/// LibreOffice `--convert-to` filter for a target extension.
fn lo_filter(target: &str) -> Option<&'static str> {
    Some(match target {
        "pdf" => "pdf",
        "docx" => "docx:MS Word 2007 XML",
        "txt" => "txt:Text (encoded):UTF8",
        "md" => "md",
        "html" => "html:XHTML Writer File:UTF8",
        "xlsx" => "xlsx:Calc MS Excel 2007 XML",
        "ods" => "ods",
        "csv" => "csv:Text - txt - csv (StarCalc):44,34,76",
        "tsv" => "csv:Text - txt - csv (StarCalc):9,34,76",
        "pptx" => "pptx:Impress MS PowerPoint 2007 XML",
        _ => return None,
    })
}

/// LibreOffice `--infilter` for a source file on its way to `target`.
fn source_filter(src: &Path, ext: &str, target: &str) -> JobResult<Option<&'static str>> {
    if ext != "csv" {
        return Ok(lo_infilter(ext));
    }
    let bytes = std::fs::read(src)?;
    let workbook = matches!(target, "xlsx" | "ods");
    Ok(Some(delimited::csv_filter(
        &String::from_utf8_lossy(&bytes),
        workbook,
    )))
}

/// LibreOffice `--infilter` for a source extension.
fn lo_infilter(src: &str) -> Option<&'static str> {
    match src {
        "tsv" => Some("CSV:9,34,76"),
        "txt" => Some("Text (encoded):UTF8"),
        "html" => Some("HTML (StarWriter)"),
        _ => None,
    }
}

/// Per-job LibreOffice settings: macros off (security level "very high"),
/// never update links on load (Writer: 2 = never, Calc: 1 = never), block
/// untrusted referer links, no active content / OLE automation.
pub const LO_REGISTRY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="BlockUntrustedRefererLinks" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableActiveContent" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableOLEAutomation" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Writer/Content/Update"><prop oor:name="Link" oor:op="fuse"><value>2</value></prop></item>
<item oor:path="/org.openoffice.Office.Calc/Content/Update"><prop oor:name="Link" oor:op="fuse"><value>1</value></prop></item>
</oor:items>
"#;

/// Seed a fresh profile directory with [`LO_REGISTRY`].
pub fn write_hardened_profile(profile: &Path) -> std::io::Result<()> {
    let user = profile.join("user");
    std::fs::create_dir_all(&user)?;
    std::fs::write(user.join("registrymodifications.xcu"), LO_REGISTRY)
}

/// Run `soffice --convert-to` into `work/out/` and return that folder.
fn soffice_run(
    ctx: &Ctx,
    src: &Path,
    convert_to: &str,
    infilter: Option<&str>,
    work: &WorkDir,
) -> JobResult<(PathBuf, RunOut)> {
    let so = require(ctx.deps, "soffice")?;
    let profile = WorkDir::system()?;
    write_hardened_profile(profile.path())?;
    let outdir = work.join("out");
    std::fs::create_dir_all(&outdir)?;
    let mut cmd = Cmd::new(so)
        .arg(format!(
            "-env:UserInstallation={}",
            file_url(profile.path())
        ))
        .args([
            "--headless",
            "--invisible",
            "--norestore",
            "--nolockcheck",
            "--nodefault",
            "--nologo",
        ]);
    if let Some(f) = infilter {
        cmd = cmd.arg(format!("--infilter={f}"));
    }
    let out = cmd
        .arg("--convert-to")
        .arg(convert_to)
        .arg("--outdir")
        .arg(&outdir)
        .arg(src)
        .env("SAL_USE_VCLPLUGIN", "svp")
        .run()?;
    Ok((outdir, out))
}

/// Run `soffice --convert-to` in `work` and return the produced file.
pub fn soffice(
    ctx: &Ctx,
    src: &Path,
    convert_to: &str,
    infilter: Option<&str>,
    work: &WorkDir,
) -> JobResult<PathBuf> {
    let (outdir, out) = soffice_run(ctx, src, convert_to, infilter, work)?;
    match single_file_in(&outdir) {
        Ok(p) => Ok(p),
        Err(_) => {
            let msg = out
                .stdout
                .lines()
                .chain(out.stderr.lines())
                .map(str::trim)
                .find(|l| l.starts_with("Error"))
                .map(str::to_string)
                .unwrap_or_else(|| {
                    format!(
                        "LibreOffice produced no output (exit {:?})",
                        out.status.code()
                    )
                });
            if is_pages(src) && msg.contains("could not be loaded") && !pages_import_available() {
                return Err(JobError::missing("LibreOffice's Pages import", "libwpg"));
            }
            Err(JobError::tool_failed(format!("soffice: {msg}")))
        }
    }
}

fn is_pages(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pages"))
}

/// LibreOffice opens Pages files in a library that needs libwpg. Arch's
/// libreoffice packages do not depend on it, so without it every Pages file
/// fails to load with the same message as a damaged one.
fn pages_import_available() -> bool {
    let lib = "libwpg-0.3.so.3";
    let extra = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
    std::env::split_paths(&extra)
        .chain(
            [
                "/usr/lib",
                "/usr/lib64",
                "/usr/local/lib",
                "/usr/lib/x86_64-linux-gnu",
                "/usr/lib/aarch64-linux-gnu",
            ]
            .map(PathBuf::from),
        )
        .any(|d| d.join(lib).exists())
}

/// soffice conversion straight into `stem.<out_ext>` next to the input.
pub fn soffice_to_output(
    ctx: &Ctx,
    input: &Input,
    src: &Path,
    convert_to: &str,
    infilter: Option<&str>,
    out_ext: &str,
) -> JobResult<Produced> {
    ctx.progress(None, "Converting with LibreOffice");
    let staged = input.stage("", out_ext)?;
    let work = WorkDir::new_in(&input.out_dir)?;
    let produced = soffice(ctx, src, convert_to, infilter, &work)?;
    staged.take_from(&produced)?;
    Ok(staged.commit()?.into())
}

/// Pandoc conversion (used for EPUB when available).
///
/// A crafted input must not be able to embed other local files (e.g.
/// `![](~/.ssh/id_rsa)` into an EPUB) or fetch URLs. Preferred: pandoc's own
/// `--sandbox` (pandoc >= 2.15). Distro builds without `embed_data_files`
/// (Arch's `pandoc-cli`) cannot read their own templates in sandbox mode and
/// fail every docx/epub write, so there pandoc runs under bubblewrap instead:
/// no network, no home directory, only the input file and the output folder.
/// With neither available the conversion is refused, never run unconfined.
fn pandoc(ctx: &Ctx, src: &Path, from: &str, to: &str, out: &Path) -> JobResult<()> {
    let p = require(ctx.deps, "pandoc")?;
    if pandoc_sandbox_works(p)? {
        Cmd::new(p)
            .arg("--sandbox")
            .args(["-f", from, "-t", to, "-o"])
            .arg(out)
            .arg(src)
            .run_ok()?;
        return Ok(());
    }
    let Some(bwrap) = ctx.deps.path("bwrap") else {
        return Err(JobError::new(
            ErrorCode::MissingDependency,
            "pandoc cannot run with --sandbox on this system (built without embedded \
             data files); install the 'bubblewrap' package so Nashi can isolate it",
        ));
    };
    if !bwrap_works(bwrap)? {
        return Err(JobError::new(
            ErrorCode::MissingDependency,
            "pandoc cannot be isolated here: bubblewrap is not allowed to create \
             namespaces (unprivileged user namespaces are off in the kernel or container)",
        ));
    }
    pandoc_bwrap(bwrap, p, src, from, to, out)
}

/// Whether pandoc can run isolated, by its own sandbox or by bubblewrap.
fn pandoc_usable(ctx: &Ctx) -> JobResult<bool> {
    let Some(p) = ctx.deps.path("pandoc") else {
        return Ok(false);
    };
    if pandoc_sandbox_works(p)? {
        return Ok(true);
    }
    match ctx.deps.path("bwrap") {
        Some(bwrap) => bwrap_works(bwrap),
        None => Ok(false),
    }
}

/// bubblewrap's base command: nothing shared, read-only system files.
fn bwrap_base(bwrap: &Path) -> Cmd {
    let mut cmd = Cmd::new(bwrap)
        .args(["--unshare-all", "--die-with-parent", "--new-session"])
        .args(["--clearenv", "--setenv", "LC_ALL", "C.UTF-8"])
        .args(["--setenv", "HOME", "/nonexistent"])
        .args(["--ro-bind", "/usr", "/usr"]);
    for p in [
        "/lib",
        "/lib64",
        "/bin",
        "/etc/ld.so.cache",
        "/etc/localtime",
    ] {
        cmd = cmd.args(["--ro-bind-try", p, p]);
    }
    cmd
}

/// Whether bubblewrap can start a container here. Containers and hardened
/// kernels often forbid the user namespaces it needs. Probed once per process.
fn bwrap_works(bwrap: &Path) -> JobResult<bool> {
    static WORKS: OnceLock<bool> = OnceLock::new();
    if let Some(w) = WORKS.get() {
        return Ok(*w);
    }
    let ok = bwrap_base(bwrap)
        .args(["--", "/usr/bin/true"])
        .run()?
        .status
        .success();
    Ok(*WORKS.get_or_init(|| ok))
}

/// Whether `pandoc --sandbox` can write a docx (needs its data files). Probed
/// once per process; a cancelled probe is not cached.
fn pandoc_sandbox_works(pandoc: &Path) -> JobResult<bool> {
    static WORKS: OnceLock<bool> = OnceLock::new();
    if let Some(w) = WORKS.get() {
        return Ok(*w);
    }
    let ok = Cmd::new(pandoc)
        .args([
            "--sandbox",
            "-f",
            "markdown",
            "-t",
            "docx",
            "-o",
            "/dev/null",
        ])
        .run()?
        .status
        .success();
    Ok(*WORKS.get_or_init(|| ok))
}

/// Run pandoc inside a bubblewrap container: read-only `/usr`, empty `/tmp`,
/// no network or other namespaces shared, input bound read-only at a fixed
/// path, and only the (private, per-job) output directory writable.
fn pandoc_bwrap(
    bwrap: &Path,
    pandoc: &Path,
    src: &Path,
    from: &str,
    to: &str,
    out: &Path,
) -> JobResult<()> {
    let (Some(out_dir), Some(out_name)) = (out.parent(), out.file_name()) else {
        return Err(JobError::tool_failed("invalid pandoc output path"));
    };
    let mut cmd = bwrap_base(bwrap);
    // A pandoc outside /usr (e.g. ~/.local/bin) is bound in at a fixed path.
    let prog: &OsStr = if pandoc.starts_with("/usr") {
        pandoc.as_os_str()
    } else {
        cmd = cmd.arg("--ro-bind").arg(pandoc).arg("/nashi/pandoc");
        OsStr::new("/nashi/pandoc")
    };
    let mut target = PathBuf::from("/nashi/out");
    target.push(out_name);
    cmd.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"])
        .arg("--ro-bind")
        .arg(src)
        .arg("/nashi/input")
        .arg("--bind")
        .arg(out_dir)
        .arg("/nashi/out")
        .args(["--chdir", "/nashi/out", "--"])
        .arg(prog)
        .args(["-f", from, "-t", to, "-o"])
        .arg(&target)
        .arg("/nashi/input")
        .run_ok()
        .map_err(|mut e| {
            if e.code == ErrorCode::ToolFailed {
                e.message = e.message.replacen("bwrap", "pandoc (bwrap)", 1);
            }
            e
        })?;
    Ok(())
}

fn pandoc_format(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "md" => "markdown",
        "docx" => "docx",
        "html" => "html",
        "epub" => "epub",
        "txt" => "plain",
        "rtf" => "rtf",
        _ => return None,
    })
}

/// Normalise special sources to something LibreOffice understands.
/// Returns `(path, ext)` of the effective source.
fn effective_source(ctx: &Ctx, input: &Input, work: &WorkDir) -> JobResult<(PathBuf, String)> {
    match input.ext() {
        "textclipping" => {
            let data = std::fs::read(&input.path)?;
            let text = textclip::extract_text(&data).ok_or_else(|| {
                JobError::invalid_input(
                    "no text found in the clipping (resource-fork clippings are not supported)",
                )
            })?;
            let p = work.join("clipping.txt");
            std::fs::write(&p, text)?;
            Ok((p, "txt".into()))
        }
        "rtfd" => {
            if input.path.is_dir() {
                let rtf = input.path.join("TXT.rtf");
                let regular = std::fs::symlink_metadata(&rtf).is_ok_and(|m| m.is_file());
                if regular {
                    return Ok((rtf, "rtf".into()));
                }
                return Err(JobError::invalid_input("RTFD bundle has no TXT.rtf"));
            }
            // A bundle flattened into a zip archive.
            let dest = work.join("rtfd");
            std::fs::create_dir_all(&dest)?;
            super::archive::extract_into(
                ctx,
                &input.path,
                "zip",
                &dest,
                super::archive::Links::RemoveAll,
            )
            .map_err(|_| JobError::invalid_input("not an RTFD bundle"))?;
            find_named(&dest, "TXT.rtf")
                .map(|p| (p, "rtf".into()))
                .ok_or_else(|| JobError::invalid_input("RTFD bundle has no TXT.rtf"))
        }
        // The imports below always read UTF-8; Excel and Notepad often save something else.
        ext @ ("csv" | "tsv" | "txt" | "md") => {
            let Some(text) = crate::textenc::decode_foreign(&std::fs::read(&input.path)?) else {
                return Ok((input.path.clone(), ext.into()));
            };
            let p = work.join(&format!("source.{ext}"));
            std::fs::write(&p, text)?;
            Ok((p, ext.into()))
        }
        "epub" => {
            if ctx.deps.has("pandoc") {
                return Ok((input.path.clone(), "epub".into()));
            }
            let html = epub::epub_to_html(ctx, &input.path, work)?;
            Ok((html, "html".into()))
        }
        _ => Ok((input.path.clone(), input.ext().to_string())),
    }
}

fn find_named(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let ft = std::fs::symlink_metadata(&p).ok()?.file_type();
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if let Some(f) = find_named(&p, name) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
    }
    None
}

/// Convert a document/presentation/spreadsheet/text file.
pub fn convert(ctx: &Ctx, input: &Input, target: &str) -> JobResult<Produced> {
    ctx.progress(None, "Converting");
    let work = WorkDir::new_in(&input.out_dir)?;
    let (src, src_ext) = effective_source(ctx, input, &work)?;

    // Plain text is valid Markdown: copy natively.
    if src_ext == "txt" && target == "md" {
        let staged = input.stage("", "md")?;
        std::fs::copy(&src, staged.path())?;
        return Ok(staged.commit_allow_empty()?.into());
    }
    if src_ext == "txt" && target == "txt" {
        let staged = input.stage("", "txt")?;
        std::fs::copy(&src, staged.path())?;
        return Ok(staged.commit_allow_empty()?.into());
    }
    // EPUB source via pandoc.
    if src_ext == "epub" {
        let to = match target {
            "md" => "gfm",
            "txt" => "plain",
            "html" => "html",
            "docx" => "docx",
            _ => "html",
        };
        if target == "pdf" {
            let html = work.join("book.html");
            pandoc(ctx, &src, "epub", "html", &html)?;
            return soffice_to_output(ctx, input, &html, "pdf", lo_infilter("html"), "pdf");
        }
        let staged = input.stage("", target)?;
        let tmp = work.join(&format!("out.{target}"));
        pandoc(ctx, &src, "epub", to, &tmp)?;
        staged.take_from(&tmp)?;
        return Ok(staged.commit()?.into());
    }
    // EPUB from HTML (native epub source path) is a direct copy.
    if src_ext == "html" && target == "html" {
        let staged = input.stage("", "html")?;
        std::fs::copy(&src, staged.path())?;
        return Ok(staged.commit()?.into());
    }
    match target {
        "epub" => {
            let staged = input.stage("", "epub")?;
            if src_ext == "txt" {
                let text = String::from_utf8_lossy(&std::fs::read(&src)?).into_owned();
                epub::write_epub(
                    staged.path(),
                    input.stem(),
                    &epub::text_to_xhtml_body(&text),
                    &epub::Language::default(),
                )?;
                return Ok(staged.commit()?.into());
            }
            // Without a way to isolate pandoc, LibreOffice writes the book.
            if let (Some(from), true) = (pandoc_format(&src_ext), pandoc_usable(ctx)?) {
                let tmp = work.join("out.epub");
                pandoc(ctx, &src, from, "epub", &tmp)?;
                staged.take_from(&tmp)?;
                return Ok(staged.commit()?.into());
            }
            // LibreOffice → XHTML, packaged natively as EPUB.
            let xhtml = soffice(
                ctx,
                &src,
                "html:XHTML Writer File:UTF8",
                lo_infilter(&src_ext),
                &work,
            )?;
            let html = String::from_utf8_lossy(&std::fs::read(&xhtml)?).into_owned();
            epub::write_epub(
                staged.path(),
                input.stem(),
                &epub::html_body(&html),
                &epub::source_language(&html),
            )?;
            Ok(staged.commit()?.into())
        }
        "jpg" | "png" => {
            ctx.progress(None, "Converting with LibreOffice");
            let pdf_path = if category_of(&src_ext) == Category::Spreadsheet {
                spreadsheet_pdf(ctx, &src, &src_ext, &work)?
            } else {
                soffice(ctx, &src, "pdf", lo_infilter(&src_ext), &work)?
            };
            pdf::to_images(ctx, &pdf_path, input.stem(), &input.out_dir, target)
        }
        "pdf" if src_ext == "html" => {
            // A user's page is sanitised first (no scripts, nothing remote,
            // only regular files from its own folder); generated HTML is ours.
            let page = if input.ext() == "html" {
                let base = input.path.parent().unwrap_or(Path::new("."));
                let clean = htmlsafe::sanitize(&std::fs::read(&src)?, base);
                let page = work.join("page.html");
                std::fs::write(&page, clean)?;
                page
            } else {
                src.clone()
            };
            soffice_to_output(
                ctx,
                input,
                &page,
                "pdf:writer_pdf_Export",
                lo_infilter("html"),
                "pdf",
            )
        }
        _ => {
            let filter = lo_filter(target).ok_or_else(|| {
                JobError::unsupported(format!(".{} to .{target} is not supported", input.ext()))
            })?;
            if category_of(&src_ext) == Category::Spreadsheet && target == "txt" {
                return Err(JobError::unsupported(
                    "spreadsheet to text is not supported",
                ));
            }
            if category_of(&src_ext) == Category::Spreadsheet && target == "pdf" {
                ctx.progress(None, "Converting with LibreOffice");
                let staged = input.stage("", "pdf")?;
                let produced = spreadsheet_pdf(ctx, &src, &src_ext, &work)?;
                staged.take_from(&produced)?;
                return Ok(staged.commit()?.into());
            }
            if matches!(src_ext.as_str(), "xlsx" | "xls" | "ods") && matches!(target, "csv" | "tsv")
            {
                ctx.progress(None, "Converting with LibreOffice");
                if let Some(done) = every_sheet(ctx, input, &src, target, &work)? {
                    return Ok(done);
                }
            }
            let infilter = source_filter(&src, &src_ext, target)?;
            soffice_to_output(ctx, input, &src, filter, infilter, target)
        }
    }
}

/// A workbook's sheets as CSV or TSV: one filled sheet becomes `stem.csv`,
/// several become `stem-sheets/stem-<sheet>.csv`, and empty ones are left out.
/// `None` when there is at most one sheet or nothing in any of them, so the
/// plain conversion of the first sheet gives the same result.
fn every_sheet(
    ctx: &Ctx,
    input: &Input,
    src: &Path,
    target: &str,
    work: &WorkDir,
) -> JobResult<Option<Produced>> {
    let flat_work = WorkDir::new_in(work.path())?;
    let flat = std::fs::read_to_string(soffice(ctx, src, "fods", None, &flat_work)?)?;
    let (plain, names) = sheets::with_plain_names(&flat);
    if names.len() < 2 {
        return Ok(None);
    }
    let book = work.join("book.fods");
    std::fs::write(&book, plain)?;
    drop(flat_work);
    let separator = if target == "tsv" { 9 } else { 44 };
    // The last token asks for every sheet; the ones before it are the defaults.
    let filter = format!(
        "csv:Text - txt - csv (StarCalc):{separator},34,76,1,,0,false,true,true,false,false,-1"
    );
    let sheet_work = WorkDir::new_in(work.path())?;
    let (dir, _) = soffice_run(ctx, &book, &filter, None, &sheet_work)?;
    let mut filled = Vec::new();
    let mut written = 0;
    for (i, name) in names.iter().enumerate() {
        let file = dir.join(format!("book-s{i}.csv"));
        // Cached copies of linked workbooks are listed like sheets but not exported.
        let Ok(content) = std::fs::read(&file) else {
            continue;
        };
        written += 1;
        if !sheets::is_blank(&content) {
            filled.push((file, name));
        }
    }
    if written == 0 {
        return Err(JobError::tool_failed("LibreOffice exported no sheets"));
    }
    match filled.as_slice() {
        [] => Ok(None),
        [(file, _)] => {
            let staged = input.stage("", target)?;
            staged.take_from(file)?;
            Ok(Some(staged.commit()?.into()))
        }
        _ => {
            let staged = input.stage_dir("-sheets")?;
            for (file, name) in &filled {
                let stem = sheets::file_stem(input.stem(), name);
                std::fs::rename(file, unique_path(staged.path(), &stem, target))?;
            }
            Ok(Some(staged.commit()?.into()))
        }
    }
}

/// Spreadsheet to PDF with pages that fit the sheet: saved as flat ODS
/// first, page styles rewritten by [`sheetfit`] (wide sheets landscape,
/// every sheet one page wide), then printed. Falls back to a direct
/// conversion when the flat ODS step fails.
fn spreadsheet_pdf(ctx: &Ctx, src: &Path, src_ext: &str, work: &WorkDir) -> JobResult<PathBuf> {
    let infilter = source_filter(src, src_ext, "pdf")?;
    let flat_work = WorkDir::new_in(work.path())?;
    let flat = soffice(ctx, src, "fods", infilter, &flat_work)
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let Some(flat) = flat else {
        return soffice(ctx, src, "pdf", infilter, work);
    };
    let sheet = work.join("sheet.fods");
    std::fs::write(&sheet, sheetfit::fit_pages(&flat).unwrap_or(flat))?;
    drop(flat_work);
    soffice(ctx, &sheet, "pdf", None, work)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(
            file_url(Path::new("/tmp/a b/ü")),
            "file:///tmp/a%20b/%C3%BC"
        );
    }
}
