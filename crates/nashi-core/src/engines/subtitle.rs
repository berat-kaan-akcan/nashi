//! SRT ↔ VTT and subtitle → plain text, natively.

use std::path::PathBuf;

use super::{Ctx, Input};
use crate::events::{JobError, JobResult};

#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: Vec<String>,
}

fn parse_ts(s: &str) -> Option<u64> {
    let s = s.trim().replace(',', ".");
    let (hms, ms) = s.split_once('.').unwrap_or((&s, "0"));
    let parts: Vec<&str> = hms.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<u64>().ok()?,
            m.parse::<u64>().ok()?,
            s.parse::<u64>().ok()?,
        ),
        [m, s] => (0, m.parse::<u64>().ok()?, s.parse::<u64>().ok()?),
        _ => return None,
    };
    let mut ms_str: String = ms.chars().take(3).collect();
    while ms_str.len() < 3 {
        ms_str.push('0');
    }
    let ms: u64 = ms_str.parse().ok()?;
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

fn timing(line: &str) -> Option<(u64, u64)> {
    let (a, b) = line.split_once("-->")?;
    let b = b.split_whitespace().next()?; // drop VTT cue settings
    Some((parse_ts(a)?, parse_ts(b)?))
}

/// Parse SRT or VTT (the format is detected per block).
pub fn parse(text: &str) -> Vec<Cue> {
    let text = text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let header = text.lines().next().unwrap_or("");
    let webvtt =
        header == "WEBVTT" || header.starts_with("WEBVTT ") || header.starts_with("WEBVTT\t");
    let mut cues = Vec::new();
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        let Some(ti) = lines.iter().position(|l| l.contains("-->")) else {
            continue; // header, NOTE, STYLE, REGION
        };
        if lines[..ti]
            .iter()
            .any(|l| l.starts_with("NOTE") || l.starts_with("STYLE"))
        {
            continue;
        }
        // A cue also ends at the next timing line, for files without blank lines.
        let mut i = ti;
        while let Some((start_ms, end_ms)) = lines.get(i).and_then(|l| timing(l)) {
            i += 1;
            let mut body: Vec<String> = Vec::new();
            while i < lines.len() && timing(lines[i]).is_none() {
                body.push(lines[i].to_string());
                i += 1;
            }
            // SRT numbers its cues, so digits right before a timing line are the
            // next number. WebVTT has no numbers, so there they are the cue's text.
            let numbered = body.last().is_some_and(|l| {
                let l = l.trim();
                !l.is_empty() && l.chars().all(|c| c.is_ascii_digit())
            });
            if i < lines.len() && !webvtt && numbered {
                body.pop();
            }
            cues.push(Cue {
                start_ms,
                end_ms,
                text: body,
            });
        }
    }
    // WebVTT requires start-time order; the stable sort keeps cues that start together in file order.
    cues.sort_by_key(|c| c.start_ms);
    cues
}

fn fmt_ts(ms: u64, sep: char) -> String {
    format!(
        "{:02}:{:02}:{:02}{sep}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub fn to_srt(cues: &[Cue]) -> String {
    let mut o = String::new();
    for (i, c) in cues.iter().enumerate() {
        o.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            fmt_ts(c.start_ms, ','),
            fmt_ts(c.end_ms, ','),
            srt_lines(&c.text).join("\n")
        ));
    }
    o
}

/// SRT files from VLC, mpv and Aegisub move a caption with the SSA-style
/// `{\an1}`…`{\an9}` override, which WebVTT players show as text. A line that
/// held only tags goes too: a blank line would end the WebVTT cue.
fn without_position_tags(lines: &[String]) -> Vec<String> {
    let mut kept = Vec::with_capacity(lines.len());
    for line in lines {
        let mut out = String::with_capacity(line.len());
        let mut rest = line.as_str();
        let mut tagged = false;
        while let Some(at) = rest.find("{\\an") {
            let tail = &rest.as_bytes()[at + 4..];
            if tail.len() >= 2 && (b'1'..=b'9').contains(&tail[0]) && tail[1] == b'}' {
                out.push_str(&rest[..at]);
                rest = &rest[at + 6..];
                tagged = true;
            } else {
                out.push_str(&rest[..at + 4]);
                rest = &rest[at + 4..];
            }
        }
        out.push_str(rest);
        if !(tagged && out.trim().is_empty()) {
            kept.push(out);
        }
    }
    kept
}

pub fn to_vtt(cues: &[Cue]) -> String {
    let mut o = String::from("WEBVTT\n\n");
    for c in cues {
        o.push_str(&format!(
            "{} --> {}\n{}\n\n",
            fmt_ts(c.start_ms, '.'),
            fmt_ts(c.end_ms, '.'),
            without_position_tags(&c.text)
                .iter()
                .map(|l| vtt_line(l))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    o
}

/// What follows the `<` of a real cue tag, up to and including its `>`.
struct CueTag<'a> {
    /// `/` for a closing tag, else empty.
    slash: &'a str,
    /// Lower-case name, or empty for a timestamp.
    name: String,
    /// Everything after the name: classes, annotation or attributes, and `>`.
    rest: &'a str,
    len: usize,
}

/// Reads a cue tag from the text after a `<`. Only the tags and timestamps of
/// WebVTT and SRT count, so "5 < 6 and 7 > 3" and "x <b + 1" stay text.
fn cue_tag(s: &str) -> Option<CueTag<'_>> {
    // A tag never holds another `<`, which also keeps long runs of them linear.
    let close = s.find(['<', '>']).filter(|i| s[*i..].starts_with('>'))?;
    let inner = &s[..close];
    let tag = |slash, name: String, rest| {
        Some(CueTag {
            slash,
            name,
            rest,
            len: close + 1,
        })
    };
    if is_timestamp(inner) {
        return tag("", String::new(), &s[..=close]);
    }
    let body = inner.strip_prefix('/').unwrap_or(inner);
    let slash = &inner[..inner.len() - body.len()];
    let end = body
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(body.len());
    let name = body[..end].to_ascii_lowercase();
    let after = &body[end..];
    let gap = |c: char| matches!(c, ' ' | '\t' | '\x0c');
    let known = match name.as_str() {
        "b" | "i" | "u" | "c" | "ruby" | "rt" => {
            after.is_empty() || after.starts_with('.') && !after.contains(char::is_whitespace)
        }
        "v" | "lang" => after.is_empty() || after.starts_with('.') || after.starts_with(gap),
        "font" => after.is_empty() || after.starts_with(gap),
        _ => false,
    };
    if !known {
        return None;
    }
    let from = slash.len() + end;
    tag(slash, name, &s[from..=close])
}

/// `mm:ss.ttt` or `hh:mm:ss.ttt`, as WebVTT writes them inside a cue.
fn is_timestamp(s: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let Some((clock, ms)) = s.split_once('.') else {
        return false;
    };
    let parts: Vec<&str> = clock.splitn(4, ':').collect();
    matches!(parts.len(), 2 | 3)
        && digits(ms)
        && ms.len() == 3
        && digits(parts[0])
        && parts[0].len() >= 2
        && parts[1..].iter().all(|p| digits(p) && p.len() == 2)
}

/// Copies `s`, passing every cue tag to `tag` and every other piece to `text`.
fn map_markup(
    s: &str,
    mut tag: impl FnMut(&CueTag, &mut String),
    text: impl Fn(&str, &mut String),
) -> String {
    let mut out = String::with_capacity(s.len());
    let mut from = 0;
    let mut at = 0;
    while let Some(i) = s[at..].find('<') {
        let start = at + i;
        at = start + 1;
        if let Some(t) = cue_tag(&s[at..]) {
            text(&s[from..start], &mut out);
            tag(&t, &mut out);
            at += t.len;
            from = at;
        }
    }
    text(&s[from..], &mut out);
    out
}

/// WebVTT players read a bare `<` or `&` as markup and drop text after it.
/// Tag names are case-sensitive there, so `<I>` from SRT becomes `<i>`.
fn vtt_line(s: &str) -> String {
    map_markup(
        s,
        |t, out| {
            out.push('<');
            out.push_str(t.slash);
            out.push_str(&t.name);
            out.push_str(t.rest);
        },
        |text, out| {
            for (i, c) in text.char_indices() {
                match c {
                    '<' => out.push_str("&lt;"),
                    '&' if !starts_entity(&text[i + 1..]) => out.push_str("&amp;"),
                    c => out.push(c),
                }
            }
        },
    )
}

/// Whether the text after a `&` completes an entity such as `amp;` or `#39;`.
fn starts_entity(s: &str) -> bool {
    // The longest HTML entity name has 31 letters; the limit keeps this linear.
    let Some(end) = s.bytes().take(40).position(|b| b == b';') else {
        return false;
    };
    let name = &s[..end];
    let all = |s: &str, ok: fn(&u8) -> bool| !s.is_empty() && s.as_bytes().iter().all(ok);
    match name.strip_prefix('#') {
        Some(n) => match n.strip_prefix(['x', 'X']) {
            Some(hex) => all(hex, u8::is_ascii_hexdigit),
            None => all(n, u8::is_ascii_digit),
        },
        None => {
            name.starts_with(|c: char| c.is_ascii_alphabetic())
                && all(name, u8::is_ascii_alphanumeric)
        }
    }
}

/// `&amp;` goes last, so that `&amp;lt;` stays the text `&lt;`.
fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// SRT knows `<b>`, `<i>`, `<u>` and `<font>`; classes and the other WebVTT
/// tags would show as text. A blank line would end the cue, so none is kept.
fn srt_lines(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            decode_entities(&map_markup(
                l,
                |t, out| {
                    if matches!(t.name.as_str(), "b" | "i" | "u") {
                        out.push_str(&format!("<{}{}>", t.slash, t.name));
                    } else if t.name == "font" {
                        out.push_str(&format!("<{}font{}", t.slash, t.rest));
                    }
                },
                |text, out| out.push_str(text),
            ))
        })
        .filter(|l| !l.trim().is_empty())
        .collect()
}

/// Plain text: no tags, and no `{…}` overrides from SSA-style SRT files.
fn strip_markup(s: &str) -> String {
    let untagged = map_markup(s, |_, _| {}, |text, out| out.push_str(text));
    let mut o = String::new();
    let mut in_brace = false;
    for ch in untagged.chars() {
        match ch {
            '{' => in_brace = true,
            '}' if in_brace => in_brace = false,
            c if !in_brace => o.push(c),
            _ => {}
        }
    }
    decode_entities(&o)
}

pub fn to_txt(cues: &[Cue]) -> String {
    let mut o = String::new();
    for c in cues {
        for l in &c.text {
            let t = strip_markup(l);
            let t = t.trim();
            if !t.is_empty() {
                o.push_str(t);
                o.push('\n');
            }
        }
    }
    o
}

pub fn convert(ctx: &Ctx, input: &Input, target: &str) -> JobResult<PathBuf> {
    ctx.progress(None, "Converting");
    let raw = std::fs::read(&input.path)?;
    // Older subtitle files are often in a Windows code page.
    let text = match crate::textenc::decode_foreign(&raw) {
        Some(text) => text.into(),
        None => String::from_utf8_lossy(&raw),
    };
    let cues = parse(&text);
    if cues.is_empty() {
        return Err(JobError::invalid_input("no subtitle cues found"));
    }
    let out = match target {
        "srt" => to_srt(&cues),
        "vtt" => to_vtt(&cues),
        "txt" => to_txt(&cues),
        _ => {
            return Err(JobError::unsupported(format!(
                "subtitles to .{target} are not supported"
            )))
        }
    };
    let staged = input.stage("", target)?;
    std::fs::write(staged.path(), out)?;
    Ok(staged.commit()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "1\r\n00:00:01,000 --> 00:00:02,500\r\nHello <i>world</i>\r\n\r\n2\r\n00:01:02,003 --> 01:00:00,000\r\nLine one\r\nLine two\r\n";
    const VTT: &str = "WEBVTT\n\nNOTE a comment\n\nintro\n00:01.000 --> 00:02.500 align:start\nHello <i>world</i>\n\n01:02.003 --> 1:00:00.000\nLine one\nLine two\n";

    #[test]
    fn position_tags() {
        let lines = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            without_position_tags(&lines(&[
                "{\\an8}Top",
                "{\\an2} {\\an8} ",
                "a {\\an0} {\\b1}b"
            ])),
            lines(&["Top", "a {\\an0} {\\b1}b"])
        );
        // A line that was already blank is not a tag line.
        assert_eq!(without_position_tags(&lines(&["x", ""])), lines(&["x", ""]));
    }

    #[test]
    fn roundtrip() {
        let a = parse(SRT);
        let b = parse(VTT);
        assert_eq!(a, b);
        assert_eq!(a[1].start_ms, 62_003);
        let vtt = to_vtt(&a);
        assert!(vtt.starts_with("WEBVTT\n\n00:00:01.000 --> 00:00:02.500\n"));
        assert_eq!(parse(&vtt), a);
        let srt = to_srt(&b);
        assert!(srt.starts_with("1\n00:00:01,000 --> 00:00:02,500\n"));
        assert_eq!(parse(&srt), a);
        assert_eq!(to_txt(&a), "Hello world\nLine one\nLine two\n");
    }

    fn cue(text: &str) -> Vec<Cue> {
        vec![Cue {
            start_ms: 0,
            end_ms: 1000,
            text: text.split('\n').map(String::from).collect(),
        }]
    }

    fn body(file: &str) -> &str {
        file.split_once("00:00:01")
            .unwrap()
            .1
            .split_once('\n')
            .unwrap()
            .1
            .trim_end()
    }

    #[test]
    fn text_that_only_looks_like_markup_stays() {
        for text in [
            "5 < 6 and 7 > 3",
            "I <3 you",
            "x <b + 1 and y > 3",
            "<i love you",
            "x <c + 1 and y > 3",
        ] {
            assert_eq!(to_txt(&cue(text)), format!("{text}\n"));
            assert_eq!(body(&to_srt(&cue(text))), text);
            // WebVTT players read a bare `<` as the start of a tag.
            assert_eq!(body(&to_vtt(&cue(text))), text.replace('<', "&lt;"));
        }
    }

    #[test]
    fn webvtt_only_tags_leave_srt() {
        let c = cue(
            "<c.red>Red</c> <v.loud Ann>Hi</v> <lang.x en>yo</lang> <ruby.a>base<rt.b>top</rt></ruby>\n\
             <b.big>Bold</b> <i.x>it</i> <u.y.z>un</u> <00:01.500>late <font color=\"red\">f</font>",
        );
        assert_eq!(
            body(&to_srt(&c)),
            "Red Hi yo basetop\n<b>Bold</b> <i>it</i> <u>un</u> late <font color=\"red\">f</font>"
        );
        assert_eq!(to_txt(&c), "Red Hi yo basetop\nBold it un late f\n");
    }

    #[test]
    fn webvtt_output_escapes_only_what_needs_it() {
        assert_eq!(
            body(&to_vtt(&cue(
                "Tom & Jerry &amp; &#60; <I>Al</I> <c.red>x</c>"
            ))),
            "Tom &amp; Jerry &amp; &#60; <i>Al</i> <c.red>x</c>"
        );
    }

    #[test]
    fn entities_are_decoded_once() {
        let c = cue("Tom &amp; Jerry &lt;3 &amp;lt;");
        assert_eq!(body(&to_srt(&c)), "Tom & Jerry <3 &lt;");
        assert_eq!(to_txt(&c), "Tom & Jerry <3 &lt;\n");
    }

    #[test]
    fn blank_lines_do_not_cut_an_srt_cue() {
        let vtt = "WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n \t\nGoodbye\n";
        let srt = to_srt(&parse(vtt));
        assert_eq!(srt, "1\n00:00:01,000 --> 00:00:02,000\nHello\nGoodbye\n\n");
    }

    #[test]
    fn long_runs_of_tag_starts_stay_fast() {
        let noise = "<".repeat(200_000) + &"<v ".repeat(50_000) + &"&a".repeat(100_000);
        let started = std::time::Instant::now();
        to_vtt(&cue(&noise));
        to_srt(&cue(&noise));
        to_txt(&cue(&noise));
        assert!(started.elapsed().as_secs() < 5);
    }
}
