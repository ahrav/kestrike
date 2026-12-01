//! The spawn guard of the fixture module: a child a test starts through
//! [`status_quiet`] or [`output_quiet`] starts only once no fixture and no
//! lock-holding test lives, and none begins until the child has executed, so
//! the child shares no lock file that one of them has open.

use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::fixture::{Live, output_quiet, status_quiet};

/// How long a test holds its state before it reads what the other thread
/// did. A child started at once makes its directory, and a membership let in
/// at once begins, well inside this time; one held off does neither, however
/// long it is.
const HELD: Duration = Duration::from_millis(200);

/// While a membership lives, the child of a [`status_quiet`] call on another
/// thread has not run. Once the membership ends the call returns, and the
/// child has run to its end.
#[test]
fn a_child_of_status_quiet_starts_only_after_the_last_membership_ends() {
    let scratch = crate::scratch::own_dir(&std::env::temp_dir(), "status-quiet", 0o700);
    let made = scratch.join("made");
    let live = Live::enter();
    let (calling, called) = mpsc::channel();
    let spawner = thread::spawn({
        let made = made.clone();
        move || {
            calling.send(()).unwrap();
            status_quiet(Command::new("mkdir").arg(made))
        }
    });
    called.recv().unwrap();
    thread::sleep(HELD);
    let early = made.exists();
    drop(live);
    let status = spawner.join().unwrap().unwrap();
    let late = made.exists();
    fs::remove_dir_all(&scratch).unwrap();
    assert!(!early, "the child ran while a membership lived");
    assert!(late, "the child did not run once none lived: {status}");
}

/// How long a test waits for a membership that a helper whose guard ends at
/// the child's exec lets in at once. Such a helper never uses the time up;
/// one that keeps the guard while the child runs lets none in, however long
/// it is.
const LET_IN: Duration = Duration::from_secs(10);

/// Calls `spawn` on a thread of its own with a command whose child stops at a
/// `pre_exec` hook, after its fork and before its exec, and once let go
/// executes `cat` on a pipe the test holds, so it runs until the test closes
/// that pipe. Returns whether a [`Live::enter`] on another thread came back
/// while the child stood at the hook, and whether it came back by the time
/// [`LET_IN`] had passed with the child still running.
///
/// `Command::spawn` returns only when the child has executed, so a helper
/// that holds the spawn guard across it holds the guard for as long as the
/// child stands at the hook, and one that ends the guard there lets the
/// membership in while the child runs.
fn membership_around_a_child_held_before_its_exec(
    spawn: fn(&mut Command) -> io::Result<()>,
) -> (bool, bool) {
    let (mut reached, standing) = io::pipe().unwrap();
    let (gate, mut release) = io::pipe().unwrap();
    let mut command = Command::new("cat");
    let (standing_fd, gate_fd) = (standing.as_raw_fd(), gate.as_raw_fd());
    // SAFETY: the hook runs in the forked child ahead of its exec and calls
    // only `write`, `read` and `dup2`, which are async-signal-safe, on one
    // byte of its own stack and on descriptors the child inherited.
    unsafe {
        command.pre_exec(move || {
            let mut byte = [0_u8];
            if libc::write(standing_fd, byte.as_ptr().cast(), 1) != 1
                || libc::read(gate_fd, byte.as_mut_ptr().cast(), 1) != 1
                || libc::dup2(gate_fd, libc::STDIN_FILENO) != libc::STDIN_FILENO
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    // The spawning thread keeps the two pipe ends the hook names open until
    // the call returns and closes them then, so a call that returns with no
    // child ends the read below.
    let spawner = thread::spawn(move || {
        let spawned = spawn(&mut command);
        drop((standing, gate));
        spawned
    });
    reached.read_exact(&mut [0]).unwrap();
    let (entering, entered) = mpsc::channel();
    let member = thread::spawn(move || {
        let live = Live::enter();
        // The test has stopped listening where the membership began late.
        let _ = entering.send(());
        drop(live);
    });
    let early = entered.recv_timeout(HELD).is_ok();
    release.write_all(&[0]).unwrap();
    let late = early || entered.recv_timeout(LET_IN).is_ok();
    // The child's `cat` reads the gate to its end, which is here.
    drop(release);
    spawner.join().unwrap().unwrap();
    if late {
        member.join().unwrap();
    }
    (early, late)
}

/// While the child of a [`status_quiet`] call has yet to execute, no
/// membership begins: the helper holds the spawn guard through the spawn.
/// Once the child has executed one begins while the child still runs: the
/// guard ends there and not at the child's end.
#[test]
fn no_membership_begins_until_a_child_of_status_quiet_has_executed() {
    let (early, late) =
        membership_around_a_child_held_before_its_exec(|command| status_quiet(command).map(drop));
    assert!(
        !early,
        "a membership began while the child had yet to execute"
    );
    assert!(late, "no membership began while the child ran");
}

/// The same for [`output_quiet`].
#[test]
fn no_membership_begins_until_a_child_of_output_quiet_has_executed() {
    let (early, late) =
        membership_around_a_child_held_before_its_exec(|command| output_quiet(command).map(drop));
    assert!(
        !early,
        "a membership began while the child had yet to execute"
    );
    assert!(late, "no membership began while the child ran");
}
