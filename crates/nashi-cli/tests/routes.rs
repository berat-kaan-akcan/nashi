//! Conversion routes. Each group is skipped (not failed) when its tool is missing.

mod common;
use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;

fn sniff_is(p: &Path, magic: &[u8], offset: usize) {
    let h = std::fs::read(p).unwrap();
    assert!(
        h.len() >= offset + magic.len() && &h[offset..offset + magic.len()] == magic,
        "{} does not look right: {:?}",
        p.display(),
        &h[..h.len().min(16)]
    );
}

#[test]
fn image_to_image_and_pdf() {
    need!("magick");
    let d = tempfile::tempdir().unwrap();
    let p = png(d.path(), "pic.png");
    let before = hash(&p);
    for (t, magic, off) in [
        ("jpg", &b"\xFF\xD8\xFF"[..], 0),
        ("webp", b"WEBP", 8),
        ("tiff", b"II*\0", 0),
        ("bmp", b"BM", 0),
        ("pdf", b"%PDF", 0),
    ] {
        let r = convert(t, &[&p]);
        r.ok();
        let out = r.one();
        assert_eq!(out, d.path().join(format!("pic.{t}")));
        sniff_is(&out, magic, off);
    }
    let j = jpg(d.path(), "photo.jpg");
    let r = convert("png", &[&j]);
    r.ok();
    sniff_is(&r.one(), b"\x89PNG", 0);
    assert_eq!(hash(&p), before);
    assert_no_temp(d.path());
}

#[test]
fn image_avif_both_ways() {
    need!("magick", "ffmpeg");
    let d = tempfile::tempdir().unwrap();
    let p = png(d.path(), "pic.png");
    let r = convert("avif", &[&p]);
    r.ok();
    let avif = r.one();
    sniff_is(&avif, b"ftyp", 4);
    let r = convert("jpg", &[&avif]);
    r.ok();
    sniff_is(&r.one(), b"\xFF\xD8\xFF", 0);
}

#[test]
fn image_heic_reports_missing_or_works() {
    need!("magick");
    let d = tempfile::tempdir().unwrap();
    let p = png(d.path(), "pic.png");
    let r = convert("heic", &[&p]);
    if r.code == 0 {
        sniff_is(&r.one(), b"ftyp", 4);
    } else {
        skipped("HEIC output (libheif missing)");
        assert_eq!(r.code, 3);
        assert_eq!(r.error_codes(), ["missing_dependency"]);
    }
    assert_no_temp(d.path());
}

#[test]
fn svg_routes() {
    need!("magick");
    let d = tempfile::tempdir().unwrap();
    let v = svg(d.path(), "logo.svg");
    for (t, magic) in [
        ("png", &b"\x89PNG"[..]),
        ("pdf", b"%PDF"),
        ("jpg", b"\xFF\xD8\xFF"),
    ] {
        let r = convert(t, &[&v]);
        r.ok();
        sniff_is(&r.one(), magic, 0);
    }
}

#[test]
fn audio_routes() {
    need!("ffmpeg", "ffprobe");
    let d = tempfile::tempdir().unwrap();
    let w = wav(d.path(), "tone.wav", 1.0);
    for t in ["mp3", "m4a", "flac", "ogg", "opus", "aiff", "wma"] {
        let r = convert(t, &[&w]);
        r.ok();
        let out = r.one();
        let j = ffprobe_json(&out);
        assert_eq!(j["streams"][0]["codec_type"], "audio", "{t}");
        let dur: f64 = j["format"]["duration"].as_str().unwrap().parse().unwrap();
        assert!((dur - 1.0).abs() < 0.2, "{t} duration {dur}");
    }
    // And back from mp3.
    let r = convert("wav", &[&d.path().join("tone.mp3")]);
    assert_eq!(r.one(), d.path().join("tone (1).wav"));
    // Progress fractions were reported.
    assert!(r
        .events
        .iter()
        .any(|e| e["event"] == "progress" && e["fraction"].as_f64().is_some()));
}

#[test]
fn video_routes() {
    need!("ffmpeg", "ffprobe");
    let d = tempfile::tempdir().unwrap();
    let v = mp4(d.path(), "clip.mp4", 1.0, "161x121"); // odd size on purpose
    for t in [
        "mov", "mkv", "webm", "avi", "wmv", "gif", "mp3", "m4a", "wav", "flac", "ogg",
    ] {
        let r = convert(t, &[&v]);
        r.ok();
        let out = r.one();
        let j = ffprobe_json(&out);
        assert!(
            j["streams"].as_array().is_some_and(|s| !s.is_empty()),
            "{t}"
        );
    }
    let r = convert("mp4", &[&d.path().join("clip.gif")]);
    r.ok();
    let j = ffprobe_json(&r.one());
    assert_eq!(j["streams"][0]["codec_name"], "h264");
}

/// Only the sound is kept, for every video container.
#[test]
fn sound_of_a_video_is_saved_as_audio() {
    need!("ffmpeg", "ffprobe");
    let d = tempfile::tempdir().unwrap();
    let v = mp4(d.path(), "clip.mp4", 1.0, "160x120");
    for source in ["mp4", "mov", "mkv", "webm", "avi", "wmv"] {
        let dir = d.path().join(source);
        std::fs::create_dir(&dir).unwrap();
        let input = dir.join(format!("clip.{source}"));
        if source == "mp4" {
            std::fs::copy(&v, &input).unwrap();
        } else {
            let r = convert(source, &[&v]);
            r.ok();
            std::fs::rename(r.one(), &input).unwrap();
        }
        for (target, codec) in [
            ("m4a", "aac"),
            ("wav", "pcm_s16le"),
            ("flac", "flac"),
            ("ogg", "vorbis"),
        ] {
            let r = convert(target, &[&input]);
            r.ok();
            let j = ffprobe_json(&r.one());
            let streams = j["streams"].as_array().unwrap();
            assert_eq!(streams.len(), 1, "{source} -> {target}: {streams:?}");
            // A codec with more depth than 16 bits decodes to a deeper WAV.
            let found = streams[0]["codec_name"].as_str().unwrap();
            assert!(
                found == codec || (target == "wav" && found.starts_with("pcm_")),
                "{source} -> {target}: {found}"
            );
        }
    }
}

#[test]
fn audio_target_from_silent_video_is_invalid_input() {
    need!("ffmpeg", "ffprobe");
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("silent.mp4");
    tool(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=64x64:duration=1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            s(&p),
        ],
    );
    let r = convert("mp3", &[&p]);
    assert_eq!(r.error_codes(), ["invalid_input"]);
}

#[test]
fn pdf_routes() {
    need!("pdftoppm", "pdftotext");
    let d = tempfile::tempdir().unwrap();
    let one = pdf(d.path(), "one.pdf", 1);
    let three = pdf(d.path(), "three.pdf", 3);
    let r = convert("png", &[&one]);
    r.ok();
    assert_eq!(r.one(), d.path().join("one.png"));
    let r = convert("jpg", &[&three]);
    r.ok();
    let dir = r.one();
    assert_eq!(dir, d.path().join("three-pages"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
    let r = convert("txt", &[&three]);
    r.ok();
    let t = std::fs::read_to_string(r.one()).unwrap();
    assert!(t.contains("Page 1 hello") && t.contains("Page 3 hello"));
    let r = convert("md", &[&three]);
    r.ok();
    assert!(std::fs::read_to_string(r.one()).unwrap().contains("---"));
    let r = convert("epub", &[&one]);
    r.ok();
    sniff_is(&r.one(), b"PK\x03\x04", 0);
    assert_no_temp(d.path());
}

#[test]
fn pdf_to_office() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let p = pdf(d.path(), "doc.pdf", 1);
    for t in ["docx", "pptx"] {
        let r = convert(t, &[&p]);
        r.ok();
        sniff_is(&r.one(), b"PK\x03\x04", 0);
    }
    // Presentations: pptx -> pdf / png.
    let pptx = d.path().join("doc.pptx");
    let r = convert("pdf", &[&pptx]);
    r.ok();
    assert_eq!(r.one(), d.path().join("doc (1).pdf"));
    if have(&["pdftoppm"], "pptx -> png") {
        let r = convert("png", &[&pptx]);
        r.ok();
        sniff_is(&r.one(), b"\x89PNG", 0);
    }
}

#[test]
fn text_and_markdown_routes() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let t = text(d.path(), "notes.txt", "Hello text\n\nSecond paragraph\n");
    let m = text(d.path(), "readme.md", "# Title\n\nHello **world**\n");
    for target in ["docx", "pdf", "md", "html", "epub"] {
        let r = convert(target, &[&t]);
        r.ok();
        r.one();
    }
    assert_eq!(
        std::fs::read_to_string(d.path().join("notes.md")).unwrap(),
        "Hello text\n\nSecond paragraph\n"
    );
    for target in ["docx", "pdf", "txt", "html", "epub"] {
        let r = convert(target, &[&m]);
        r.ok();
        r.one();
    }
    let txt = std::fs::read_to_string(d.path().join("readme.txt")).unwrap();
    assert!(txt.contains("Hello world") && !txt.contains("**"));
    if have(&["pdftoppm"], "md -> png") {
        let r = convert("png", &[&m]);
        r.ok();
        sniff_is(&r.one(), b"\x89PNG", 0);
    }
}

/// A crafted Markdown file must not pull other local files into the EPUB
/// (pandoc runs under `--sandbox` or bubblewrap, never unconfined).
#[test]
fn pandoc_does_not_embed_outside_files() {
    need!("pandoc", "magick", "unzip");
    let d = tempfile::tempdir().unwrap();
    let secret_dir = tempfile::tempdir().unwrap();
    let secret = png(secret_dir.path(), "secret.png");
    let m = text(
        d.path(),
        "evil.md",
        &format!("# Title\n\n![x]({})\n", secret.display()),
    );
    let r = convert("epub", &[&m]);
    if r.error_codes() == ["missing_dependency"] {
        skipped("pandoc unusable without bubblewrap");
        return;
    }
    r.ok();
    let listing = Command::new("unzip")
        .arg("-l")
        .arg(r.one())
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&listing.stdout);
    assert!(
        !listing.contains("media/"),
        "outside file was embedded:\n{listing}"
    );
}

#[test]
fn docx_and_rtf_routes() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let t = text(d.path(), "src.txt", "Body text\n");
    convert("docx", &[&t]).ok();
    let docx = d.path().join("src.docx");
    for target in ["pdf", "txt", "md", "html", "epub"] {
        let r = convert(target, &[&docx]);
        r.ok();
        r.one();
    }
    if have(&["pdftoppm"], "docx -> jpg") {
        let r = convert("jpg", &[&docx]);
        r.ok();
        sniff_is(&r.one(), b"\xFF\xD8\xFF", 0);
    }
    let rtf = text(d.path(), "r.rtf", r"{\rtf1\ansi Hello RTF\par}");
    let r = convert("docx", &[&rtf]);
    r.ok();
    let r = convert("txt", &[&rtf]);
    r.ok();
    assert!(std::fs::read_to_string(r.one())
        .unwrap()
        .contains("Hello RTF"));
    // RTFD bundle (directory with TXT.rtf).
    let bundle = d.path().join("Note.rtfd");
    std::fs::create_dir(&bundle).unwrap();
    std::fs::write(bundle.join("TXT.rtf"), r"{\rtf1\ansi Bundle text\par}").unwrap();
    let r = convert("txt", &[&bundle]);
    r.ok();
    assert_eq!(r.one(), d.path().join("Note.txt"));
    assert!(std::fs::read_to_string(r.one())
        .unwrap()
        .contains("Bundle text"));
}

#[test]
fn spreadsheet_routes() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let c = text(d.path(), "t.csv", "a,b\n1,\"x,y\"\n");
    for target in ["xlsx", "ods", "tsv", "pdf"] {
        let r = convert(target, &[&c]);
        r.ok();
        r.one();
    }
    assert_eq!(
        std::fs::read_to_string(d.path().join("t.tsv")).unwrap(),
        "a\tb\n1\tx,y\n"
    );
    let r = convert("csv", &[&d.path().join("t.xlsx")]);
    r.ok();
    assert_eq!(
        std::fs::read_to_string(r.one()).unwrap(),
        "a,b\n1,\"x,y\"\n"
    );
    let r = convert("csv", &[&d.path().join("t.tsv")]);
    r.ok();
    let r = convert("xlsx", &[&d.path().join("t.ods")]);
    r.ok();
}

/// A sheet wider than a portrait page prints landscape, one page wide;
/// a narrow one stays portrait.
#[test]
fn spreadsheet_pdf_fits_page_width() {
    need!("soffice", "pdfinfo");
    let d = tempfile::tempdir().unwrap();
    let pages = |pdf: &Path| {
        let out = Command::new("pdfinfo").arg(pdf).output().unwrap();
        let info = String::from_utf8_lossy(&out.stdout).into_owned();
        let field = |k: &str| {
            info.lines()
                .find_map(|l| l.strip_prefix(k))
                .unwrap()
                .trim()
                .to_string()
        };
        let size: Vec<f64> = field("Page size:")
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect();
        (field("Pages:").parse::<u32>().unwrap(), size[0] > size[1])
    };
    // Twenty default-width columns: about 45 cm of content.
    let row: Vec<String> = (1..=20).map(|i| format!("col{i}")).collect();
    let wide = text(d.path(), "wide.csv", &format!("{}\n", row.join(",")));
    let r = convert("pdf", &[&wide]);
    r.ok();
    let (n, landscape) = pages(&r.one());
    assert!(landscape, "wide sheet should be landscape");
    assert_eq!(n, 1, "wide sheet should fit one page wide");

    let narrow = text(d.path(), "narrow.csv", "a,b\n1,2\n");
    let r = convert("pdf", &[&narrow]);
    r.ok();
    let (n, landscape) = pages(&r.one());
    assert!(!landscape, "narrow sheet should stay portrait");
    assert_eq!(n, 1);
}

#[test]
fn epub_source_routes() {
    need!("soffice");
    if !have_any(&["7z", "bsdtar", "pandoc"], "epub reader") {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let t = text(d.path(), "book.txt", "Chapter one text\n\nMore text\n");
    convert("epub", &[&t]).ok();
    let e = d.path().join("book.epub");
    for target in ["html", "txt", "md", "docx", "pdf"] {
        let r = convert(target, &[&e]);
        // Reading an EPUB takes pandoc, which only runs isolated.
        if r.error_codes() == ["missing_dependency"] {
            skipped(r.errors()[0]["message"].as_str().unwrap());
            return;
        }
        r.ok();
        r.one();
    }
    let txt = std::fs::read_to_string(d.path().join("book (1).txt")).unwrap();
    assert!(txt.contains("Chapter one text"));
}

fn textclipping(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    // Minimal binary plist: {"UTI-Data": {"public.utf8-plain-text": <data>}}
    let mut d = b"bplist00".to_vec();
    let mut offs = Vec::new();
    offs.push(d.len());
    d.extend_from_slice(&[0xD1, 1, 2]);
    offs.push(d.len());
    d.push(0x58);
    d.extend_from_slice(b"UTI-Data");
    offs.push(d.len());
    d.extend_from_slice(&[0xD1, 3, 4]);
    offs.push(d.len());
    let k = b"public.utf8-plain-text";
    d.extend_from_slice(&[0x5F, 0x10, k.len() as u8]);
    d.extend_from_slice(k);
    offs.push(d.len());
    d.extend_from_slice(&[0x4F, 0x10, text.len() as u8]);
    d.extend_from_slice(text.as_bytes());
    let table = d.len();
    d.extend(offs.iter().map(|o| *o as u8));
    d.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 1]);
    d.extend_from_slice(&(offs.len() as u64).to_be_bytes());
    d.extend_from_slice(&0u64.to_be_bytes());
    d.extend_from_slice(&(table as u64).to_be_bytes());
    let p = dir.join(name);
    std::fs::write(&p, d).unwrap();
    p
}

#[test]
fn textclipping_native_routes() {
    let d = tempfile::tempdir().unwrap();
    let c = textclipping(d.path(), "snip.textclipping", "Clipped words");
    for t in ["txt", "md", "epub"] {
        let r = convert(t, &[&c]);
        r.ok();
        r.one();
    }
    assert_eq!(
        std::fs::read_to_string(d.path().join("snip.txt")).unwrap(),
        "Clipped words"
    );
    if have(&["soffice"], "textclipping -> docx") {
        let r = convert("docx", &[&c]);
        r.ok();
    }
    // Garbage clipping -> invalid_input.
    let bad = text(d.path(), "bad.textclipping", "nothing here");
    assert_eq!(convert("txt", &[&bad]).error_codes(), ["invalid_input"]);
}

#[test]
fn subtitle_routes() {
    let d = tempfile::tempdir().unwrap();
    let srt = text(d.path(), "s.srt", "1\n00:00:01,000 --> 00:00:02,500\nHello <b>there</b>\n\n2\n00:00:03,000 --> 00:00:04,000\nBye\n");
    let r = convert("vtt", &[&srt]);
    r.ok();
    let vtt = r.one();
    let v = std::fs::read_to_string(&vtt).unwrap();
    assert!(v.starts_with("WEBVTT\n\n00:00:01.000 --> 00:00:02.500\nHello <b>there</b>"));
    let r = convert("srt", &[&vtt]);
    assert_eq!(
        std::fs::read_to_string(r.one()).unwrap(),
        std::fs::read_to_string(&srt).unwrap() + "\n"
    );
    let r = convert("txt", &[&vtt]);
    assert_eq!(
        std::fs::read_to_string(r.one()).unwrap(),
        "Hello there\nBye\n"
    );
    let empty = text(d.path(), "e.srt", "nothing");
    assert_eq!(convert("vtt", &[&empty]).error_codes(), ["invalid_input"]);
}

fn make_tree(dir: &Path) -> std::path::PathBuf {
    let src = dir.join("tree");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("a.txt"), "alpha").unwrap();
    std::fs::write(src.join("sub/b.txt"), "beta").unwrap();
    src
}

fn archive_routes_with(env: &[(&str, &str)]) {
    let d = tempfile::tempdir().unwrap();
    let src = make_tree(d.path());
    let zip = d.path().join("pack.zip");
    if have(&["7z"], "zip made by 7z") {
        let st = std::process::Command::new("7z")
            .args(["a", "-tzip", "-bso0", s(&zip), "a.txt", "sub"])
            .current_dir(&src)
            .status()
            .unwrap();
        assert!(st.success());
    } else {
        tool(
            "bsdtar",
            &[
                "--format",
                "zip",
                "-cf",
                s(&zip),
                "-C",
                s(&src),
                "a.txt",
                "sub",
            ],
        );
    }
    let conv = |t: &str, p: &Path| {
        let r = run_env(&["convert", t, s(p), "--json"], env);
        r.ok();
        r.one()
    };
    let tar = conv("tar", &zip);
    assert_eq!(tar, d.path().join("pack.tar"));
    sniff_is(&tar, b"ustar", 257);
    let tgz = conv("gz", &zip);
    assert_eq!(tgz, d.path().join("pack.tar.gz"));
    sniff_is(&tgz, b"\x1F\x8B", 0);
    let z2 = conv("zip", &tgz);
    assert_eq!(z2, d.path().join("pack (1).zip"));
    let z3 = conv("zip", &tar);
    sniff_is(&z3, b"PK\x03\x04", 0);
    // Extract each and verify content.
    for a in [&zip, &tgz, &tar, &z2] {
        let r = run_env(&["tool", "extractArchive", s(a), "--json"], env);
        r.ok();
        let out = r.one();
        assert!(out
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("-extracted"));
        assert_eq!(
            std::fs::read_to_string(out.join("sub/b.txt")).unwrap(),
            "beta"
        );
    }
    // Single-file .gz (not a tarball).
    let gz = d.path().join("note.txt.gz");
    if have(&["gzip"], "single-file .gz") {
        let f = std::fs::File::create(&gz).unwrap();
        let st = std::process::Command::new("gzip")
            .args(["-c", s(&src.join("a.txt"))])
            .stdout(f)
            .status()
            .unwrap();
        assert!(st.success());
        let r = run_env(&["tool", "extractArchive", s(&gz), "--json"], env);
        r.ok();
        assert_eq!(
            std::fs::read_to_string(r.one().join("note.txt")).unwrap(),
            "alpha"
        );
        let z = conv("zip", &gz);
        sniff_is(&z, b"PK\x03\x04", 0);
    }
    assert_no_temp(d.path());
}

#[test]
fn archive_routes_7z() {
    need!("7z");
    archive_routes_with(&[]);
}

#[test]
fn archive_routes_bsdtar_fallback() {
    need!("bsdtar");
    archive_routes_with(&[("NASHI_DISABLE_TOOLS", "7z")]);
}

#[test]
fn html_to_pdf() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let page = text(
        d.path(),
        "page.html",
        "<!doctype html><html><body><h1>Hello page</h1><script>document.write('SCRIPTED')</script></body></html>",
    );
    let r = convert("pdf", &[&page]);
    r.ok();
    let pdf = r.one();
    sniff_is(&pdf, b"%PDF", 0);
    if have(&["pdftotext"], "text of the PDF") {
        let out = std::process::Command::new("pdftotext")
            .arg(&pdf)
            .arg("-")
            .output()
            .unwrap();
        let txt = String::from_utf8_lossy(&out.stdout);
        assert!(txt.contains("Hello page"), "{txt}");
        assert!(!txt.contains("SCRIPTED"), "script ran: {txt}");
    }
}

/// A flat ODS workbook with one text cell per sheet (`None`: empty sheet).
fn workbook(dir: &Path, name: &str, sheets: &[(&str, Option<&str>)]) -> PathBuf {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2" office:mimetype="application/vnd.oasis.opendocument.spreadsheet"><office:body><office:spreadsheet>"#,
    );
    for (sheet, cell) in sheets {
        xml.push_str(&format!(r#"<table:table table:name="{sheet}">"#));
        if let Some(c) = cell {
            xml.push_str(&format!(
                r#"<table:table-row><table:table-cell office:value-type="string"><text:p>{c}</text:p></table:table-cell></table:table-row>"#
            ));
        }
        xml.push_str("</table:table>");
    }
    xml.push_str("</office:spreadsheet></office:body></office:document>");
    let flat = text(dir, "book.fods", &xml);
    let profile = dir.join("lo-profile");
    let ext = name.rsplit('.').next().unwrap();
    tool(
        "soffice",
        &[
            &format!("-env:UserInstallation=file://{}", s(&profile)),
            "--headless",
            "--convert-to",
            ext,
            "--outdir",
            s(dir),
            s(&flat),
        ],
    );
    std::fs::remove_dir_all(profile).unwrap();
    std::fs::remove_file(flat).unwrap();
    let p = dir.join(name);
    std::fs::rename(dir.join(format!("book.{ext}")), &p).unwrap();
    p
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn every_filled_sheet_becomes_a_csv() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let book = workbook(
        d.path(),
        "fruit.xlsx",
        &[
            ("Boş", None),
            ("Zam", Some("elma")),
            ("Ağaç", Some("armut")),
        ],
    );
    let r = convert("csv", &[&book]);
    r.ok();
    let dir = r.one();
    assert_eq!(dir, d.path().join("fruit-sheets"));
    let names: Vec<_> = walk(&dir)
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(read(&dir.join("fruit-Zam.csv")), "elma\n");
    assert_eq!(read(&dir.join("fruit-Ağaç.csv")), "armut\n");
    assert_no_temp(d.path());
}

#[test]
fn a_workbook_with_one_filled_sheet_is_one_csv() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let book = workbook(
        d.path(),
        "one.xlsx",
        &[("Empty", None), ("Data", Some("elma"))],
    );
    let r = convert("tsv", &[&book]);
    r.ok();
    assert_eq!(r.one(), d.path().join("one.tsv"));
    assert_eq!(read(&r.one()), "elma\n");
}

/// LibreOffice builds file names from sheet names, so these would fail the
/// export or leave its folder.
#[test]
fn sheet_names_cannot_choose_the_path() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let book = workbook(
        d.path(),
        "odd.ods",
        &[
            ("x/../../../evil", Some("one")),
            ("a%2Fb", Some("two")),
            ("R&amp;D", Some("three")),
        ],
    );
    let r = convert("csv", &[&book]);
    r.ok();
    let dir = r.one();
    let mut texts: Vec<_> = walk(&dir).iter().map(|p| read(p)).collect();
    texts.sort();
    assert_eq!(texts, ["one\n", "three\n", "two\n"]);
    assert_eq!(read(&dir.join("odd-a%2Fb.csv")), "two\n");
    assert_eq!(read(&dir.join("odd-R&D.csv")), "three\n");
    // Only the workbook and the output folder.
    assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 2);
}

#[test]
fn csv_that_is_not_utf8_keeps_its_letters() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let expected = "ad\tşehir\nÇağrı\tİzmir\n";
    let turkish = d.path().join("cp1254.csv");
    std::fs::write(&turkish, b"ad,\xfeehir\n\xc7a\xf0r\xfd,\xddzmir\n").unwrap();
    let utf16 = d.path().join("utf16.csv");
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(
        "ad,şehir\nÇağrı,İzmir\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    std::fs::write(&utf16, bytes).unwrap();
    for input in [&turkish, &utf16] {
        let before = hash(input);
        let r = convert("tsv", &[input]);
        r.ok();
        assert_eq!(read(&r.one()), expected, "{}", input.display());
        assert_eq!(hash(input), before);
    }
}

/// Turkish and most European Excel versions separate CSV with semicolons,
/// because the comma is their decimal mark.
#[test]
fn semicolon_csv_keeps_its_columns() {
    need!("soffice");
    let d = tempfile::tempdir().unwrap();
    let c = text(
        d.path(),
        "tr.csv",
        "ad;fiyat;tarih\nelma;1,5;3.12.2026\narmut;1.234,50;4.5\n",
    );
    // Between text formats nothing but the separator changes.
    let r = convert("tsv", &[&c]);
    r.ok();
    assert_eq!(
        read(&r.one()),
        "ad\tfiyat\ttarih\nelma\t1,5\t3.12.2026\narmut\t1.234,50\t4.5\n"
    );
    // In a workbook the prices are numbers, and nothing else turns into a date.
    let r = convert("xlsx", &[&c]);
    r.ok();
    let r = convert("tsv", &[&r.one()]);
    r.ok();
    assert_eq!(
        read(&r.one()),
        "ad\tfiyat\ttarih\nelma\t1.5\t3.12.2026\narmut\t1234.5\t4.5\n"
    );
}

#[test]
fn text_that_is_not_utf8_keeps_its_letters() {
    need!("soffice", "pdftotext");
    let d = tempfile::tempdir().unwrap();
    for name in ["note.txt", "readme.md"] {
        let input = d.path().join(name);
        std::fs::write(&input, b"\xc7a\xf0r\xfd \xfe\xfd\xfe\n").unwrap();
        let before = hash(&input);
        let r = convert("pdf", &[&input]);
        r.ok();
        let out = Command::new("pdftotext")
            .args([s(&r.one()), "-"])
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(shown.contains("Çağrı şış"), "{name}: {shown}");
        assert_eq!(hash(&input), before);
    }
    let r = convert("md", &[&d.path().join("note.txt")]);
    r.ok();
    assert_eq!(read(&r.one()), "Çağrı şış\n");
}

#[test]
fn subtitles_that_are_not_utf8_keep_their_letters() {
    let d = tempfile::tempdir().unwrap();
    let turkish = d.path().join("cp1254.srt");
    std::fs::write(
        &turkish,
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\n\xc7a\xf0r\xfd \xfe\xfd\xfe\r\n",
    )
    .unwrap();
    let utf16 = d.path().join("utf16.srt");
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(
        "1\r\n00:00:01,000 --> 00:00:02,000\r\nÇağrı şış\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    std::fs::write(&utf16, bytes).unwrap();
    for input in [&turkish, &utf16] {
        let before = hash(input);
        for target in ["vtt", "txt"] {
            let r = convert(target, &[input]);
            r.ok();
            let out = read(&r.one());
            assert!(out.trim_end().ends_with("Çağrı şış"), "{target}: {out}");
        }
        assert_eq!(hash(input), before);
    }
}
