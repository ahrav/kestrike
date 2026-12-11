//! The library's test executable limits descriptor inheritance and ends the children that
//! survive one of its processes, with the process groups those children lead.
//!
//! [`arrange`] runs before `main`:
//!
//! - It sets close-on-exec on each inherited descriptor above 2, so a program this process
//!   starts releases an inherited lock descriptor at `exec`.
//! - It registers fork handlers. A child that this process forks through the C library's `fork`
//!   asks the kernel for SIGKILL at the end of the thread that forked it, and reports its id to
//!   the watcher.
//! - It starts a watcher to clean up reported children when the test process exits. The watcher
//!   sends SIGKILL to each reported child it still holds and to the process group that child
//!   leads. When a stand-in shell leads the group, SIGKILL reaches its descendants that remain
//!   in that group.
//!
//! Marking descriptors close-on-exec requires `CLOSE_RANGE_CLOEXEC` (Linux 5.11). Signaling a
//! process group requires `PIDFD_SIGNAL_PROCESS_GROUP` (Linux 6.9).

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use super::bounded::watch;

/// The id of the process `arrange` ran in.
static OWNER: AtomicI32 = AtomicI32::new(0);
/// The id of the process that last entered `fork`: in a child, its parent at the fork.
static FORKER: AtomicI32 = AtomicI32::new(0);
/// The socket a forked child reports its id on, or -1.
static REPORT: AtomicI32 = AtomicI32::new(-1);
static GROUPS: AtomicBool = AtomicBool::new(false);
static WITHHELD: AtomicBool = AtomicBool::new(false);
static HANDLED: AtomicBool = AtomicBool::new(false);

const LOOK_MS: libc::c_int = 20;
const ANSWER_MS: libc::c_int = 10_000;
const WATCHED: u8 = b'w';
const GROUPED: u8 = b'g';

/// `grouped` is true when the kernel accepts `PIDFD_SIGNAL_PROCESS_GROUP`; otherwise the watcher
/// signals each reported child alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Arranged {
    pub(crate) withheld: bool,
    pub(crate) handled: bool,
    pub(crate) watched: bool,
    pub(crate) grouped: bool,
}

pub(crate) fn arranged() -> Arranged {
    Arranged {
        withheld: WITHHELD.load(Ordering::SeqCst),
        handled: HANDLED.load(Ordering::SeqCst),
        watched: REPORT.load(Ordering::SeqCst) >= 0,
        grouped: GROUPS.load(Ordering::SeqCst),
    }
}

extern "C" fn arrange() {
    // SAFETY: `getpid` takes no operand and reads no memory of the caller.
    let own = unsafe { libc::getpid() };
    OWNER.store(own, Ordering::SeqCst);
    WITHHELD.store(close_range(3, libc::c_uint::MAX, true), Ordering::SeqCst);
    if let Some((report, answer)) = watched(own) {
        REPORT.store(report, Ordering::SeqCst);
        GROUPS.store(answer == GROUPED, Ordering::SeqCst);
    }
    // SAFETY: both handlers call async-signal-safe functions alone and read and write atomics;
    // they stay registered for the life of the process.
    let registered = unsafe { libc::pthread_atfork(Some(entering), None, Some(forked)) };
    HANDLED.store(registered == 0, Ordering::SeqCst);
}

// SAFETY: the C library calls each function of `.init_array` once, on the main thread, before
// `main`. `arrange` ignores the arguments the C library passes.
#[used]
#[unsafe(link_section = ".init_array")]
static ARRANGE: extern "C" fn() = arrange;

fn close_range(first: libc::c_uint, last: libc::c_uint, on_exec: bool) -> bool {
    let flags = if on_exec {
        libc::CLOSE_RANGE_CLOEXEC
    } else {
        0
    };
    // SAFETY: `close_range` takes three integers and reads no memory of the caller.
    unsafe { libc::syscall(libc::SYS_close_range, first, last, flags) == 0 }
}

fn raised(descriptor: OwnedFd) -> io::Result<OwnedFd> {
    if descriptor.as_raw_fd() > 2 {
        return Ok(descriptor);
    }
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` takes a descriptor and an integer minimum and reads
    // no memory of the caller.
    let copy = unsafe { libc::fcntl(descriptor.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned a descriptor that this value alone owns.
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

fn pair() -> io::Result<[OwnedFd; 2]> {
    let mut ends = [-1; 2];
    let kind = libc::SOCK_STREAM | libc::SOCK_CLOEXEC;
    // SAFETY: `socketpair` writes two descriptors into `ends`, which holds two.
    if unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, ends.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned two descriptors that these values alone own.
    let [reports, report] = ends.map(|end| unsafe { OwnedFd::from_raw_fd(end) });
    Ok([raised(reports)?, raised(report)?])
}

fn watched(own: libc::pid_t) -> Option<(RawFd, u8)> {
    let [reports, report] = pair().ok()?;
    // SAFETY: `fork` takes no operand. The child runs `between`, which ends in `_exit`.
    match unsafe { libc::fork() } {
        -1 => None,
        0 => {
            drop(report);
            between(own, reports)
        }
        between => {
            drop(reports);
            let answer = answered(&report);
            if answer.is_none() {
                // SAFETY: `kill` takes two integers. `between` is this process's unreaped child.
                unsafe { libc::kill(between, libc::SIGKILL) };
            }
            reaped(between);
            answer.map(|answer| (report.into_raw_fd(), answer))
        }
    }
}

fn between(own: libc::pid_t, reports: OwnedFd) -> ! {
    let parent = watch(own).and_then(raised);
    // SAFETY: `getppid`, `fork` and `_exit` take integers or nothing and read no memory of the
    // caller.
    unsafe {
        let Ok(parent) = parent else { libc::_exit(1) };
        if libc::getppid() != own {
            libc::_exit(1);
        }
        match libc::fork() {
            0 => watcher(&reports, &parent),
            -1 => libc::_exit(1),
            _ => libc::_exit(0),
        }
    }
}

fn reaped(child: libc::pid_t) {
    let mut status = 0;
    // SAFETY: `waitpid` writes the status into `status`, which outlives the call.
    while unsafe { libc::waitpid(child, &raw mut status, 0) } == -1
        && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
    {}
}

fn answered(report: &OwnedFd) -> Option<u8> {
    let mut answer = [0_u8; 1];
    let mut look = libc::pollfd {
        fd: report.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: `poll` reads and writes the one entry `look`, and `recv` writes at most one
        // byte into `answer`, which holds one.
        let got = unsafe {
            match libc::poll(&raw mut look, 1, ANSWER_MS) {
                1 => libc::recv(report.as_raw_fd(), answer.as_mut_ptr().cast(), 1, 0),
                0 => return None,
                _ => -1,
            }
        };
        if got != -1 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return (got == 1).then_some(answer[0]);
        }
    }
}

extern "C" fn entering() {
    // SAFETY: `getpid` takes no operand and reads no memory of the caller.
    FORKER.store(unsafe { libc::getpid() }, Ordering::SeqCst);
}

extern "C" fn forked() {
    let owner = OWNER.load(Ordering::SeqCst);
    // The `FORKER` check restricts parent-death signal setup to children forked by `owner`.
    if FORKER.load(Ordering::SeqCst) != owner {
        return;
    }
    // `prctl` reads its four variadic operands as `unsigned long` values.
    let death = libc::c_ulong::from(libc::SIGKILL.unsigned_abs());
    let unused: libc::c_ulong = 0;
    let report = REPORT.load(Ordering::SeqCst);
    // SAFETY: `prctl`, `getpid`, `getppid`, `kill` and `send` are async-signal-safe. `send` reads
    // the bytes of `own`, which outlives the call.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused);
        let own = libc::getpid();
        // The PID check covers the race in which `owner` exits before the child requests its
        // parent-death signal.
        if libc::getppid() != owner {
            libc::kill(own, libc::SIGKILL);
        }
        if report >= 0 {
            let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
            libc::send(
                report,
                (&raw const own).cast(),
                size_of::<libc::pid_t>(),
                flags,
            );
        }
    }
}

struct Held {
    pin: OwnedFd,
    ended: bool,
}

fn watcher(reports: &OwnedFd, parent: &OwnedFd) -> ! {
    let alone = secluded([reports.as_raw_fd(), parent.as_raw_fd()]);
    let refused = |error: io::Error| error.raw_os_error() == Some(libc::EINVAL);
    let answer = match signalled(parent, 0, true).is_err_and(refused) {
        true => WATCHED,
        false => GROUPED,
    };
    let flags = libc::MSG_NOSIGNAL;
    // SAFETY: `send` reads the one byte of `answer`, which outlives the call, and `_exit` takes
    // an integer.
    unsafe {
        if !alone || libc::send(reports.as_raw_fd(), (&raw const answer).cast(), 1, flags) != 1 {
            libc::_exit(1);
        }
        if let Some(left) = followed(reports, parent) {
            end(&left);
        }
        libc::_exit(0)
    }
}

/// The watcher closes descriptors outside `kept` to release its references to test-run locks and
/// pipes.
fn secluded(kept: [RawFd; 2]) -> bool {
    // SAFETY: `setsid` takes no operand; `chdir` and `open` read a C string literal; `dup2` and
    // `close` take integers. `getrlimit` writes into `limit` and `setrlimit` reads it.
    unsafe {
        libc::setsid();
        libc::chdir(c"/".as_ptr());
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        for stream in 0..3 {
            if null < 0 || libc::dup2(null, stream) < 0 {
                libc::close(stream);
            }
        }
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) == 0 {
            limit.rlim_cur = limit.rlim_max;
            libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit);
        }
    }
    let [Ok(low), Ok(high)] = kept.map(libc::c_uint::try_from) else {
        return false;
    };
    let (low, high) = (low.min(high), low.max(high));
    let between = low.checked_add(1).zip(high.checked_sub(1));
    let above = high.checked_add(1);
    (low <= 3 || close_range(3, low - 1, false))
        && between.is_none_or(|(first, last)| first > last || close_range(first, last, false))
        && above.is_none_or(|first| close_range(first, libc::c_uint::MAX, false))
}

fn followed(reports: &OwnedFd, parent: &OwnedFd) -> Option<Vec<Held>> {
    let look = |descriptor| libc::pollfd {
        fd: descriptor,
        events: libc::POLLIN,
        revents: 0,
    };
    let (mut held, mut partial, mut open) = (Vec::<Held>::new(), Vec::new(), true);
    loop {
        let reports_or_none = if open { reports.as_raw_fd() } else { -1 };
        let mut looks = vec![look(parent.as_raw_fd()), look(reports_or_none)];
        let living = |child: &Held| {
            look(if child.ended {
                -1
            } else {
                child.pin.as_raw_fd()
            })
        };
        looks.extend(held.iter().map(living));
        let pause = if held.iter().any(|child| child.ended) {
            LOOK_MS
        } else {
            -1
        };
        let count = libc::nfds_t::try_from(looks.len()).ok()?;
        // SAFETY: `poll` reads and writes the `count` entries of `looks`.
        if unsafe { libc::poll(looks.as_mut_ptr(), count, pause) } < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        for (child, look) in held.iter_mut().zip(&looks[2..]) {
            child.ended |= look.revents & libc::POLLIN != 0;
        }
        let over = looks[0].revents & libc::POLLIN != 0;
        if over || looks[1].revents != 0 {
            open = received(reports, &mut partial, &mut held);
        }
        held.retain(|child| !child.ended || group_stands(&child.pin));
        if over {
            return Some(held);
        }
    }
}

fn received(reports: &OwnedFd, partial: &mut Vec<u8>, held: &mut Vec<Held>) -> bool {
    let mut bytes = [0_u8; 4096];
    let open = loop {
        let flags = libc::MSG_DONTWAIT;
        // SAFETY: `recv` writes at most `bytes.len()` bytes into `bytes`.
        let got = unsafe {
            libc::recv(
                reports.as_raw_fd(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
                flags,
            )
        };
        match usize::try_from(got) {
            Ok(0) => break false,
            Ok(count) => partial.extend_from_slice(&bytes[..count]),
            Err(_) => match io::Error::last_os_error().kind() {
                io::ErrorKind::Interrupted => {}
                io::ErrorKind::WouldBlock => break true,
                _ => break false,
            },
        }
    };
    let (ids, _) = partial.as_chunks::<{ size_of::<libc::pid_t>() }>();
    for id in ids.iter().copied().map(libc::pid_t::from_ne_bytes) {
        if let (true, Ok(pin)) = (id > 1, watch(id)) {
            let ended = false;
            held.push(Held { pin, ended });
        }
    }
    let whole = size_of_val(ids);
    partial.drain(..whole);
    open
}

/// With `group`, `signalled` signals the process group that the process of `pin` leads
/// (`PIDFD_SIGNAL_PROCESS_GROUP`). The kernel resolves the group through `pin`, so the signal
/// targets only the original group even if another group later reuses its ID.
fn signalled(pin: &OwnedFd, signal: libc::c_int, group: bool) -> io::Result<()> {
    let flags = if group {
        libc::PIDFD_SIGNAL_PROCESS_GROUP
    } else {
        0
    };
    let none = std::ptr::null::<libc::siginfo_t>();
    // SAFETY: `pidfd_send_signal` with a null `siginfo_t` takes integers and reads no memory of
    // the caller.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pin.as_raw_fd(),
            signal,
            none,
            flags,
        )
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn group_stands(pin: &OwnedFd) -> bool {
    match signalled(pin, 0, true) {
        Ok(()) => true,
        Err(error) => error.raw_os_error() == Some(libc::EPERM),
    }
}

fn end(left: &[Held]) {
    for child in left {
        let _an_ended_child_takes_none = signalled(&child.pin, libc::SIGKILL, false);
        let _a_child_may_lead_no_group = signalled(&child.pin, libc::SIGKILL, true);
    }
}

#[cfg(test)]
#[path = "watcher_tests.rs"]
mod tests;
