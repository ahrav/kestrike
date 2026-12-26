//! [`Left`] selects the entry planted at an evidence name before the lane runs. The lane must put a
//! regular file of its own at the name and leave the contents of `kept`, or its absence, unchanged.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use super::super::{absent, made, read_file, written};
use super::fixture::HANG;
use crate::chaos_receipt_replay::defaulted;
use crate::pre_push_checks::push::{Run, signal, which};
use crate::restart::executable;
use crate::rust_lane::Lane;

#[derive(Clone, Copy, Debug)]
pub(in crate::rust_lane_checkers) enum Left {
    Symbolic,
    Hard,
    Dangling,
    Fifo,
}

impl Left {
    pub(in crate::rust_lane_checkers) const ALL: [Left; 4] =
        [Left::Symbolic, Left::Hard, Left::Dangling, Left::Fifo];

    pub(in crate::rust_lane_checkers) fn plant(self, kept: &Path, planted: &Path, text: &str) {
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

    pub(in crate::rust_lane_checkers) fn intact(self, kept: &Path, text: &str) -> bool {
        match self {
            Left::Symbolic | Left::Hard => read_file(kept) == text,
            Left::Dangling | Left::Fifo => absent(kept),
        }
    }
}

pub(in crate::rust_lane_checkers) fn fifo(path: &Path) {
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

pub(super) const SUMMARY: &str = "summary.md";

pub(super) const EARLIER_LINE: &str = "- an earlier line\n";

pub(in crate::rust_lane_checkers) fn assert_own_summary_replaced(
    lane: &Lane,
    evidence: &Path,
    kind: Left,
    row: &str,
    refused: impl FnOnce() -> Run,
) -> String {
    let (kept, summary) = (lane.path("outside.md"), evidence.join(SUMMARY));
    made(evidence);
    kind.plant(&kept, &summary, EARLIER_LINE);
    let step = refused();
    assert!(
        kind.intact(&kept, EARLIER_LINE),
        "{row}: the lane wrote through the entry left at {SUMMARY}: {step:?}"
    );
    assert_eq!(step.code, Some(1), "{row}: {step:?}");
    let failure = read_file(&evidence.join("failure.txt"));
    assert_own_file(&summary, row);
    assert_eq!(read_file(&summary), format!("- red: {failure}"), "{row}");
    assert!(
        absent(&lane.path(SUMMARY)),
        "{row}: the lane wrote a summary outside its evidence directory"
    );
    failure
}

/// `step` records the run of a lane that owns `evidence/summary.md`. During that run, a stand-in
/// created `done`, linked the summary to `kept`, and failed the provisioning child. `kept` must
/// still hold [`EARLIER_LINE`], and the summary must be a single-link regular file holding only
/// the lane's refusal line.
pub(super) fn assert_failed_provision_spared(
    lane: &Lane,
    evidence: &Path,
    kept: &Path,
    done: &Path,
    step: &Run,
) {
    let summary = evidence.join(SUMMARY);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(!absent(done), "the stand-in planted nothing: {step:?}");
    let provision = read_file(&evidence.join("provision.txt"));
    assert!(
        provision.contains("::error::rust-lane.sh failed at line "),
        "the provisioning child printed no refusal of its own: {provision}"
    );
    assert_eq!(
        read_file(kept),
        EARLIER_LINE,
        "a refusal went through the link made at {SUMMARY}: {step:?}"
    );
    assert_own_file(&summary, "a failed provision");
    assert_eq!(
        read_file(&summary),
        "- red: provision failed; see provision.txt in the evidence\n"
    );
    assert!(
        absent(&lane.path(SUMMARY)),
        "the lane wrote a summary outside its evidence directory"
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

/// The digest stand-in holds the lane's first lock digest until the case has sent `SIGTERM`.
pub(in crate::rust_lane_checkers) fn stopped_in_the_lock_digest(
    lane: &Lane,
    mut command: Command,
    row: &str,
) -> (ExitStatus, String, String) {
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
    let ended = child.wait(HANG);
    let stand_in = lane.bin().join("sha256sum");
    fs::remove_file(&stand_in).unwrap_or_else(|error| {
        panic!("{row}: the digest stand-in stays ahead of the case's later commands: {error}")
    });
    ended
}

pub(super) fn path_without_rm(lane: &Lane) -> OsString {
    let linked = lane.path("no-rm");
    made(&linked);
    for name in ["bash", "git", "mkdir", "sha256sum", "sleep"] {
        symlink(which(name), linked.join(name))
            .unwrap_or_else(|error| panic!("the link to {name}: {error}"));
    }
    let mut path = OsString::from(lane.bin());
    path.push(":");
    path.push(linked);
    path
}

const RM_CALLS: &str = "rm-calls.txt";

pub(super) fn inert_rm(lane: &Lane) -> (&'static str, OsString) {
    executable(
        &lane.bin().join("rm"),
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$STUB_RM_CALLS\"\nexit 0\n",
    );
    ("STUB_RM_CALLS", lane.path(RM_CALLS).into_os_string())
}

/// Any log line containing the displayed `evidence` path fails the assertion, even when the path
/// matches only part of an argument.
#[track_caller]
pub(super) fn assert_evidence_unlinked_by_the_standard_rm(lane: &Lane, evidence: &Path) {
    let evidence = evidence.display().to_string();
    let named: Vec<String> = fs::read_to_string(lane.path(RM_CALLS))
        .unwrap_or_default()
        .lines()
        .filter(|call| call.contains(&evidence))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        named,
        Vec::<String>::new(),
        "the lane unlinked evidence by the rm that PATH names"
    );
}

/// On `SIGTERM` during the lock digest, the lane must replace the planted `exit.txt` entry and
/// preserve the contents or absence of `kept`.
pub(in crate::rust_lane_checkers) fn assert_stopped_in_the_lock_digest(
    lane: &Lane,
    evidence: &Path,
    command: Command,
    kind: Left,
) {
    let row = format!("{kind:?}");
    let (kept, exit) = (lane.path("outside.txt"), evidence.join("exit.txt"));
    made(evidence);
    kind.plant(&kept, &exit, "0\n");
    let (status, stdout, stderr) = stopped_in_the_lock_digest(lane, command, &row);
    assert_eq!(status.code(), Some(143), "{row}: {stdout}{stderr}");
    assert!(
        kind.intact(&kept, "0\n"),
        "{row}: the stop wrote through the entry left at exit.txt"
    );
    assert_own_file(&exit, &row);
    assert_eq!(read_file(&exit), "143\n", "{row}");
}

/// A directory of mode 0500 refuses the unlink of its entries. The drop restores mode 0700, so
/// a case that panics leaves a directory its `Lane` can remove.
pub(in crate::rust_lane_checkers) struct Unwritable<'a>(&'a Path);

impl<'a> Unwritable<'a> {
    pub(in crate::rust_lane_checkers) fn new(directory: &'a Path) -> Self {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o500))
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        Self(directory)
    }
}

impl Drop for Unwritable<'_> {
    fn drop(&mut self) {
        drop(fs::set_permissions(
            self.0,
            fs::Permissions::from_mode(0o700),
        ));
    }
}

const CAP_DAC_OVERRIDE: libc::c_ulong = 1;

/// A process with effective `CAP_DAC_OVERRIDE` can bypass mode 0500 to unlink directory entries.
/// When the effective UID is 0, the child drops `CAP_DAC_OVERRIDE` from its bounding set before
/// `exec`.
pub(in crate::rust_lane_checkers) fn bound_by_the_mode(command: &mut Command) {
    // SAFETY: `geteuid` takes no argument and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    // SAFETY: between fork and `execve`, the closure makes one raw system call, which takes no
    // lock and allocates nothing, and reads errno through `last_os_error` on its failure.
    unsafe {
        command.pre_exec(|| {
            let drop = libc::c_ulong::try_from(libc::PR_CAPBSET_DROP).unwrap_or_default();
            let none: libc::c_ulong = 0;
            if libc::syscall(libc::SYS_prctl, drop, CAP_DAC_OVERRIDE, none, none, none) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn shape(path: &Path) -> (String, u64, Option<PathBuf>) {
    let entry =
        fs::symlink_metadata(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    (
        format!("{:?}", entry.file_type()),
        entry.nlink(),
        fs::read_link(path).ok(),
    )
}

const NOT_UNLINKED: &str =
    "rust-lane.sh: the lane could not unlink exit.txt in the evidence and wrote no 143 there: ";

/// Mode 0500 on `evidence` refuses the unlink of the entry planted at `exit.txt`. A stop during
/// the lock digest must exit 143, name the refused unlink on standard error, and preserve the
/// entry and `kept`. The case requires a process subject to the directory's write permissions;
/// a privileged process unlinks `exit.txt` despite mode 0500.
pub(super) fn assert_stop_keeps_an_entry_it_cannot_unlink(
    lane: &Lane,
    evidence: &Path,
    mut command: Command,
    kind: Left,
) {
    let row = format!("{kind:?}");
    let (kept, exit) = (lane.path("outside.txt"), evidence.join("exit.txt"));
    made(evidence);
    kind.plant(&kept, &exit, "0\n");
    let planted = shape(&exit);
    bound_by_the_mode(&mut command);
    let (status, stdout, stderr) = {
        let _held = Unwritable::new(evidence);
        stopped_in_the_lock_digest(lane, command, &row)
    };
    assert_eq!(status.code(), Some(143), "{row}: {stdout}{stderr}");
    assert!(stderr.contains(NOT_UNLINKED), "{row}: {stderr}");
    assert!(
        kind.intact(&kept, "0\n"),
        "{row}: the stop wrote through the entry it could not unlink"
    );
    assert_eq!(
        shape(&exit),
        planted,
        "{row}: another entry stands at exit.txt"
    );
}

/// A reader holds the FIFO at `exit.txt`, so an open for writing there returns at once and a
/// write reaches the reader. A process subject to directory permissions cannot unlink the FIFO
/// while `evidence` has mode 0500.
pub(super) fn assert_stop_sends_no_byte_to_a_fifo_it_cannot_unlink(
    lane: &Lane,
    evidence: &Path,
    mut command: Command,
) {
    let exit = evidence.join("exit.txt");
    made(evidence);
    fifo(&exit);
    bound_by_the_mode(&mut command);
    let mut reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&exit)
        .unwrap_or_else(|error| panic!("{}: {error}", exit.display()));
    let planted = shape(&exit);
    let (status, stdout, stderr) = {
        let _held = Unwritable::new(evidence);
        stopped_in_the_lock_digest(lane, command, "a FIFO with a reader")
    };
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    let mut sent = Vec::new();
    match reader.read_to_end(&mut sent) {
        Err(error) if error.kind() != io::ErrorKind::WouldBlock => {
            panic!("{}: {error}", exit.display())
        }
        _ => {}
    }
    assert_eq!(
        String::from_utf8_lossy(&sent),
        "",
        "the stop wrote to the FIFO it could not unlink"
    );
    assert!(stderr.contains(NOT_UNLINKED), "{stderr}");
    assert_eq!(shape(&exit), planted, "another entry stands at exit.txt");
}
