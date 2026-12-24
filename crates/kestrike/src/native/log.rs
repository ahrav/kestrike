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
//!   that returns a refusal, where no port exists, and in the environment's
//!   finish, behind the port's close. It waits at most [`LAST_LINES`] for
//!   the queue's thread to write what the queue holds, so a process that
//!   exits right behind either call has given a reader that drains its
//!   error stream the native lines the call produced. With the stream
//!   full it costs that time once, and the lines the queue then still
//!   holds are lost with the process.
//! - COUNTED: a line the queue refuses is counted, and the count goes out
//!   as one line, `kestrike: dropped N native log lines`, ahead of the next
//!   line the queue takes, where the dropped lines would have stood, or at
//!   the next [`written`].
//! - ORDER: the stream's lock orders the lines of every thread and of both
//!   libraries, and the queue's one writer keeps that order.
//! - FOR THE PROCESS: the destination is set up once, ahead of the first
//!   native call of the environment's initialization, and is never taken
//!   down. The stream stays open, and the queue and its thread live to the
//!   process's end, so a line a native library logs behind the
//!   environment's finish or at the process's exit is taken as well. Such
//!   a line stands behind every [`written`]: it is written only where the
//!   queue's thread runs before the process ends.
//!
//! In test and measure builds a hold of the hardware cell can open the
//! shim's stream ahead of the environment. Its buffer then takes both
//! libraries' lines, and [`install`] leaves it in place and builds no
//! destination.

use std::ffi::{c_char, c_int, c_long, c_void};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::handoff::Handoff;

/// Lines the queue holds at most, beside the one its thread is writing.
const LINES: usize = 1024;

/// The longest line the queue takes, in bytes: a pipe takes a write of at
/// most this length whole. A longer line is offered in parts of this
/// length.
const LINE_BYTES: usize = libc::PIPE_BUF;

/// The queue in front of the error stream, with the lines it refused since
/// the last count went out (COUNTED).
struct Queue {
    lines: Handoff,
    dropped: AtomicU64,
}

impl Queue {
    /// Offers the count of the lines dropped since the last count went
    /// out, where one stands. The count stands as dropped until the queue
    /// takes it. The caller holds the stream's lock.
    fn count(&self) {
        let mut lines = &self.lines;
        let dropped = self.dropped.load(Ordering::Acquire);
        if dropped > 0 {
            let count = format!("kestrike: dropped {dropped} native log lines\n");
            if lines.write(count.as_bytes()).is_ok() {
                self.dropped.fetch_sub(dropped, Ordering::AcqRel);
            }
        }
    }

    /// Takes `line` or counts it as dropped, without a wait, behind the
    /// count of the lines dropped ahead of it. The caller holds the
    /// stream's lock.
    fn offer(&self, line: &[u8]) {
        self.count();
        let mut lines = &self.lines;
        if lines.write(line).is_err() {
            self.dropped.fetch_add(1, Ordering::AcqRel);
        }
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
    fn flockfile(stream: *mut libc::FILE);
    fn funlockfile(stream: *mut libc::FILE);
}

/// The stream's write hook. It offers each line of `text` to the queue behind `cookie`, a line longer than [`LINE_BYTES`] in parts, and answers `len`, so the stream reads every write as taken (NO-WAIT). The C library calls it under the stream's lock, one call at a time (ORDER).
unsafe extern "C" fn wrote(cookie: *mut c_void, text: *const c_char, len: usize) -> isize {
    // SAFETY: `cookie` is the queue `open` leaked for this stream, and the C library passes `len` readable bytes at `text`.
    let (queue, text) = unsafe {
        (
            &*cookie.cast::<Queue>(),
            std::slice::from_raw_parts(text.cast::<u8>(), len),
        )
    };
    for line in text.split_inclusive(|byte| *byte == b'\n') {
        for part in line.chunks(LINE_BYTES) {
            queue.offer(part);
        }
    }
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
    let queue = Box::into_raw(Box::new(Queue {
        lines,
        dropped: AtomicU64::new(0),
    }));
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

/// Sets the destination up, once for the process, as the first pre-init hook of the environment's initialization: ahead of the first native call that can log (FOR THE PROCESS).
///
/// # Errors
///
/// The error number of a setup that failed, now or at the process's earlier attempt.
pub(super) fn install() -> Result<(), i32> {
    #[cfg(any(test, feature = "measure"))]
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

/// How long a process's last lines may take to reach its error stream ahead of an end: the longest [`written`] waits for the native libraries' lines behind a refused start and behind a finish, and the time the client program gives its own last lines behind its end record. One value serves both, so a start whose error stream does not drain pays one known time at each.
pub(super) const LAST_LINES: Duration = Duration::from_secs(2);

/// How long [`written`] sleeps between two reads of the queue's counts.
const LOOK: Duration = Duration::from_micros(200);

/// Waits until the queue's thread has written, or failed, every line the queue took, for at most [`LAST_LINES`], with the count of dropped lines offered first (ONE BOUNDED WAIT). An initialization that returns a refusal and the environment's finish call it, on their own thread, which polls no port there. With the error stream full it waits out its bound. With no destination it returns at once.
pub(super) fn written() {
    let Some(Ok(destination)) = DESTINATION.get() else {
        return;
    };
    // SAFETY: the stream stays open for the process, and its lock orders this count among the lines of every logging thread.
    unsafe {
        flockfile(destination.stream);
        destination.queue.count();
        funlockfile(destination.stream);
    }
    let began = Instant::now();
    loop {
        let tally = destination.queue.lines.tally();
        if tally.written + tally.failed >= tally.taken || began.elapsed() >= LAST_LINES {
            return;
        }
        std::thread::sleep(LOOK);
    }
}
