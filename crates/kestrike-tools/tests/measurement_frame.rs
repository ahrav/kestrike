#![cfg(target_os = "linux")]
//! The tools binary runs `measurement-frame -h` in a child with SIGXFSZ unblocked at its default
//! action. The limited arm opens standard output for append on a file of `LIMIT` bytes and sets the
//! child's soft file size limit to `LIMIT`: once the root has caught SIGXFSZ, the help's write
//! returns `EFBIG` and the binary exits 120 with the failed write's line. The control arm keeps the
//! test process's soft file size limit and gives the child a new file: the binary exits 0 with the
//! help text.

use std::fs::{self, File};
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::temp_dir::make_temp_dir;

use crate::pre_push_checks::file_size::started;
use crate::restart::waitable;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
const WITHIN: Duration = Duration::from_secs(120);
/// `REAPED` bounds the wait for a child killed past `WITHIN`.
const REAPED: Duration = Duration::from_secs(10);
/// `LIMIT` is the length of the limited arm's output file and the child's soft file size limit, in
/// bytes.
const LIMIT: u64 = 1 << 20;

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
        Self(make_temp_dir("measurement-frame-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `ran` starts `kestrike-tools <checkout> measurement-frame -h` with standard output on `out` and
/// standard error on a new file `err`, and in the child SIGXFSZ unblocked at its default action, a
/// core limit of 0 and, where `limit` is given, the soft file size limit `limit` under the inherited
/// hard limit. It returns the exit status and standard error's bytes, and kills the child's process
/// group past [`WITHIN`].
fn ran(out: File, err: &Path, limit: Option<u64>) -> (ExitStatus, Vec<u8>) {
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["measurement-frame", "-h"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(File::create_new(err).expect("the error file is made"));
    started(&mut command, libc::SIG_DFL, limit);
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let mut child = command.spawn().expect("the run starts");
    let deadline = Instant::now() + WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the run is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let pid = libc::pid_t::try_from(child.id()).expect("a process id");
            // SAFETY: `waitable` passed, so SIGCHLD leaves an exited child unreaped, and this thread
            // is the child's one waiter: `child` stands unreaped and `-pid` names the group it leads.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let reaped = Instant::now() + REAPED;
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < reaped {
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the run ends within {WITHIN:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    (status, fs::read(err).expect("the error file reads"))
}

/// The limited arm attempts to append the help text to a file of exactly `LIMIT` bytes under a soft
/// file size limit of `LIMIT` in the child: the binary exits 120, the file keeps its length, and
/// standard error reports that the write of standard output failed with `EFBIG`. The control arm
/// inherits the test process's soft file size limit and writes to a new empty file: the binary
/// exits 0 with the help text and an empty standard error. A signal that ends either arm fails the
/// case in `ran`, which names the signal.
#[test]
fn help_past_the_file_size_limit_exits_120_and_without_a_limit_exits_0() {
    let mut bounds = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit64` writes the process's file size limits into the local `bounds`.
    let read = unsafe { libc::getrlimit64(libc::RLIMIT_FSIZE, &mut bounds) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    assert!(
        bounds.rlim_cur == libc::RLIM64_INFINITY || bounds.rlim_cur >= LIMIT,
        "the soft file size limit of {} bytes is below the {LIMIT} bytes of the limited arm",
        bounds.rlim_cur
    );
    let scratch = Scratch::new();
    let limited = scratch.0.join("limited");
    let full = File::options()
        .append(true)
        .create_new(true)
        .open(&limited)
        .expect("the limited arm's output file is made");
    full.set_len(LIMIT)
        .expect("the limited arm's output file takes its length");
    let (status, err) = ran(full, &scratch.0.join("limited.err"), Some(LIMIT));
    assert_eq!(
        (status.code(), String::from_utf8_lossy(&err).into_owned()),
        (
            Some(120),
            "measurement-frame: standard output: File too large (os error 27)\n".to_owned()
        )
    );
    let length = fs::metadata(&limited).expect("the output file's length reads");
    assert_eq!(length.len(), LIMIT);
    let control = scratch.0.join("control");
    let out = File::create_new(&control).expect("the control arm's output file is made");
    let (status, err) = ran(out, &scratch.0.join("control.err"), None);
    assert_eq!((status.code(), err), (Some(0), Vec::new()));
    let help = fs::read_to_string(&control).expect("the help text reads");
    assert!(
        help.starts_with("usage: measurement-frame [-h] {check,floors,report,ticket} ...\n"),
        "{help}"
    );
}
