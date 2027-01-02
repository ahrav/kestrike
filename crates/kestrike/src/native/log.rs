//! The destination of the native libraries' log lines.
//!
//! SPDK and DPDK write a log line on the thread that produced it, to a C
//! stream. A line written to the process's error stream waits on that
//! stream's reader, with the thread and the stream's lock held. From the
//! environment's first pre-init hook on, both libraries log to one stream
//! of this module instead. Its write hands each line to a [`Handoff`] over
//! a duplicate of descriptor 2, which takes the line or refuses it without
//! a wait, and whose thread alone writes to the descriptor. DPDK is given
//! the stream as its log stream. SPDK reaches it through the shim's log
//! callback, which writes a line outside a hold to the stream DPDK's log
//! was given.
//!
//! Invariants owned by this module:
//!
//! - NO-WAIT: a line a native library logs to the stream, on any thread, is
//!   taken into the bounded queue or dropped. No write of a native line
//!   ever blocks a thread that polls a port: no logging thread waits on
//!   the error stream's reader, and none holds the stream's lock across a
//!   write to the descriptor.
//! - ONE BOUNDED WAIT: the one wait for the queue is [`written`], and it
//!   stands where the calling thread polls no port: in an initialization
//!   that returns a refusal, where no port exists, in the environment's
//!   finish, behind the port's close, and in the C boundary's start that
//!   is refused at its environment's stage, behind its echo of the log
//!   that stage kept. It waits at most [`LAST_LINES`] for
//!   the queue's thread to write what the queue holds, so a process that
//!   exits right behind such a call has given a reader that drains its
//!   error stream the native lines the call produced. With the stream
//!   full it costs that time once at each, and the lines the queue then
//!   still holds are lost with the process. The wait runs at every
//!   refusal of an initialization that runs under no hold of the native
//!   log, `Config` and
//!   `AlreadyInitialized` among them, which a hosted start does not reach:
//!   its own checks and its reservation stand ahead of the environment's.
//!   A refusal ahead of the first pre-init hook finds no destination, and
//!   the wait returns at once.
//! - COUNTED: a line the queue refuses is counted, a line whose entry gets
//!   no memory among them, and the count goes out
//!   as one line, `kestrike: dropped N native log lines`, ahead of the next
//!   line the queue takes, where the dropped lines would have stood, or at
//!   the next [`written`]. The count rides with that next line as one entry
//!   of the queue, taken or refused together, so a count never takes the
//!   slot of the line behind it; refused together, the count stays and
//!   rises by one. A line handed over in parts takes a slot for each part,
//!   and a count for each part the queue refuses. The count starts a line:
//!   behind an entry that ended no line, as the first part of a line whose
//!   last part the queue refused, it takes a line feed ahead of it. A count
//!   that stands as [`written`] begins is offered at each look of that
//!   wait, until the queue takes it or the wait ends.
//! - ORDER: the stream's lock orders the lines of every thread and of both
//!   libraries, and the queue's one writer keeps that order.
//! - FOR THE PROCESS: the destination is set up once, ahead of the first
//!   native call of the environment's initialization, and is never taken
//!   down. The stream stays open, and the queue and its thread live to the
//!   process's end, so a line a native library logs behind the
//!   environment's finish or at the process's exit is taken as well. Such
//!   a line stands behind every [`written`]: it is written only where the
//!   queue's thread runs before the process ends. The queue's thread takes
//!   the CPU set of the thread that set the destination up: where that
//!   thread was bound to one CPU ahead of the environment's initialization,
//!   as the owner program binds its polling thread, the queue's thread
//!   writes on that CPU. The write takes that CPU's time with no
//!   destination as well, where no hold stands: the thread that logs a
//!   line then writes it itself.
//!
//! One limit is the handoff's: a line the descriptor took a part of ends
//! the native log for the process's life. The handoff's thread writes no
//! line behind such a part, so each later line is taken and counted as
//! failed in the handoff's tally, which no count line reports.
//!
//! The shim's install, which the setup asks for its callback, also opens
//! the shim's own stream and starts the shim's writer thread. With the
//! destination's stream as DPDK's, no line reaches that stream, and the
//! shim's thread stands idle.
//!
//! A hold can open the shim's stream ahead of the environment: an
//! initialization that holds the native log through its native steps, as
//! the soak's acceptance mode does, and in test and measure builds a hold
//! of the hardware cell. The hold's buffer then takes both libraries'
//! lines, and [`install`] leaves the shim's stream in place and builds no
//! destination, in every build. Behind such a hold the shim's own queue
//! takes DPDK's lines, an unheld SPDK line is the shim's write to standard
//! error on the thread that logs it, and [`written`] waits for nothing.

use std::ffi::{c_char, c_int, c_long, c_void};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::env::Locked;
use super::handoff::Handoff;

/// Lines the queue holds at most, beside the one its thread is writing.
const LINES: usize = 1024;

/// The longest entry the queue takes, in bytes: a pipe takes a write of at
/// most this length whole.
pub(super) const LINE_BYTES: usize = libc::PIPE_BUF;

/// The room a count line takes ahead of the line it rides with, in bytes:
/// the line feed that ends an unfinished line ahead of it, the line's fixed
/// words and the twenty digits of the largest count.
const COUNT_BYTES: usize = 57;

/// The longest part of a line the stream offers, in bytes, so that a part
/// and a count ahead of it are one entry of at most [`LINE_BYTES`]. A
/// longer line is offered in parts of this length.
const PART_BYTES: usize = LINE_BYTES - COUNT_BYTES;

/// The queue in front of the error stream, with the lines it refused since
/// the last count went out (COUNTED) and whether the last entry it took
/// ended a line.
pub(super) struct Queue {
    lines: Handoff,
    dropped: AtomicU64,
    /// Whether the last entry the queue took ended in a line feed, read and
    /// written under the stream's lock. It reads true until the queue has
    /// taken an entry.
    ended: AtomicBool,
}

impl Queue {
    /// A queue over `lines` that has refused no line and taken none.
    pub(super) fn over(lines: Handoff) -> Self {
        Self {
            lines,
            dropped: AtomicU64::new(0),
            ended: AtomicBool::new(true),
        }
    }

    /// The count line for `dropped` lines, written into `room`, behind a
    /// line feed where the last entry the queue took ended no line, so
    /// that the count starts a line. The room stands in the caller's
    /// frame, so a count asks the allocator for nothing.
    fn counted<'a>(&self, dropped: u64, room: &'a mut [u8; COUNT_BYTES]) -> &'a [u8] {
        let ahead = if self.ended.load(Ordering::Acquire) {
            ""
        } else {
            "\n"
        };
        let mut rest = &mut room[..];
        // The room holds the longest count line, so the write takes it whole.
        let _ = writeln!(rest, "{ahead}kestrike: dropped {dropped} native log lines");
        let written = COUNT_BYTES - rest.len();
        &room[..written]
    }

    /// Offers the count of the lines dropped since the last count went
    /// out, where one stands, as an entry of its own: [`written`] calls it
    /// where no line follows. The count stands as dropped until the queue
    /// takes it. The caller holds the stream's lock.
    fn count(&self) {
        let dropped = self.dropped.load(Ordering::Acquire);
        if dropped == 0 {
            return;
        }
        let mut room = [0; COUNT_BYTES];
        if self.taken(self.counted(dropped, &mut room), &[]) {
            self.dropped.fetch_sub(dropped, Ordering::AcqRel);
            self.ended.store(true, Ordering::Release);
        }
    }

    /// Whether the queue took `count` and `line` behind it as one entry.
    fn taken(&self, count: &[u8], line: &[u8]) -> bool {
        self.lines.offer_behind(count, line).is_ok()
    }

    /// Takes `line`, of at most [`PART_BYTES`] bytes, or counts it as
    /// dropped, without a wait. Where lines were dropped ahead of it, their
    /// count rides with it as one entry, which the queue takes or refuses
    /// whole: a count offered by itself would take each slot a slow reader
    /// frees, and no line would get through. Refused together, the count
    /// stays and rises by one. A line whose entry gets no memory is
    /// dropped and counted as a line that finds the queue full is: the
    /// count is written into a room of this frame, and the entry's one
    /// copy is asked by a call that can fail, so no line ends the process
    /// for want of memory on the thread that logs it. The caller holds the
    /// stream's lock.
    pub(super) fn offer(&self, line: &[u8]) {
        let dropped = self.dropped.load(Ordering::Acquire);
        let taken = if dropped == 0 {
            self.taken(&[], line)
        } else {
            let mut room = [0; COUNT_BYTES];
            self.taken(self.counted(dropped, &mut room), line)
        };
        if !taken {
            self.dropped.fetch_add(1, Ordering::AcqRel);
            return;
        }
        if dropped > 0 {
            self.dropped.fetch_sub(dropped, Ordering::AcqRel);
        }
        self.ended.store(line.ends_with(b"\n"), Ordering::Release);
    }
}

/// The destination: the stream both libraries log to, and the queue its writes reach.
struct Destination {
    stream: *mut libc::FILE,
    queue: &'static Queue,
}

// SAFETY: the stream is used under its own lock alone, and the queue is shared by reference.
unsafe impl Send for Destination {}
// SAFETY: as for `Send`.
unsafe impl Sync for Destination {}

/// The process's destination, or the error number of the setup that failed (FOR THE PROCESS).
static DESTINATION: OnceLock<Result<Destination, i32>> = OnceLock::new();

/// The C library's `cookie_io_functions_t`: the four hooks of a stream that `fopencookie` opens.
#[repr(C)]
struct Hooks {
    read: Option<unsafe extern "C" fn(*mut c_void, *mut c_char, usize) -> isize>,
    write: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize) -> isize>,
    seek: Option<unsafe extern "C" fn(*mut c_void, *mut c_long, c_int) -> c_int>,
    close: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
}

unsafe extern "C" {
    fn fopencookie(cookie: *mut c_void, mode: *const c_char, hooks: Hooks) -> *mut libc::FILE;
}

/// The stream's write hook. It offers each line of `text` to the queue behind `cookie`, a line longer than [`PART_BYTES`] in parts, and answers `len`, so the stream reads every write as taken (NO-WAIT). The C library calls it under the stream's lock, one call at a time (ORDER). It leaves the caller's `errno` as it found it, as the shim's hook for DPDK's stream does, so a native caller that reads `errno` behind its own log line reads its own error.
unsafe extern "C" fn wrote(cookie: *mut c_void, text: *const c_char, len: usize) -> isize {
    // SAFETY: the C library gives the calling thread an `errno` it can read and write.
    let entered = unsafe { *libc::__errno_location() };
    // SAFETY: `cookie` is the queue `open` leaked for this stream, and the C library passes `len` readable bytes at `text`.
    let (queue, text) = unsafe {
        (
            &*cookie.cast::<Queue>(),
            std::slice::from_raw_parts(text.cast::<u8>(), len),
        )
    };
    for line in text.split_inclusive(|byte| *byte == b'\n') {
        for part in line.chunks(PART_BYTES) {
            queue.offer(part);
        }
    }
    // SAFETY: as for the read above.
    unsafe { *libc::__errno_location() = entered };
    len.cast_signed()
}

/// Opens the destination and makes its stream the one both libraries log to.
///
/// # Errors
///
/// The error number of the step that failed: the duplication of descriptor 2, the start of the queue's thread, or `ENOMEM` for a stream that did not open. Nothing of the native libraries is changed then.
fn open() -> Result<Destination, i32> {
    let code = |error: std::io::Error| error.raw_os_error().unwrap_or(libc::EIO);
    let error = std::io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .map_err(code)?;
    let lines =
        Handoff::over(File::from(error), "kestrike-log", LINES, LINE_BYTES).map_err(code)?;
    let queue = Box::into_raw(Box::new(Queue::over(lines)));
    let hooks = Hooks {
        read: None,
        write: Some(wrote),
        seek: None,
        close: None,
    };
    // SAFETY: the mode is a C string, and the queue is leaked for the process, so it outlives the stream, which is never closed.
    let stream = unsafe { fopencookie(queue.cast(), c"w".as_ptr(), hooks) };
    if stream.is_null() {
        // SAFETY: the pointer came from `Box::into_raw` above, and no stream names it.
        drop(unsafe { Box::from_raw(queue) });
        return Err(libc::ENOMEM);
    }
    // SAFETY: the stream is open and no thread uses it yet. The caller holds the process's latch and has made no native call, so no thread logs while the shim installs its callback and DPDK takes the stream. The hold ends at once: it is taken for the shim's one install alone.
    unsafe {
        libc::setvbuf(stream, std::ptr::null_mut(), libc::_IONBF, 0);
        sys::spdk_sys_log_hold();
        sys::spdk_sys_log_release();
        sys::rte_openlog_stream(stream.cast());
    }
    // SAFETY: the queue stays allocated for the process.
    let queue = unsafe { &*queue };
    Ok(Destination { stream, queue })
}

/// Sets the destination up, once for the process, as the first pre-init hook of the environment's initialization: ahead of the first native call that can log (FOR THE PROCESS). Where a hold opened the shim's stream ahead of the environment, that stream stays the libraries' and no destination is built, in every build.
///
/// # Errors
///
/// The error number of a setup that failed, now or at the process's earlier attempt.
pub(super) fn install() -> Result<(), i32> {
    // SAFETY: the call reads the shim's own state under the shim's lock.
    if DESTINATION.get().is_none() && !unsafe { sys::spdk_sys_log_stream() }.is_null() {
        return Ok(());
    }
    match DESTINATION.get_or_init(open) {
        Ok(_) => Ok(()),
        Err(code) => Err(*code),
    }
}

/// The destination's stream, once [`install`] has set it up.
pub(super) fn stream() -> Option<*mut sys::FILE> {
    match DESTINATION.get() {
        Some(Ok(destination)) => Some(destination.stream.cast()),
        _ => None,
    }
}

/// Whether `stream` is the destination's and the last entry its queue took ended no line, with no count standing: an echo then starts its first line with a line feed. Where a count stands, the count's own line feed ends that line. The caller holds the stream's lock.
pub(super) fn unfinished(stream: *mut libc::FILE) -> bool {
    let Some(Ok(destination)) = DESTINATION.get() else {
        return false;
    };
    destination.stream == stream
        && destination.queue.dropped.load(Ordering::Acquire) == 0
        && !destination.queue.ended.load(Ordering::Acquire)
}

/// How long a process's last lines may take to reach its error stream ahead of an end: the longest [`written`] waits for the native libraries' lines behind a refused start and behind a finish, and the time the client program gives its own last lines behind its end record. One value serves both, so a start whose error stream does not drain pays one known time at each.
pub(super) const LAST_LINES: Duration = Duration::from_secs(2);

/// How long [`written`] sleeps between two reads of the queue's counts. The sleep is `nanosleep`, called directly ([`pause`](crate::bind::pause)), and its refusal is dropped: where the host's system call policy refuses it, the wait reads the counts again at once, to the same bound. The standard library's sleep panics at such a refusal, and a start whose initialization failed makes this wait between that failure and its hold, where a panic asks the host for memory and a build whose panics abort ends the process.
const LOOK: Duration = Duration::from_micros(200);

/// Waits until the queue's thread has written, or failed, every line the queue took, for at most [`LAST_LINES`]. A count of dropped lines that stands is offered at each look, under the stream's lock, until the queue takes it, and the wait ends ahead of its bound only where no count stands (ONE BOUNDED WAIT, COUNTED). An initialization that returns a refusal, the environment's finish and the C boundary's start refused at its environment's stage call it, on their own thread, which polls no port there. With the error stream full it waits out its bound. With no destination it returns at once.
pub(super) fn written() {
    let Some(Ok(destination)) = DESTINATION.get() else {
        return;
    };
    let queue = destination.queue;
    let began = Instant::now();
    loop {
        if queue.dropped.load(Ordering::Acquire) > 0 {
            // SAFETY: the stream stays open for the process, and its lock orders this count among the lines of every logging thread.
            let _locked = unsafe { Locked::new(destination.stream) };
            queue.count();
        }
        let counted = queue.dropped.load(Ordering::Acquire) == 0;
        let tally = queue.lines.tally();
        let settled = counted && tally.written + tally.failed >= tally.taken;
        if settled || began.elapsed() >= LAST_LINES {
            return;
        }
        let _refused = crate::bind::pause(LOOK);
    }
}

/// Ends the process with `status` behind the native libraries' last lines, which it gives [`LAST_LINES`] at the most. It
/// runs no exit handler and no destructor: one of the native library's could close a device, or give back the memory
/// that the device may still write.
pub fn leave(status: u8) -> ! {
    written();
    // SAFETY: `_exit` takes any status and runs no handler and no destructor of the process.
    unsafe { libc::_exit(status.into()) }
}
