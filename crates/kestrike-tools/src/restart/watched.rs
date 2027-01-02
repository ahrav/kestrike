//! A watcher process stops the children it holds once the test process that started it has ended.
//! The library's unit tests and the test executable `tools` both include this file.
//!
//! [`watched`] starts the watcher. The caller is a function of `.init_array`, which runs before
//! `main` while the process holds one thread. The test process forks an intermediate child, which
//! forks the watcher and exits, so the watcher is no child of the test process. The watcher leads
//! a session of its own, holds a process descriptor of the test process and its end of the record
//! socket, and keeps no other descriptor of the test run.
//!
//! A record carries a process descriptor of one child of the test process:
//!
//! - A forked child sends [`HANDED`] for itself and starts its program once the watcher has
//!   answered with [`ACK`].
//! - The test process sends [`PASSED`] through [`passed`] for a child it started. The watcher sends
//!   that child no signal for the record. The record carries a second descriptor, one end of a
//!   socket pair that [`passed`] makes for that one record, and the watcher sends [`TAKEN`] on it
//!   once it holds the child. A record that the watcher cannot take gets no byte and that end is
//!   closed, which [`passed`] reads as the watcher's refusal. Once the send has returned, the
//!   socket holds the record with its descriptors, and the watcher reads it at its next turn or
//!   behind the end of the test process.
//!
//! After the test process ends, by any exit, the watcher sends SIGKILL to each child it holds and
//! to the process group that child leads (`PIDFD_SIGNAL_PROCESS_GROUP`, Linux 6.9). The group
//! signal reaches the descendants that stay in the child's group. The descriptor binds the signal
//! to the child across numeric ID reuse. On a kernel that refuses the group signal, the watcher
//! signals each child alone. The kernel permits the watcher's SIGKILL if the watcher's real or
//! effective user ID matches the child's real or saved set-user-ID, or if the watcher holds
//! `CAP_KILL` in the child's user namespace. The watcher drops a child that has ended once the
//! group the child led has no member.
//!
//! The watcher runs under the name [`NAME`]. Its parent, the intermediate child, ends at the
//! watcher's start, so the kernel hands the watcher to the nearest subreaper among the test
//! process's ancestors, or to the first process of its PID namespace. A test process that marked
//! itself a subreaper is that ancestor for each test executable it starts again, and it reaps
//! the watchers it adopted, by that name, at one handoff in [`passed`]'s every 64 ([`swept`]).

use std::ffi::CStr;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rustix::io::fcntl_dupfd_cloexec;
use rustix::process::{Pid, PidfdFlags, WaitId, WaitIdOptions, pidfd_open, waitid};

/// The owner's end of the record socket, or -1 until a watcher answers at startup.
pub(super) static REPORT: AtomicI32 = AtomicI32::new(-1);

/// The pause in milliseconds between two group probes of an ended child.
pub(super) const LOOK_MS: libc::c_int = 20;
/// The bound in milliseconds on the watcher's startup answer and on a forked child's handoff.
pub(super) const ANSWER_MS: libc::c_int = 10_000;
/// The owner's byte that releases the intermediate child of the startup.
pub(super) const GO: u8 = b's';
/// The watcher's startup answer when its group-signal probe fails.
pub(super) const WATCHED: u8 = b'w';
/// The watcher's startup answer when its group-signal probe succeeds.
pub(super) const GROUPED: u8 = b'g';
/// The byte of a handoff record. [`acknowledge`] queues [`ACK`] with this value.
pub(super) const HANDED: u8 = b'h';
/// The byte of a record by which the test process hands over a child it started ([`passed`]).
pub(super) const PASSED: u8 = b'p';
/// The watcher's answer to a [`PASSED`] record whose child it holds: one byte on the socket end
/// that the record carried.
pub(super) const TAKEN: u8 = b't';
/// `raised` and `watched` place each descriptor copy at or above `FLOOR`, above the standard
/// streams.
pub(super) const FLOOR: RawFd = 3;

/// One operand of the C library's variadic `syscall`: a long word. Each raw call passes six, the
/// number musl's `syscall` reads.
pub(super) type Word = libc::c_long;

/// A zero operand: an absent `siginfo_t` pointer, an empty flag word, or an operand past those
/// the kernel's call reads.
pub(super) const ZERO: Word = 0;

/// `close_range` applies the kernel's `close_range` to the descriptors `first..=last`. With
/// `flags` 0 the kernel closes them; with `CLOSE_RANGE_CLOEXEC` it marks them close-on-exec.
pub(super) fn close_range(first: libc::c_uint, last: libc::c_uint, flags: libc::c_uint) -> bool {
    // SAFETY: `close_range` takes three integers by value and reads no memory of the caller. The
    // call passes six long words for musl's `syscall`; the kernel reads the first three.
    let done = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            first as Word,
            last as Word,
            flags as Word,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    done == 0
}

/// `raised` returns `descriptor` when it is above 2. For a descriptor of 0, 1 or 2 it returns a
/// close-on-exec copy above 2 and closes the original. The watcher puts the null device on
/// descriptors 0 to 2, so each descriptor it keeps stands above them.
pub(super) fn raised(descriptor: OwnedFd) -> io::Result<OwnedFd> {
    if descriptor.as_raw_fd() >= FLOOR {
        return Ok(descriptor);
    }
    Ok(fcntl_dupfd_cloexec(&descriptor, FLOOR)?)
}

/// `pair` makes the record socket: two connected, close-on-exec sequenced-packet sockets above
/// descriptor 2, the watcher's end first. The kernel delivers each send as one record.
pub(super) fn pair() -> io::Result<[OwnedFd; 2]> {
    let mut ends = [-1; 2];
    let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC;
    // SAFETY: `socketpair` writes two descriptors into `ends`, which holds two.
    if unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, ends.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned two descriptors that these values alone own.
    let [reports, report] = ends.map(|end| unsafe { OwnedFd::from_raw_fd(end) });
    Ok([raised(reports)?, raised(report)?])
}

/// `watched` starts the watcher and returns two descriptors of the owner's end of the record
/// socket, the one [`REPORT`] takes and a copy of it, with the watcher's answer, [`WATCHED`] or
/// [`GROUPED`].
/// `watched` sends [`GO`] only after `own_child`
/// confirms the descriptor names a child. If `own_child` returns a descriptor and `watched`
/// receives neither [`WATCHED`] nor [`GROUPED`], `watched` attempts to send SIGKILL through the
/// descriptor. On any handshake failure, `watched` closes its socket end before reaping the
/// intermediate.
pub(super) fn watched(own: libc::pid_t) -> Option<([RawFd; 2], u8)> {
    let [reports, report] = pair().ok()?;
    // SAFETY: the child allocates after `fork`; `arrange` assumes a single-threaded process at
    // the fork. The child runs `between`, which ends in `_exit`.
    match unsafe { libc::fork() } {
        -1 => None,
        0 => {
            drop(report);
            between(own, &reports)
        }
        child => {
            drop(reports);
            let held = own_child(child);
            let answer = match &held {
                Some(_) if said(&report, GO) => answered(&report, ANSWER_MS),
                _ => None,
            };
            let answer = answer.filter(|answer| [WATCHED, GROUPED].contains(answer));
            if let (None, Some(held)) = (answer, &held) {
                let _an_ended_child_takes_none = signalled(held, libc::SIGKILL, 0);
            }
            // The intermediate's process descriptor closes before the copy, so the copy can take
            // its slot in a descriptor table that has no other free slot.
            drop(held);
            let spare = fcntl_dupfd_cloexec(&report, FLOOR).ok();
            let Some((answer, spare)) = answer.zip(spare) else {
                drop(report);
                reaped(child);
                return None;
            };
            reaped(child);
            Some(([report, spare].map(OwnedFd::into_raw_fd), answer))
        }
    }
}

/// `pidfd` opens a close-on-exec process descriptor on the process `id`. It owns a returned 0
/// only where [`zero_names`] holds for `id`. A process that runs with descriptor 0 closed gets 0
/// as its lowest free number. A call that a filter answers with 0 opens nothing, and descriptor
/// 0 is then whatever stood there before the call. `pidfd` gives such a 0 up with `InvalidData`
/// and leaves it open.
fn pidfd(id: libc::pid_t) -> io::Result<OwnedFd> {
    let process = Pid::from_raw(id).ok_or(io::ErrorKind::InvalidInput)?;
    let pin = pidfd_open(process, PidfdFlags::empty())?;
    if pin.as_raw_fd() != 0 || zero_names(id) {
        return Ok(pin);
    }
    let _stays_open = pin.into_raw_fd();
    Err(io::ErrorKind::InvalidData.into())
}

/// [`named_by`] takes a record shorter than this many bytes: `RECORD_BYTES` of
/// `crates/kestrike-tools/src/process.rs`.
const RECORD_BYTES: u64 = 4096;

/// `zero_names` returns whether the kernel's record of descriptor 0, `/proc/self/fdinfo/0`, is
/// that of a process descriptor of the process `id`, as [`named_by`] reads it.
fn zero_names(id: libc::pid_t) -> bool {
    named_by(Path::new("/proc/self/fdinfo/0"), id)
}

/// `named_by` returns whether `record`, the kernel's record of a descriptor, is that of a process
/// descriptor of the process `id`. The rule is `zero_names` of
/// `crates/kestrike-tools/src/process.rs`, the library's check of a descriptor 0 that
/// `pidfd_open` returned, and `named_by` holds that function's four bounds: it opens the record
/// without blocking, takes a regular file alone, reads less than [`RECORD_BYTES`], and wants
/// exactly one line that opens `Pid:` and a tab and whose value is `id` in decimal. A record
/// outside a bound names no process, and neither does one that cannot be read.
///
/// A copy of the rule stands here because no executable that includes this file can call it:
/// the rule is a private function, the executable `tools` takes this file into a crate of its
/// own, and the rule's file is a frozen path of the chaos contract (`frozen_paths` of
/// `chaos/project.yaml`), which changes by that contract's route alone. A change of a bound
/// there is made here as well. The record's path is an operand so that a case holds each bound
/// on a file of its own.
pub(super) fn named_by(record: &Path, id: libc::pid_t) -> bool {
    let read = || -> io::Result<Vec<u8>> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(record)?;
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.take(RECORD_BYTES).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let Ok(bytes) = read() else { return false };
    let whole = u64::try_from(bytes.len()).is_ok_and(|length| length < RECORD_BYTES);
    let mut ids = bytes
        .split(|&byte| byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"Pid:\t"));
    whole && ids.next() == Some(id.to_string().as_bytes()) && ids.next().is_none()
}

/// `own_child` opens a process descriptor on `id` and returns it when `waitid` on the descriptor
/// confirms an unreaped child of this process. `waitid` rejects a descriptor for a process
/// outside the caller's waitable children.
pub(super) fn own_child(id: libc::pid_t) -> Option<OwnedFd> {
    let pin = pidfd(id).ok()?;
    let looked = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
    waitid(WaitId::PidFd(pin.as_fd()), looked)
        .is_ok()
        .then_some(pin)
}

/// `between` is the intermediate child. It waits for the owner's [`GO`], opens a process
/// descriptor of the owner, forks the watcher and exits. The intermediate is the watcher's
/// immediate parent, so the test process reaps the intermediate independently of the watcher.
pub(super) fn between(own: libc::pid_t, reports: &OwnedFd) -> ! {
    let released = answered(reports, ANSWER_MS) == Some(GO);
    let parent = pidfd(own).and_then(raised);
    // SAFETY: the watcher allocates after this `fork`; `arrange` assumes a single-threaded
    // process at the first fork, and this child has one thread. Each branch ends in `_exit`.
    unsafe {
        let Ok(parent) = parent else { libc::_exit(1) };
        // If `getppid()` still equals `own` after the open, the owner held that PID throughout
        // the open and `parent` names the owner.
        if !released || libc::getppid() != own {
            libc::_exit(1);
        }
        match libc::fork() {
            0 => watcher(reports, &parent),
            -1 => libc::_exit(1),
            _ => libc::_exit(0),
        }
    }
}

pub(super) fn reaped(child: libc::pid_t) {
    let mut status = 0;
    // SAFETY: `waitpid` writes the status into `status`, which outlives the call.
    while unsafe { libc::waitpid(child, &raw mut status, 0) } == -1
        && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
    {}
}

/// `said` sends `byte` as one record on `socket` and returns whether the kernel took it.
pub(super) fn said(socket: &OwnedFd, byte: u8) -> bool {
    // SAFETY: `send` reads the one byte of `byte`, which outlives the call.
    unsafe {
        libc::send(
            socket.as_raw_fd(),
            (&raw const byte).cast(),
            1,
            libc::MSG_NOSIGNAL,
        ) == 1
    }
}

/// `answered` waits up to `wait` milliseconds for a one-byte record on `socket`. End-of-stream,
/// timeout, and read failure yield `None`.
/// `answered` measures every poll timeout against the same start time.
pub(super) fn answered(socket: &OwnedFd, wait: libc::c_int) -> Option<u8> {
    let mut answer = [0_u8; 1];
    let mut look = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let (begun, wait) = (
        Instant::now(),
        Duration::from_millis(wait.unsigned_abs().into()),
    );
    loop {
        let left = wait
            .saturating_sub(begun.elapsed())
            .as_nanos()
            .div_ceil(1_000_000);
        let left = libc::c_int::try_from(left).unwrap_or(libc::c_int::MAX);
        // SAFETY: `poll` reads and writes the one entry `look`, and `recv` writes at most one
        // byte into `answer`, which holds one.
        let got = unsafe {
            match libc::poll(&raw mut look, 1, left) {
                1 => libc::recv(socket.as_raw_fd(), answer.as_mut_ptr().cast(), 1, 0),
                0 => return None,
                _ => -1,
            }
        };
        if got != -1 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return (got == 1).then_some(answer[0]);
        }
    }
}

pub(super) const SLICE_MS: libc::c_int = 20;

/// The watcher acknowledges a handoff with this signal through the child's process descriptor.
/// The child blocks the signal for the handoff and takes it with `sigtimedwait`.
pub(super) const ACK: libc::c_int = libc::SIGURG;

/// The most descriptors that one record carries: the two of a [`PASSED`] record.
pub(super) const CARRIED: usize = 2;

/// `ROOM` includes the control header and alignment padding for one `SCM_RIGHTS` message of
/// [`CARRIED`] descriptors.
// SAFETY: `CMSG_SPACE` computes a size from its operand and reads no memory.
pub(super) const ROOM: usize =
    unsafe { libc::CMSG_SPACE(size_of::<[RawFd; CARRIED]>() as libc::c_uint) } as usize;

/// The control buffer of one record, aligned for a `cmsghdr`.
#[repr(C)]
pub(super) union Control {
    header: libc::cmsghdr,
    room: [u8; ROOM],
}

pub(super) fn again() -> bool {
    let kind = io::Error::last_os_error().kind();
    kind == io::ErrorKind::WouldBlock || kind == io::ErrorKind::Interrupted
}

/// `sent` sends `text` as one record that carries the descriptors of `carried`, in their order:
/// one for a handoff, two for a [`PASSED`] record. It retries after `EAGAIN`, `EINTR` and
/// `ETOOMANYREFS`, one try of `left` each. For a sender without `CAP_SYS_RESOURCE`, Linux returns
/// `ETOOMANYREFS` when the user's in-flight descriptor count exceeds the sender's
/// `RLIMIT_NOFILE`.
pub(super) fn sent<const N: usize>(
    report: RawFd,
    text: &[u8],
    carried: [RawFd; N],
    left: &mut libc::c_int,
) -> bool {
    const { assert!(N >= 1 && N <= CARRIED) };
    let width = size_of::<[RawFd; N]>() as libc::c_uint;
    let mut text = libc::iovec {
        iov_base: text.as_ptr().cast_mut().cast(),
        iov_len: text.len(),
    };
    let mut control = Control { room: [0; ROOM] };
    // SAFETY: all-zero bytes are a valid `msghdr`. `message` points at `text` and `control`,
    // which outlive the calls. `control` holds `ROOM` bytes, the space of one header with
    // `CARRIED` descriptors, and `carried` holds `CARRIED` at the most, so `header` and its data
    // lie inside it. `poll` with a count of 0 reads no entry.
    unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut text;
        message.msg_iovlen = 1;
        message.msg_control = (&raw mut control).cast();
        message.msg_controllen = libc::CMSG_SPACE(width) as _;
        let header = libc::CMSG_FIRSTHDR(&raw const message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(width) as _;
        libc::CMSG_DATA(header)
            .cast::<[RawFd; N]>()
            .write_unaligned(carried);
        let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
        let whole = text.iov_len as isize;
        loop {
            if libc::sendmsg(report, &raw const message, flags) == whole {
                return true;
            }
            let crowded = io::Error::last_os_error().raw_os_error() == Some(libc::ETOOMANYREFS);
            if !(crowded || again()) || *left <= 0 {
                return false;
            }
            *left -= 1;
            libc::poll(std::ptr::null_mut(), 0, SLICE_MS);
        }
    }
}

/// `passed` hands the watcher of this process a copy of `pin`, a process descriptor of a child this
/// process started, in one [`PASSED`] record, and returns `Ok` once the watcher has answered
/// [`TAKEN`]: the watcher then holds the child and sends it SIGKILL behind the end of this
/// process unless the child and the group it led have ended by then. The answer comes on a
/// socket pair that the call makes for its one record, whose other end the record carries, so
/// no other call of `passed` reads it. The send retries as [`sent`] does, and the wait for the
/// answer takes what the send left of [`ANSWER_MS`], in tries of [`SLICE_MS`].
///
/// # Errors
///
/// - `Unsupported` where no watcher answered at the start of this process.
/// - The error of the socket pair's making, and the error of the last send where the socket took
///   no record, as `EPIPE` behind the end of the watcher.
/// - [`REFUSED`], of kind `Other`, where the record's end of the pair was closed with no answer.
///   The watcher closes it with each descriptor of a record it refuses, and the kernel closes a
///   descriptor that the watcher has no free number for at the watcher's read, so a watcher
///   whose descriptor table is full holds nothing of the record.
/// - [`UNANSWERED`], of kind `TimedOut`, where no answer came inside the bound. A watcher that
///   takes the record later holds the child all the same.
///
/// Behind each error the caller stops the child: no answer says that the watcher holds it.
pub(super) fn passed(pin: &OwnedFd) -> io::Result<()> {
    /// One call of `passed` in this many makes a turn of [`swept`].
    const TURNS: usize = 64;
    static PASSED_SO_FAR: AtomicUsize = AtomicUsize::new(0);
    let report = REPORT.load(Ordering::SeqCst);
    if report < 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no watcher answered at the start of this process",
        ));
    }
    if PASSED_SO_FAR
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(TURNS)
    {
        swept();
    }
    let [answer, own] = pair()?;
    let mut left = ANSWER_MS / SLICE_MS;
    if !sent(
        report,
        &[PASSED],
        [pin.as_raw_fd(), answer.as_raw_fd()],
        &mut left,
    ) {
        return Err(io::Error::last_os_error());
    }
    // The record's copy of the answer's end is now the only one, so its close ends `own`'s
    // stream.
    drop(answer);
    match answered(&own, left * SLICE_MS) {
        Some(TAKEN) => Ok(()),
        None if !hung_up(&own) => Err(io::Error::new(io::ErrorKind::TimedOut, UNANSWERED)),
        _ => Err(io::Error::other(REFUSED)),
    }
}

/// The words of [`passed`]'s error for a record that the watcher did not take.
pub(super) const REFUSED: &str = "the watcher took no descriptor from the record";
/// The words of [`passed`]'s error for a record that got no answer inside the bound.
pub(super) const UNANSWERED: &str = "the watcher left the record unanswered inside its bound";

/// The name the watcher gives its process, which the kernel keeps for the record of a process
/// that has ended. No program of the test run takes this name.
pub(super) const NAME: &CStr = c"ks-watcher";

/// `swept` reaps each ended watcher that this process adopted, and returns their count. A
/// process that marked itself a subreaper adopts the watcher of each test executable it starts
/// again: the watcher's parent ends at the watcher's start, and the kernel hands an orphan to its
/// nearest subreaper ancestor. Such a watcher ends behind its own test process and would stand
/// as a zombie until this process ends. `swept` reads the children of this process's first
/// thread, which is the thread that adopts, and waits for those alone that have ended under the
/// name [`NAME`], so it takes no status that a case waits for. Where the kernel lists no children
/// (`/proc/<pid>/task/<tid>/children`), it reaps none.
pub(super) fn swept() -> usize {
    // SAFETY: `getpid` takes no operand and reads no memory of the caller.
    let own = unsafe { libc::getpid() };
    let Ok(children) = std::fs::read_to_string(format!("/proc/{own}/task/{own}/children")) else {
        return 0;
    };
    let ended = format!("({}) Z ", NAME.to_string_lossy());
    let mut reaped = 0;
    for child in children.split_ascii_whitespace() {
        let Ok(record) = std::fs::read_to_string(format!("/proc/{child}/stat")) else {
            continue;
        };
        let named = record
            .split_once(' ')
            .is_some_and(|(_, rest)| rest.starts_with(&ended));
        let Some(child) = child.parse().ok().and_then(Pid::from_raw).filter(|_| named) else {
            continue;
        };
        let taken = WaitIdOptions::EXITED | WaitIdOptions::NOHANG;
        if matches!(waitid(WaitId::Pid(child), taken), Ok(Some(_))) {
            reaped += 1;
        }
    }
    reaped
}

/// The fields of a `siginfo_t` for a signal queued with a value, in the kernel's layout.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Queued {
    pub(super) signal: libc::c_int,
    pub(super) error: libc::c_int,
    pub(super) code: libc::c_int,
    pub(super) sender: Sender,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Sender {
    pub(super) process: libc::pid_t,
    pub(super) user: libc::uid_t,
    pub(super) value: libc::sigval,
}

/// The `whole` member gives `Info` storage large enough and aligned for a `siginfo_t`.
#[repr(C)]
pub(super) union Info {
    pub(super) queued: Queued,
    pub(super) whole: libc::siginfo_t,
}

/// `acknowledge` queues [`ACK`] with the value [`HANDED`] to the process that `pin` names. The
/// kernel permits `SI_QUEUE` for a caller-built record sent to another process.
pub(super) fn acknowledge(pin: &OwnedFd) -> io::Result<()> {
    // SAFETY: all-zero bytes are a valid `siginfo_t`.
    let mut info = Info {
        whole: unsafe { std::mem::zeroed() },
    };
    info.queued = Queued {
        signal: ACK,
        error: 0,
        code: libc::SI_QUEUE,
        sender: Sender {
            process: 0,
            user: 0,
            value: libc::sigval {
                sival_ptr: std::ptr::without_provenance_mut(usize::from(HANDED)),
            },
        },
    };
    info.whole.si_signo = ACK;
    info.whole.si_errno = 0;
    info.whole.si_code = libc::SI_QUEUE;
    queued(pin, ACK, &raw const info, 0)
}

/// `pin` is the process descriptor the child sent. `ended` marks an exited child the watcher
/// retains while its process group has a member.
pub(super) struct Held {
    pub(super) pin: OwnedFd,
    pub(super) ended: bool,
}

/// `answer` maps the watcher's two probes of its own process descriptor to its startup answer.
/// A failed direct probe gives `None`: the watcher then exits unanswered. After the direct probe
/// succeeds, `answer` returns [`GROUPED`] if the group probe succeeds and [`WATCHED`] if it
/// fails.
pub(super) fn answer(direct: &io::Result<()>, group: &io::Result<()>) -> Option<u8> {
    match (direct, group) {
        (Err(_), _) => None,
        (Ok(()), Ok(())) => Some(GROUPED),
        (Ok(()), Err(_)) => Some(WATCHED),
    }
}

pub(super) fn watcher(reports: &OwnedFd, parent: &OwnedFd) -> ! {
    let alone = secluded([reports.as_raw_fd(), parent.as_raw_fd()]);
    // SAFETY: `prctl` with `PR_SET_NAME` reads the NUL-terminated bytes of `NAME`, a constant,
    // and no other memory of the caller. The call passes six long words for musl's `syscall`;
    // the kernel reads the first two.
    let named = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            Word::from(libc::PR_SET_NAME),
            NAME.as_ptr() as Word,
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        ) == 0
    };
    // After `setsid`, the watcher leads its own process group, so the group probe has a member
    // to reach.
    // SAFETY: `getpid` takes no operand and reads no memory of the caller.
    let probed = pidfd(unsafe { libc::getpid() }).ok().and_then(|own| {
        let group = signalled(&own, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP);
        answer(&signalled(&own, 0, 0), &group)
    });
    // SAFETY: the watcher allocates in `followed`; `arrange` assumes a single-threaded process
    // at the first fork, and the watcher has one thread. Each path ends in `_exit`.
    unsafe {
        let Some(answer) = probed.filter(|_| alone && named) else {
            libc::_exit(1)
        };
        if !said(reports, answer) {
            libc::_exit(1);
        }
        if let Some(left) = followed(reports, parent, answer == GROUPED) {
            end(&left);
        }
        libc::_exit(0)
    }
}

/// `secluded` detaches the watcher from the test run. It returns true once `setsid` has
/// succeeded and every descriptor numbered 3 or higher outside `kept` is closed.
///
/// - `setsid` moves the watcher into a session and group of its own, so a signal to the test
///   process's group leaves the watcher running.
/// - `secluded` continues after `chdir` or `setrlimit` fails. If `open` or `dup2` fails for a
///   standard stream, `secluded` closes that stream.
/// - The closes release the watcher's copies of the test run's locks and pipes. They run ahead of
///   the `open`, so a full descriptor table leaves the null device a slot.
pub(super) fn secluded(kept: [RawFd; 2]) -> bool {
    // SAFETY: `setsid` takes no argument.
    if unsafe { libc::setsid() } == -1 {
        return false;
    }
    let [Ok(low), Ok(high)] = kept.map(libc::c_uint::try_from) else {
        return false;
    };
    let (low, high) = (low.min(high), low.max(high));
    // Both values come from non-negative `c_int`s, so each `+ 1` stays in range.
    let closed = [
        (3, low.saturating_sub(1)),
        (low + 1, high.saturating_sub(1)),
        (high + 1, libc::c_uint::MAX),
    ]
    .into_iter()
    .all(|(first, last)| first > last || close_range(first, last, 0));
    // SAFETY: `chdir` and `open` read a C string literal. All-zero bytes are a valid `rlimit`;
    // `getrlimit` writes into `limit` and `setrlimit` reads it.
    unsafe {
        libc::chdir(c"/".as_ptr());
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        for stream in 0..3 {
            if null < 0 || libc::dup2(null, stream) < 0 {
                libc::close(stream);
            }
        }
        if null > 2 {
            libc::close(null);
        }
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) == 0 {
            limit.rlim_cur = limit.rlim_max;
            libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit);
        }
    }
    closed
}

pub(super) fn look(descriptor: RawFd) -> libc::pollfd {
    libc::pollfd {
        fd: descriptor,
        events: libc::POLLIN,
        revents: 0,
    }
}

/// `followed` tracks children reported through `reports` and returns those still held when the
/// test process ends. `None` means the end of the test process is unknown, and the watcher then
/// signals nothing.
pub(super) fn followed(reports: &OwnedFd, parent: &OwnedFd, grouped: bool) -> Option<Vec<Held>> {
    let (mut held, mut open) = (Vec::<Held>::new(), true);
    loop {
        let socket = if open { reports.as_raw_fd() } else { -1 };
        let mut looks = vec![look(parent.as_raw_fd()), look(socket)];
        let living = |child: &Held| {
            look(if child.ended {
                -1
            } else {
                child.pin.as_raw_fd()
            })
        };
        looks.extend(held.iter().map(living));
        // The leader's descriptor reports leader exit. While the watcher holds an ended leader,
        // it checks group membership every `LOOK_MS` to detect group exit.
        let ended = held.iter().any(|child| child.ended);
        if polled(&mut looks, if ended { LOOK_MS } else { -1 }).is_err() {
            // A failed poll of the whole set leaves every entry unread. Separate polls isolate
            // a child's poll failure from the other children, and a child whose own poll fails
            // reads as running.
            let (fixed, children) = looks.split_at_mut(2);
            polled(fixed, LOOK_MS).ok()?;
            for child in children {
                child.revents = 0;
                let _a_failed_poll_reads_as_running = polled(std::slice::from_mut(child), 0);
            }
        }
        let over = looks[0].revents & libc::POLLIN != 0;
        // If `reports` remains open when the test process ends, the watcher calls `received` to
        // collect queued child reports.
        let drain = open && (over || looks[1].revents != 0);
        open = turned(reports, &mut held, &looks[2..], drain, grouped) && open;
        if over {
            return Some(held);
        }
    }
}

/// `turned` applies one poll's results to `held` and returns whether the record socket stays
/// open. `seen` holds the poll entry of each child of `held`, in order.
///
/// - `POLLIN` on a child's descriptor means the child has ended.
/// - The group signal goes through the leader's descriptor, so an ended leader stays held
///   while its group has a member.
/// - With `drain`, `turned` calls `received` after it has closed the descriptors of the
///   children it dropped, so `recvmsg` can install a handoff's descriptor in a slot that those
///   closes freed.
pub(super) fn turned(
    reports: &OwnedFd,
    held: &mut Vec<Held>,
    seen: &[libc::pollfd],
    drain: bool,
    grouped: bool,
) -> bool {
    for (child, seen) in held.iter_mut().zip(seen) {
        child.ended |= seen.revents & libc::POLLIN != 0;
    }
    held.retain(|child| !child.ended || (grouped && group_stands(&child.pin)));
    !drain || received(reports, held)
}

pub(super) fn polled(looks: &mut [libc::pollfd], pause: libc::c_int) -> io::Result<()> {
    loop {
        let count = looks.len() as libc::nfds_t;
        // SAFETY: `poll` reads and writes the `count` entries of `looks`.
        if unsafe { libc::poll(looks.as_mut_ptr(), count, pause) } >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// What one read of the record socket gave. `Handed` and `Passed` carry the process descriptor of a
/// child, and `Passed` carries the socket end on which the child's starter reads the watcher's
/// answer as well. `record` returns them for an untruncated message containing exactly one byte:
/// [`HANDED`] with one descriptor, or [`PASSED`] with two, the child's first.
/// [`names_a_process`] returns true for the child's descriptor. On a format mismatch, which a
/// message whose control data the kernel cut is, `record` closes the descriptors it receives
/// and returns `Refused`. The kernel cuts the control data where the watcher has no free
/// descriptor number for each descriptor of the record, and closes each one it did not deliver.
/// `Empty` is a socket with nothing queued, and `Closed` is the end of the socket or a failed
/// read.
///
/// A zero-byte read can be an empty record, which may carry descriptors, or the end of the
/// socket.
pub(super) enum Record {
    Handed(OwnedFd),
    Passed { pin: OwnedFd, answer: OwnedFd },
    Refused,
    Empty,
    Closed,
}

/// `received` returns whether the socket stays open. Only `Handed` qualifies for [`ACK`]: the
/// child of a `Passed` record waits for none and may run its program, which takes no signal from
/// the watcher while the test process stands. The starter of a `Passed` record waits in the
/// child's place: once the watcher holds the child, `received` sends [`TAKEN`] on the record's
/// second descriptor and closes it. A `Refused` record gets no byte, and `record` has closed what
/// it carried, so the starter of a refused `Passed` record reads the end of its socket.
pub(super) fn received(reports: &OwnedFd, held: &mut Vec<Held>) -> bool {
    loop {
        match record(reports) {
            Record::Handed(pin) => {
                let _an_ended_child_takes_none = acknowledge(&pin);
                held.push(Held { pin, ended: false });
            }
            Record::Passed { pin, answer } => {
                held.push(Held { pin, ended: false });
                let _a_starter_that_gave_up_reads_none = said(&answer, TAKEN);
            }
            Record::Refused => {}
            Record::Empty => return true,
            Record::Closed => return false,
        }
    }
}

pub(super) fn record(reports: &OwnedFd) -> Record {
    let mut bytes = [0_u8; 2];
    let mut text = libc::iovec {
        iov_base: bytes.as_mut_ptr().cast(),
        iov_len: bytes.len(),
    };
    let mut control = Control { room: [0; ROOM] };
    let mut carried = Vec::new();
    // SAFETY: all-zero bytes are a valid `msghdr`. `message` points at `text` and `control`,
    // which outlive the call. The kernel writes each control header and its data inside the
    // `ROOM` bytes of `control`, and each descriptor it writes there is new and owned by the
    // value that takes it.
    let (got, flags) = unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut text;
        message.msg_iovlen = 1;
        message.msg_control = (&raw mut control).cast();
        message.msg_controllen = ROOM as _;
        let taken = libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC;
        let got = loop {
            let got = libc::recvmsg(reports.as_raw_fd(), &raw mut message, taken);
            if got != -1 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break got;
            }
        };
        if got < 0 {
            let empty = io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock;
            return if empty { Record::Empty } else { Record::Closed };
        }
        let mut header = libc::CMSG_FIRSTHDR(&raw const message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let room = ((*header).cmsg_len as u64).saturating_sub(libc::CMSG_LEN(0).into());
                let data = libc::CMSG_DATA(header).cast::<RawFd>();
                for index in 0..usize::try_from(room).unwrap_or(0) / size_of::<RawFd>() {
                    carried.push(OwnedFd::from_raw_fd(data.add(index).read_unaligned()));
                }
            }
            header = libc::CMSG_NXTHDR(&raw const message, header);
        }
        (got, message.msg_flags)
    };
    let cut = flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0;
    if got == 0 && carried.is_empty() && !cut && hung_up(reports) {
        return Record::Closed;
    }
    let whole = got == 1 && !cut;
    let mut carried = carried.into_iter();
    match (carried.next(), carried.next(), carried.next()) {
        (Some(pin), None, None) if whole && bytes[0] == HANDED && names_a_process(&pin) => {
            Record::Handed(pin)
        }
        (Some(pin), Some(answer), None) if whole && bytes[0] == PASSED && names_a_process(&pin) => {
            Record::Passed { pin, answer }
        }
        _ => Record::Refused,
    }
}

/// The kernel answers a signal-0 probe through a descriptor of another kind with `EBADF`. A
/// process descriptor still identifies a process after reaping: the probe returns `ESRCH`.
pub(super) fn names_a_process(pin: &OwnedFd) -> bool {
    !matches!(signalled(pin, 0, 0), Err(error) if error.raw_os_error() == Some(libc::EBADF))
}

/// The kernel reports `POLLHUP` or `POLLRDHUP` when the peer of `socket` is closed or has shut
/// down its sending side.
pub(super) fn hung_up(socket: &OwnedFd) -> bool {
    let mut look = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLRDHUP,
        revents: 0,
    };
    let ended = libc::POLLHUP | libc::POLLRDHUP;
    // SAFETY: `poll` reads and writes the one entry `look`.
    unsafe { libc::poll(&raw mut look, 1, 0) == 1 && look.revents & ended != 0 }
}

/// `signalled` sends `signal` through the process descriptor `pin`. With `flags` 0 the signal
/// goes to the process; with `PIDFD_SIGNAL_PROCESS_GROUP` it goes to the process group that the
/// process leads, which the kernel resolves through `pin`.
pub(super) fn signalled(
    pin: &impl AsFd,
    signal: libc::c_int,
    flags: libc::c_uint,
) -> io::Result<()> {
    queued(pin, signal, std::ptr::null(), flags)
}

/// A non-null `info` points at the record that the kernel delivers with the signal.
pub(super) fn queued(
    pin: &impl AsFd,
    signal: libc::c_int,
    info: *const Info,
    flags: libc::c_uint,
) -> io::Result<()> {
    // SAFETY: `pidfd_send_signal` takes its operands by value and reads the record behind
    // `info`, which is null or outlives the call. The call passes six long words for musl's
    // `syscall`; the kernel reads the first four.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            Word::from(pin.as_fd().as_raw_fd()),
            Word::from(signal),
            info as Word,
            flags as Word,
            ZERO,
            ZERO,
        )
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// For a signal-0 process-group probe, `ESRCH` means the group has no member. Success and
/// `EPERM` mean it has one. A probe that a security module denies with `EACCES` leaves the
/// group's state unknown, so `stands` conservatively returns `true`.
pub(super) fn stands(probe: &io::Result<()>) -> bool {
    !matches!(probe, Err(error) if error.raw_os_error() == Some(libc::ESRCH))
}

pub(super) fn group_stands(pin: &OwnedFd) -> bool {
    stands(&signalled(pin, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP))
}

pub(super) fn end(left: &[Held]) {
    for child in left {
        let _an_ended_child_takes_none = signalled(&child.pin, libc::SIGKILL, 0);
        let _a_child_may_lead_no_group =
            signalled(&child.pin, libc::SIGKILL, libc::PIDFD_SIGNAL_PROCESS_GROUP);
    }
}
