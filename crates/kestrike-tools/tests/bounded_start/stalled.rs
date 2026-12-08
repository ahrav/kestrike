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
use std::path::PathBuf;

use super::support::Scratch;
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

/// A process that claimed the wrapper's token opens the holders' FIFO, sets the alarm, writes the
/// holders' byte as its last step ahead of the role's call, and makes that call; every other
/// process returns at once. `queued` is the count of bytes that the socket holds for the `splice`
/// call, against its low-water mark of two: one byte moves into the pipe and the call waits for
/// the second, and with none the call waits for the first.
fn stalled(queued: Option<usize>) {
    let Some(place) = started_by_shell(PLACE) else {
        return;
    };
    let mut holders = OpenOptions::new()
        .write(true)
        .open(place.join(HOLDERS))
        .expect(NO_FIFO);
    // SAFETY: `signal` takes the signal and the default action by value.
    let reset = unsafe { libc::signal(libc::SIGALRM, libc::SIG_DFL) };
    assert_ne!(reset, libc::SIG_ERR, "{}", io::Error::last_os_error());
    // SAFETY: `alarm` takes its seconds by value.
    unsafe { libc::alarm(ALARM) };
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
