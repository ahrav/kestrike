//! An empty state path and relative drive names resolve from the guest's working directory.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::genmc_declaration::Scratch;
use crate::genmc_declaration::{array, member, string};
use crate::process_support::marker;
use crate::restart::bounded;

const LIMIT: Duration = Duration::from_secs(60);
const QEMU: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/guest_binder/qemu");

fn guest(root: &Path, mode: &str) -> Command {
    let mut cmd = Command::new(QEMU);
    cmd.current_dir(root)
        .env_clear()
        .env("FAKE_STATE", ".")
        .env("FAKE_GUEST", mode);
    cmd
}

#[test]
fn an_empty_state_directory_uses_the_working_directory() {
    let scratch = Scratch::new("empty-state");
    scratch.write("-", b"backing");
    let mut guard = Command::new("/bin/bash");
    guard.env_clear().args(["-c", "[[ ! -w / ]] || exit 77; for f in /argv.txt /backing.txt /backing-bytes.txt; do [[ ! -e $f && ! -L $f ]] || exit 77; done"]);
    let state = match bounded(guard, LIMIT).status.code() {
        Some(0) => "",
        Some(77) => {
            eprintln!("empty-state arm skipped: protected root name; checking dash backing");
            "."
        }
        other => panic!("root guard: {other:?}"),
    };
    let mut cmd = guest(scratch.path(), "closed");
    cmd.env("FAKE_STATE", state).arg("file=-,format=raw");
    assert_eq!(bounded(cmd, LIMIT).status.code(), Some(0));
    for (file, value) in [
        ("argv.txt", "file=-,format=raw"),
        ("backing.txt", "-"),
        ("backing-bytes.txt", "7"),
    ] {
        assert_eq!(
            marker(&scratch.path().join(file)).unwrap(),
            value.as_bytes()
        );
    }
}

#[test]
fn an_inherited_backing_name_does_not_supply_a_missing_drive() {
    let scratch = Scratch::new("missing-drive");
    scratch.write("drive", b"bytes");
    let mut cmd = guest(scratch.path(), "closed");
    cmd.env("backing", "drive").arg("--name");
    let out = bounded(cmd, LIMIT);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(marker(&scratch.path().join("argv.txt")).unwrap(), b"--name");
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 2);
    let mut cmd = guest(scratch.path(), "closed");
    std::os::unix::fs::symlink("./drive", scratch.path().join("link")).unwrap();
    cmd.args(["--version", "file=link,format=raw,readonly=on"]);
    let out = bounded(cmd, LIMIT);
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
    assert_eq!(
        marker(&scratch.path().join("backing-bytes.txt")).unwrap(),
        b"5"
    );
}

#[test]
fn a_flood_rejects_repeat_overflow_and_accepts_the_signed_minimum() {
    let source = kestrike_tools::json::parse_unique(include_str!(
        "../../src/guest_binder/console_recorded.json"
    ))
    .unwrap();
    let at_limit = "0".repeat(4300);
    let past_limit = "0".repeat(4301);
    for mode in ["flood", "late-flood"] {
        let row = array(member(&source, "consoles"))
            .iter()
            .find(|r| string(member(r, "name")) == format!("fake {mode}"))
            .unwrap();
        let transcript = super::recorded::unpack(member(row, "text"))
            .replace(kestrike_tools::guest_binder::TEST, "");
        let (prefix, suffix) = transcript.split_once(&"x".repeat(200000)).unwrap();
        for (n, code, line) in [
            (at_limit.as_str(), 0, Some("")),
            (past_limit.as_str(), 1, None),
            ("12345678901234567890", 1, None),
            ("00000000000000000000003", 0, Some("xxx")),
            ("9223372036854775808", 1, None),
            ("-9223372036854775809", 1, None),
            ("1__2", 1, None),
            ("\u{a0}2\u{a0}", 0, Some("xx")),
            ("\u{85}2\u{202f}", 0, Some("xx")),
            ("1\u{a0}2", 1, None),
            ("-9223372036854775808", 0, Some("")),
            (" +0_2 ", 0, Some("xx")),
        ] {
            let scratch = Scratch::new("repeat");
            scratch.write("drive", b"");
            let mut cmd = Command::new("/bin/bash");
            cmd.current_dir(scratch.path())
                .env_clear()
                .env("FAKE_STATE", ".")
                .env("FAKE_GUEST", mode)
                .env("FAKE_FLOOD", n)
                .args([
                    "-c",
                    "exec \"$@\" > >(/usr/bin/head -c 8192)",
                    "flood",
                    QEMU,
                    "file=drive",
                ]);
            let out = bounded(cmd, LIMIT);
            assert_eq!(out.status.code(), Some(code), "{mode} {n}");
            let text = str::from_utf8(&out.stdout).unwrap();
            let expected =
                line.map_or_else(|| prefix.to_owned(), |s| format!("{prefix}{s}{suffix}"));
            assert_eq!(text, expected, "{mode} {n}");
        }
    }
}

#[test]
fn state_output_requires_a_regular_destination() {
    let scratch = Scratch::new("guest-state-entry");
    scratch.write("drive", b"data");
    let path = scratch.path().join("backing.txt");
    for kind in ["link", "directory", "fifo", "regular"] {
        let _fifo = if kind == "fifo" {
            let mut make = Command::new("/usr/bin/mkfifo");
            make.arg(&path);
            assert!(bounded(make, LIMIT).status.success());
            Some(
                fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&path)
                    .unwrap(),
            )
        } else {
            None
        };
        match kind {
            "fifo" => {}
            "link" => std::os::unix::fs::symlink("drive", &path).unwrap(),
            "directory" => fs::create_dir(&path).unwrap(),
            _ => fs::write(&path, "old").unwrap(),
        }
        let mut cmd = guest(scratch.path(), "closed");
        cmd.arg("file=drive");
        let out = bounded(cmd, LIMIT);
        assert_eq!(
            out.status.code(),
            Some(i32::from(kind != "regular")),
            "{kind}"
        );
        assert_eq!(fs::read(scratch.path().join("drive")).unwrap(), b"data");
        if kind == "regular" {
            assert_eq!(marker(&path).unwrap(), b"drive");
        }
        if kind == "directory" {
            fs::remove_dir(&path).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
    }
}
