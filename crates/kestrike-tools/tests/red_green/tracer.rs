//! A hold of the tool's read that needs no lease: the case traces the one thread of the role
//! that runs the tool, lets it run from one stop to the next until it enters its open of a leg's
//! `attempt-1.stdout`, and keeps it stopped there while the case sends its signal.
//!
//! The trace reaches that thread alone. The seize asks no option that follows a fork, a clone
//! or an exec, so no other thread of the role and no process the thread starts is traced, and
//! [`Trace::children`] holds what the kernel said of each such process. The detach takes the
//! trace off; the kernel does the same where the tracing thread ends. A tracee's stops are
//! reported to the thread that seized it, so one thread of the case seizes, steps and detaches.
//!
//! The requests that take their operands by value go through `try_trace` of the pre-push
//! cases. This module's own `unsafe` calls are two, each in one function: the wait for a stop
//! ([`report`]) and the read of a stop's system call ([`system_call`]).

use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::pre_push_checks::validated::{SYSCALL_STOP, try_trace};

/// The bound of a trace from its seize to the open it holds: the run's steps ahead of that open
/// are a build of the fixture's legs under a tracer, and a run that reaches no such open within
/// it fails the case.
const TRACES: Duration = Duration::from_secs(120);

/// The most bytes read of a path that a traced `openat` names: the kernel takes no longer one.
const PATH_BYTES: usize = 4096;

/// The trace of one thread of a process, from its seize to its detach. The drop detaches a
/// trace that still stands, so a case that fails or panics leaves no traced thread behind.
pub struct Trace {
    process: libc::pid_t,
    thread: libc::pid_t,
    /// The thread stands in a trace stop, where the kernel takes a detach.
    stopped: bool,
    attached: bool,
    children: Vec<(libc::pid_t, libc::pid_t)>,
}

impl Trace {
    /// Seizes `thread` of `process` with the one option that marks a system call's stops, and
    /// shows that the trace stands: the kernel names the calling thread as the thread's tracer.
    /// The thread runs on until the first step.
    ///
    /// # Errors
    ///
    /// The kernel's refusal of the seize, as `EPERM` under a host that lets no process trace
    /// its child.
    pub fn seize(process: libc::pid_t, thread: libc::pid_t) -> io::Result<Self> {
        let marked = usize::try_from(libc::PTRACE_O_TRACESYSGOOD).expect("an option fits");
        try_trace(libc::PTRACE_SEIZE, thread, marked)?;
        let trace = Self {
            process,
            thread,
            stopped: false,
            attached: true,
            children: Vec::new(),
        };
        let own = fs::read_link("/proc/thread-self").expect("the kernel names this thread");
        let own = own.file_name().and_then(|name| name.to_str()?.parse().ok());
        assert!(own.is_some(), "the kernel names this thread by a number");
        assert_eq!(
            tracer_of(thread),
            own,
            "the kernel names this thread as the tracer of the thread {thread}"
        );
        Ok(trace)
    }

    /// Runs the thread from one stop to the next until it enters an `openat` whose path, read
    /// from the thread's memory as the call gives it, `names` takes, and returns that path with
    /// the thread stopped ahead of the open. Each signal the thread would take is passed on to
    /// it. `between` runs at each stop, so a case can fail there by what a stand-in left.
    ///
    /// # Panics
    ///
    /// The thread ends, or enters no such open within [`TRACES`].
    pub fn run_to_open(&mut self, names: impl Fn(&Path) -> bool, between: impl Fn()) -> PathBuf {
        let limit = Instant::now() + TRACES;
        let (mut deliver, mut entered) = (0, None);
        if !self.stopped {
            self.request(libc::PTRACE_INTERRUPT, 0);
            self.stop(limit);
        }
        loop {
            between();
            self.request(libc::PTRACE_SYSCALL, deliver);
            self.stopped = false;
            let code = self.stop(limit);
            let signal = code & 0xff;
            if code >> 8 != 0 {
                // A stop of the trace's own, as the one an interrupt asks for: no signal.
                deliver = 0;
                continue;
            }
            if signal != SYSCALL_STOP {
                deliver = usize::try_from(signal).expect("a stop's signal is a byte");
                continue;
            }
            deliver = 0;
            match system_call(self.thread) {
                Call::Entry(number, path) => {
                    entered = Some(number);
                    if number == libc::SYS_openat {
                        let path = self.path(path);
                        if path.as_deref().is_some_and(&names) {
                            return path.expect("the path was read");
                        }
                    }
                }
                Call::Exit(made) => {
                    let starts = [libc::SYS_clone, libc::SYS_clone3];
                    if entered.take().is_some_and(|call| starts.contains(&call)) && made > 0 {
                        self.started(made);
                    }
                }
                Call::Other => {}
            }
        }
    }

    /// Each process that the thread started while it was traced, with the tracer that the
    /// kernel named for it at the thread's return from the call that started it: 0 for a
    /// process that nobody traces.
    pub fn children(&self) -> &[(libc::pid_t, libc::pid_t)] {
        &self.children
    }

    /// Detaches from the stopped thread, which runs on untraced.
    pub fn release(mut self) {
        assert!(self.stopped, "the thread stands in a stop of the trace");
        self.request(libc::PTRACE_DETACH, 0);
        self.attached = false;
    }

    fn request(&self, request: libc::c_uint, data: usize) {
        if let Err(error) = try_trace(request, self.thread, data) {
            panic!("ptrace {request} of the thread {}: {error}", self.thread);
        }
    }

    /// Waits for the thread's next stop and returns its code, the signal in the low byte and
    /// the trace's event above it. It yields the processor between its first thousand polls and
    /// sleeps 1 ms between later ones.
    fn stop(&mut self, limit: Instant) -> libc::c_int {
        let mut polls = 0_u32;
        loop {
            match report(self.thread) {
                Ok(Some(status)) if libc::WIFSTOPPED(status) => {
                    self.stopped = true;
                    return status >> 8;
                }
                Ok(Some(status)) => {
                    self.attached = false;
                    panic!(
                        "the traced thread {} ended: status {status:#x}",
                        self.thread
                    );
                }
                Ok(None) => {}
                Err(error) => panic!("the report of the thread {}: {error}", self.thread),
            }
            assert!(
                Instant::now() < limit,
                "the traced thread {} reached no stop within {TRACES:?}",
                self.thread
            );
            if polls < 1000 {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
            polls = polls.saturating_add(1);
        }
    }

    /// The NUL-terminated path at `address` of the traced process's memory, or none where the
    /// memory does not read or holds no NUL within [`PATH_BYTES`].
    fn path(&self, address: u64) -> Option<PathBuf> {
        let memory = File::open(format!("/proc/{}/mem", self.process)).ok()?;
        let mut bytes = vec![0; PATH_BYTES];
        let mut read = 0;
        while read < bytes.len() {
            let at = address.checked_add(u64::try_from(read).ok()?)?;
            match memory.read_at(&mut bytes[read..], at) {
                Ok(0) | Err(_) => break,
                Ok(more) => read += more,
            }
            if bytes[..read].contains(&0) {
                break;
            }
        }
        let end = bytes[..read].iter().position(|byte| *byte == 0)?;
        bytes.truncate(end);
        Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }

    /// Notes the task `made` where it is a process of its own and no thread of the traced
    /// process, with the tracer its status names. A task that has ended by this read is passed.
    fn started(&mut self, made: i64) {
        let Ok(made) = libc::pid_t::try_from(made) else {
            return;
        };
        let group = field(made, "Tgid:\t");
        if let (Some(group), Some(tracer)) = (group, tracer_of(made))
            && group != self.process
        {
            self.children.push((made, tracer));
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if !self.attached {
            return;
        }
        if !self.stopped && try_trace(libc::PTRACE_INTERRUPT, self.thread, 0).is_ok() {
            let limit = Instant::now() + Duration::from_secs(10);
            while Instant::now() < limit {
                match report(self.thread) {
                    Ok(None) => std::thread::yield_now(),
                    _ => break,
                }
            }
        }
        let _ = try_trace(libc::PTRACE_DETACH, self.thread, 0);
    }
}

/// The tracer that the kernel names for the task `id` in its status, 0 for none, or none where
/// the status does not read.
pub fn tracer_of(id: libc::pid_t) -> Option<libc::pid_t> {
    field(id, "TracerPid:\t")
}

/// The number behind `name` in the status of the task `id`.
fn field(id: libc::pid_t, name: &str) -> Option<libc::pid_t> {
    let status = fs::read_to_string(format!("/proc/{id}/status")).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix(name))?;
    line.trim().parse().ok()
}

/// The status of a stop or an end of `thread` that the calling thread has not read yet, or
/// none where the thread runs.
fn report(thread: libc::pid_t) -> io::Result<Option<libc::c_int>> {
    let mut status = 0;
    // SAFETY: `waitpid` writes one status into `status`, which outlives the call. `__WALL`
    // takes a thread that is no leader of its process, and `WNOHANG` returns at once.
    let waited = unsafe { libc::waitpid(thread, &raw mut status, libc::__WALL | libc::WNOHANG) };
    match waited {
        0 => Ok(None),
        id if id == thread => Ok(Some(status)),
        _ => Err(io::Error::last_os_error()),
    }
}

/// What a stop at a system call holds: the call's number and its second argument at its entry,
/// its return value at its exit.
enum Call {
    Entry(libc::c_long, u64),
    Exit(i64),
    Other,
}

/// Reads the system call at whose entry or exit `thread` stands.
fn system_call(thread: libc::pid_t) -> Call {
    let size = std::mem::size_of::<libc::ptrace_syscall_info>();
    // SAFETY: all-zero bytes are a `ptrace_syscall_info`. The request writes at most `size`
    // bytes into `info`, which outlives the call, and takes the size in the address slot.
    let (written, info) = unsafe {
        let mut info: libc::ptrace_syscall_info = std::mem::zeroed();
        let written = libc::ptrace(
            libc::PTRACE_GET_SYSCALL_INFO,
            thread,
            std::ptr::without_provenance_mut::<libc::c_void>(size),
            (&raw mut info).cast::<libc::c_void>(),
        );
        (written, info)
    };
    assert!(written > 0, "{}", io::Error::last_os_error());
    // SAFETY: `op` names the member of the union that the kernel filled.
    unsafe {
        if info.op == libc::PTRACE_SYSCALL_INFO_ENTRY {
            let entry = info.u.entry;
            let number = libc::c_long::try_from(entry.nr).unwrap_or(-1);
            Call::Entry(number, entry.args[1])
        } else if info.op == libc::PTRACE_SYSCALL_INFO_EXIT {
            Call::Exit(info.u.exit.sval)
        } else {
            Call::Other
        }
    }
}
