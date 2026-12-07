//! The cases stop a lane of `scripts/rust-lane.sh` at the exit of the `wait4` that reaped the timer
//! of its command's deadline, and check the stop handler's effects: the lane exits with status
//! 143, its command got the handler's `SIGTERM`, and no process of the lane remains.
//!
//! Each case builds a [`Lane`] and starts its commands from [`Lane::command`], each as a [`Step`]
//! in a process group of its own with the null device as its standard streams. The helper in
//! [`trace`] traces the lane's shell, so the case itself waits for the step and reads its exit.
//! The [`Lane`] stands until the case's last assertion: its drop ends each process that still
//! carries the case's marker.
//!
//! A kernel that refuses the trace of the shell leaves a case unjudged: the case prints the
//! refusal and returns.

#![cfg(all(target_os = "linux", target_env = "gnu"))]

mod trace;

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

use crate::pre_push_checks::push::{signal, top};
use crate::process_support::marker;
use crate::restart::executable;
use crate::rust_lane::{Lane, scanned};
use crate::rust_lane_workflows::workflow::{HARDWARE_WORKFLOW, WORKFLOW, lane_commands, read};

use trace::{HANG, Step, Stop, stop_as_the_shell_s_wait_takes_the_timer_s_exit, tracer};

/// The recorder's `sleep` is a child of the recorder, so the shell that starts the recorder keeps
/// exactly one `sleep` child of its own.
const RECORDER: &str =
    "#!/usr/bin/env bash\nprintf '%s\\n' \"$$\" > \"$STUB_PIDS\"\nsleep 600 &\nwait\n";

/// A stand-in shell: it starts a `sleep` and the program its first argument names, and waits for
/// both, as a lane's shell waits for its timer and its command.
const WAITING: &str = "sleep 600 &\n\"$1\" &\nwait";

/// `reaped` runs the helper on `step` and returns the command's id once the shell has its
/// `SIGTERM` at the reap of the timer. Where the kernel refused the trace, `reaped` prints the
/// refusal and returns `None`.
///
/// # Panics
///
/// `reaped` panics with the helper's error.
fn reaped(
    lane: &Lane,
    step: &mut Step,
    stop: impl FnOnce(libc::pid_t) -> Result<(), String>,
) -> Option<libc::pid_t> {
    match stop_as_the_shell_s_wait_takes_the_timer_s_exit(lane, step, stop) {
        Ok(Stop::AtTheReap(command)) => Some(command),
        Ok(Stop::Refused(refusal)) => {
            println!("skipped: this host's kernel refuses a trace of the lane's shell: {refusal}");
            None
        }
        Err(failure) => panic!("{failure}"),
    }
}

/// `sent` sends `number` to `pid`, a process the case holds unreaped or a child of a shell the
/// case holds stopped, so the id names that process alone.
fn sent(pid: libc::pid_t, number: libc::c_int) {
    signal(
        u32::try_from(pid).expect("a process id is positive"),
        number,
    );
}

/// `handled` lists the ids of the commands that recorded the `SIGTERM` they handled, and is empty
/// where no command recorded one.
fn handled(lane: &Lane) -> Vec<String> {
    let path = lane.path("pids.stopped");
    let bytes = match marker(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("{}: {error}", path.display()),
    };
    String::from_utf8_lossy(&bytes)
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// `left` scans for the processes of `lane`'s marker until a scan finds none or [`HANG`] has
/// passed, and returns one further scan. A process that took `SIGTERM` or `SIGKILL` can show in
/// `/proc` after the shell that sent it has exited, for as long as the host takes to run it once.
fn left(lane: &Lane) -> Vec<libc::pid_t> {
    let scan = || scanned(lane.marker()).expect("/proc lists");
    let limit = Instant::now() + HANG;
    while !scan().is_empty() && Instant::now() < limit {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    scan()
}

/// A `SIGTERM` to a lane's process group reaches the shell and the timer of the command the shell
/// waits for, and the timer can exit before the shell's handler runs. A handler that then waited
/// for the timer would wait for an exit the kernel has already given the shell, which is a wait
/// for the command the handler has yet to stop. The lane ends at 143 with the interrupted exit
/// record, its command got the handler's `SIGTERM`, and the scan finds no process of the lane.
#[test]
fn a_stop_that_reaches_the_shell_as_its_wait_takes_the_timer_s_exit_ends_the_lane() {
    let lane = Lane::new();
    let script = Path::new("scripts/rust-lane.sh");
    let mut step = Step::started(lane.lane(top(), script, &["miri"]));
    let to_the_timer = |timer| {
        sent(timer, libc::SIGTERM);
        Ok(())
    };
    let Some(command) = reaped(&lane, &mut step, to_the_timer) else {
        return;
    };
    let status = step.ended_within(HANG).expect("the lane did not stop");
    assert_eq!(status.code(), Some(143), "{status}");
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    assert!(
        handled(&lane).contains(&command.to_string()),
        "the stop handler sent the command no TERM"
    );
    assert_eq!(left(&lane), [], "a process of the stopped lane remains");
}

/// The workflow runs a lane under `timeout --kill-after`. At the step's limit `timeout` sends a
/// `SIGTERM` to the lane's shell and to its own process group, which holds the shell and the timer;
/// the command leads its own session. If the shell is still running when the grace period ends,
/// `timeout` sends the same processes a `SIGKILL`. Only the shell's handler stops the command. If
/// `SIGKILL` reaches the shell before the handler signals the command, the command outlives the
/// step. The test triggers `timeout`'s deadline handler by sending `SIGALRM` to the workflow's
/// `miri` step. Once `timeout` has exited, the scan finds no process of the step, the command got
/// the handler's `SIGTERM`, `evidence/exit.txt` contains `143\n`, and `timeout` exits with 124,
/// its status for a limit that needed no `SIGKILL`.
#[test]
fn a_step_s_limit_that_reaches_the_shell_as_its_wait_takes_the_timer_s_exit_leaves_no_command_behind_the_step()
 {
    let lane = Lane::new();
    let script = lane.path("step.sh");
    let commands = lane_commands(&(read(WORKFLOW) + &read(HARDWARE_WORKFLOW)));
    File::create_new(&script)
        .and_then(|mut file| writeln!(file, "{}", commands.get("miri")))
        .unwrap_or_else(|error| panic!("{}: {error}", script.display()));
    let mut shell = lane.command("bash");
    shell
        .args(["--noprofile", "--norc", "-eo", "pipefail"])
        .arg(&script)
        .current_dir(top());
    let mut step = Step::started(shell);
    let limited = step.id();
    let at_the_limit = |_| {
        sent(limited, libc::SIGALRM);
        Ok(())
    };
    let Some(command) = reaped(&lane, &mut step, at_the_limit) else {
        return;
    };
    let status = step.ended_within(HANG).expect("the step did not end");
    assert_eq!(left(&lane), [], "a process of the step outlived it");
    assert!(
        handled(&lane).contains(&command.to_string()),
        "the stop handler sent the command no TERM"
    );
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    assert_eq!(status.code(), Some(124), "{status}");
}

/// The stand-in command records its own PID in `pids`. The stand-in shell waits for both a command
/// and a timer, matching the lane shell's wait, so step ownership is the distinguishing condition.
/// The cases that seize a lane's shell provide a positive control for the `/proc` tracer check.
#[test]
fn a_shell_that_is_not_the_step_s_gets_no_trace_and_no_signal_of_the_stop_at_the_reap() {
    let lane = Lane::new();
    let recorder = lane.path("recorder");
    executable(&recorder, RECORDER);
    let mut shell = lane.command("bash");
    shell.args(["-c", WAITING, "bash"]).arg(&recorder);
    let mut stand_in = Step::started(shell);
    let mut sleeper = lane.command("sleep");
    sleeper.arg("600");
    let mut step = Step::started(sleeper);
    let went_on = |timer| {
        Err(format!(
            "the helper went on to its stop of the timer {timer} of a shell that is not the step's"
        ))
    };
    let refusal = match stop_as_the_shell_s_wait_takes_the_timer_s_exit(&lane, &mut step, went_on) {
        Err(refusal) => refusal,
        Ok(stop) => panic!("the helper came to {stop:?} for a shell that is not the step's"),
    };
    let command = lane.read("pids");
    assert_eq!(
        refusal,
        format!(
            "the shell {} of the command {} is neither the step {} nor its child",
            stand_in.id(),
            command.trim_end(),
            step.id()
        )
    );
    assert_eq!(stand_in.poll(), None, "the stand-in shell ended");
    assert_eq!(tracer(stand_in.id()), Ok(0), "the stand-in shell is traced");
}
