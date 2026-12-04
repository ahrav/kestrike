#![cfg(target_os = "linux")]
//! The tools binary runs `acceptance -h` with SIGXFSZ at its default action in the child and standard
//! output appended to a file. Under a soft file size limit equal to the file's length, the help's
//! write past the limit returns `EFBIG` once the root has caught SIGXFSZ, and the binary exits 120
//! with the failed write's line; with no limit it exits 0 with the help text.

use std::fs::{self, File};
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
const WITHIN: Duration = Duration::from_secs(120);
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
        Self(make_temp_dir("acceptance-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `ran` starts `kestrike-tools <checkout> acceptance -h` with standard output on `out` and standard
/// error on a new file `err`, SIGXFSZ at its default action in the child, and the child's soft file
/// size limit set to `limit` where it is given. It returns the exit status and standard error's
/// bytes, and kills the child's process group past [`WITHIN`].
fn ran(out: File, err: &Path, limit: Option<u64>) -> (ExitStatus, Vec<u8>) {
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["acceptance", "-h"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(File::create_new(err).expect("the error file is made"));
    // SAFETY: Between fork and exec, the closure calls `getrlimit`, `setrlimit` and `signal`, which
    // are async-signal-safe. The limit calls use a local `rlimit`; `signal` resets the child's
    // `SIGXFSZ` disposition.
    unsafe {
        command.pre_exec(move || {
            if let Some(limit) = limit {
                let mut bounds = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                if libc::getrlimit(libc::RLIMIT_FSIZE, &mut bounds) != 0 {
                    return Err(io::Error::last_os_error());
                }
                bounds.rlim_cur = limit;
                if libc::setrlimit(libc::RLIMIT_FSIZE, &bounds) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::signal(libc::SIGXFSZ, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().expect("the run starts");
    let deadline = Instant::now() + WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the run is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let pid = libc::pid_t::try_from(child.id()).expect("a process id");
            // SAFETY: `kill` takes the negated id of the group `child` leads, which `try_wait` has not
            // yet reaped.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let _ = child.wait();
            panic!("the run ends within {WITHIN:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    (status, fs::read(err).expect("the error file reads"))
}

/// The limited arm attempts to append the help text to a file of exactly `LIMIT` bytes under a soft
/// file size limit of `LIMIT` in the child: the binary exits 120, the file keeps its length, and
/// standard error holds the library's line for a failed write of standard output with the text for
/// `EFBIG`. The control arm inherits the test process's soft file size limit and writes to a new
/// empty file: the binary exits 0 with the help text and an empty standard error. A signal that
/// ends either arm fails the case in `ran`, which names the signal.
#[test]
fn help_past_the_file_size_limit_exits_120_and_without_a_limit_exits_0() {
    let mut bounds = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the process's file size limits into the local `bounds`.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut bounds) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    if bounds.rlim_cur != libc::RLIM_INFINITY && bounds.rlim_cur < LIMIT {
        println!(
            "the soft file size limit of {} bytes is below the {LIMIT} bytes of the limited arm",
            bounds.rlim_cur
        );
        return;
    }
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
            "acceptance: standard output: File too large (os error 27)\n".to_owned()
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
        help.starts_with("usage: acceptance [-h] {check,judge} ...\n"),
        "{help}"
    );
}
