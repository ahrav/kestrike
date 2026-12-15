//! `verification/reach/measure.sh` uses `reach-measure hold [--group] STOP STATUS COMMAND
//! [ARGUMENT ...]` to supervise one invocation of `COMMAND`. The tool holds its child by a
//! process descriptor from the child's start to its reap. `STOP` and `STATUS` are descriptor
//! numbers of pipe ends whose other ends the script holds.
//!
//! Closing the script's end of `STOP`, writing a byte to that end, or sending SIGHUP, SIGINT or
//! SIGTERM to the tool requests a stop. The tool answers the first request with one signal to the
//! child, or with `--group` to the process group the child leads. After reaping the child, the
//! tool writes the child's status and a line feed to `STATUS`, waits for the close of `STOP`, and
//! exits with that status.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

use crate::process::{self, Environment, INTERRUPT};

pub const HOLD_USAGE: &str =
    "usage: reach-measure hold [--group] STOP STATUS COMMAND [ARGUMENT ...]";

/// The tool reports `UNREAD` when it cannot read the child's termination status.
const UNREAD: u8 = 125;

/// The tool sends the child the first signal of `STOPS` that it did not inherit as ignored.
const STOPS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGHUP, libc::SIGINT];

/// The caller passes the arguments behind `hold` and uses the return value as the exit code.
pub fn hold(args: &[OsString]) -> u8 {
    let (group, rest) = match args.split_first() {
        Some((first, rest)) if first == "--group" => (true, rest),
        _ => (false, args),
    };
    let [stop, status, program, arguments @ ..] = rest else {
        say(HOLD_USAGE);
        return 2;
    };
    let (Some(stop), Some(status)) = (number(stop), number(status)) else {
        say(HOLD_USAGE);
        return 2;
    };
    if stop == status {
        say(HOLD_USAGE);
        return 2;
    }
    let ends = end(stop, libc::O_RDONLY).and_then(|()| end(status, libc::O_WRONLY));
    if let Err(reason) = ends {
        say(&format!("reach-measure: {reason}"));
        return 2;
    }
    let code = held(group, stop, program, arguments);
    reported(status, code);
    let _ = blocked().and_then(|open| awaited(&[stop], &open));
    code
}

/// `number` reads a descriptor number of 3 or more, written as decimal digits with no leading
/// zero. Descriptors 0, 1 and 2 stay the child's streams.
fn number(text: &OsString) -> Option<RawFd> {
    let text = text.to_str()?;
    let digits = !text.starts_with('0') && text.bytes().all(|byte| byte.is_ascii_digit());
    let number = text.parse::<RawFd>().ok().filter(|_| digits)?;
    (number >= 3).then_some(number)
}

/// Close-on-exec keeps `STOP` and `STATUS` out of the child.
fn end(number: RawFd, access: libc::c_int) -> Result<(), String> {
    let side = if access == libc::O_RDONLY {
        "read"
    } else {
        "write"
    };
    let refused = |what: &str| format!("descriptor {number} {what}");
    // SAFETY: `F_GETFL` takes the descriptor number by value and reads its status flags.
    let flags = unsafe { libc::fcntl(number, libc::F_GETFL) };
    if flags == -1 {
        let error = io::Error::last_os_error();
        return Err(refused(&format!("is not open: {error}")));
    }
    let mut status = std::mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `fstat` writes one `stat` into `status`, which outlives the call.
    if unsafe { libc::fstat(number, status.as_mut_ptr()) } != 0 {
        let error = io::Error::last_os_error();
        return Err(refused(&format!("cannot be read: {error}")));
    }
    // SAFETY: `fstat` returned 0 and filled `status`.
    let mode = unsafe { status.assume_init() }.st_mode;
    if mode & libc::S_IFMT != libc::S_IFIFO || flags & libc::O_ACCMODE != access {
        return Err(refused(&format!("is no {side} end of a pipe")));
    }
    // SAFETY: `F_SETFD` takes the descriptor number and the flag by value.
    if unsafe { libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
        let error = io::Error::last_os_error();
        return Err(refused(&format!("takes no close-on-exec flag: {error}")));
    }
    Ok(())
}

fn held(group: bool, stop: RawFd, program: &OsString, arguments: &[OsString]) -> u8 {
    let name = program.to_string_lossy();
    let signal = match chosen() {
        Ok(signal) => signal,
        Err(error) => return refused(&name, &format!("the dispositions cannot be read: {error}")),
    };
    if let Err(error) = process::install_handlers() {
        return refused(&name, &format!("the handlers were not installed: {error}"));
    }
    if let Err(sentence) = process::refuse_ignored_sigchld() {
        return refused(&name, &sentence);
    }
    let open = match blocked() {
        Ok(open) => open,
        Err(error) => return refused(&name, &format!("the signals stay unblocked: {error}")),
    };
    let now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    match ready(&[stop], &open, Some(&now)) {
        Ok(events) if events.iter().any(|&event| event != 0) => {
            return by_signal(INTERRUPT.recorded().unwrap_or(signal));
        }
        Ok(_) => {}
        Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
        Err(error) => return refused(&name, &format!("the stop end cannot be read: {error}")),
    }
    if let Some(recorded) = INTERRUPT.recorded() {
        return by_signal(recorded);
    }
    let mut command = Command::new(program);
    command.args(arguments);
    if group {
        command.process_group(0);
    }
    let handled = process::handled_set();
    // SAFETY: the hook runs in the forked child before `exec` and calls `child_defaults` alone,
    // which must use only async-signal-safe operations. The closure owns `handled`, initialized
    // before the fork.
    unsafe {
        command.pre_exec(move || process::child_defaults(&handled));
    }
    let started =
        process::exec_last(&mut command, Environment::Inherited).and_then(|()| command.spawn());
    let child = match started {
        Ok(child) => child,
        Err(error) => {
            say(&format!("reach-measure: {name} is not started: {error}"));
            return if error.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            };
        }
    };
    stopped(child, group, signal, stop, &open, &name)
}

/// `stopped` waits for the end of `child`, sends `signal` at the first stop request, and reaps
/// the child.
fn stopped(
    mut child: Child,
    group: bool,
    signal: libc::c_int,
    stop: RawFd,
    open: &libc::sigset_t,
    name: &str,
) -> u8 {
    let pid = child.id();
    let descriptor = match process::pidfd(pid) {
        Ok(descriptor) => descriptor,
        Err(error) => {
            say(&format!(
                "reach-measure: {name} ({pid}) cannot be held: {error}; stopping it"
            ));
            if let Err(error) = by_id(pid, group, signal) {
                say(&format!(
                    "reach-measure: the stop of {name} ({pid}) failed: {error}"
                ));
            }
            let _ = child.wait();
            return UNREAD;
        }
    };
    let halt = || {
        let sent = if group {
            by_id(pid, true, signal)
        } else {
            through(&descriptor, signal)
        };
        if let Err(error) = sent {
            say(&format!(
                "reach-measure: the stop of {name} ({pid}) failed: {error}"
            ));
        }
    };
    let ended = ended(&descriptor, stop, open, halt);
    if group {
        let _ = by_id(pid, true, signal);
    }
    let reaped = child.wait();
    match (ended, reaped) {
        (Ok(()), Ok(status)) => code(status),
        (Err(error), _) | (_, Err(error)) => {
            say(&format!(
                "reach-measure: the wait for {name} ({pid}) failed: {error}; its exit is unknown"
            ));
            UNREAD
        }
    }
}

/// `ended` waits for the child's exit and watches `stop` until `stop` first reports an event.
/// Before each wait, `ended` calls `halt` if `halt` is still pending and either `stop` has left
/// the watch set or `INTERRUPT` holds a signal. Before returning a wait error other than
/// `EINTR`, `ended` calls `halt` if still pending.
fn ended(
    descriptor: &OwnedFd,
    stop: RawFd,
    open: &libc::sigset_t,
    halt: impl FnOnce(),
) -> io::Result<()> {
    let mut halt = Some(halt);
    let mut watching = true;
    let ended = loop {
        if (!watching || INTERRUPT.recorded().is_some())
            && let Some(halt) = halt.take()
        {
            halt();
        }
        let ends = [descriptor.as_raw_fd(), stop];
        let watched = if watching { &ends[..] } else { &ends[..1] };
        match ready(watched, open, None) {
            Ok(events) if events.first().is_some_and(|&event| event != 0) => break Ok(()),
            Ok(events) => watching = watching && events.get(1).is_none_or(|&event| event == 0),
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            Err(error) => break Err(error),
        }
    };
    if ended.is_err()
        && let Some(halt) = halt.take()
    {
        halt();
    }
    ended
}

fn chosen() -> io::Result<libc::c_int> {
    for signal in STOPS {
        let mut current = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: With a null new action, `sigaction` writes the current disposition into
        // `current`, storage for one `sigaction` that outlives the call.
        if unsafe { libc::sigaction(signal, std::ptr::null(), current.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `sigaction` returned 0 and filled `current`.
        if unsafe { current.assume_init() }.sa_sigaction != libc::SIG_IGN {
            return Ok(signal);
        }
    }
    Ok(libc::SIGTERM)
}

fn through(descriptor: &OwnedFd, signal: libc::c_int) -> io::Result<()> {
    let (fd, none) = (libc::c_long::from(descriptor.as_raw_fd()), 0);
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and the flags by value and a
    // null `siginfo_t` pointer; `descriptor` stays open across the call.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd,
            libc::c_long::from(signal),
            none,
            none,
        )
    };
    if sent == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn blocked() -> io::Result<libc::sigset_t> {
    let handled = process::handled_set();
    // SAFETY: all-zero bytes are a valid `sigset_t`, which `pthread_sigmask` overwrites.
    let mut open: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: `handled` is an initialized set and `open` a set the call writes; both outlive it.
    let status = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &handled, &mut open) };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    for signal in process::SIGNALS {
        // SAFETY: `open` is an initialized set and `signal` a valid signal number.
        unsafe { libc::sigdelset(&mut open, signal) };
    }
    Ok(open)
}

fn ready(
    ends: &[RawFd],
    open: &libc::sigset_t,
    timeout: Option<&libc::timespec>,
) -> io::Result<Vec<libc::c_short>> {
    let mut polled: Vec<libc::pollfd> = ends
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let count = libc::nfds_t::try_from(polled.len()).expect("two descriptors at most");
    let timeout = timeout.map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: `polled` holds `count` entries, which `ppoll` reads and writes; `timeout` is null or
    // points at a `timespec` the caller holds, and `open` is an initialized set.
    let answered = unsafe { libc::ppoll(polled.as_mut_ptr(), count, timeout, open) };
    if answered < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(polled.iter().map(|entry| entry.revents).collect())
}

fn awaited(ends: &[RawFd], open: &libc::sigset_t) -> io::Result<()> {
    loop {
        match ready(ends, open, None) {
            Ok(events) if events.iter().any(|&event| event != 0) => return Ok(()),
            Ok(_) => {}
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            Err(error) => return Err(error),
        }
    }
}

fn by_id(pid: u32, group: bool, signal: libc::c_int) -> io::Result<()> {
    let id = libc::pid_t::try_from(pid).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let target = if group { -id } else { id };
    // SAFETY: `kill` takes two integers by value and touches no memory of the caller.
    if unsafe { libc::kill(target, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn reported(status: RawFd, code: u8) {
    let line = format!("{code}\n");
    let mut left = line.as_bytes();
    while !left.is_empty() {
        // SAFETY: `write` reads at most `left.len()` bytes of `left`, which outlives the call.
        let wrote = unsafe { libc::write(status, left.as_ptr().cast(), left.len()) };
        match usize::try_from(wrote) {
            Ok(count) if count > 0 => left = left.get(count..).unwrap_or_default(),
            Ok(_) => return,
            Err(_) => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    say(&format!(
                        "reach-measure: the status {code} was not written: {error}"
                    ));
                    return;
                }
            }
        }
    }
}

fn code(status: std::process::ExitStatus) -> u8 {
    let code = process::exit_code(status);
    let code = if code < 0 {
        128_i32.checked_sub(code)
    } else {
        Some(code)
    };
    code.and_then(|code| u8::try_from(code).ok())
        .unwrap_or(UNREAD)
}

fn by_signal(signal: libc::c_int) -> u8 {
    128_i32
        .checked_add(signal)
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(UNREAD)
}

fn refused(name: &str, reason: &str) -> u8 {
    say(&format!("reach-measure: {reason}; {name} is not started"));
    UNREAD
}

fn say(line: &str) {
    let _ = writeln!(io::stderr(), "{line}");
}
