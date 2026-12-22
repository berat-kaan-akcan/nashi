//! How a CSV file separates its columns and writes its decimals.

/// Records looked at to find the separator.
const SAMPLE: usize = 50;

/// LibreOffice's import filter for a CSV file. `numbers` asks for decimals such
/// as `1,5` to become numbers (for workbooks); otherwise they stay as written.
pub fn csv_filter(text: &str, numbers: bool) -> &'static str {
    if !semicolons(text) {
        "CSV:44,34,76"
    } else if numbers && decimal_commas(text) {
        // Turkish (1055) for its decimal comma. The last `false` keeps LibreOffice
        // from reading 4.5 as the 4th of May.
        "CSV:59,34,76,1,,1055,false,false"
    } else {
        "CSV:59,34,76"
    }
}

/// Excel separates with semicolons where the comma is the decimal mark. That is
/// the case only when every record has the same number of semicolons and the
/// commas do not line up as well, unless each of those sits inside a number.
fn semicolons(text: &str) -> bool {
    let mut records: Vec<(usize, usize)> = Vec::new();
    let (mut commas, mut semis) = (0, 0);
    let mut only_decimals = true;
    let mut quoted = false;
    let bytes = text.as_bytes();
    let digit = |i: Option<usize>| i.and_then(|i| bytes.get(i)).is_some_and(u8::is_ascii_digit);
    for (i, b) in bytes.iter().chain(b"\n").enumerate() {
        match b {
            b'"' => quoted = !quoted,
            _ if quoted => {}
            b',' => {
                commas += 1;
                only_decimals &= digit(i.checked_sub(1)) && digit(Some(i + 1));
            }
            b';' => semis += 1,
            b'\n' | b'\r' => {
                if commas + semis > 0 {
                    records.push((commas, semis));
                }
                (commas, semis) = (0, 0);
                if records.len() == SAMPLE {
                    break;
                }
            }
            _ => {}
        }
    }
    let aligned = |count: fn(&(usize, usize)) -> usize| {
        records
            .first()
            .is_some_and(|r| count(r) > 0 && records.iter().all(|x| count(x) == count(r)))
    };
    aligned(|r| r.1) && (only_decimals || !aligned(|r| r.0))
}

/// Whether a field is a number with a decimal comma, such as `1.234,50`.
fn decimal_commas(text: &str) -> bool {
    text.split([';', '\n', '\r']).any(|field| {
        let field = field
            .trim()
            .trim_matches('"')
            .trim_start_matches(['-', '+']);
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        field.split_once(',').is_some_and(|(whole, part)| {
            let mut groups = whole.split('.');
            digits(part)
                && groups.next().is_some_and(digits)
                && groups.all(|g| g.len() == 3 && digits(g))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_separator() {
        for text in [
            "a;b\n1;2\n",
            "ad;fiyat\r\nelma;1,5\r\n\r\narmut;2\r\n",
            "elma;1,5\narmut;2,5",
            "a;\"x;y\"\n\"1,2\n;;\";b\n",
        ] {
            assert!(semicolons(text), "{text:?}");
        }
        for text in [
            "",
            "plain\n",
            "a,b\n1,2\n",
            "a,b;c\nd,e\n",
            "a,b;c\nd,e;f\n",
            "a,\"b;c\"\nd,\"e;f\"\n",
        ] {
            assert!(!semicolons(text), "{text:?}");
        }
    }

    #[test]
    fn finds_decimal_commas() {
        for text in ["a;1,5", "a;\"-1.234,50\"\n"] {
            assert!(decimal_commas(text), "{text:?}");
        }
        for text in ["a;1.5", "a;b,c", "a;1,2,3", "a;12.34,5", "a;,5"] {
            assert!(!decimal_commas(text), "{text:?}");
        }
    }

    #[test]
    fn filters() {
        assert_eq!(csv_filter("a,b\n", true), "CSV:44,34,76");
        assert_eq!(csv_filter("a;1.5\n", true), "CSV:59,34,76");
        assert_eq!(csv_filter("a;1,5\n", false), "CSV:59,34,76");
        assert!(csv_filter("a;1,5\n", true).contains("1055"));
    }
}
