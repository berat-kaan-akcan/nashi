//! Page setup for spreadsheet → PDF.
//!
//! LibreOffice prints a sheet with its own page style, which for most files
//! is A4/Letter portrait at 100%: a table wider than the page spills its last
//! columns onto separate pages. Before printing, the sheet is saved as flat
//! ODS (`.fods`, one XML file) and its page styles are rewritten here:
//!
//! - a page style whose sheets are wider than its portrait print area turns
//!   landscape; narrow (long) sheets keep portrait;
//! - every page style fits its sheets to one page wide (`style:scale-to-X`),
//!   unless the file already asks for a custom scale or page count.
//!
//! The XML is written by LibreOffice itself, so a small tag scanner is enough;
//! anything unexpected leaves the style unchanged.

use std::collections::HashMap;

/// Default page when a style gives no size: A4, 2 cm side margins
/// (LibreOffice's defaults).
const DEFAULT_PAGE: (f64, f64) = (595.3, 841.9);
const DEFAULT_MARGIN: f64 = 56.7;
/// Columns past this are never content (Calc's max is 16384).
const MAX_COLS: u64 = 16_384;

/// One XML tag: its byte range and text (`<name attr="…" …>`).
pub(super) struct Tag<'a> {
    pub start: usize,
    pub end: usize,
    pub text: &'a str,
}

impl<'a> Tag<'a> {
    pub fn name(&self) -> &'a str {
        let t = self.text.trim_start_matches('<').trim_start_matches('/');
        let n = t
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(t.len());
        &t[..n]
    }
    pub fn is_close(&self) -> bool {
        self.text.starts_with("</")
    }
    pub fn is_empty(&self) -> bool {
        self.text.ends_with("/>")
    }
    pub fn attr(&self, name: &str) -> Option<&'a str> {
        attr(self.text, name)
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = tag[from..].find(name) {
        let at = from + i;
        let before = tag[..at].chars().next_back();
        let rest = &tag[at + name.len()..];
        if before.is_some_and(char::is_whitespace) {
            if let Some(v) = rest.strip_prefix("=\"") {
                return v.find('"').map(|e| &v[..e]);
            }
        }
        from = at + name.len();
    }
    None
}

/// All element tags in order (comments, declarations and text skipped).
pub(super) fn tags(xml: &str) -> Vec<Tag<'_>> {
    let b = xml.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(off) = xml[i..].find('<') {
        let start = i + off;
        if xml[start..].starts_with("<!--") {
            i = xml[start..].find("-->").map_or(b.len(), |e| start + e + 3);
            continue;
        }
        // Find the closing '>' outside quoted attribute values.
        let mut j = start + 1;
        let mut quote: Option<u8> = None;
        while j < b.len() {
            match (quote, b[j]) {
                (Some(q), c) if c == q => quote = None,
                (None, b'"' | b'\'') => quote = Some(b[j]),
                (None, b'>') => break,
                _ => {}
            }
            j += 1;
        }
        if j >= b.len() {
            break;
        }
        let text = &xml[start..=j];
        if !(text.starts_with("<?") || text.starts_with("<!")) {
            out.push(Tag {
                start,
                end: j + 1,
                text,
            });
        }
        i = j + 1;
    }
    out
}

/// A length such as `2.5cm` in points.
fn length_pt(v: &str) -> Option<f64> {
    let split = v.find(|c: char| c.is_ascii_alphabetic())?;
    let n: f64 = v[..split].parse().ok()?;
    let k = match &v[split..] {
        "pt" => 1.0,
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        "in" => 72.0,
        "pc" => 12.0,
        "px" => 0.75,
        _ => return None,
    };
    Some(n * k)
}

fn count(v: Option<&str>) -> u64 {
    v.and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .clamp(1, MAX_COLS)
}

/// One sheet while scanning: its table style, column runs (width, count),
/// the column after the last used cell, and the current cell's column.
struct Sheet {
    style: String,
    runs: Vec<(f64, u64)>,
    last: u64,
    col: u64,
}

/// Width (pt) of the used columns of every table, with its style name.
fn table_widths(tags: &[Tag<'_>]) -> Vec<(String, f64)> {
    let mut col_width: HashMap<&str, f64> = HashMap::new();
    let mut cur_style: Option<&str> = None;
    for t in tags {
        match t.name() {
            "style:style" if !t.is_close() => {
                cur_style = (t.attr("style:family") == Some("table-column"))
                    .then(|| t.attr("style:name"))
                    .flatten();
            }
            "style:table-column-properties" => {
                if let (Some(n), Some(w)) =
                    (cur_style, t.attr("style:column-width").and_then(length_pt))
                {
                    col_width.insert(n, w);
                }
            }
            _ => {}
        }
    }
    let default_col = 64.0; // Calc's default column (2.26 cm)

    let mut out = Vec::new();
    let mut table: Option<Sheet> = None;
    let mut depth = 0usize;
    for t in tags {
        match (t.name(), t.is_close()) {
            ("table:table", false) if !t.is_empty() => {
                depth += 1;
                if depth == 1 {
                    let style = t.attr("table:style-name").unwrap_or("").to_string();
                    table = Some(Sheet {
                        style,
                        runs: Vec::new(),
                        last: 0,
                        col: 0,
                    });
                }
            }
            ("table:table", true) => {
                if depth == 1 {
                    if let Some(Sheet {
                        style, runs, last, ..
                    }) = table.take()
                    {
                        let mut left = last;
                        let mut w = 0.0;
                        for (cw, n) in runs {
                            if left == 0 {
                                break;
                            }
                            let take = n.min(left);
                            w += cw * take as f64;
                            left -= take;
                        }
                        w += default_col * left as f64;
                        out.push((style, w));
                    }
                }
                depth = depth.saturating_sub(1);
            }
            _ if depth != 1 => {}
            ("table:table-column", false) => {
                if let Some(Sheet { runs, .. }) = table.as_mut() {
                    let w = if t.attr("table:visibility").is_some_and(|v| v != "visible") {
                        0.0
                    } else {
                        t.attr("table:style-name")
                            .and_then(|s| col_width.get(s).copied())
                            .unwrap_or(default_col)
                    };
                    runs.push((w, count(t.attr("table:number-columns-repeated"))));
                }
            }
            ("table:table-row", false) => {
                if let Some(Sheet { col, .. }) = table.as_mut() {
                    *col = 0;
                }
            }
            ("table:table-cell" | "table:covered-table-cell", false) => {
                if let Some(Sheet { last, col, .. }) = table.as_mut() {
                    let n = count(t.attr("table:number-columns-repeated"));
                    let used = !t.is_empty() || t.attr("office:value-type").is_some();
                    if used {
                        let span = count(t.attr("table:number-columns-spanned"));
                        *last = (*last).max((*col + n.max(span)).min(MAX_COLS));
                    }
                    *col = (*col + n).min(MAX_COLS);
                }
            }
            _ => {}
        }
    }
    out
}

/// Rewrite the page styles of a flat ODS document (see the module docs).
/// Returns `None` when nothing needed to change.
pub fn fit_pages(xml: &str) -> Option<String> {
    let tags = tags(xml);
    let widths = table_widths(&tags);
    if widths.is_empty() {
        return None;
    }

    // table style -> master page -> page layout
    let mut master_of: HashMap<&str, &str> = HashMap::new();
    let mut layout_of: HashMap<&str, &str> = HashMap::new();
    for t in tags.iter().filter(|t| !t.is_close()) {
        match t.name() {
            "style:style" if t.attr("style:family") == Some("table") => {
                if let (Some(n), Some(m)) = (t.attr("style:name"), t.attr("style:master-page-name"))
                {
                    master_of.insert(n, m);
                }
            }
            "style:master-page" => {
                if let (Some(n), Some(l)) = (t.attr("style:name"), t.attr("style:page-layout-name"))
                {
                    layout_of.insert(n, l);
                }
            }
            _ => {}
        }
    }
    let default_layout = layout_of.get("Default").copied();
    // Widest sheet per page layout.
    let mut widest: HashMap<&str, f64> = HashMap::new();
    for (style, w) in &widths {
        let layout = master_of
            .get(style.as_str())
            .and_then(|m| layout_of.get(m).copied())
            .or(default_layout);
        if let Some(l) = layout {
            let e = widest.entry(l).or_insert(0.0);
            *e = e.max(*w);
        }
    }

    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut cur_layout: Option<&str> = None;
    for t in &tags {
        match t.name() {
            "style:page-layout" if !t.is_close() => cur_layout = t.attr("style:name"),
            "style:page-layout" => cur_layout = None,
            "style:page-layout-properties" => {
                let Some(w) = cur_layout.and_then(|l| widest.get(l)) else {
                    continue;
                };
                let new = fit_layout(t.text, *w);
                if new != t.text {
                    edits.push((t.start, t.end, new));
                }
            }
            _ => {}
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(xml.len() + 256);
    let mut at = 0;
    for (s, e, new) in edits {
        out.push_str(&xml[at..s]);
        out.push_str(&new);
        at = e;
    }
    out.push_str(&xml[at..]);
    Some(out)
}

/// New `<style:page-layout-properties …>` for a sheet `content` pt wide.
fn fit_layout(tag: &str, content: f64) -> String {
    let mut tag = tag.to_string();
    let len = |n| attr(&tag, n).and_then(length_pt);
    let (pw, ph) = match (len("fo:page-width"), len("fo:page-height")) {
        (Some(w), Some(h)) => (w, h),
        _ => DEFAULT_PAGE,
    };
    let margins = len("fo:margin-left").unwrap_or(DEFAULT_MARGIN)
        + len("fo:margin-right").unwrap_or(DEFAULT_MARGIN);
    let (short, long) = (pw.min(ph), pw.max(ph));
    let portrait = pw <= ph;

    if portrait && content > short - margins + 0.5 {
        tag = set_attr(&tag, "fo:page-width", &format!("{:.3}pt", long));
        tag = set_attr(&tag, "fo:page-height", &format!("{:.3}pt", short));
        tag = set_attr(&tag, "style:print-orientation", "landscape");
    }

    // Keep an explicit scale or page count from the file.
    let custom_scale = attr(&tag, "style:scale-to").is_some_and(|v| v != "100%");
    let fit_set = [
        "style:scale-to-pages",
        "style:scale-to-X",
        "style:scale-to-Y",
    ]
    .iter()
    .any(|n| attr(&tag, n).is_some_and(|v| v != "0"));
    if !custom_scale && !fit_set {
        tag = remove_attr(&tag, "style:scale-to");
        tag = set_attr(&tag, "style:scale-to-X", "1");
        tag = set_attr(&tag, "style:scale-to-Y", "0");
    }
    tag
}

fn find_attr(tag: &str, name: &str) -> Option<(usize, usize)> {
    let v = attr(tag, name)?;
    let vstart = v.as_ptr() as usize - tag.as_ptr() as usize;
    let start = vstart - name.len() - 2;
    Some((start, vstart + v.len() + 1))
}

fn set_attr(tag: &str, name: &str, value: &str) -> String {
    let new = format!("{name}=\"{value}\"");
    match find_attr(tag, name) {
        Some((s, e)) => format!("{}{new}{}", &tag[..s], &tag[e..]),
        None => {
            let end = if tag.ends_with("/>") {
                tag.len() - 2
            } else {
                tag.len() - 1
            };
            format!("{} {new}{}", tag[..end].trim_end(), &tag[end..])
        }
    }
}

fn remove_attr(tag: &str, name: &str) -> String {
    match find_attr(tag, name) {
        Some((s, e)) => format!("{}{}", tag[..s].trim_end(), &tag[e..]),
        None => tag.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(cols: &[&str], cells: usize, layout: &str) -> String {
        let mut styles = String::new();
        let mut columns = String::new();
        for (i, w) in cols.iter().enumerate() {
            styles.push_str(&format!(
                r#"<style:style style:name="co{i}" style:family="table-column"><style:table-column-properties fo:break-before="auto" style:column-width="{w}"/></style:style>"#
            ));
            columns.push_str(&format!(
                r#"<table:table-column table:style-name="co{i}"/>"#
            ));
        }
        columns.push_str(r#"<table:table-column table:number-columns-repeated="16000"/>"#);
        let mut row = String::new();
        for i in 0..cells {
            row.push_str(&format!(
                r#"<table:table-cell office:value-type="string"><text:p>c{i} a&gt;b</text:p></table:table-cell>"#
            ));
        }
        row.push_str(r#"<table:table-cell table:number-columns-repeated="16000"/>"#);
        format!(
            r#"<?xml version="1.0"?><office:document><office:automatic-styles>{styles}<style:style style:name="ta1" style:family="table" style:master-page-name="Default"/><style:page-layout style:name="pm1">{layout}</style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Default" style:page-layout-name="pm1"/></office:master-styles><office:body><office:spreadsheet><table:table table:name="S" table:style-name="ta1">{columns}<table:table-row>{row}</table:table-row><table:table-row table:number-rows-repeated="5"><table:table-cell table:number-columns-repeated="16384"/></table:table-row></table:table></office:spreadsheet></office:body></office:document>"#
        )
    }

    const A4: &str = r#"<style:page-layout-properties fo:page-width="21.001cm" fo:page-height="29.7cm" style:print-orientation="portrait" fo:margin-left="1.9cm" fo:margin-right="1.9cm" style:scale-to="100%" style:writing-mode="lr-tb"/>"#;

    fn props(xml: &str) -> String {
        let s = xml.find("<style:page-layout-properties").unwrap();
        let e = s + xml[s..].find("/>").unwrap() + 2;
        xml[s..e].to_string()
    }

    #[test]
    fn wide_sheet_turns_landscape_and_fits_width() {
        // The real-world case: five columns, 23.3 cm of content on A4.
        let x = doc(
            &["0.612cm", "5.629cm", "4.773cm", "3.254cm", "9.006cm"],
            5,
            A4,
        );
        let p = props(&fit_pages(&x).unwrap());
        assert!(p.contains(r#"style:print-orientation="landscape""#), "{p}");
        assert!(p.contains(r#"fo:page-width="841.890pt""#), "{p}");
        assert!(p.contains(r#"style:scale-to-X="1""#), "{p}");
        assert!(p.contains(r#"style:scale-to-Y="0""#), "{p}");
        assert!(!p.contains("style:scale-to=\""), "{p}");
    }

    #[test]
    fn narrow_sheet_stays_portrait() {
        // Unused wide columns after the content do not count.
        let x = doc(&["3cm", "4cm", "40cm"], 2, A4);
        let p = props(&fit_pages(&x).unwrap());
        assert!(p.contains(r#"style:print-orientation="portrait""#), "{p}");
        assert!(p.contains(r#"fo:page-width="21.001cm""#), "{p}");
        assert!(p.contains(r#"style:scale-to-X="1""#), "{p}");
    }

    #[test]
    fn default_page_without_size() {
        let x = doc(
            &["10cm", "10cm"],
            2,
            r#"<style:page-layout-properties style:writing-mode="lr-tb"/>"#,
        );
        let p = props(&fit_pages(&x).unwrap());
        assert!(p.contains(r#"style:print-orientation="landscape""#), "{p}");
        assert!(p.contains(r#"fo:page-height="595.300pt""#), "{p}");
    }

    #[test]
    fn keeps_explicit_scaling() {
        let custom = A4.replace("style:scale-to=\"100%\"", "style:scale-to=\"70%\"");
        let x = doc(&["10cm", "10cm"], 2, &custom);
        let p = props(&fit_pages(&x).unwrap());
        assert!(p.contains(r#"style:scale-to="70%""#), "{p}");
        assert!(!p.contains("scale-to-X"), "{p}");
        let pages = A4.replace("style:scale-to=\"100%\"", "style:scale-to-pages=\"2\"");
        let x = doc(&["1cm"], 1, &pages);
        let p = props(&fit_pages(&x).unwrap_or(x.clone()));
        assert!(p.contains(r#"style:scale-to-pages="2""#), "{p}");
    }

    #[test]
    fn helpers() {
        assert_eq!(length_pt("1in"), Some(72.0));
        assert_eq!(length_pt("bad"), None);
        assert_eq!(attr(r#"<a xb="1" b="2">"#, "b"), Some("2"));
        assert_eq!(set_attr("<a x=\"1\"/>", "y", "2"), "<a x=\"1\" y=\"2\"/>");
        assert_eq!(remove_attr("<a x=\"1\" y=\"2\"/>", "x"), "<a y=\"2\"/>");
        assert!(fit_pages("<office:document/>").is_none());
    }
}
