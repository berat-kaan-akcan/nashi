//! `nashi-cli`: the engine front-end used by the Nashi UI.
//! Contract: `docs/CLI-PROTOCOL.md`. With `--json`, stdout carries only JSON;
//! diagnostics go to stderr.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use clap::{Parser, Subcommand, ValueEnum};
use nashi_core::catalog;
use nashi_core::checksum;
use nashi_core::deps::{self, Deps};
use nashi_core::detect;
use nashi_core::download;
use nashi_core::events::{ErrorCode, Event, Sink};
use nashi_core::job::{self, JobKind};
use nashi_core::options::Options;
use nashi_core::preview;
use nashi_core::process;
use nashi_core::suggest;

#[derive(Clone, Copy, ValueEnum)]
enum CliPreviewKind {
    Frame,
    Waveform,
    Pages,
}

impl From<CliPreviewKind> for preview::PreviewKind {
    fn from(k: CliPreviewKind) -> Self {
        match k {
            CliPreviewKind::Frame => preview::PreviewKind::Frame,
            CliPreviewKind::Waveform => preview::PreviewKind::Waveform,
            CliPreviewKind::Pages => preview::PreviewKind::Pages,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum CliDownloadKind {
    Auto,
    Video,
    Audio,
    Thumbnail,
    Image,
}

impl From<CliDownloadKind> for download::DownloadKind {
    fn from(k: CliDownloadKind) -> Self {
        match k {
            CliDownloadKind::Auto => download::DownloadKind::Auto,
            CliDownloadKind::Video => download::DownloadKind::Video,
            CliDownloadKind::Audio => download::DownloadKind::Audio,
            CliDownloadKind::Thumbnail => download::DownloadKind::Thumbnail,
            CliDownloadKind::Image => download::DownloadKind::Image,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum CliAlgorithm {
    Sha256,
    Sha512,
    Md5,
}

impl From<CliAlgorithm> for checksum::Algorithm {
    fn from(a: CliAlgorithm) -> Self {
        match a {
            CliAlgorithm::Sha256 => checksum::Algorithm::Sha256,
            CliAlgorithm::Sha512 => checksum::Algorithm::Sha512,
            CliAlgorithm::Md5 => checksum::Algorithm::Md5,
        }
    }
}

#[derive(Parser)]
#[command(name = "nashi-cli", version, about = "Nashi conversion engine")]
struct Cli {
    /// Machine-readable output (JSON / JSON lines on stdout).
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Full catalog (formats, targets, tools, actions, availability).
    Catalog,
    /// Wheel items for exactly these files.
    Wheel {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Per-file category, extension, size, media facts, PDF pages.
    Inspect {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// External tool availability, versions and Arch package names.
    Deps,
    /// Convert each file to TARGET.
    Convert {
        target: String,
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long)]
        out_dir: Option<PathBuf>,
        #[arg(long)]
        options: Option<String>,
        /// Read an archive password from the first line of stdin (never an argument).
        #[arg(long)]
        password_stdin: bool,
    },
    /// Run a tool.
    Tool {
        tool_id: String,
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long)]
        out_dir: Option<PathBuf>,
        #[arg(long)]
        options: Option<String>,
        /// Read an archive password from the first line of stdin (never an argument).
        #[arg(long)]
        password_stdin: bool,
    },
    /// List the metadata fields of a file.
    Metadata { file: PathBuf },
    /// Render preview PNGs (frame, waveform, PDF pages) into DIR.
    Preview {
        file: PathBuf,
        #[arg(long)]
        kind: CliPreviewKind,
        #[arg(long)]
        out_dir: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        at: Option<f64>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        adjust: Option<String>,
    },
    /// Suggest areas to redact in a picture or a video frame (reads the text with OCR).
    Suggest {
        file: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        at: Option<f64>,
        #[arg(long)]
        kinds: Option<String>,
        #[arg(long)]
        lang: Option<String>,
    },
    /// Print checksums of files, or check the files in a checksum list.
    Hash {
        #[arg(required_unless_present = "verify", conflicts_with = "verify")]
        files: Vec<PathBuf>,
        /// Default sha256; with --verify, the one the list was made with.
        #[arg(long, ignore_case = true)]
        algorithm: Option<CliAlgorithm>,
        /// Check every file named in this list (paths are relative to it).
        #[arg(long, value_name = "LIST")]
        verify: Option<PathBuf>,
    },
    /// Download a URL via yt-dlp or curl.
    Download {
        url: String,
        #[arg(long, default_value = "auto")]
        kind: CliDownloadKind,
        #[arg(long)]
        out_dir: Option<PathBuf>,
    },
}

/// Set when stdout could not be written, so the exit code can say so.
static STDOUT_FAILED: AtomicBool = AtomicBool::new(false);

/// `println!` that records a failed write instead of panicking.
macro_rules! out {
    ($($arg:tt)*) => {
        if writeln!(std::io::stdout(), $($arg)*).is_err() {
            STDOUT_FAILED.store(true, Ordering::Relaxed);
        }
    };
}

fn print_json<T: serde::Serialize>(v: &T) {
    let mut out = std::io::stdout().lock();
    let written = serde_json::to_writer(&mut out, v)
        .map_err(std::io::Error::from)
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.flush());
    if written.is_err() {
        STDOUT_FAILED.store(true, Ordering::Relaxed);
    }
}

struct JsonSink;

impl Sink for JsonSink {
    fn emit(&self, e: &Event) {
        print_json(e);
    }
}

struct HumanSink {
    last: Mutex<Option<(Option<usize>, i64)>>,
}

impl Sink for HumanSink {
    fn emit(&self, e: &Event) {
        match e {
            Event::Start { total, .. } => eprintln!("Processing {total} file(s)…"),
            Event::Progress {
                input,
                index,
                fraction,
                message,
            } => {
                let pct = fraction.map(|f| (f * 100.0).round() as i64).unwrap_or(-1);
                let mut last = self.last.lock().unwrap();
                let key = (*index, pct / 10);
                if *last != Some(key) {
                    *last = Some(key);
                    let name = input.as_deref().unwrap_or("all inputs");
                    if pct >= 0 {
                        eprintln!("  {message} {name}: {pct}%");
                    } else {
                        eprintln!("  {message} {name}…");
                    }
                }
            }
            Event::Output { path, message, .. } => {
                out!("{path}");
                if let Some(m) = message {
                    out!("{m}");
                }
            }
            Event::Error {
                input,
                code,
                message,
                ..
            } => {
                let code = serde_json::to_value(code)
                    .ok()
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or_default();
                eprintln!(
                    "error [{code}] {}: {message}",
                    input.as_deref().unwrap_or("job")
                );
            }
            Event::Done {
                outputs,
                failed,
                cancelled,
            } => {
                if *cancelled {
                    eprintln!("Cancelled.");
                } else {
                    eprintln!("Done: {} output(s), {failed} failed.", outputs.len());
                }
            }
        }
    }
}

fn wheel_files(files: &[PathBuf]) -> Vec<(String, String, catalog::Category)> {
    files
        .iter()
        .map(|f| {
            let abs = std::path::absolute(f).unwrap_or_else(|_| f.clone());
            let d = detect::detect(&abs);
            (abs.to_string_lossy().into_owned(), d.ext, d.category)
        })
        .collect()
}

fn run_job(
    json: bool,
    kind: JobKind,
    files: Vec<PathBuf>,
    out_dir: Option<PathBuf>,
    options: Option<String>,
    password_stdin: bool,
) -> ExitCode {
    if let Err(e) = job::validate(&kind, &files) {
        eprintln!("nashi-cli: {e}");
        return ExitCode::from(2);
    }
    let mut opts = match Options::parse(options.as_deref()) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("nashi-cli: {e}");
            return ExitCode::from(2);
        }
    };
    if password_stdin {
        match nashi_core::secret::Secret::read_stdin() {
            Ok(password) => opts.password = password,
            Err(e) => {
                eprintln!("nashi-cli: {e}");
                return ExitCode::from(2);
            }
        }
    }
    if let Err(e) = process::install_signal_handlers() {
        eprintln!("nashi-cli: cannot install signal handlers: {e}");
    }
    let deps = Deps::global();
    let summary = if json {
        job::run(&kind, &files, out_dir.as_deref(), &opts, deps, &JsonSink)
    } else {
        let sink = HumanSink {
            last: Mutex::new(None),
        };
        job::run(&kind, &files, out_dir.as_deref(), &opts, deps, &sink)
    };
    ExitCode::from(summary.exit_code() as u8)
}

fn out_bytes(line: &[u8]) {
    let mut out = std::io::stdout().lock();
    if out
        .write_all(line)
        .and_then(|()| out.write_all(b"\n"))
        .is_err()
    {
        STDOUT_FAILED.store(true, Ordering::Relaxed);
    }
}

fn hash_files(files: &[PathBuf], algorithm: checksum::Algorithm, json: bool) -> ExitCode {
    let mut failed = false;
    let mut found = Vec::new();
    for f in files {
        match checksum::digest(f, algorithm) {
            Ok(digest) if json => found.push(serde_json::json!({
                "path": std::path::absolute(f).unwrap_or_else(|_| f.clone()).to_string_lossy(),
                "hash": digest,
            })),
            Ok(digest) => out_bytes(&checksum::line(&digest, f)),
            Err(e) => {
                failed = true;
                if json {
                    found.push(serde_json::json!({
                        "path": std::path::absolute(f).unwrap_or_else(|_| f.clone()).to_string_lossy(),
                        "error": { "code": e.code, "message": e.message },
                    }));
                } else {
                    eprintln!("nashi-cli: {}: {}", f.display(), e.message);
                }
            }
        }
    }
    if json {
        print_json(&serde_json::json!({ "algorithm": algorithm.name(), "files": found }));
    }
    ExitCode::from(u8::from(failed))
}

/// Checks a list as `sha256sum -c` does. Anything that could not be confirmed,
/// also a damaged line or an empty list, is a failure.
fn hash_verify(list: &Path, chosen: Option<checksum::Algorithm>, json: bool) -> ExitCode {
    let text = match std::fs::read(list) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("nashi-cli: {}: {e}", list.display());
            return ExitCode::from(1);
        }
    };
    let base = list.parent().unwrap_or(Path::new(""));
    let mut results = Vec::new();
    let mut damaged = 0;
    let mut algorithm = chosen;
    for line in text.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let (expected, path) = match checksum::parse(line) {
            checksum::Entry::Ignored => continue,
            checksum::Entry::Damaged => {
                damaged += 1;
                continue;
            }
            checksum::Entry::File { digest, path } => (digest, path),
        };
        // The first digest tells which algorithm made the list.
        algorithm = algorithm.or(checksum::Algorithm::from_digits(expected.len()));
        let status = match algorithm {
            Some(a) if a.digits() == expected.len() => {
                match checksum::digest(&base.join(&path), a) {
                    Ok(d) if d == expected => "ok",
                    Ok(_) => "mismatch",
                    Err(_) => "unreadable",
                }
            }
            _ => "wrong_length",
        };
        if !json {
            let text = match status {
                "ok" => "OK",
                "mismatch" => "FAILED",
                "unreadable" => "FAILED open or read",
                _ => "FAILED (the digest has the wrong length)",
            };
            out!("{}: {text}", checksum::shown(&path));
        }
        results.push((path, status));
    }
    let bad = results.iter().filter(|(_, s)| *s != "ok").count();
    let passed = bad == 0 && damaged == 0 && !results.is_empty();
    if json {
        print_json(&serde_json::json!({
            "algorithm": algorithm.map(|a| a.name()),
            "ok": passed,
            "damaged_lines": damaged,
            "files": results
                .iter()
                .map(|(p, s)| serde_json::json!({ "path": p.to_string_lossy(), "status": s }))
                .collect::<Vec<_>>(),
        }));
    } else {
        if results.is_empty() {
            eprintln!("nashi-cli: {}: no checksums found", list.display());
        }
        if bad > 0 {
            eprintln!("nashi-cli: {bad} file(s) could not be confirmed");
        }
        if damaged > 0 {
            eprintln!("nashi-cli: {damaged} line(s) are not checksums");
        }
    }
    ExitCode::from(u8::from(!passed))
}

fn main() -> ExitCode {
    let code = real_main();
    if std::io::stdout().flush().is_err() || STDOUT_FAILED.load(Ordering::Relaxed) {
        eprintln!("nashi-cli: the results could not be written to standard output");
        return ExitCode::from(1);
    }
    code
}

fn real_main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match cli.cmd {
        Cmd::Catalog => {
            let c = catalog::catalog(Deps::global());
            if json {
                print_json(&c);
            } else {
                out!("Formats:");
                for f in &c.formats {
                    out!(
                        "  {:<13} {:<13} → {}",
                        f.ext,
                        f.category.as_str(),
                        f.targets.join(", ")
                    );
                }
                out!("Tools:");
                for t in &c.tools {
                    let avail = if t.available {
                        String::new()
                    } else {
                        format!("  (missing: {})", t.missing.join(", "))
                    };
                    out!("  {:<17} {}{avail}", t.id, t.title.en);
                }
                out!("Actions:");
                for a in c.actions {
                    out!("  {:<17} {}", a.id, a.title.en);
                }
            }
        }
        Cmd::Wheel { files } => {
            let w = catalog::wheel(&wheel_files(&files), Deps::global());
            if json {
                print_json(&w);
            } else {
                for f in &w.files {
                    out!("{} ({}, {})", f.path, f.ext, f.category.as_str());
                }
                let mark = |a: bool| if a { "" } else { " (unavailable)" };
                out!(
                    "Convert: {}",
                    w.convert
                        .iter()
                        .map(|t| format!("{}{}", t.id, mark(t.available)))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                out!(
                    "Tools:   {}",
                    w.tools
                        .iter()
                        .map(|t| format!("{}{}", t.id, mark(t.available)))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                out!(
                    "Actions: {}",
                    w.actions
                        .iter()
                        .map(|a| a.id)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
        Cmd::Inspect { files } => {
            let deps = Deps::global();
            let list: Vec<detect::Inspect> = files
                .iter()
                .map(|f| {
                    detect::inspect(deps, &std::path::absolute(f).unwrap_or_else(|_| f.clone()))
                })
                .collect();
            if json {
                print_json(&serde_json::json!({ "files": list }));
            } else {
                for i in &list {
                    let cat = i.category.map(|c| c.as_str()).unwrap_or("unknown");
                    let mut extra = Vec::new();
                    if let Some(s) = i.size {
                        extra.push(format!("{s} bytes"));
                    }
                    if let Some(d) = i.duration {
                        extra.push(format!("{d:.2}s"));
                    }
                    if let (Some(w), Some(h)) = (i.width, i.height) {
                        extra.push(format!("{w}x{h}"));
                    }
                    if let Some(p) = i.pages {
                        extra.push(format!("{p} pages"));
                    }
                    out!("{}: {} ({cat}) {}", i.path, i.ext, extra.join(", "));
                }
            }
        }
        Cmd::Deps => {
            let r = deps::report(Deps::global());
            if json {
                print_json(&serde_json::json!({ "tools": r }));
            } else {
                for d in &r {
                    let state = if d.available { "ok     " } else { "missing" };
                    out!(
                        "  {state} {:<13} {:<12} pacman -S {}{}",
                        d.id,
                        d.version.as_deref().unwrap_or("-"),
                        d.package,
                        if d.optional { "  (optional)" } else { "" }
                    );
                }
            }
        }
        Cmd::Convert {
            target,
            files,
            out_dir,
            options,
            password_stdin,
        } => {
            return run_job(
                json,
                JobKind::Convert(target.to_ascii_lowercase()),
                files,
                out_dir,
                options,
                password_stdin,
            )
        }
        Cmd::Tool {
            tool_id,
            files,
            out_dir,
            options,
            password_stdin,
        } => {
            return run_job(
                json,
                JobKind::Tool(tool_id),
                files,
                out_dir,
                options,
                password_stdin,
            )
        }
        Cmd::Metadata { file } => {
            let abs = std::path::absolute(&file).unwrap_or(file);
            match nashi_core::engines::metadata::read(Deps::global(), &abs) {
                Ok(fields) => {
                    if json {
                        print_json(&serde_json::json!({ "fields": fields }));
                    } else {
                        for f in &fields {
                            out!("{}: {}", f.key, f.value);
                        }
                    }
                }
                Err(err) => {
                    let code = if err.code == ErrorCode::MissingDependency {
                        3
                    } else {
                        1
                    };
                    if json {
                        print_json(&serde_json::json!({
                            "error": { "code": err.code, "message": err.message }
                        }));
                    } else {
                        eprintln!("nashi-cli: {}", err.message);
                    }
                    return ExitCode::from(code);
                }
            }
        }
        Cmd::Preview {
            file,
            kind,
            out_dir,
            at,
            width,
            height,
            pages,
            color,
            adjust,
        } => {
            if let Err(e) = process::install_signal_handlers() {
                eprintln!("nashi-cli: cannot install signal handlers: {e}");
            }
            let req = preview::PreviewRequest {
                file,
                kind: kind.into(),
                out_dir,
                at,
                width,
                height,
                pages,
                color,
                adjust,
            };
            match preview::run(Deps::global(), &req) {
                Ok(out) => {
                    if json {
                        print_json(&out);
                    } else {
                        out!(
                            "{} ({}x{}): {} file(s)",
                            out.kind.as_str(),
                            out.width,
                            out.height,
                            out.files.len()
                        );
                        for f in &out.files {
                            out!("  {f}");
                        }
                    }
                }
                Err(err) => {
                    let code_num: u8 =
                        if err.code == ErrorCode::Cancelled || process::is_cancelled() {
                            130
                        } else if err.code == ErrorCode::MissingDependency {
                            3
                        } else {
                            1
                        };
                    if json {
                        print_json(&serde_json::json!({
                            "error": {
                                "code": err.code,
                                "message": err.message,
                            }
                        }));
                    } else {
                        let code_str = serde_json::to_value(err.code)
                            .ok()
                            .and_then(|v| v.as_str().map(String::from))
                            .unwrap_or_default();
                        eprintln!("error [{code_str}]: {}", err.message);
                    }
                    return ExitCode::from(code_num);
                }
            }
        }
        Cmd::Suggest {
            file,
            at,
            kinds,
            lang,
        } => {
            if let Err(e) = process::install_signal_handlers() {
                eprintln!("nashi-cli: cannot install signal handlers: {e}");
            }
            let req = suggest::SuggestRequest {
                file,
                at,
                kinds,
                lang,
            };
            match suggest::run(Deps::global(), &req) {
                Ok(out) => {
                    if json {
                        print_json(&out);
                    } else {
                        out!(
                            "{} suggestion(s) in {}x{} ({})",
                            out.rects.len(),
                            out.width,
                            out.height,
                            out.language
                        );
                        for r in &out.rects {
                            out!("  {} {},{} {}x{}", r.kind, r.x, r.y, r.w, r.h);
                        }
                    }
                }
                Err(err) => {
                    let code_num: u8 =
                        if err.code == ErrorCode::Cancelled || process::is_cancelled() {
                            130
                        } else if err.code == ErrorCode::MissingDependency {
                            3
                        } else {
                            1
                        };
                    if json {
                        print_json(&serde_json::json!({
                            "error": { "code": err.code, "message": err.message }
                        }));
                    } else {
                        eprintln!("nashi-cli: {}", err.message);
                    }
                    return ExitCode::from(code_num);
                }
            }
        }
        Cmd::Hash {
            files,
            algorithm,
            verify,
        } => {
            let algorithm = algorithm.map(Into::into);
            return match verify {
                Some(list) => hash_verify(&list, algorithm, json),
                None => hash_files(
                    &files,
                    algorithm.unwrap_or(checksum::Algorithm::Sha256),
                    json,
                ),
            };
        }
        Cmd::Download { url, kind, out_dir } => {
            if let Err(e) = process::install_signal_handlers() {
                eprintln!("nashi-cli: cannot install signal handlers: {e}");
            }
            let deps = Deps::global();
            let summary = if json {
                download::run(&url, kind.into(), out_dir.as_deref(), deps, &JsonSink)
            } else {
                let sink = HumanSink {
                    last: Mutex::new(None),
                };
                download::run(&url, kind.into(), out_dir.as_deref(), deps, &sink)
            };
            return ExitCode::from(summary.exit_code() as u8);
        }
    }
    ExitCode::SUCCESS
}
