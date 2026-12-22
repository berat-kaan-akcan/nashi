//! Text files that are not UTF-8: UTF-16 and the Windows code pages that
//! Excel and Notepad save in Western Europe and Turkey.

/// Windows-1252 for the bytes 0x80–0x9F; the rest of the page is Latin-1.
/// Unassigned bytes become U+FFFD.
const CP1252_HIGH: [char; 32] = [
    '€', '\u{fffd}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{fffd}', 'Ž',
    '\u{fffd}', '\u{fffd}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{fffd}',
    'ž', 'Ÿ',
];

/// The file's text when it has to be re-encoded, or `None` when it is already UTF-8.
pub fn decode_foreign(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return Some(utf16(rest, u16::from_le_bytes));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return Some(utf16(rest, u16::from_be_bytes));
    }
    // UTF-16 without a mark: plain letters have a zero in every other byte.
    let zeros = |odd: usize| {
        bytes
            .iter()
            .skip(odd)
            .step_by(2)
            .filter(|b| **b == 0)
            .count()
    };
    let (even, odd) = (zeros(0), zeros(1));
    if even.max(odd) > bytes.len() / 4 {
        return Some(if odd > even {
            utf16(bytes, u16::from_le_bytes)
        } else {
            utf16(bytes, u16::from_be_bytes)
        });
    }
    if std::str::from_utf8(bytes).is_ok() {
        return None;
    }
    Some(windows(bytes))
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units = bytes
        .chunks(2)
        .filter_map(|c| Some(unit([*c.first()?, *c.get(1)?])));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or('\u{fffd}'))
        .collect()
}

/// Windows-1254 is Windows-1252 with six Icelandic letters replaced by Turkish
/// ones. Those six are read as Turkish unless the text also has á, í, ó, ú, æ
/// or å, which Icelandic and Faroese need and Turkish does not have.
fn windows(bytes: &[u8]) -> String {
    let nordic = bytes.iter().any(|b| {
        matches!(
            b,
            0xc1 | 0xc5 | 0xc6 | 0xcd | 0xd3 | 0xda | 0xe1 | 0xe5 | 0xe6 | 0xed | 0xf3 | 0xfa
        )
    });
    bytes
        .iter()
        .map(|&b| match b {
            0xd0 if !nordic => 'Ğ',
            0xdd if !nordic => 'İ',
            0xde if !nordic => 'Ş',
            0xf0 if !nordic => 'ğ',
            0xfd if !nordic => 'ı',
            0xfe if !nordic => 'ş',
            0x80..=0x9f => CP1252_HIGH[usize::from(b - 0x80)],
            _ => char::from(b),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_is_left_alone() {
        assert_eq!(decode_foreign("şehir,ğ\n".as_bytes()), None);
        assert_eq!(decode_foreign("\u{feff}a,b\n".as_bytes()), None);
        assert_eq!(decode_foreign(b"a\0b,plain text\n"), None);
        assert_eq!(decode_foreign(b""), None);
    }

    #[test]
    fn utf16_with_and_without_a_mark() {
        let text = "ad,şehir\nAli,İzmir\n";
        let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for bytes in [
            le.clone(),
            be.clone(),
            [&[0xff, 0xfe], &le[..]].concat(),
            [&[0xfe, 0xff], &be[..]].concat(),
        ] {
            assert_eq!(decode_foreign(&bytes).as_deref(), Some(text));
        }
    }

    #[test]
    fn windows_pages() {
        let d = |b: &[u8]| decode_foreign(b).unwrap();
        assert_eq!(
            d(b"\xdeI\xdeL\xdd \xf0\xfd\xfe \xd6\xe7 5 \x80"),
            "ŞIŞLİ ğış Öç 5 €"
        );
        assert_eq!(d(b"caf\xe9 na\xefve"), "café naïve");
        // "það er íþrótt": the same bytes, but in Icelandic.
        assert_eq!(d(b"\xfea\xf0 er \xed\xfer\xf3tt"), "það er íþrótt");
    }
}
