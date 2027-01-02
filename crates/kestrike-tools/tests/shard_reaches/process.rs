//! Cross-program agreement and the built command's file, count and output boundaries.

use std::fs::File;

use super::vectors::record;
use super::{HEADER, Scratch, item, page, refusal, scratch_root, tool};

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn both_programs_name_the_same_reach_for_the_same_bytes() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    for (format, byte, word) in [
        (2, 0, "shared"),
        (3, 0, "shared"),
        (4, 1, "instance"),
        (5, 0, "shared"),
        (6, 0, "shared"),
        (7, 2, "attached"),
    ] {
        let bytes = record(format, byte);
        let row = super::run(&super::single("shard#7", &bytes));
        assert_eq!(row.status.code(), Some(i32::from(byte != 0)));
        let rows = String::from_utf8(row.stdout).unwrap();
        assert!(
            rows.split_whitespace()
                .any(|s| s.strip_prefix("reach=") == Some(word)),
            "{rows}"
        );
        let mut other = Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "run",
                "--quiet",
                "--locked",
                "--offline",
                "-p",
                "kestrike",
                "--bin",
                "kestrike-record",
                "--",
                "shard#7",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        other.stdin.take().unwrap().write_all(&bytes).unwrap();
        let output = other.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let fields = String::from_utf8(output.stdout).unwrap();
        assert!(
            fields
                .lines()
                .any(|s| s.strip_prefix("reach: ") == Some(word)),
            "{fields}"
        );
    }
}

#[test]
fn a_file_past_the_byte_bound_is_refused() {
    let scratch = Scratch::within(scratch_root(), "shard-reaches-size");
    let path = scratch.0.join("large");
    File::create(&path)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    let out = tool(&path).output().unwrap();
    assert_eq!(out.status.code(), Some(14));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .lines()
            .last()
            .unwrap()
            .contains("file exceeds")
    );
}

#[test]
fn the_item_bound_applies_to_the_whole_run_not_each_page() {
    let items: Vec<_> = (0..100_000)
        .map(|n| format!(r#"{{"pk":{{"S":"other#{n}"}}}}"#))
        .collect();
    let first = page(
        "null",
        Some("next"),
        &items.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let last = page(r#""next""#, None, &[&item("shard#7", &record(2, 0))]);
    refusal(&format!("{HEADER}{first}{last}"), 14, "item count exceeds");
}

#[cfg(target_os = "linux")]
#[test]
fn an_unwritable_report_never_credits_shared_reach() {
    use super::{TOOL, single};
    use std::{fs, io::pipe, process::Command};

    let scratch = Scratch::within(scratch_root(), "shard-reaches-output");
    let path = scratch.0.join("shared");
    fs::write(&path, single("shard#7", &record(2, 0))).unwrap();
    let mut full = tool(&path);
    full.stdout(File::options().write(true).open("/dev/full").unwrap());
    let (reader, writer) = pipe().unwrap();
    drop(reader);
    let mut broken = tool(&path);
    broken.stdout(writer);
    let mut closed = Command::new("sh");
    closed
        .args(["-c", "exec \"$@\" >&-", "sh", TOOL, ".", "shard-reaches"])
        .arg(&path);
    for mut cmd in [full, broken, closed] {
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .lines()
                .last()
                .unwrap()
                .contains("standard output")
        );
    }
    fs::write(&path, single("shard#7", &record(4, 1))).unwrap();
    let out = tool(&path)
        .stdout(File::options().write(true).open("/dev/full").unwrap())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let diagnostic = String::from_utf8(out.stderr).unwrap();
    let last = diagnostic.lines().last().unwrap();
    assert!(
        last.contains("standard output")
            && last.contains("single-host reach: shard#7 instance; single-host count: 1"),
        "{last}"
    );
}
