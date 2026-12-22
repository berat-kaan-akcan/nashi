//! File checksums (`nashi-cli hash`), in the format of `sha256sum` and friends.

use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use md5::Md5;
use sha2::digest::Digest;
use sha2::{Sha256, Sha512};

use crate::events::{JobError, JobResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Sha256,
    Sha512,
    Md5,
}

impl Algorithm {
    pub fn name(self) -> &'static str {
        match self {
            Algorithm::Sha256 => "sha256",
            Algorithm::Sha512 => "sha512",
            Algorithm::Md5 => "md5",
        }
    }

    /// Hexadecimal digits in a digest.
    pub fn digits(self) -> usize {
        match self {
            Algorithm::Sha256 => 64,
            Algorithm::Sha512 => 128,
            Algorithm::Md5 => 32,
        }
    }

    pub fn from_digits(digits: usize) -> Option<Algorithm> {
        [Algorithm::Sha256, Algorithm::Sha512, Algorithm::Md5]
            .into_iter()
            .find(|a| a.digits() == digits)
    }
}

/// The lowercase hexadecimal digest of a file, read in parts.
pub fn digest(path: &Path, algorithm: Algorithm) -> JobResult<String> {
    // Reading a pipe or a device could wait forever.
    if !std::fs::metadata(path)?.is_file() {
        return Err(JobError::invalid_input("not a regular file"));
    }
    let file = File::open(path)?;
    match algorithm {
        Algorithm::Sha256 => stream::<Sha256>(file),
        Algorithm::Sha512 => stream::<Sha512>(file),
        Algorithm::Md5 => stream::<Md5>(file),
    }
}

fn stream<D: Digest>(mut file: File) -> JobResult<String> {
    let mut hasher = D::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    let bytes = hasher.finalize();
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// `digest  path`; like coreutils, a name with a backslash or a line break is
/// escaped and the line starts with a backslash.
pub fn line(digest: &str, path: &Path) -> Vec<u8> {
    let name = path.as_os_str().as_bytes();
    let mut out = Vec::with_capacity(digest.len() + name.len() + 3);
    if name.iter().any(|b| matches!(b, b'\\' | b'\n' | b'\r')) {
        out.push(b'\\');
    }
    out.extend_from_slice(digest.as_bytes());
    out.extend_from_slice(b"  ");
    for b in name {
        match b {
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            _ => out.push(*b),
        }
    }
    out
}

/// A name from a list, safe to print: escaped as in [`line()`], and other control
/// characters as `\\x1b`, so it stays on its line and cannot steer a terminal.
pub fn shown(path: &Path) -> String {
    let name = path.to_string_lossy();
    if !name.chars().any(|c| c == '\\' || c.is_control()) {
        return name.into_owned();
    }
    let mut out = String::from("\\");
    for c in name.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// One line of a checksum list.
#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    /// Blank or a comment.
    Ignored,
    File {
        digest: String,
        path: PathBuf,
    },
    /// Neither: counts as a failure rather than being skipped.
    Damaged,
}

/// Reads `<hex>  <path>` or `<hex> *<path>`. The path is kept as written.
pub fn parse(line: &[u8]) -> Entry {
    if line.first() == Some(&b'#') || line.iter().all(|b| matches!(b, b' ' | b'\t')) {
        return Entry::Ignored;
    }
    let (escaped, line) = match line.strip_prefix(b"\\") {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let digits = line.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    let name = match &line[digits..] {
        [b' ', b' ' | b'*', name @ ..] if digits >= 32 && !name.is_empty() => name,
        _ => return Entry::Damaged,
    };
    let name = match escaped {
        true => match unescape(name) {
            Some(name) => name,
            None => return Entry::Damaged,
        },
        false => name.to_vec(),
    };
    Entry::File {
        digest: String::from_utf8_lossy(&line[..digits]).to_ascii_lowercase(),
        path: PathBuf::from(OsString::from_vec(name)),
    }
}

fn unescape(name: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(name.len());
    let mut bytes = name.iter();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'\\' => match bytes.next()? {
                b'\\' => b'\\',
                b'n' => b'\n',
                b'r' => b'\r',
                _ => return None,
            },
            b => *b,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: &str = "d41d8cd98f00b204e9800998ecf8427e";

    fn file(line: &str) -> Option<String> {
        match parse(line.as_bytes()) {
            Entry::File { digest, path } => {
                assert_eq!(digest, D);
                Some(path.to_str().unwrap().to_string())
            }
            _ => None,
        }
    }

    #[test]
    fn digests_match_the_published_vectors() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("abc");
        std::fs::write(&p, "abc").unwrap();
        assert_eq!(
            digest(&p, Algorithm::Md5).unwrap(),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            digest(&p, Algorithm::Sha256).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(digest(&p, Algorithm::Sha512)
            .unwrap()
            .starts_with("ddaf35a193617abacc417349ae204131"));
        assert!(digest(d.path(), Algorithm::Md5).is_err());
    }

    #[test]
    fn reads_both_modes_and_keeps_names_as_written() {
        assert_eq!(file(&format!("{D}  a b.txt")).unwrap(), "a b.txt");
        assert_eq!(file(&format!("{D} *a.txt")).unwrap(), "a.txt");
        assert_eq!(file(&format!("{D}  *a#b ")).unwrap(), "*a#b ");
        assert_eq!(
            file(&format!("{}  a", D.to_ascii_uppercase())).unwrap(),
            "a"
        );
        assert_eq!(parse(b"# made today"), Entry::Ignored);
        assert_eq!(parse(b" \t"), Entry::Ignored);
        for bad in [
            format!("{D} a"),
            format!("{D}  "),
            D.to_string(),
            "abc  a".into(),
        ] {
            assert_eq!(parse(bad.as_bytes()), Entry::Damaged, "{bad:?}");
        }
    }

    #[test]
    fn odd_names_survive_a_round_trip() {
        for name in ["plain", "new\nline", "back\\slash", "cr\r"] {
            assert_eq!(
                parse(&line(D, Path::new(name))),
                Entry::File {
                    digest: D.into(),
                    path: name.into()
                }
            );
        }
        assert_eq!(parse(format!("\\{D}  a\\x").as_bytes()), Entry::Damaged);
    }
}
