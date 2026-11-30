//! The SIGTERM handler sets `REQUESTED` through an async-signal-safe atomic
//! store. `Serving::installed` saves the inherited `sigaction` with its handler, flags and
//! mask, and `drop` restores it, so a process that inherited a non-default
//! action keeps it once the loop ends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

static REQUESTED: AtomicBool = AtomicBool::new(false);

/// Whether a [`Serving`] holds the SIGTERM disposition; at most one does.
static ACTIVE: AtomicBool = AtomicBool::new(false);

extern "C" fn request_close(_: libc::c_int) {
    REQUESTED.store(true, Ordering::Relaxed);
}

pub(crate) struct Serving {
    #[cfg(test)]
    start: Instant,
    #[cfg(test)]
    limit: Duration,
    #[cfg(test)]
    reported: bool,
    previous: libc::sigaction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallError {
    /// Another [`Serving`] holds the SIGTERM disposition and keeps its close request.
    Held,
    /// `sigaction` set `errno` to this value. The previous disposition remains in effect, and `installed_on`
    /// releases `ACTIVE` so another caller can retry.
    Sigaction(i32),
}

impl Serving {
    pub(crate) fn start(limit: Duration) -> Self {
        #[cfg_attr(
            not(test),
            expect(unused_mut, reason = "only the test build records the limit")
        )]
        let mut serving = Self::installed();
        eprintln!("owner serving until {limit:?} or SIGTERM");
        #[cfg(test)]
        {
            serving.start = Instant::now();
            serving.limit = limit;
        }
        serving
    }

    pub(crate) fn installed() -> Self {
        match Self::try_installed() {
            Ok(serving) => serving,
            Err(InstallError::Held) => panic!("one serving loop owns SIGTERM at a time"),
            Err(InstallError::Sigaction(_)) => panic!("SIGTERM accepts the close handler"),
        }
    }

    pub(crate) fn try_installed() -> Result<Self, InstallError> {
        Self::installed_on(libc::SIGTERM)
    }

    pub(super) fn installed_on(signal: libc::c_int) -> Result<Self, InstallError> {
        if ACTIVE.swap(true, Ordering::Relaxed) {
            return Err(InstallError::Held);
        }
        REQUESTED.store(false, Ordering::Relaxed);
        // SAFETY: the handler performs one atomic store, which is async-signal-safe; a zeroed
        // `sigaction` is a valid value to fill, and `previous` receives the action replaced.
        let (installed, previous) = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = request_close as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            let mut previous: libc::sigaction = std::mem::zeroed();
            (libc::sigaction(signal, &action, &mut previous), previous)
        };
        if installed != 0 {
            let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            // No `Serving` exists yet to release the flag from `Drop`.
            ACTIVE.store(false, Ordering::Relaxed);
            return Err(InstallError::Sigaction(errno));
        }
        Ok(Self {
            #[cfg(test)]
            start: Instant::now(),
            #[cfg(test)]
            limit: Duration::MAX,
            #[cfg(test)]
            reported: false,
            previous,
        })
    }

    /// Whether a SIGTERM ended the loop: `keep` saw the request and printed the
    /// close line. A signal that arrives after the time limit ended the loop
    /// leaves this false, so a run that timed out keeps its completion checks.
    #[cfg(test)]
    pub(crate) fn signalled(&self) -> bool {
        self.reported
    }

    /// Whether a SIGTERM arrived since the live [`Serving`] started, read
    /// by a loop that runs under a guard another scope holds.
    pub(crate) fn requested() -> bool {
        REQUESTED.load(Ordering::Relaxed)
    }

    /// Whether the loop runs on: no SIGTERM yet and the limit not reached.
    #[cfg(test)]
    pub(crate) fn keep(&mut self) -> bool {
        if REQUESTED.load(Ordering::Relaxed) {
            if !self.reported {
                self.reported = true;
                eprintln!(
                    "close requested by SIGTERM after {:?}",
                    self.start.elapsed()
                );
            }
            return false;
        }
        self.start.elapsed() < self.limit
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        // SAFETY: `drop` restores the handler, flags and mask saved by `Serving::installed`.
        unsafe { libc::sigaction(libc::SIGTERM, &self.previous, std::ptr::null_mut()) };
        ACTIVE.store(false, Ordering::Relaxed);
    }
}
