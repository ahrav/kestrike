#![cfg(target_os = "linux")]
//! The tools binary runs `hit-gate -h` in a child with SIGXFSZ unblocked at its default action and
//! standard output opened for append on a file of `LIMIT` bytes. The limited arm sets the child's
//! soft file size limit to `LIMIT`: once the root has caught SIGXFSZ, the help's write returns
//! `EFBIG` and the binary exits 120 with the failed write's line. The control arm keeps the test
//! process's soft file size limit, with at least 64 KiB above `LIMIT`: the binary exits 0 and appends
//! the help text.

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
pub(crate) const LIMIT: u64 = 1 << 20;

/// `headroom` panics if the test process's soft file size limit is below `LIMIT` + 64 KiB. The
/// check reserves at least 64 KiB for the control arm to append help text.
pub(crate) fn headroom() {
    let mut bounds = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit64` writes the process's file size limits into the local `bounds`.
    let read = unsafe { libc::getrlimit64(libc::RLIMIT_FSIZE, &mut bounds) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    assert!(
        bounds.rlim_cur == libc::RLIM64_INFINITY || bounds.rlim_cur >= LIMIT + (1 << 16),
        "the soft file size limit of {} bytes is below the {} bytes of the control arm",
        bounds.rlim_cur,
        LIMIT + (1 << 16)
    );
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
        Self(make_temp_dir("hit-gate-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn sized(path: &Path) -> File {
    let file = File::options()
        .append(true)
        .create_new(true)
        .open(path)
        .expect("the output file is made");
    file.set_len(LIMIT)
        .expect("the output file takes its length");
    file
}

/// `ran` starts `kestrike-tools <checkout> <tool> -h` with standard output on `out` and standard
/// error on a new file `err`, and in the child SIGXFSZ unblocked at its default action, a core limit
/// of 0 and, where `limit` is given, the soft file size limit `limit` under the inherited hard limit.
/// It returns the exit status and standard error's bytes, and kills the child's process group past
/// [`WITHIN`].
pub(crate) fn ran(tool: &str, out: File, err: &Path, limit: Option<u64>) -> (ExitStatus, Vec<u8>) {
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args([tool, "-h"])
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

/// Each arm gives the child a file of `LIMIT` zero bytes opened for append. Under a soft file size
/// limit of `LIMIT` in the child the binary exits 120, the file keeps its length, and standard error
/// names `standard output` with the system's text for `EFBIG`. Under the test process's soft file size
/// limit the binary exits 0 with an empty standard error, and the help text follows the file's `LIMIT`
/// zero bytes. `ran` fails the case and names the signal where a signal ends either arm.
#[test]
fn help_past_the_file_size_limit_exits_120_and_without_a_limit_exits_0() {
    headroom();
    let scratch = Scratch::new();
    let limited = scratch.0.join("limited");
    let (status, err) = ran(
        "hit-gate",
        sized(&limited),
        &scratch.0.join("limited.err"),
        Some(LIMIT),
    );
    assert_eq!(
        (status.code(), String::from_utf8_lossy(&err).into_owned()),
        (
            Some(120),
            "hit-gate: standard output: File too large (os error 27)\n".to_owned()
        )
    );
    let length = fs::metadata(&limited).expect("the output file's length reads");
    assert_eq!(length.len(), LIMIT);
    let control = scratch.0.join("control");
    let (status, err) = ran(
        "hit-gate",
        sized(&control),
        &scratch.0.join("control.err"),
        None,
    );
    assert_eq!((status.code(), err), (Some(0), Vec::new()));
    let written = fs::read(&control).expect("the control arm's output file reads");
    let at = usize::try_from(LIMIT).expect("LIMIT fits a usize");
    assert!(written.len() > at, "the control arm appended nothing");
    let (zeros, help) = written.split_at(at);
    assert!(zeros.iter().all(|&byte| byte == 0));
    let help = std::str::from_utf8(help).expect("the help text is UTF-8");
    assert!(
        help.starts_with("usage: hit-gate [-h] {check,schedule,judge} ...\n"),
        "{help}"
    );
}
