//! An empty state path and relative drive names resolve from the guest's working directory.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::genmc_declaration::Scratch;
use crate::restart::bounded;

const LIMIT: Duration = Duration::from_secs(5);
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
    let mut cmd = Command::new("/bin/bash");
    cmd.current_dir(scratch.path()).env_clear().env("FAKE_STATE", "").env("FAKE_GUEST","closed")
        .args(["-c", "[[ ! -w / ]] || exit 77; for f in /argv.txt /backing.txt /backing-bytes.txt; do [[ ! -e $f && ! -L $f ]] || exit 77; done; exec \"$@\"", "case",QEMU,"file=-,format=raw"]);
    let out = bounded(cmd, LIMIT);
    if out.status.code() == Some(77) {
        eprintln!("empty-state run skipped: filesystem root is writable or contains a state name");
        return;
    }
    assert_eq!(out.status.code(), Some(0));
    for (file, value) in [
        ("argv.txt", "file=-,format=raw"),
        ("backing.txt", "-"),
        ("backing-bytes.txt", "7"),
    ] {
        assert_eq!(
            fs::read(scratch.path().join(file)).unwrap(),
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
    assert_eq!(
        fs::read(scratch.path().join("argv.txt")).unwrap(),
        b"--name"
    );
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 2);
    let mut cmd = guest(scratch.path(), "closed");
    cmd.args(["--version", "file=drive,format=raw,readonly=on"]);
    let out = bounded(cmd, LIMIT);
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
    assert_eq!(
        fs::read(scratch.path().join("backing-bytes.txt")).unwrap(),
        b"5"
    );
}

#[test]
fn a_flood_rejects_repeat_overflow_and_accepts_the_signed_minimum() {
    for mode in ["flood", "late-flood"] {
        for (n, code, line) in [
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
                    "set -o pipefail; \"$@\" | /usr/bin/head -c 8192",
                    "flood",
                    QEMU,
                    "file=drive",
                ]);
            let out = bounded(cmd, LIMIT);
            assert_eq!(out.status.code(), Some(code), "{mode} {n}");
            let text = str::from_utf8(&out.stdout).unwrap();
            let mut lines = text.lines();
            let anchor = if mode == "flood" {
                "guest-binder: ready "
            } else {
                "guest-binder: exit 0"
            };
            assert!(lines.any(|x| x.starts_with(anchor)));
            assert_eq!(lines.next(), line);
        }
    }
}

#[test]
fn state_output_requires_a_regular_destination() {
    let scratch = Scratch::new("guest-state-entry");
    scratch.write("drive", b"data");
    let path = scratch.path().join("backing.txt");
    for kind in ["link", "directory", "regular"] {
        match kind {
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
            assert_eq!(fs::read(&path).unwrap(), b"drive");
        }
        if kind == "directory" {
            fs::remove_dir(&path).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
    }
}
