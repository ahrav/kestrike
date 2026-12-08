//! [`cancel`] runs a lane's workflow step under the runner's shell and stops it as the Actions runner
//! does on a cancellation: one `SIGINT` to the step's shell once the step's long command has recorded
//! its process id.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::Lane;
use crate::restart::waitable;
use crate::rust_lane_deadline::{await_untracked, tracked};

/// `HANG` limits two waits on the monotonic clock: one for the long command to record its id and one
/// for the stopped shell to exit. Reaching either limit is a hang.
const HANG: Duration = Duration::from_secs(120);

const LOOK: Duration = Duration::from_millis(50);

/// The step's shell. While the case holds it unreaped its id names it alone, so its drop sends it
/// `SIGKILL` by that id and reaps it.
struct Step(Child);

impl Drop for Step {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `cancel` writes `step`, the `run:` text of `name`'s workflow step, to `step.sh` in `lane`'s
/// scratch directory and starts `bash --noprofile --norc -eo pipefail` on that file from `cwd`, with
/// the lane's environment, `MODULE=credit_model` and `env` over it, as the leader of a session of its
/// own with `SIGINT` at its default and stdin, stdout and stderr on the null device. Once `STUB_PIDS`
/// holds a process id it sends the shell `SIGINT` and waits for the shell's exit, which must be 143,
/// the stop handler's. Each id in `STUB_PIDS` must stand in `STUB_PIDS.stopped` too: a long command
/// records there the `TERM` it handles, and one that left by `KILL` alone records nothing. `cancel`
/// returns the processes that still carry the lane's marker once [`await_untracked`] returns.
///
/// # Panics
///
/// `cancel` panics where `step.sh` stands already, where the shell exits before a long command
/// records its id, where no id is recorded or the shell has not ended within [`HANG`], where the
/// exit is other than 143, and where a recorded long command recorded no stop signal.
pub(crate) fn cancel(
    lane: &Lane,
    name: &str,
    step: &str,
    cwd: &Path,
    env: &[(&str, &OsStr)],
) -> Vec<(libc::pid_t, String)> {
    let pids = lane.path("pids");
    let stopped = lane.path("pids.stopped");
    match fs::remove_file(&stopped) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            panic!("{}: {error}", stopped.display())
        }
        _ => {}
    }
    let script = lane.path("step.sh");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&script)
        .and_then(|mut file| file.write_all(format!("{step}\n").as_bytes()))
        .unwrap_or_else(|error| panic!("{}: {error}", script.display()));
    let mut command = lane.command("bash");
    command
        .args(["--noprofile", "--norc", "-eo", "pipefail"])
        .arg(&script)
        .current_dir(cwd)
        .env("MODULE", "credit_model")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: between fork and exec the child calls `setsid` and `signal`, both async-signal-safe,
    // and reads errno through `last_os_error` on their failure.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 || libc::signal(libc::SIGINT, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    waitable().unwrap_or_else(|reason| panic!("the {name} step is not started: {reason}"));
    let mut shell = Step(
        command
            .spawn()
            .unwrap_or_else(|error| panic!("the {name} step starts: {error}")),
    );
    let begun = Instant::now();
    while !recorded(&pids) {
        if let Some(status) = exited(&mut shell, name) {
            panic!("the {name} step exited {status} before its long command started");
        }
        assert!(
            begun.elapsed() <= HANG,
            "the {name} step never started its long command"
        );
        thread::sleep(LOOK);
    }
    let id = libc::pid_t::try_from(shell.0.id()).expect("a process id fits pid_t");
    // SAFETY: `kill` takes two integers by value. The shell is held unreaped, so `id` names it.
    let sent = unsafe { libc::kill(id, libc::SIGINT) };
    assert_eq!(
        sent,
        0,
        "the {name} step's shell is sent SIGINT: {}",
        io::Error::last_os_error()
    );
    let stopped_at = Instant::now();
    let status = loop {
        if let Some(status) = exited(&mut shell, name) {
            break status;
        }
        assert!(
            stopped_at.elapsed() <= HANG,
            "the {name} step had not ended {HANG:?} behind its stop"
        );
        thread::sleep(LOOK);
    };
    assert_eq!(
        status.code(),
        Some(143),
        "the {name} step ended otherwise than at its stop handler's exit: {status}"
    );
    let signalled = match fs::read_to_string(&stopped) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("{}: {error}", stopped.display()),
    };
    let signalled: Vec<&str> = signalled.split_whitespace().collect();
    let started = lane.read("pids");
    let unsignalled: Vec<&str> = started
        .split_whitespace()
        .filter(|pid| !signalled.contains(pid))
        .collect();
    assert_eq!(
        unsignalled,
        Vec::<&str>::new(),
        "the {name} step's stop sent a long command no signal that the command handles"
    );
    await_untracked(lane);
    tracked(lane)
}

fn recorded(pids: &Path) -> bool {
    fs::read_to_string(pids).is_ok_and(|text| !text.trim().is_empty())
}

fn exited(shell: &mut Step, name: &str) -> Option<ExitStatus> {
    shell
        .0
        .try_wait()
        .unwrap_or_else(|error| panic!("the {name} step's shell is polled: {error}"))
}
