//! A stand-in that the test executable plays behind a shell wrapper: it writes the holders' byte and
//! then sits in one system call until a signal ends it. In the `splice` role the call holds the lock
//! on the standard-output pipe while it contains a byte, so a read of that pipe waits inside the
//! kernel until the stand-in exits. In the `hold` role the call holds the same lock and moves no
//! byte, so the last close of the pipe's read end waits. In the `pause` role, the stand-in waits in
//! `pause` and leaves the pipe lock available to readers.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::support::{PATIENCE, Scratch};
use crate::restart::{role_needs_its_token, shell_token, shell_word, started_by_shell};

const PLACE: &str = "BOUNDED_START_STALL";

/// The name of the holders' FIFO in the stand-in's scratch directory, which the case makes and
/// opens for reading ahead of the start.
pub(super) const HOLDERS: &str = "holders";

/// SIGALRM terminates a surviving stand-in `ALARM` seconds after it arms the timer.
pub(super) const ALARM: u32 = 60;

const ROLES: [&str; 3] = ["splice", "hold", "pause"];

const NO_FIFO: &str = "the case made the holders' FIFO";

fn case(role: &str) -> String {
    let name = format!("a_stand_in_sits_in_{role}_until_a_signal_ends_it");
    crate::case_id(module_path!(), &name)
}

/// `stand_in` writes the wrapper of `role`, one of [`ROLES`], into `scratch`: it names `scratch`
/// in [`PLACE`], leaves the shell's token there and replaces the shell with the test executable's
/// case of that role.
pub(super) fn stand_in(scratch: &Scratch, role: &str) -> PathBuf {
    assert!(ROLES.contains(&role), "{role} is a role");
    let body = format!(
        "{PLACE}={}\nexport {PLACE}\n{}exec {} --exact {} --nocapture --test-threads 1\n",
        shell_word(scratch.path()),
        shell_token(PLACE),
        shell_word(&std::env::current_exe().expect("the test executable")),
        case(role)
    );
    scratch.stand_in(role, &body)
}

/// A process that claimed the wrapper's token sets SIGALRM's action to its default, unblocks
/// SIGALRM and sets the alarm ahead of its open of the holders' FIFO, and writes the holders' byte
/// as its last step before the role's call; every other
/// process returns at once. `queued` is the count of bytes that the socket holds for the `splice`
/// call, against its low-water mark of two: one byte moves into the pipe and the call waits for
/// the second, and with none the call waits for the first.
fn stalled(queued: Option<usize>) {
    let Some(place) = started_by_shell(PLACE) else {
        return;
    };
    // SAFETY: `signal` takes the signal and the default action by value.
    let reset = unsafe { libc::signal(libc::SIGALRM, libc::SIG_DFL) };
    assert_ne!(reset, libc::SIG_ERR, "{}", io::Error::last_os_error());
    // SAFETY: all-zero bytes are a valid `sigset_t`, which `sigemptyset` initializes and
    // `sigaddset` extends; `pthread_sigmask` reads the set and stores no old mask through null.
    let unblocked = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGALRM);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut())
    };
    assert_eq!(unblocked, 0, "{}", io::Error::from_raw_os_error(unblocked));
    // SAFETY: `alarm` takes its seconds by value.
    unsafe { libc::alarm(ALARM) };
    let mut holders = OpenOptions::new()
        .write(true)
        .open(place.join(HOLDERS))
        .expect(NO_FIFO);
    let Some(queued) = queued else {
        holders
            .write_all(b"x")
            .expect("the holders' byte is written");
        // SAFETY: `pause` takes no argument.
        unsafe { libc::pause() };
        panic!("pause returned");
    };
    let (source, mut sink) = UnixStream::pair().expect("the socket pair is made");
    let low: libc::c_int = 2;
    let size = libc::socklen_t::try_from(size_of::<libc::c_int>()).expect("a size fits");
    // SAFETY: `setsockopt` reads `size` bytes at the address of `low`, which outlives the call.
    let set = unsafe {
        let value = (&raw const low).cast();
        libc::setsockopt(
            source.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVLOWAT,
            value,
            size,
        )
    };
    assert_eq!(set, 0, "{}", io::Error::last_os_error());
    sink.write_all(&b"x"[..queued])
        .expect("the socket's byte is written");
    holders
        .write_all(b"x")
        .expect("the holders' byte is written");
    let null = std::ptr::null_mut();
    // SAFETY: `splice` takes both descriptors, the length and the flags by value, and reads a
    // null offset as the descriptor's own position.
    let moved = unsafe { libc::splice(source.as_raw_fd(), null, 1, null, 65536, 0) };
    panic!("splice returned {moved}: {}", io::Error::last_os_error());
}

#[test]
fn a_stand_in_sits_in_splice_until_a_signal_ends_it() {
    stalled(Some(1));
}

#[test]
fn a_stand_in_sits_in_hold_until_a_signal_ends_it() {
    stalled(Some(0));
}

#[test]
fn a_stand_in_sits_in_pause_until_a_signal_ends_it() {
    stalled(None);
}

#[test]
fn only_a_claimed_wrapper_start_plays_a_stand_in() {
    for role in ROLES {
        role_needs_its_token(&case(role), &[PLACE], PLACE, NO_FIFO);
    }
}

/// The test requires the stand-in to exit on `SIGALRM`. The case kills a stand-in that outlives
/// the alarm by [`PATIENCE`] while it holds that child unreaped, and then fails.
#[test]
fn a_stand_in_started_with_sigalrm_blocked_ends_at_its_own_alarm() {
    let scratch = Scratch::new();
    let (mut holders, _) = scratch.holders(HOLDERS);
    let mut command = Command::new(stand_in(&scratch, "pause"));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the hook runs in the forked child before `exec`. It zeroes a local signal set,
    // captures `errno` on failure, and calls `sigemptyset`, `sigaddset` and `sigprocmask`, which
    // are async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGALRM);
            match libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        });
    }
    let alarm = Duration::from_secs(ALARM.into());
    let begun = Instant::now();
    let mut child = command.spawn().expect("the stand-in starts");
    let started = holders.started();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the stand-in is polled") {
            break Some(status);
        }
        if begun.elapsed() >= alarm + PATIENCE {
            child.kill().expect("the stand-in is killed");
            child.wait().expect("the stand-in is reaped");
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(started, "the stand-in runs");
    let status = status.expect("the stand-in ends at its alarm");
    assert_eq!(status.signal(), Some(libc::SIGALRM), "{status:?}");
}
