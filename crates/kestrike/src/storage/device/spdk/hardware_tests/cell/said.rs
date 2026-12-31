//! Cell commands can defer stderr output on a per-thread basis. Dropping the [`Deferred`] that opened a thread's
//! queue writes the queued lines, and so does dropping any [`Deferred`] of that thread during an unwind.
//!
//! A libtest harness that runs a selection of cases writes a case's name and its outcome to standard output in
//! separate writes, and a write of another thread between the two splits that line for a reader of the stream. In
//! such a harness each line of the cell goes to libtest's capture, so the harness's descriptors 1 and 2 carry
//! libtest's writes alone. A process started with `--exact`, `--nocapture` or `--no-capture`, or with
//! `RUST_TEST_NOCAPTURE` set to anything but `0`, is a command entry, a case's own child or a case run by name:
//! there each line of the cell goes to the process's descriptors. A command entry says so itself through
//! [`entered`], so its lines reach its descriptors under any words.

use std::cell::RefCell;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::marker::PhantomData;
use std::os::unix::fs::OpenOptionsExt;
use std::process::Stdio;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

thread_local! {
    static QUEUED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// `said` renders `line` before it borrows the queue, so a formatter that panics, calls `said` or drops a
/// [`Deferred`] finds the queue unborrowed.
pub(crate) fn said(line: std::fmt::Arguments<'_>) {
    let line = line.to_string();
    let unqueued = QUEUED.with_borrow_mut(|queued| match queued {
        Some(lines) => {
            lines.push(line);
            None
        }
        None => Some(line),
    });
    if let Some(line) = unqueued {
        written(&line);
    }
}

/// The lines that wait in the calling thread's queue, or none where no [`Deferred`] stands.
#[cfg(test)]
pub(crate) fn waiting() -> Vec<String> {
    QUEUED.with_borrow(|queued| queued.clone().unwrap_or_default())
}

const UNREAD: u8 = 0;
const HARNESS: u8 = 1;
const OWN: u8 = 2;

/// Where the cell's lines of this process go: `UNREAD` until the first line or child, then `HARNESS` or `OWN`.
static STREAMS: AtomicU8 = AtomicU8::new(UNREAD);

/// A command entry calls `entered` ahead of its first line. The process is then the entry's own whatever words
/// started it, so each line of the cell goes to its descriptors.
pub(crate) fn entered() {
    STREAMS.store(OWN, Ordering::Release);
}

/// Whether this process is a harness whose descriptors 1 and 2 carry libtest's writes alone.
fn harness() -> bool {
    let read = STREAMS.load(Ordering::Acquire);
    if read != UNREAD {
        return read == HARNESS;
    }
    let own = ["--exact", "--nocapture", "--no-capture"];
    let named = std::env::args_os().any(|word| own.iter().any(|flag| word == *flag));
    let uncaptured = std::env::var("RUST_TEST_NOCAPTURE").is_ok_and(|value| value != "0");
    let found = if named || uncaptured { OWN } else { HARNESS };
    match STREAMS.compare_exchange(UNREAD, found, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => found == HARNESS,
        Err(stands) => stands == HARNESS,
    }
}

/// `kept` returns `false` and writes nothing where the cell's lines go to this process's descriptors. In a harness
/// it prints `text` with `eprint!`, which libtest's capture of the calling case takes, and returns `true`. A thread
/// that holds no capture prints to standard error there, and a write that standard error refuses panics inside the
/// macro: `kept` ends that panic, so its caller continues.
pub(crate) fn kept(text: std::fmt::Arguments<'_>) -> bool {
    let kept = harness();
    if kept {
        let printed = std::panic::AssertUnwindSafe(|| eprint!("{text}"));
        let _ = std::panic::catch_unwind(printed);
    }
    kept
}

/// The standard error of a child that the cell's commands start: this process's own where the cell's lines go
/// to its descriptors, and none in a harness, whose standard error a child would otherwise write to.
pub(crate) fn child_error() -> Stdio {
    match harness() {
        true => Stdio::null(),
        false => Stdio::inherit(),
    }
}

/// `written` writes `line` and a line feed at once, past a deferral of the calling thread, and lets its caller
/// continue after a write or flush error of the error stream.
pub(crate) fn written(line: &dyn std::fmt::Display) {
    if kept(format_args!("{line}\n")) {
        return;
    }
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{line}").and_then(|()| err.flush());
}

/// Nested `Deferred` scopes share the outer scope's queue, which holds its lines in memory until the outer scope drops
/// or a scope drops during an unwind.
pub(crate) struct Deferred {
    outer: bool,
    _thread: PhantomData<*const ()>,
}

/// During unwind, a scope shares one stderr poll budget across its entire queue.
pub(crate) const UNWIND_WAIT: Duration = Duration::from_secs(1);

#[cfg(test)]
thread_local! {
    /// The callback lets tests consume pipe capacity after `poll` reports an event but before `sent` writes.
    pub(crate) static POLLED: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    pub(crate) static UNFLAGGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The error number a flagged write ends in, in the place of the write itself.
    pub(crate) static REFUSED: std::cell::Cell<Option<libc::c_int>> = const { std::cell::Cell::new(None) };
    /// What the last write of `sent` returned: its count, or -1 beside its error number.
    pub(crate) static MET: std::cell::Cell<Option<(isize, Option<libc::c_int>)>> = const { std::cell::Cell::new(None) };
    pub(crate) static AGAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

enum Sent {
    Wrote(usize),
    Full,
    Failed,
}

enum Second {
    Direct,
    Own(File),
}

/// For a character device or FIFO, `second` sets `O_NONBLOCK` on a separate open file description to preserve `out`'s status flags.
fn second(out: libc::c_int) -> Option<Second> {
    match kind(out)? {
        libc::S_IFCHR | libc::S_IFIFO => {
            let flags = libc::O_NONBLOCK | libc::O_NOCTTY;
            let again = format!("/proc/self/fd/{out}");
            let opened = OpenOptions::new()
                .write(true)
                .custom_flags(flags)
                .open(again);
            opened.ok().map(Second::Own)
        }
        _ => None,
    }
}

fn kind(out: libc::c_int) -> Option<libc::mode_t> {
    let mut found = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `found` is writable for one `stat` record.
    if unsafe { libc::fstat(out, found.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: a zero result means the kernel filled the whole record.
    Some(unsafe { found.assume_init() }.st_mode & libc::S_IFMT)
}

fn sent(out: libc::c_int, own: &mut Option<Second>, bytes: &[u8]) -> Sent {
    let retried = |error: &io::Error| {
        matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
        )
    };
    #[cfg(test)]
    let flagged = !UNFLAGGED.get();
    #[cfg(not(test))]
    let flagged = true;
    #[cfg(test)]
    if own.is_none() && AGAIN.get() {
        return Sent::Full;
    }
    if own.is_none() && flagged {
        let part = libc::iovec {
            iov_base: bytes.as_ptr().cast_mut().cast(),
            iov_len: bytes.len(),
        };
        #[cfg(test)]
        let planted = REFUSED.get();
        #[cfg(not(test))]
        let planted: Option<libc::c_int> = None;
        let (wrote, met) = match planted {
            Some(number) => (-1, io::Error::from_raw_os_error(number)),
            None => {
                // SAFETY: `part` names the readable range of `bytes` for the duration of the call, and the call reads that range alone.
                let wrote = unsafe { libc::pwritev2(out, &part, 1, -1, libc::RWF_NOWAIT) };
                (wrote, io::Error::last_os_error())
            }
        };
        #[cfg(test)]
        MET.set(Some((wrote, met.raw_os_error().filter(|_| wrote < 0))));
        // Another error, or a count of 0, says nothing of the stream: the second way writes with no flag and answers for it.
        match (usize::try_from(wrote), met) {
            (Ok(wrote), _) if wrote > 0 => return Sent::Wrote(wrote),
            (Err(_), error) if retried(&error) => return Sent::Full,
            _ => {}
        }
    }
    if own.is_none() {
        *own = second(out);
    }
    let wrote = match own {
        Some(Second::Own(file)) => file.write(bytes),
        Some(Second::Direct) => {
            // SAFETY: `bytes` is readable for `bytes.len()` bytes through the call, and `write` reads that range alone.
            let wrote = unsafe { libc::write(out, bytes.as_ptr().cast(), bytes.len()) };
            usize::try_from(wrote).map_err(|_| io::Error::last_os_error())
        }
        None => return Sent::Failed,
    };
    #[cfg(test)]
    MET.set(Some(match &wrote {
        Ok(wrote) => (*wrote as isize, None),
        Err(error) => (-1, error.raw_os_error()),
    }));
    match wrote {
        Ok(wrote) if wrote > 0 => Sent::Wrote(wrote),
        Err(error) if retried(&error) => Sent::Full,
        _ => Sent::Failed,
    }
}

/// `wait` sets one poll budget for all lines. Each poll event permits one write attempt of at most `PIPE_BUF` bytes. The return value counts each line with at least one byte written, including a partially written final line.
pub(crate) fn written_until(out: libc::c_int, lines: &[String], wait: Duration) -> usize {
    let began = Instant::now();
    // `poll` always reports regular files writable. Direct writes advance `out`'s offset by the number of bytes written.
    let mut own = (kind(out) == Some(libc::S_IFREG)).then_some(Second::Direct);
    for (whole, line) in lines.iter().enumerate() {
        let text = format!("{line}\n");
        let mut left = text.as_bytes();
        let taken = |left: &[u8]| whole + usize::from(left.len() < text.len());
        while !left.is_empty() {
            let room = wait.saturating_sub(began.elapsed());
            if room.is_zero() {
                return taken(left);
            }
            match super::tools::polled(out, libc::POLLOUT, room) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(_) => return taken(left),
            }
            #[cfg(test)]
            if let Some(mut between) = POLLED.take() {
                between();
                POLLED.set(Some(between));
            }
            let most = &left[..left.len().min(libc::PIPE_BUF)];
            match sent(out, &mut own, most) {
                Sent::Wrote(wrote) => left = &left[wrote..],
                Sent::Full => std::thread::sleep(room.min(Duration::from_millis(1))),
                Sent::Failed => return taken(left),
            }
        }
    }
    lines.len()
}
fn unwound(mut lines: Vec<String>) -> Vec<String> {
    if harness() {
        for line in &lines {
            let _ = kept(format_args!("{line}\n"));
        }
        return Vec::new();
    }
    let whole = written_until(libc::STDERR_FILENO, &lines, UNWIND_WAIT);
    lines.split_off(whole)
}

impl Deferred {
    pub(crate) fn begin() -> Self {
        let outer = QUEUED.with_borrow_mut(|queued| match queued {
            Some(_) => false,
            None => {
                *queued = Some(Vec::new());
                true
            }
        });
        Self {
            outer,
            _thread: PhantomData,
        }
    }
}

impl Drop for Deferred {
    fn drop(&mut self) {
        let unwinding = std::thread::panicking();
        if !(self.outer || unwinding) {
            return;
        }
        let lines = match self.outer {
            true => QUEUED.take(),
            false => QUEUED.with_borrow_mut(|queued| queued.as_mut().map(std::mem::take)),
        };
        let lines = lines.unwrap_or_default();
        if !unwinding {
            for line in lines {
                written(&line);
            }
            return;
        }
        // A nested scope returns the unwritten lines to the head of the queue; the outer scope drops them.
        let unwritten = unwound(lines);
        if !self.outer {
            QUEUED.with_borrow_mut(|queued| {
                if let Some(queued) = queued {
                    let later = std::mem::replace(queued, unwritten);
                    queued.extend(later);
                }
            });
        }
    }
}
