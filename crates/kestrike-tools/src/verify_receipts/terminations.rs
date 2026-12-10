//! [`Terminations`] is the verifier's scoped record of SIGINT, SIGTERM and SIGHUP.
//! [`Terminations::install`] keeps `SIG_IGN` and installs [`record`] for each other signal of the
//! three, and [`record`] keeps the first signal it receives. The holder reads the record through
//! [`Terminations::recorded`], stops the child it started, removes what it made, and ends the
//! guard.
//!
//! [`Terminations::end`] sets each caught signal to the action `install` read for it, with that
//! action's flags and mask, and clears the record. For a recorded signal whose restored action
//! is `SIG_DFL`, `end` unblocks and raises the signal, and calls `abort` if the raise returns.
//! For a recorded signal whose restored action is a handler, `end` raises the signal; if the
//! calling thread blocks the signal, the signal remains pending.
//!
//! A guard holds [`STANDING`] from its install to its end, so one guard stands in a process at a
//! time. If masking succeeds, `end` blocks the three signals in the calling thread while it
//! restores the actions and reads the record. That orders the read behind every call of
//! [`record`] on the calling thread, and a caught signal directed to the calling thread during
//! the block stays pending until that thread unblocks it. If restoration succeeds, the restored
//! action applies on delivery. A call of [`record`] on another thread can store its signal after
//! the read; [`Terminations::recorded`] then returns that signal until the next `install` clears
//! it. The tool starts its reader threads with the three signals blocked, so the calling thread
//! is the one thread that runs [`record`] there.

use std::io;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::process::{self, SIGNALS};

/// The first signal [`record`] received since the last clear, or 0.
static RECORDED: AtomicI32 = AtomicI32::new(0);

/// The lock a guard holds from its install to its end.
static STANDING: Mutex<()> = Mutex::new(());

/// `record` stores `signal` in [`RECORDED`] when it holds 0. The one compare-exchange of an
/// atomic is async-signal-safe.
extern "C" fn record(signal: libc::c_int) {
    let _ = RECORDED.compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);
}

/// `acted` sets the action of `signal` to `new`, or only reads it for `None`, and returns the
/// action `sigaction` reports as the previous one.
fn acted(signal: i32, new: Option<&libc::sigaction>) -> io::Result<libc::sigaction> {
    // SAFETY: all-zero bytes are a valid `sigaction`, which the call overwrites with the previous
    // action. `new` is null or points at an initialized action, and both outlive the call.
    unsafe {
        let mut stood: libc::sigaction = std::mem::zeroed();
        let new = new.map_or(std::ptr::null(), std::ptr::from_ref);
        if libc::sigaction(signal, new, &raw mut stood) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(stood)
    }
}

/// `restored` sets each signal of `caught` to its paired action, last caught first, attempts
/// every one, and returns the first error.
fn restored(caught: &[(i32, libc::sigaction)]) -> io::Result<()> {
    let mut first = Ok(());
    for (signal, stood) in caught.iter().rev() {
        first = first.and(acted(*signal, Some(stood)).map(drop));
    }
    first
}

/// A standing guard: each signal it caught with the action `install` replaced, in the order of
/// [`SIGNALS`].
#[must_use = "the handlers stand until the guard's end or its drop"]
pub struct Terminations {
    caught: Option<Vec<(i32, libc::sigaction)>>,
    _standing: MutexGuard<'static, ()>,
}

impl Terminations {
    /// `install` takes [`STANDING`], stores 0 in [`RECORDED`] and installs [`record`] for each
    /// of [`SIGNALS`] whose action is not `SIG_IGN`. The installed action carries `SA_RESTART`
    /// and an empty mask, so the kernel adds only the delivered signal to the mask of the thread
    /// that runs [`record`]. `install` leaves the calling thread's signal mask as it is.
    /// `install` waits for [`STANDING`] while a guard of another thread holds it; a thread that
    /// holds a guard must end it before calling `install` again.
    ///
    /// # Errors
    ///
    /// If reading or changing an action fails, `install` returns that error after its guard's
    /// drop attempts to restore each action it changed.
    pub fn install() -> io::Result<Self> {
        let standing = STANDING.lock().unwrap_or_else(PoisonError::into_inner);
        RECORDED.store(0, Ordering::SeqCst);
        let mut guard = Self {
            caught: Some(Vec::with_capacity(SIGNALS.len())),
            _standing: standing,
        };
        // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` initializes its mask.
        let handler = unsafe {
            let mut handler: libc::sigaction = std::mem::zeroed();
            handler.sa_sigaction = record as extern "C" fn(libc::c_int) as libc::sighandler_t;
            handler.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&raw mut handler.sa_mask);
            handler
        };
        for signal in SIGNALS {
            if acted(signal, None)?.sa_sigaction == libc::SIG_IGN {
                continue;
            }
            let stood = acted(signal, Some(&handler))?;
            guard.caught.get_or_insert_default().push((signal, stood));
        }
        Ok(guard)
    }

    pub fn recorded() -> Option<i32> {
        Some(RECORDED.load(Ordering::SeqCst)).filter(|&signal| signal != 0)
    }

    /// `end` performs the signal handoff and releases [`STANDING`].
    ///
    /// # Errors
    ///
    /// `end` returns the first error of these steps, in this order: the change of the calling
    /// thread's mask, the restoration of an action, and the handoff of a recorded signal. It
    /// attempts every restoration whether or not the mask changed or an earlier one failed, and
    /// it attempts the handoff of a recorded signal in `caught` regardless of restoration
    /// errors: it emulates the default handler for a saved `SIG_DFL` action and raises the
    /// signal otherwise.
    pub fn end(mut self) -> io::Result<()> {
        self.close()
    }

    fn close(&mut self) -> io::Result<()> {
        let Some(caught) = self.caught.take() else {
            return Ok(());
        };
        let read = || (restored(&caught), RECORDED.swap(0, Ordering::SeqCst));
        let mut inside = None;
        let masked = process::blocked(|| inside = Some(read()));
        let (restored, signal) = inside.unwrap_or_else(read);
        let stood = caught.iter().find(|(caught, _)| *caught == signal);
        let Some((_, stood)) = stood else {
            return masked.and(restored);
        };
        let handed = if stood.sa_sigaction == libc::SIG_DFL {
            signal_hook::low_level::emulate_default_handler(signal)
        } else {
            signal_hook::low_level::raise(signal)
        };
        masked.and(restored).and(handed)
    }
}

impl Drop for Terminations {
    fn drop(&mut self) {
        let _ = self.close();
    }
}
