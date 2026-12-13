//! [`cancel`] runs a lane's workflow step under the runner's shell and sends it the first signal of
//! the Actions runner's cancellation: one `SIGINT` to the step's shell once the step's long command
//! has recorded its process id.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::Lane;
use crate::pre_push_checks::push::signal;
use crate::restart::waitable;
use crate::rust_lane_deadline::{await_untracked, tracked};

/// `HANG` limits two waits on the monotonic clock: one for the long command to record its id and one
/// for the stopped shell to exit. Reaching either limit is a hang.
const HANG: Duration = Duration::from_secs(120);

const LOOK: Duration = Duration::from_millis(50);

/// The child the case starts as the step's shell. `exec` keeps the child's id, so in the checker
/// steps, whose text ends in `exec timeout`, the id names `timeout`, which relays `SIGINT` to the
/// lane's Bash and exits with its status. The case keeps the child unreaped, so the id names it alone.
struct Step(Child);

impl Drop for Step {
    fn drop(&mut self) {
        let Err(reason) = stopped(&mut self.0) else {
            return;
        };
        // A panic raised while the thread already unwinds aborts the test process.
        if thread::panicking() {
            eprintln!("the step's shell is not stopped: {reason}");
        } else {
            panic!("the step's shell is not stopped: {reason}");
        }
    }
}

pub(crate) fn stopped(shell: &mut Child) -> Result<(), String> {
    let poll = |shell: &mut Child| shell.try_wait().map_err(|error| format!("poll: {error}"));
    if poll(shell)?.is_some() {
        return Ok(());
    }
    shell.kill().map_err(|error| format!("SIGKILL: {error}"))?;
    let sent = Instant::now();
    while poll(shell)?.is_none() {
        if sent.elapsed() > HANG {
            return Err(format!("unreaped {HANG:?} behind SIGKILL"));
        }
        thread::sleep(LOOK);
    }
    Ok(())
}

/// `cancel` writes `step`, the `run:` text of `name`'s workflow step, to `step.sh` in `lane`'s
/// scratch directory and starts `bash --noprofile --norc -eo pipefail` on that file from `cwd`, with
/// the lane's environment, `MODULE=credit_model` and `env` over it, as the leader of a session of its
/// own with stdin, stdout and stderr on the null device. The child resets `SIGINT` to its default,
/// since a test run started in the background of a shell without job control inherits it ignored.
/// Once `STUB_PIDS` holds a process id, `cancel` sends the child `SIGINT`, the first signal of the
/// runner's cancellation, and waits for the child's exit, which must be 143, the stop handler's.
///
/// The step's stand-ins for long commands append their id to `STUB_PIDS` as they start and, from a
/// `TERM` trap, to `STUB_PIDS.stopped`. Each id in `STUB_PIDS` must stand in `STUB_PIDS.stopped`
/// too: a command that left by `KILL` alone records nothing there, and the exit and the scan for
/// survivors read the same for both. `cancel` returns the processes that still carry the lane's
/// marker once [`await_untracked`] returns.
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
    lane.owned(&command);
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
    // `shell` is unreaped until `exited` reaps it, so its id still names the step's shell.
    signal(shell.0.id(), libc::SIGINT);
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
    await_untracked(lane, 0);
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
