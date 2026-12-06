#![cfg(target_os = "linux")]
//! The `acceptance` root of the tools binary catches SIGXFSZ ahead of its commands. Each case starts
//! the binary through [`ran`], which passes the child to [`finished`] and returns after [`finished`]
//! has read its pipes and reaped it.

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
/// The stand-in appends the `SigBlk` and `SigIgn` lines of its own `/proc` status to the file the
/// environment variable named by [`SIGNALS`] points to, then exits 1. It uses only shell builtins.
const STAND_IN: &str = "#!/bin/sh\nwhile read -r key mask; do\n  case $key in SigBlk:|SigIgn:) printf '%s %s\\n' \"$key\" \"$mask\" ;; esac\ndone < \"/proc/$$/status\" >> \"$KESTRIKE_ACCEPTANCE_SIGNALS\"\nexit 1\n";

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

/// The limited arm gives the child a soft file size limit of 0 and, as standard output, an empty
/// file opened for append: the help's write returns `EFBIG`, the binary exits 120 with the
/// `acceptance: standard output: File too large (os error 27)\n` diagnostic on stderr, and the file
/// stays empty. The control arm inherits the file size limit and reads the help from a pipe: the
/// binary exits 0 with an empty stderr. A run that a signal ends has no exit code, which fails its
/// comparison.
#[test]
fn help_past_the_file_size_limit_exits_120_and_without_a_limit_exits_0() {
    let scratch = Scratch::new();
    let limited = scratch.0.join("limited");
    let empty = File::options()
        .append(true)
        .create_new(true)
        .open(&limited)
        .expect("the limited arm's output file is made");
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

/// `logged` reads and removes the stand-in's log and returns, for each start in order, whether its
/// `SigBlk` mask and its `SigIgn` mask hold SIGXFSZ.
fn logged(log: &Path) -> Vec<(bool, bool)> {
    let text = fs::read_to_string(log).expect("a stand-in started and logged its masks");
    fs::remove_file(log).expect("the log is removed");
    let held = |line: &str, key: &str| {
        let mask = line
            .strip_prefix(key)
            .unwrap_or_else(|| panic!("{key} stands in its place in {text:?}"));
        let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
        mask & (1 << (libc::SIGXFSZ - 1)) != 0
    };
    let lines: Vec<&str> = text.lines().collect();
    lines
        .chunks(2)
        .map(|start| match start {
            [blocked, ignored] => (held(blocked, "SigBlk:"), held(ignored, "SigIgn:")),
            _ => panic!("each start logs two masks in {text:?}"),
        })
        .collect()
}

/// `check` over the checkout's records starts its first child, a stand-in on the run's `PATH`,
/// after the root installs its SIGXFSZ handler. Whether SIGXFSZ starts at its default action or
/// ignored, the binary gives each child SIGXFSZ unblocked and unignored: the root's handler
/// replaces an inherited ignore and `execve` resets a handler. The control arms start the stand-in
/// itself, which logs the ignore and the block it inherits.
#[test]
fn a_child_of_check_starts_with_the_file_size_signal_unblocked_and_unignored() {
    let scratch = Scratch::new();
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("signals"));
    fs::create_dir(&bin).expect("the stand-ins' directory is made");
    for name in ["cargo", "git", "python3"] {
        executable(&bin.join(name), STAND_IN);
    }
    for disposition in [libc::SIG_DFL, libc::SIG_IGN] {
        let mut command = tool(&["check"], disposition, None);
        command.env_clear().env("PATH", &bin).env(SIGNALS, &log);
        let run = ran(command, Stdio::piped());
        assert_eq!(run.code, Some(2), "{disposition}: {}", run.stderr);
        let mut starts = logged(&log);
        starts.dedup();
        assert_eq!(starts, [(false, false)], "{disposition}");
    }
    let direct = |disposition: libc::sighandler_t, block: bool| {
        let mut command = Command::new(bin.join("cargo"));
        command.env_clear().env(SIGNALS, &log);
        started(&mut command, disposition, None);
        if block {
            // SAFETY: the hook calls `sigemptyset`, `sigaddset` and `sigprocmask`, which are
            // async-signal-safe, on a set of its own, and reads `errno` alone on its error path.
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
        assert_eq!(ran(command, Stdio::piped()).code, Some(1));
        logged(&log)
    };
    assert_eq!(direct(libc::SIG_IGN, false), [(false, true)]);
    assert_eq!(direct(libc::SIG_DFL, true), [(true, false)]);
}
