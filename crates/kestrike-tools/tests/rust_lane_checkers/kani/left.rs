//! [`Left`] selects the entry planted at an evidence name before the lane runs. The lane must put a
//! regular file of its own at the name and leave the contents of `kept`, or its absence, unchanged.

use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use super::super::{absent, made, read_file, written};
use super::fixture::HANG;
use crate::chaos_receipt_replay::defaulted;
use crate::pre_push_checks::push::signal;
use crate::restart::executable;
use crate::rust_lane::Lane;

#[derive(Clone, Copy, Debug)]
pub(super) enum Left {
    Symbolic,
    Hard,
    Dangling,
    Fifo,
}

impl Left {
    pub(super) const ALL: [Left; 4] = [Left::Symbolic, Left::Hard, Left::Dangling, Left::Fifo];

    pub(super) fn plant(self, kept: &Path, planted: &Path, text: &str) {
        match self {
            Left::Symbolic | Left::Hard => written(kept, text),
            Left::Dangling | Left::Fifo => {}
        }
        match self {
            Left::Hard => fs::hard_link(kept, planted),
            Left::Symbolic | Left::Dangling => symlink(kept, planted),
            Left::Fifo => {
                fifo(planted);
                Ok(())
            }
        }
        .unwrap_or_else(|error| panic!("{}: {error}", planted.display()));
    }

    pub(super) fn intact(self, kept: &Path, text: &str) -> bool {
        match self {
            Left::Symbolic | Left::Hard => read_file(kept) == text,
            Left::Dangling | Left::Fifo => absent(kept),
        }
    }
}

pub(super) fn fifo(path: &Path) {
    let planted = Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo starts");
    assert!(planted.success(), "{}: {planted}", path.display());
}

#[track_caller]
pub(super) fn assert_own_file(path: &Path, row: &str) {
    let entry = fs::symlink_metadata(path)
        .unwrap_or_else(|error| panic!("{row}: {}: {error}", path.display()));
    assert!(
        entry.file_type().is_file() && entry.nlink() == 1,
        "{row}: {} is no file of the lane's own",
        path.display()
    );
}

/// `STUB_REACHED` tells the test when to send `SIGTERM`; `STUB_SENT` releases the first digest
/// after the test sends the signal. The stand-in exits 96 if polling expires.
const HELD_DIGEST: &str = r#"#!/usr/bin/env bash
if [ ! -e "$STUB_REACHED" ]; then
  : > "$STUB_REACHED"
  for ((look = 0; look < 6000; look++)); do
    [ ! -e "$STUB_SENT" ] || break
    sleep 0.01
  done
  [ -e "$STUB_SENT" ] || exit 96
fi
PATH=${PATH#*:} exec sha256sum "$@"
"#;

/// On `SIGTERM` during the lock digest, the lane must replace the planted `exit.txt` entry and
/// preserve the contents or absence of `kept`.
pub(super) fn assert_stopped_in_the_lock_digest(
    lane: &Lane,
    evidence: &Path,
    mut command: Command,
    kind: Left,
) {
    let row = format!("{kind:?}");
    let (kept, exit) = (lane.path("outside.txt"), evidence.join("exit.txt"));
    made(evidence);
    kind.plant(&kept, &exit, "0\n");
    executable(&lane.bin().join("sha256sum"), HELD_DIGEST);
    let (reached, sent) = (lane.path("digest-reached"), lane.path("stop-sent"));
    command
        .env("STUB_REACHED", &reached)
        .env("STUB_SENT", &sent);
    defaulted(&mut command, &[libc::SIGTERM]);
    let child = lane.start(command);
    let begun = Instant::now();
    while absent(&reached) {
        assert!(
            !child.ended(),
            "{row}: the lane ended ahead of its lock digest"
        );
        assert!(
            begun.elapsed() < HANG,
            "{row}: the lane never read its lock file"
        );
        thread::sleep(Duration::from_millis(10));
    }
    signal(child.pid(), libc::SIGTERM);
    written(&sent, "");
    let (status, stdout, stderr) = child.wait(HANG);
    assert_eq!(status.code(), Some(143), "{row}: {stdout}{stderr}");
    assert!(
        kind.intact(&kept, "0\n"),
        "{row}: the stop wrote through the entry left at exit.txt"
    );
    assert_own_file(&exit, &row);
    assert_eq!(read_file(&exit), "143\n", "{row}");
}
