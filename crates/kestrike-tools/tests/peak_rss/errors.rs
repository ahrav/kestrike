//! An append failure is diagnostic. Start and wait failures provide no measurement.

use super::*;
use crate::restart::executable;
use std::ffi::OsStr;

#[test]
fn failed_open_or_write_keeps_the_binary_exit_and_reports_the_record() {
    let dir = files();
    for (path, label, error) in [
        (None, "None", "No such file or directory"),
        (Some(""), "''", "No such file or directory"),
        (Some("."), "'.'", "Is a directory"),
        (Some("/dev/full"), "'/dev/full'", "No space left on device"),
    ] {
        let mut cmd = command(&dir.0, &["run", "/bin/sh", "-c", "printf measured; exit 3"]);
        if let Some(path) = path {
            cmd.env("PEAK_RSS_RECORD", path);
        } else {
            cmd.env_remove("PEAK_RSS_RECORD");
        }
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(out.stdout, b"measured");
        assert_eq!(
            out.stderr,
            format!("peak-rss: recording to PEAK_RSS_RECORD={label} failed: {error}\n").as_bytes()
        );
    }
}

#[test]
fn a_start_failure_is_distinct_from_a_binary_that_exits_one() {
    let dir = files();
    executable(&dir.0.join("plain"), "printf executed");
    for (word, error) in [
        ("missing", "No such file or directory"),
        ("plain", "Exec format error"),
        ("./plain/", "Not a directory"),
        ("./.", "Permission denied"),
        ("./..", "Permission denied"),
    ] {
        let out = run(command(&dir.0, &["run", word]));
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(
            out.stderr,
            format!("peak-rss: '{word}': {error}\n").as_bytes()
        );
        assert_eq!(out.stdout, b"");
        assert!(!dir.0.join("peak-rss.txt").exists());
    }
    outcome(&run(command(&dir.0, &["run", "/bin/false"])), 1, b"");
    assert_eq!(record(&dir.0)[0].1, "exit 1");
}

#[test]
fn an_unwaitable_child_has_no_row() {
    let dir = files();
    for (flag, code) in [("--ignore-signal=CHLD", 1), ("--default-signal=CHLD", 0)] {
        let mut cmd = Command::new("/usr/bin/env");
        cmd.env_clear()
            .env("PEAK_RSS_RECORD", "peak-rss.txt")
            .current_dir(&dir.0)
            .args([flag, "./runner", "run", "/bin/echo", "started"]);
        let out = run(cmd);
        assert_eq!(out.stdout, b"started\n");
        assert_eq!(out.status.code(), Some(code));
        assert_eq!(dir.0.join("peak-rss.txt").exists(), code == 0);
        assert_eq!(
            out.stderr,
            if code == 1 {
                &b"peak-rss: wait4: No child processes\n"[..]
            } else {
                b""
            }
        );
    }
}

#[test]
fn a_non_utf8_basename_reaches_the_row_as_bytes() {
    let dir = files();
    let name = OsStr::from_bytes(b"a\xff\r");
    symlink("/bin/true", dir.0.join(name)).unwrap();
    let mut cmd = command(&dir.0, &["run"]);
    cmd.arg(name);
    outcome(&run(cmd), 0, b"");
    assert!(
        fs::read(dir.0.join("peak-rss.txt"))
            .unwrap()
            .starts_with(b"a\xff\r\texit 0\t")
    );
}

#[test]
fn an_unwritable_verdict_stream_returns_120() {
    let dir = files();
    let mut cmd = Command::new("/bin/sh");
    cmd.env_clear()
        .current_dir(&dir.0)
        .args(["-c", "exec ./runner check missing name 1 >/dev/full"]);
    outcome(&run(cmd), 120, b"");
    assert_eq!(
        run(command(&dir.0, &["check", "missing", "name", "1"]))
            .status
            .code(),
        Some(1)
    );
}
