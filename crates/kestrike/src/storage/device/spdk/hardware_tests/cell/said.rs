//! Cell commands can defer stderr output on a per-thread basis.
//!
//! A libtest harness that runs a selection of cases writes a case's name and its outcome to standard output in
//! separate writes, and a write of another thread between the two splits that line for a reader of the stream. In
//! such a harness each line of the cell goes to libtest's capture, so the harness's descriptors 1 and 2 carry
//! libtest's writes alone. A process started with `--exact`, `--nocapture` or `--no-capture`, or with
//! `RUST_TEST_NOCAPTURE` set to anything but `0`, is a command entry, a case's own child or a case run by name:
//! there each line of the cell goes to the process's descriptors. A command entry says so itself through
//! [`entered`], so its lines reach its descriptors under any words.

use std::cell::RefCell;
use std::io::Write;
use std::marker::PhantomData;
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

pub(crate) struct Deferred {
    outer: bool,
    _thread: PhantomData<*const ()>,
}

/// During unwind, a scope shares one stderr poll budget across its entire queue.
pub(crate) const UNWIND_WAIT: Duration = Duration::from_secs(1);

/// `written_until` shares `wait` across all polls of `out`. Each write follows a poll that reported an event and carries at most `PIPE_BUF` bytes. A write can block past `wait` if `out` holds less room than the write or another writer takes the available room after the poll. The return value counts the complete lines written.
pub(crate) fn written_until(out: libc::c_int, lines: &[String], wait: Duration) -> usize {
    let began = Instant::now();
    for (whole, line) in lines.iter().enumerate() {
        let text = format!("{line}\n");
        let mut left = text.as_bytes();
        while !left.is_empty() {
            let room = wait.saturating_sub(began.elapsed());
            match super::tools::polled(out, libc::POLLOUT, room) {
                Ok(true) => {}
                Ok(false) if !room.is_zero() => continue,
                _ => return whole,
            }
            let most = &left[..left.len().min(libc::PIPE_BUF)];
            // SAFETY: `most` is readable for `most.len()` bytes through the call, and `write` reads that range alone.
            let wrote = unsafe { libc::write(out, most.as_ptr().cast(), most.len()) };
            match usize::try_from(wrote) {
                Ok(wrote) if wrote > 0 => left = &left[wrote..],
                _ => return whole,
            }
        }
    }
    lines.len()
}

/// In a harness, `unwound` passes every line to `kept` and returns an empty vector. Otherwise it returns the suffix starting with the first incomplete line, including any prefix already written to stderr.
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
