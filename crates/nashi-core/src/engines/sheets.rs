//! One CSV or TSV per sheet of a workbook.
//!
//! LibreOffice can write every sheet to a file of its own, but it builds the
//! file names from the sheet names: a `/` or `%2F` in one fails the whole
//! export or points it at another folder. So the workbook is saved as flat ODS
//! first and its sheets get plain names (`s0`, `s1`, …) before the export.

use super::sheetfit::tags;

/// A flat ODS document whose sheets are named `s0`, `s1`, … and hold values
/// instead of formulas (which would point at the old names), with the original
/// names in workbook order.
pub fn with_plain_names(xml: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(xml.len());
    let mut names = Vec::new();
    let mut at = 0;
    // Charts carry tables of their own inside a sheet; only the outer ones are sheets.
    let mut depth = 0usize;
    let mut replace = |from: usize, to: usize, new: &str| {
        out.push_str(&xml[at..from]);
        out.push_str(new);
        at = to;
    };
    for t in tags(xml) {
        let value_at = |v: &str| t.start + (v.as_ptr() as usize - t.text.as_ptr() as usize);
        match (t.name(), t.is_close()) {
            ("table:table", true) => depth = depth.saturating_sub(1),
            ("table:table", false) => {
                if depth == 0 {
                    if let Some(name) = t.attr("table:name") {
                        let from = value_at(name);
                        replace(from, from + name.len(), &format!("s{}", names.len()));
                        names.push(super::textclip::unescape_xml(name));
                    }
                }
                if !t.is_empty() {
                    depth += 1;
                }
            }
            ("table:table-cell" | "table:covered-table-cell", false) => {
                const NAME: &str = "table:formula=\"";
                if let Some(formula) = t.attr("table:formula") {
                    let from = value_at(formula);
                    replace(from - NAME.len(), from + formula.len() + 1, "");
                }
            }
            _ => {}
        }
    }
    out.push_str(&xml[at..]);
    (out, names)
}

/// The file name (without extension) for one sheet: `<stem>-<sheet>`, with
/// room left for " (n)" and the extension in 255 bytes.
pub fn file_stem(stem: &str, sheet: &str) -> String {
    const MAX_BYTES: usize = 230;
    let mut name: String = format!("{stem}-{sheet}")
        .chars()
        .map(|c| if c == '/' || c.is_control() { '_' } else { c })
        .collect();
    let mut end = name.len().min(MAX_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name.truncate(end);
    name
}

/// Whether an exported sheet holds nothing but separators and blank lines.
pub fn is_blank(csv: &[u8]) -> bool {
    csv.iter()
        .all(|b| matches!(b, b',' | b'\t' | b'\r' | b'\n' | b' '))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_sheets_and_drops_formulas() {
        let xml = concat!(
            r#"<office:spreadsheet><table:table table:name="A &amp; B" table:style-name="ta1">"#,
            r#"<table:table-cell table:formula="of:=[$'x&gt;y'.A1]" office:value="3"><text:p>3</text:p></table:table-cell>"#,
            r#"<draw:object><table:table table:name="local-table"></table:table></draw:object>"#,
            r#"</table:table><table:table table:name="../x"/><table:table table:name="C"></table:table></office:spreadsheet>"#,
        );
        let (out, names) = with_plain_names(xml);
        assert_eq!(names, ["A & B", "../x", "C"]);
        assert_eq!(
            out,
            concat!(
                r#"<office:spreadsheet><table:table table:name="s0" table:style-name="ta1">"#,
                r#"<table:table-cell  office:value="3"><text:p>3</text:p></table:table-cell>"#,
                r#"<draw:object><table:table table:name="local-table"></table:table></draw:object>"#,
                r#"</table:table><table:table table:name="s1"/><table:table table:name="s2"></table:table></office:spreadsheet>"#,
            )
        );
    }

    #[test]
    fn file_names() {
        assert_eq!(file_stem("book", "../Q1/Q2"), "book-.._Q1_Q2");
        assert_eq!(file_stem("a", &"ş".repeat(300)).len(), 230);
        assert!(is_blank(b",,\n\t\r\n"));
        assert!(!is_blank(b",0\n"));
    }
}
