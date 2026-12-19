//! The close handler stores the number of its signal in `REQUESTED` through an async-signal-safe
//! atomic store. `Serving::installed_on` saves the inherited `sigaction` with its handler, flags and
//! mask, and opens the signal on the installing thread, so a SIGTERM sent to a process that
//! started with it blocked reaches the handler. `drop` runs on that thread. It blocks the
//! signal if it was blocked before the install, then restores the saved action.
//!
//! `Serving::try_installed` installs the guard on SIGTERM and sets the close handler for SIGINT
//! and SIGHUP, so an interrupt or a hangup requests the close as a SIGTERM does.
//! `Serving::try_installed` preserves `SIG_IGN` for either signal if the process inherited that
//! action. `drop` restores each action the guard replaced.

use std::io::Write;
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

/// The number of the signal that last requested the close, and 0 while none has.
static REQUESTED: AtomicI32 = AtomicI32::new(0);

/// Whether a [`Serving`] holds the SIGTERM disposition, or a [`Claim`] holds it ahead of one; at most one
/// of either does.
static ACTIVE: AtomicBool = AtomicBool::new(false);

extern "C" fn request_close(signal: libc::c_int) {
    REQUESTED.store(signal, Ordering::Relaxed);
}

/// `SA_RESTART` restarts eligible interrupted system calls after `request_close` returns.
fn closing() -> libc::sigaction {
    // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` writes the mask of that
    // storage; the handler performs one atomic store, which is async-signal-safe.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = request_close as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        action
    }
}

/// [`Serving::try_installed`] handles [`TERMINAL`] alongside `SIGTERM`.
const TERMINAL: [libc::c_int; 2] = [libc::SIGINT, libc::SIGHUP];

/// One signal of [`TERMINAL`] under the close handler, with the action the handler replaced.
struct Beside {
    signal: libc::c_int,
    /// The action `Serving`'s drop restores for `signal`.
    previous: MaybeUninit<libc::sigaction>,
}

impl Beside {
    /// On installation, `held` returns `Some(Beside)` containing the signal and its previous
    /// action. A signal whose action is `SIG_IGN` keeps that action, and `held` returns `None`.
    /// `held` preserves each thread's signal mask.
    ///
    /// # Errors
    ///
    /// `held` returns the OS error if `sigaction` fails to read or install an action.
    fn held(signal: libc::c_int) -> std::io::Result<Option<Self>> {
        let mut previous = MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: a null new action makes the call a read, and `previous` is writable storage for
        // one `sigaction` that receives the signal's action.
        if unsafe { libc::sigaction(signal, std::ptr::null(), previous.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the successful `sigaction` query initialized `previous`.
        if unsafe { previous.assume_init_ref() }.sa_sigaction == libc::SIG_IGN {
            return Ok(None);
        }
        // SAFETY: `closing` returns an initialized action, and `previous` is writable storage for
        // one `sigaction` that receives the action replaced.
        if unsafe { libc::sigaction(signal, &closing(), previous.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Some(Self { signal, previous }))
    }
}

/// The guard of one serving loop's signal: while it lives, the signal's action is the close
/// handler and the signal is open on the thread that installed it. The guard is neither `Send`
/// nor `Sync`, so its `drop` runs on that thread and changes that thread's mask.
pub(crate) struct Serving {
    #[cfg(test)]
    start: Instant,
    #[cfg(test)]
    limit: Duration,
    #[cfg(test)]
    reported: bool,
    signal: libc::c_int,
    /// The action the install replaced. The C library can leave part of the saved mask
    /// unwritten, so the guard keeps the saved action in `MaybeUninit<libc::sigaction>` and
    /// passes its pointer back to `sigaction` for restoration.
    previous: MaybeUninit<libc::sigaction>,
    /// Whether the installing thread had `signal` blocked when the install opened it.
    blocked: bool,
    /// Each `Some` entry holds the action to restore for a signal in [`TERMINAL`].
    beside: [Option<Beside>; 2],
    _thread: PhantomData<*const ()>,
}

/// If [`Serving`] implements `Send` or `Sync`, two implementations of one trait apply and the
/// lookup becomes ambiguous.
#[cfg(test)]
const _: () = {
    trait AmbiguousIfSend<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}
    let _ = <Serving as AmbiguousIfSend<_>>::item;
    trait AmbiguousIfSync<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}
    let _ = <Serving as AmbiguousIfSync<_>>::item;
};

pub(crate) fn only(signal: libc::c_int) -> libc::sigset_t {
    // SAFETY: all-zero bytes are a valid `sigset_t`, which `sigemptyset` empties and `sigaddset`
    // extends by `signal`; an invalid `signal` leaves the set empty.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, signal);
        set
    }
}

/// The refusal of a second holder of `ACTIVE`.
fn held() -> std::io::Error {
    std::io::Error::other("one serving loop owns SIGTERM at a time")
}

/// The hold of `ACTIVE` with no handler installed. While it lives no [`Serving`] stands and none installs,
/// so its holder sets the signal's action for the process and takes no live guard's handler away. Its drop
/// gives the hold back.
pub(crate) struct Claim(());

impl Drop for Claim {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Relaxed);
    }
}

impl Serving {
    /// Takes `ACTIVE` and installs nothing.
    ///
    /// # Errors
    ///
    /// `ErrorKind::Other` with the message `one serving loop owns SIGTERM at a time` while a guard or
    /// another claim holds `ACTIVE`, which stays with its holder.
    pub(crate) fn claimed() -> std::io::Result<Claim> {
        if ACTIVE.swap(true, Ordering::Relaxed) {
            return Err(held());
        }
        Ok(Claim(()))
    }

    pub(crate) fn start(limit: Duration) -> Self {
        #[cfg_attr(
            not(test),
            expect(unused_mut, reason = "only the test build records the limit")
        )]
        let mut serving = Self::installed();
        let _ = writeln!(
            std::io::stderr().lock(),
            "owner serving until {limit:?} or SIGTERM"
        );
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
            Err(held) if held.raw_os_error().is_none() => panic!("{held}"),
            Err(_) => panic!("SIGTERM accepts the close handler"),
        }
    }

    /// A [`Beside::held`] error drops the partially initialized `serving` guard before the caller
    /// receives the error.
    pub(crate) fn try_installed() -> std::io::Result<Self> {
        let mut serving = Self::installed_on(libc::SIGTERM)?;
        for (slot, signal) in TERMINAL.into_iter().enumerate() {
            serving.beside[slot] = Beside::held(signal)?;
        }
        Ok(serving)
    }

    /// `installed_on` acquires `ACTIVE`, clears `REQUESTED`, and installs the close handler
    /// before unblocking `signal` on the calling thread. A `signal` pending for the calling
    /// thread runs the handler inside the unblock. A `signal` pending for the process does so
    /// while every other thread blocks it and it stays pending until the handler receives it; a
    /// signal wait (`sigwait`, `sigwaitinfo`, `sigtimedwait`) or a `signalfd` read, blocking or
    /// nonblocking, on another thread can take it first. A handler run inside the unblock sets
    /// `REQUESTED` by the return of `installed_on`.
    ///
    /// # Errors
    ///
    /// - `ErrorKind::Other` with the message `one serving loop owns SIGTERM at a time` while
    ///   another guard, or a [`Claim`], holds `ACTIVE`; `ACTIVE` stays with that holder.
    /// - The installer returns the `sigaction` error number and releases `ACTIVE`.
    /// - The error number of a refused `pthread_sigmask`; the guard's drop attempts to restore the
    ///   saved action and releases `ACTIVE`.
    pub(super) fn installed_on(signal: libc::c_int) -> std::io::Result<Self> {
        #[cfg(test)]
        let start = Instant::now();
        if ACTIVE.swap(true, Ordering::Relaxed) {
            return Err(held());
        }
        REQUESTED.store(0, Ordering::Relaxed);
        let mut previous = MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: `closing` returns an initialized action, and `previous` is writable storage for
        // one `sigaction` that receives the action replaced.
        let installed = unsafe { libc::sigaction(signal, &closing(), previous.as_mut_ptr()) };
        if installed != 0 {
            let refused = std::io::Error::last_os_error();
            // No `Serving` exists yet to release the flag from `Drop`.
            ACTIVE.store(false, Ordering::Relaxed);
            return Err(refused);
        }
        let mut serving = Self {
            #[cfg(test)]
            start,
            #[cfg(test)]
            limit: Duration::MAX,
            #[cfg(test)]
            reported: false,
            signal,
            previous,
            blocked: false,
            beside: [None, None],
            _thread: PhantomData,
        };
        let mut kept = MaybeUninit::<libc::sigset_t>::zeroed();
        // SAFETY: `only` returns an initialized set, and `kept` is writable storage for one
        // `sigset_t` that receives the thread's earlier mask.
        let opened =
            unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &only(signal), kept.as_mut_ptr()) };
        if opened != 0 {
            // With `blocked` false, dropping `serving` attempts to restore the saved action, then
            // releases `ACTIVE`. The drop leaves the thread's mask as the refused `pthread_sigmask`
            // call left it.
            return Err(std::io::Error::from_raw_os_error(opened));
        }
        // SAFETY: `kept` is the storage `pthread_sigmask` filled with the thread's earlier mask.
        serving.blocked = unsafe { libc::sigismember(kept.as_ptr(), signal) } == 1;
        Ok(serving)
    }

    /// Whether a SIGTERM ended the loop: `keep` saw the request and printed the
    /// close line. A signal that arrives after the time limit ended the loop
    /// leaves this false, so a run that timed out keeps its completion checks.
    #[cfg(test)]
    pub(crate) fn signalled(&self) -> bool {
        self.reported
    }

    /// Whether a held signal arrived since the live [`Serving`] started, read
    /// by a loop that runs under a guard another scope holds.
    pub(crate) fn requested() -> bool {
        REQUESTED.load(Ordering::Relaxed) != 0
    }

    /// The name a close notice prints: `SIGINT` or `SIGHUP` where that signal last requested the
    /// close, and `SIGTERM` for every other value of `REQUESTED`.
    pub(crate) fn asked() -> &'static str {
        match REQUESTED.load(Ordering::Relaxed) {
            libc::SIGINT => "SIGINT",
            libc::SIGHUP => "SIGHUP",
            _ => "SIGTERM",
        }
    }

    #[cfg(test)]
    pub(crate) fn keep(&mut self) -> bool {
        if Self::requested() {
            if !self.reported {
                self.reported = true;
                eprintln!(
                    "close requested by {} after {:?}",
                    Self::asked(),
                    self.start.elapsed()
                );
            }
            return false;
        }
        self.start.elapsed() < self.limit
    }
}

impl Drop for Serving {
    /// Restores the action of each held signal of [`TERMINAL`]. Then blocks the guard's signal if
    /// it was blocked before the install, restores the saved action and releases the flag. The
    /// thread's other mask bits keep the values the thread gave them while the guard lived.
    fn drop(&mut self) {
        for beside in self.beside.iter().rev().flatten() {
            // SAFETY: `previous` is the storage `sigaction` filled in `Beside::held` with the action
            // the handler replaced, and a null old action is valid.
            unsafe {
                libc::sigaction(
                    beside.signal,
                    beside.previous.as_ptr(),
                    std::ptr::null_mut(),
                )
            };
        }
        if self.blocked {
            // SAFETY: `only` returns an initialized set, and a null old mask is valid.
            unsafe {
                libc::pthread_sigmask(libc::SIG_BLOCK, &only(self.signal), std::ptr::null_mut())
            };
        }
        // SAFETY: `previous` is the storage `sigaction` filled at the install with the handler,
        // flags and mask it replaced, and a null old action is valid.
        unsafe { libc::sigaction(self.signal, self.previous.as_ptr(), std::ptr::null_mut()) };
        ACTIVE.store(false, Ordering::Relaxed);
    }
}
