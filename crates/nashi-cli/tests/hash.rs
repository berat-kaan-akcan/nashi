//! `nashi-cli hash` must agree with coreutils in both directions.

mod common;
use common::*;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

fn coreutils(tool: &str, dir: &Path, args: &[&str]) -> (bool, Vec<u8>) {
    let out = Command::new(tool)
        .args(args)
        .current_dir(dir)
        .env("LC_ALL", "C.UTF-8")
        .output()
        .unwrap();
    (out.status.success(), out.stdout)
}

fn nashi(dir: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(BIN)
        .arg("hash")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
    )
}

#[test]
fn lists_are_interchangeable_with_coreutils() {
    need!("sha256sum", "sha512sum", "md5sum");
    let d = tempfile::tempdir().unwrap();
    let names = ["a b.txt", "çiğ#1.bin", "*star", "new\nline", "back\\slash"];
    for (i, n) in names.iter().enumerate() {
        std::fs::write(d.path().join(n), vec![i as u8; 1_500_000 * i]).unwrap();
    }
    for algorithm in ["sha256", "sha512", "md5"] {
        let sum = format!("{algorithm}sum");
        let mut args = vec!["--algorithm", algorithm];
        args.extend(names);
        let (code, ours) = nashi(d.path(), &args);
        assert_eq!(code, 0);
        let (_, theirs) = coreutils(&sum, d.path(), &names);
        assert_eq!(ours.as_bytes(), theirs, "{algorithm}");

        let list = d.path().join("SUMS");
        std::fs::write(&list, &ours).unwrap();
        assert!(coreutils(&sum, d.path(), &["-c", "SUMS"]).0);
        // No --algorithm, and from another folder.
        let (code, text) = nashi(Path::new("/"), &["--verify", s(&list)]);
        assert_eq!(code, 0, "{text}");
        assert_eq!(text.matches(": OK").count(), names.len());
    }
}

#[test]
fn anything_not_confirmed_fails_the_check() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a"), "one").unwrap();
    std::fs::write(d.path().join("b"), "two").unwrap();
    let (_, good) = nashi(d.path(), &["a", "b"]);
    let verify = |text: &str| -> (i32, Value) {
        std::fs::write(d.path().join("SUMS"), text).unwrap();
        let (code, out) = nashi(d.path(), &["--verify", "SUMS", "--json"]);
        (code, serde_json::from_str(&out).unwrap())
    };
    let status = |v: &Value| -> Vec<String> {
        v["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["status"].as_str().unwrap().to_string())
            .collect()
    };

    let crlf = format!("# list\r\n\r\n{}", good.replace('\n', "\r\n"));
    let (code, v) = verify(&crlf);
    assert_eq!((code, status(&v)), (0, vec!["ok".into(), "ok".into()]));

    std::fs::write(d.path().join("a"), "changed").unwrap();
    std::fs::remove_file(d.path().join("b")).unwrap();
    let (code, v) = verify(&good);
    assert_eq!(
        (code, status(&v)),
        (1, vec!["mismatch".into(), "unreadable".into()])
    );
    assert_eq!(v["ok"], false);

    std::fs::write(d.path().join("a"), "one").unwrap();
    let first = good.lines().next().unwrap();
    let (code, v) = verify(&format!("{first}\nnot a checksum\n"));
    assert_eq!((code, v["damaged_lines"].as_u64()), (1, Some(1)));
    let (code, v) = verify(&format!("{first}\nd41d8cd98f00b204e9800998ecf8427e  a\n"));
    assert_eq!(
        (code, status(&v)),
        (1, vec!["ok".into(), "wrong_length".into()])
    );
    assert_eq!(verify("# nothing\n").0, 1);
    assert_eq!(nashi(d.path(), &["--verify", "missing"]).0, 1);
}

/// A list from someone else must not be able to print lines of its own.
#[test]
fn names_in_a_list_cannot_fake_results_or_control_the_terminal() {
    let d = tempfile::tempdir().unwrap();
    let digest = "d41d8cd98f00b204e9800998ecf8427e";
    let list = d.path().join("SUMS");
    std::fs::write(
        &list,
        format!("\\{digest}  x\\nsetup.bin: OK\n{digest}  \u{1b}[2K\u{9b}1Aevil\n"),
    )
    .unwrap();
    let (code, text) = nashi(d.path(), &["--verify", "SUMS"]);
    assert_eq!(code, 1);
    assert_eq!(
        text,
        "\\x\\nsetup.bin: OK: FAILED open or read\n\
         \\\\x1b[2K\\x9b1Aevil: FAILED open or read\n"
    );
}

#[test]
fn unreadable_files_and_wrong_usage() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("-a"), "").unwrap();
    let r = run(&["hash", "--json", s(&d.path().join("-a")), s(d.path())]);
    assert_eq!(r.code, 1);
    let v: Value = serde_json::from_str(r.stdout.trim()).unwrap();
    assert_eq!(v["algorithm"], "sha256");
    assert_eq!(
        v["files"][0]["hash"],
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(v["files"][1]["error"]["code"], "invalid_input");
    for bad in [
        &["hash"][..],
        &["hash", "--algorithm", "crc32", "x"],
        &["hash", "x", "--verify", "y"],
    ] {
        assert_eq!(run(bad).code, 2, "{bad:?}");
    }
}
