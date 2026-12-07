#![cfg(target_os = "linux")]
//! The `acceptance` root of the tools binary catches SIGXFSZ ahead of its commands. Each case starts
//! the binary through [`ran`], which passes the child to [`finished`] and returns after [`finished`]
//! has read its pipes and reaped it. The signal case writes its three stand-ins and their log as
//! files of a few kilobytes together, within the file size limit the test process holds.

use std::fs::{self, File};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::temp_dir::make_temp_dir;

use crate::pre_push_checks::file_size::started;
use crate::pre_push_checks::push::{Run, Tool, finished};
use crate::restart::{executable, waitable};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `SIGNALS` names the environment variable that holds the path of the stand-in's log.
const SIGNALS: &str = "KESTRIKE_ACCEPTANCE_SIGNALS";

/// `stand_in` returns a shell script that appends its own `/proc` status to the file the environment
/// variable named by [`SIGNALS`] points to, then exits 1. The shell opens `/proc/self/status` itself
/// and `/bin/cat` copies it from that descriptor in one read. The kernel renders the status again
/// at each seek and a shell's line reads seek, so a line read after an earlier line changed its
/// length can start inside a line.
fn stand_in() -> String {
    format!(
        r#"#!/bin/sh
exec 3< /proc/self/status
/bin/cat <&3 >> "${SIGNALS}"
exit 1
"#
    )
}

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `Scratch` owns a directory made under the scratch root and removes its tree on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("acceptance-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `tool` prepares `kestrike-tools <checkout> acceptance` with `args` and, in the child, SIGXFSZ
/// unblocked at `disposition`, a core limit of 0 and, where `limit` is given, the soft file size
/// limit `limit` under the inherited hard limit.
fn tool(args: &[&str], disposition: libc::sighandler_t, limit: Option<u64>) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(tree()).arg("acceptance").args(args);
    started(&mut command, disposition, limit);
    command
}

/// `ran` starts `command` with a null standard input, standard output on `out` and standard error on
/// a pipe. [`finished`] reads the piped streams and waits for the child for at most two minutes. It
/// kills and reaps a child that is still running then, and the case fails.
fn ran(mut command: Command, out: Stdio) -> Run {
    command
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::piped());
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    finished(Tool::from(command.spawn().expect("the run starts")))
}

/// The limited arm gives the child a soft file size limit of 0 and, as standard output, a new empty
/// file: the help's write returns `EFBIG`, the binary exits 120 with the
/// `acceptance: standard output: File too large (os error 27)\n` diagnostic on stderr, and the file
/// stays empty. The control arm inherits the file size limit and reads the help from a pipe: the
/// binary exits 0 with an empty stderr. A run that a signal ends has no exit code, which fails its
/// comparison.
#[test]
fn help_past_the_file_size_limit_exits_120_and_without_a_limit_exits_0() {
    let scratch = Scratch::new();
    let limited = scratch.0.join("limited");
    let empty = File::create_new(&limited).expect("the limited arm's output file is made");
    let run = ran(tool(&["-h"], libc::SIG_DFL, Some(0)), empty.into());
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (
            Some(120),
            "acceptance: standard output: File too large (os error 27)\n"
        )
    );
    let length = fs::metadata(&limited).expect("the output file's length reads");
    assert_eq!(length.len(), 0);
    let run = ran(tool(&["-h"], libc::SIG_DFL, None), Stdio::piped());
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert!(
        run.stdout
            .starts_with("usage: acceptance [-h] {check,judge} ...\n"),
        "{}",
        run.stdout
    );
}

/// `logged` reads and removes the stand-in's log and returns, for each status in order, whether its
/// `SigBlk` mask and its `SigIgn` mask hold SIGXFSZ. Where the log does not read, the panic holds
/// the standard error of `run`.
fn logged(log: &Path, run: &Run) -> Vec<(bool, bool)> {
    let text = fs::read_to_string(log).unwrap_or_else(|error| {
        panic!(
            "the stand-in's log does not read: {error}; the run's standard error: {:?}",
            run.stderr
        )
    });
    fs::remove_file(log).expect("the log is removed");
    let held = |line: &str, key: &str| {
        let mask = line
            .strip_prefix(key)
            .unwrap_or_else(|| panic!("{key} stands in its place in {text:?}"));
        let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
        mask & (1 << (libc::SIGXFSZ - 1)) != 0
    };
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("SigBlk:") || line.starts_with("SigIgn:"))
        .collect();
    assert!(!lines.is_empty(), "a status holds its masks in {text:?}");
    lines
        .chunks(2)
        .map(|start| match start {
            [blocked, ignored] => (held(blocked, "SigBlk:"), held(ignored, "SigIgn:")),
            _ => panic!("each start logs two masks in {text:?}"),
        })
        .collect()
}

/// Both root arms start the binary with SIGXFSZ unblocked, one at its default action and one
/// ignored. `check` over the checkout's records then starts a stand-in on the run's `PATH` after the
/// root installs its SIGXFSZ handler, and every stand-in the run starts logs SIGXFSZ unblocked and
/// unignored: the root's handler replaces an inherited ignore, `execve` resets a handler, and the
/// root leaves the mask as it finds it. The control arms start the stand-in itself, which logs the
/// ignore and the block it inherits.
#[test]
fn a_child_of_check_starts_with_the_file_size_signal_unblocked_and_unignored() {
    let scratch = Scratch::new();
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("signals"));
    fs::create_dir(&bin).expect("the stand-ins' directory is made");
    for name in ["cargo", "git", "python3"] {
        executable(&bin.join(name), &stand_in());
    }
    let path = std::env::join_paths([&bin]).expect("the stand-ins' directory is one entry of PATH");
    for disposition in [libc::SIG_DFL, libc::SIG_IGN] {
        let mut command = tool(&["check"], disposition, None);
        command.env_clear().env("PATH", &path).env(SIGNALS, &log);
        let run = ran(command, Stdio::piped());
        assert_eq!(run.code, Some(2), "{disposition}: {}", run.stderr);
        let mut starts = logged(&log, &run);
        starts.dedup();
        assert_eq!(starts, [(false, false)], "{disposition}");
    }
    let direct = |disposition: libc::sighandler_t, block: bool| {
        let mut command = Command::new(bin.join("cargo"));
        command.env_clear().env(SIGNALS, &log);
        started(&mut command, disposition, None);
        if block {
            // The hook of `started` runs first and unblocks SIGXFSZ, so this hook's block stands
            // at the exec.
            // SAFETY: all-zero bytes are a valid `sigset_t`, which `sigemptyset` initializes before
            // `sigaddset` and `sigprocmask` read it. The three calls are async-signal-safe and act
            // on the hook's own set, and the error path builds its error from `errno` without a
            // lock or an allocation.
            unsafe {
                command.pre_exec(|| {
                    let mut set: libc::sigset_t = std::mem::zeroed();
                    libc::sigemptyset(&mut set);
                    libc::sigaddset(&mut set, libc::SIGXFSZ);
                    if libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let run = ran(command, Stdio::piped());
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        logged(&log, &run)
    };
    assert_eq!(direct(libc::SIG_IGN, false), [(false, true)]);
    assert_eq!(direct(libc::SIG_DFL, true), [(true, false)]);
}
