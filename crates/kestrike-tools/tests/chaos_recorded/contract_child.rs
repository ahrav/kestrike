//! The cases exercise `kestrike-tools <top> chaos-validate-contract` and its Git child where
//! memory runs out, where SIGCHLD is ignored and where a link's target has two spellings under
//! the locale's codec. Each case holds the standard output, the
//! standard error and the exit status of `chaos/tools/validate_contract.py` at the commit
//! `7592e8ab22ec6810fe3fce64e2ad1d23224842c1` under
//! Python 3.9.25, started as `python3 -I -B` in a directory with the ledger and the project file
//! of `chaos_contract_streams`, under `LC_ALL=C.UTF-8` or the locale the case names.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::tools::chaos_validate_contract::NAME;

use crate::pre_push_checks::push::{alive, executable, fresh, process_id};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LEDGER: &str = include_str!("../chaos_contract_streams/ledger.json");
const PROJECT: &str = include_str!("../chaos_contract_streams/project.yaml");

/// The address space limit of the cases that run out of memory, in bytes.
const SPACE: libc::rlim_t = 512 << 20;

/// The script's line for an uncaught `MemoryError`, exit 2.
const EXHAUSTED: &str =
    "validate_contract: the check itself failed and decided nothing: MemoryError: \n";

/// A full object id that names no commit.
const ABSENT: &str = "0123456789abcdef0123456789abcdef01234567";

/// The cases treat a tool still running after 60 seconds as hung.
const LIMIT: Duration = Duration::from_secs(60);

/// The scratch directory of one case. The drop removes it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let scratch = Self(fresh(scratch_root(), "chaos-contract-child-"));
        fs::write(scratch.0.join("ledger.json"), LEDGER).expect("the ledger is written");
        fs::write(scratch.0.join("project.yaml"), PROJECT).expect("the project file is written");
        scratch
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the scratch directory is removed");
        }
    }
}

/// `tool` is the validator's command in `scratch` with `path` as its search path and both output
/// streams piped.
fn tool(scratch: &Path, path: &str, args: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(scratch)
        .arg(NAME)
        .args(args)
        .current_dir(scratch)
        .env_clear()
        .env("LC_ALL", "C.UTF-8")
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// `limited` starts `command` under the address space limit [`SPACE`].
fn limited(mut command: Command) -> Child {
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `setrlimit` with
    // a stack-local `rlimit`; on failure, it returns `io::Error::last_os_error()`.
    unsafe {
        command.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: SPACE,
                rlim_max: SPACE,
            };
            if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().expect("the tool starts")
}

/// `finished` polls `child` for its exit, then reads both pipes to their end. If `try_wait` fails
/// or reports `child` still running at or after [`LIMIT`], `finished` attempts to kill and reap
/// `child`, then panics.
fn finished(mut child: Child, label: &str) -> (String, String, Option<i32>) {
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(5)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{label}: the tool has not ended within {LIMIT:?}: {other:?}");
            }
        }
    };
    let (mut out, mut err) = (String::new(), String::new());
    let mut pipe = child.stdout.take().expect("standard output is piped");
    pipe.read_to_string(&mut out)
        .expect("standard output is read");
    let mut pipe = child.stderr.take().expect("standard error is piped");
    pipe.read_to_string(&mut err)
        .expect("standard error is read");
    (out, err, status.code())
}

/// The stand-in `git` publishes its process id, ignores SIGPIPE, floods standard output through
/// `yes` and then sleeps 90 seconds, past [`LIMIT`], so it outlives the closing of its pipes and
/// a tool that waited for its end would run past the limit. Under the frozen
/// script the stand-in is gone when the script has ended: `subprocess.run` kills it and waits for
/// it at the `MemoryError`.
#[test]
fn a_git_child_whose_output_no_buffer_holds_is_killed_and_reaped_at_the_memory_error() {
    let scratch = Scratch::new();
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the stand-in's directory is made");
    let flood = "#!/bin/sh\necho $$ > \"$0.new\" && mv \"$0.new\" \"$0.pid\"\ntrap '' PIPE\nyes\n\
                 sleep 90\n";
    executable(&bin.join("git"), flood);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(&scratch.0, &path, &args);
    command.args(["--freeze-commit", ABSENT]);
    let run = finished(limited(command), "flood");
    assert_eq!(run, (String::new(), EXHAUSTED.to_owned(), Some(2)));
    let stand_in = process_id(&bin.join("git.pid"));
    assert!(!alive(stand_in), "the Git child {stand_in} is reaped");
}

/// The sparse ledger matches the address space limit, so buffering it alongside the script's
/// existing allocations would exceed the limit.
#[test]
fn a_ledger_past_the_address_space_limit_ends_with_the_memory_error_line() {
    let scratch = Scratch::new();
    let ledger = File::create(scratch.0.join("big.json")).expect("the ledger is made");
    ledger.set_len(SPACE).expect("the ledger is sized");
    let command = tool(&scratch.0, "/usr/bin:/bin", &["big.json"]);
    let run = finished(limited(command), "big-ledger");
    assert_eq!(run, (String::new(), EXHAUSTED.to_owned(), Some(2)));
}

/// Where SIGCHLD is ignored, the wait for the Git child fails with `ECHILD` and the script's
/// `subprocess` reads the child's exit as 0. Git's `rev-parse` of [`ABSENT`] fails with empty
/// output, so the script reports only that [`ABSENT`] is no commit of this repository.
#[test]
fn a_git_child_s_exit_reads_as_0_where_sigchld_is_ignored() {
    let scratch = Scratch::new();
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(&scratch.0, "/usr/bin:/bin", &args);
    command.args(["--freeze-commit", ABSENT]);
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `signal`, and an
    // ignored signal stays ignored across `execve`.
    unsafe {
        command.pre_exec(|| {
            if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let run = finished(command.spawn().expect("the tool starts"), "sigchld");
    let line = format!("validate_contract: {ABSENT} is no commit of this repository\n");
    assert_eq!(run, (String::new(), line, Some(2)));
}

/// Python's EUC-JP codec decodes the bytes 8F A2 B7 to U+007E, which it encodes to the byte 7E.
/// The script holds the resolved receipts directory as text, so under `ja_JP.eucjp` it tries to
/// list `rec~` instead of the target `rec\x8f\xa2\xb7`. The lookup fails with
/// `FileNotFoundError`. The script reports up to 200 code points of the exception message and
/// exits with status 2.
#[test]
fn a_receipts_link_is_listed_by_the_bytes_the_codec_encodes_its_decoded_target_to() {
    assert!(
        super::contract_host::installed("ja_JP.eucjp"),
        "the case needs the locale ja_JP.eucjp installed"
    );
    let scratch = Scratch::new();
    let top = fs::canonicalize(&scratch.0).expect("the scratch resolves");
    let chaos = scratch.0.join("chaos");
    fs::create_dir(&chaos).expect("the contract's directory is made");
    let target = OsStr::from_bytes(b"rec\x8f\xa2\xb7");
    fs::create_dir(chaos.join(target)).expect("the link's target is made");
    symlink(target, chaos.join("receipts")).expect("the link is made");
    let args = ["ledger.json", "--root", ".", "--receipts", "chaos/receipts"];
    let mut command = tool(&scratch.0, "/usr/bin:/bin", &args);
    command.env("LC_ALL", "ja_JP.eucjp");
    let run = finished(command.spawn().expect("the tool starts"), "spelling");
    let words = format!(
        "[Errno 2] No such file or directory: '{}/chaos/rec~'",
        top.to_str().expect("a UTF-8 path")
    );
    let cut: String = words.chars().take(200).collect();
    let expected = format!(
        "validate_contract: cannot read receipts under chaos/receipts: FileNotFoundError: {cut}\n"
    );
    assert_eq!(run, (String::new(), expected, Some(2)));
}
