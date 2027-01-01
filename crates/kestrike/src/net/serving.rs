//! The close handler, which a guard installs for SIGTERM and for each of SIGINT and SIGHUP that it does not
//! find ignored, sets `REQUESTED` through an async-signal-safe atomic
//! store. `Serving::installed` saves the inherited `sigaction` with its handler, flags and
//! mask, and opens the signal on the installing thread, so a SIGTERM sent to a process that
//! started with it blocked reaches the handler. `drop` runs on that thread. It blocks the
//! signal if it was blocked before the install, then restores the saved action.
//!
//! EVERY-WORD: `request_close` sets `REQUESTED` before setting every stop word. A [`StopWord`]'s registration
//! clears its word and then reads `REQUESTED`, so the word is set after both registration and `request_close`
//! complete.

#[cfg(test)]
use std::io::Write;
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

static REQUESTED: AtomicBool = AtomicBool::new(false);

/// The number of the first signal whose handler asked for the close, 0 while none has.
static ASKED: AtomicI32 = AtomicI32::new(0);

/// Whether a [`Serving`] holds the SIGTERM disposition, or a [`Claim`] holds it ahead of one; at most one
/// of either does.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// SIGINT and SIGHUP, each with the name [`Serving::asked`] returns for it.
const TERMINAL: [(libc::c_int, &str); 2] = [(libc::SIGINT, "SIGINT"), (libc::SIGHUP, "SIGHUP")];

/// `WORDS` limits concurrent registrations and fixes the number of stop-word stores per `request_close` call.
const WORDS: usize = 16;

struct Place {
    taken: AtomicBool,
    word: AtomicBool,
}

static OWNERS: [Place; WORDS] = [const {
    Place {
        taken: AtomicBool::new(false),
        word: AtomicBool::new(false),
    }
}; WORDS];

extern "C" fn request_close(signal: libc::c_int) {
    let _ = ASKED.compare_exchange(0, signal, Ordering::Relaxed, Ordering::Relaxed);
    REQUESTED.store(true, Ordering::SeqCst);
    for place in &OWNERS {
        place.word.store(true, Ordering::SeqCst);
    }
}

fn close_action() -> libc::sigaction {
    // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` initializes its mask. The handler
    // performs one compare-exchange and [`WORDS`] + 1 stores on atomics, which are async-signal-safe.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = request_close as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        action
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
    terminal: [Option<(MaybeUninit<libc::sigaction>, bool)>; 2],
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

pub(crate) use crate::storage::device::connect::{ignore_terminal_signals, only, signals_ignored};

/// `opened` unblocks `signal` on the calling thread and returns whether that thread had it blocked.
///
/// # Errors
///
/// If `pthread_sigmask` fails, `opened` returns its error number as a `std::io::Error`.
fn opened(signal: libc::c_int) -> std::io::Result<bool> {
    let mut kept = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: `only` returns an initialized set, and `kept` is writable storage for one
    // `sigset_t` that receives the thread's earlier mask.
    let opened =
        unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &only(signal), kept.as_mut_ptr()) };
    if opened != 0 {
        return Err(std::io::Error::from_raw_os_error(opened));
    }
    // SAFETY: `kept` is the storage `pthread_sigmask` filled with the thread's earlier mask.
    Ok(unsafe { libc::sigismember(kept.as_ptr(), signal) } == 1)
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
    /// `ErrorKind::Other` with the message `one serving loop owns SIGTERM at a time` while `ACTIVE` is held:
    /// by an install on its way, by a live guard, by a guard's drop that has not ended or by another claim.
    /// `ACTIVE` stays with its holder.
    pub(crate) fn claimed() -> std::io::Result<Claim> {
        if ACTIVE.swap(true, Ordering::Relaxed) {
            return Err(held());
        }
        Ok(Claim(()))
    }

    #[cfg(test)]
    pub(crate) fn start(limit: Duration) -> Self {
        let mut serving = Self::installed();
        let _ = writeln!(std::io::stderr().lock(), "{}", serving.banner(limit));
        serving.start = Instant::now();
        serving.limit = limit;
        serving
    }

    pub(crate) fn banner(&self, limit: Duration) -> String {
        let mut banner = format!("owner serving until {limit:?} or SIGTERM");
        for (_, (_, name)) in self
            .terminal
            .iter()
            .zip(TERMINAL)
            .filter(|(saved, _)| saved.is_some())
        {
            banner.push_str(", ");
            banner.push_str(name);
        }
        banner
    }

    pub(crate) fn installed() -> Self {
        match Self::try_installed() {
            Ok(serving) => serving,
            Err(held) if held.raw_os_error().is_none() => panic!("{held}"),
            Err(_) => panic!("SIGTERM, SIGINT and SIGHUP accept the close handler"),
        }
    }

    pub(crate) fn try_installed() -> std::io::Result<Self> {
        let mut serving = Self::installed_on(libc::SIGTERM)?;
        serving.take_terminal()?;
        Ok(serving)
    }

    fn take_terminal(&mut self) -> std::io::Result<()> {
        let parked = signals_ignored();
        if *parked {
            return Ok(());
        }
        for (saved, (signal, _)) in self.terminal.iter_mut().zip(TERMINAL) {
            let mut inherited = MaybeUninit::<libc::sigaction>::zeroed();
            // SAFETY: a null new action makes the call a read, and `inherited` is writable storage for
            // one `sigaction` that receives the signal's action.
            if unsafe { libc::sigaction(signal, std::ptr::null(), inherited.as_mut_ptr()) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: `inherited` started as all-zero bytes, a valid `sigaction`, and the read wrote its
            // handler.
            if unsafe { inherited.assume_init_ref() }.sa_sigaction == libc::SIG_IGN {
                continue;
            }
            // SAFETY: `close_action` returns an initialized action, and a null old action is valid.
            if unsafe { libc::sigaction(signal, &close_action(), std::ptr::null_mut()) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let taken = saved.insert((inherited, false));
            taken.1 = opened(signal)?;
        }
        Ok(())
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
    /// - `ErrorKind::Other` with the message `one serving loop owns SIGTERM at a time` while `ACTIVE` is
    ///   held: by another install on its way, which can still fail, by a live guard, by a guard's drop that
    ///   has not ended, or by a [`Claim`]. `ACTIVE` stays with that holder, and the refusal says nothing of
    ///   the signal's action.
    /// - The installer returns the `sigaction` error number and releases `ACTIVE`.
    /// - The error number of a refused `pthread_sigmask`; the guard's drop attempts to restore the
    ///   saved action and releases `ACTIVE`.
    pub(super) fn installed_on(signal: libc::c_int) -> std::io::Result<Self> {
        #[cfg(test)]
        let start = Instant::now();
        if ACTIVE.swap(true, Ordering::Relaxed) {
            return Err(held());
        }
        REQUESTED.store(false, Ordering::Relaxed);
        ASKED.store(0, Ordering::Relaxed);
        let mut previous = MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: `close_action` returns an initialized action, and `previous` is writable storage for one
        // `sigaction` that receives the action replaced.
        let installed = unsafe { libc::sigaction(signal, &close_action(), previous.as_mut_ptr()) };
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
            terminal: [None; 2],
            _thread: PhantomData,
        };
        // With `blocked` false, dropping `serving` attempts to restore the saved action, then
        // releases `ACTIVE`. The drop leaves the thread's mask as the refused `pthread_sigmask`
        // call left it.
        serving.blocked = opened(signal)?;
        Ok(serving)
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

    pub(crate) fn asked() -> &'static str {
        // The handler attempts to record the signal in `ASKED` before storing `true` in `REQUESTED`.
        let first = match REQUESTED.load(Ordering::Acquire) {
            true => ASKED.load(Ordering::Relaxed),
            false => 0,
        };
        let named = TERMINAL.iter().find(|(signal, _)| *signal == first);
        named.map_or("SIGTERM", |(_, name)| name)
    }

    /// Whether the loop runs on: no SIGTERM yet and the limit not reached.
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
    fn drop(&mut self) {
        let parked = signals_ignored();
        for (saved, (signal, _)) in self.terminal.iter().zip(TERMINAL).rev() {
            let Some((inherited, blocked)) = saved else {
                continue;
            };
            if *blocked {
                // SAFETY: `only` returns an initialized set, and a null old mask is valid.
                unsafe {
                    libc::pthread_sigmask(libc::SIG_BLOCK, &only(signal), std::ptr::null_mut())
                };
            }
            if !*parked {
                // SAFETY: `inherited` is the storage `sigaction` filled in `take_terminal` with the
                // action of `signal`, and a null old action is valid.
                unsafe { libc::sigaction(signal, inherited.as_ptr(), std::ptr::null_mut()) };
            }
        }
        drop(parked);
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

/// Each `StopWord` reserves one table entry until drop.
pub struct StopWord(&'static Place);

#[cfg(test)]
thread_local! {
    /// Runs inside a registration on this thread, between the clear of the word and the read of `REQUESTED`.
    pub(super) static CLEARED: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

impl StopWord {
    /// Takes a free place, clears its word, then sets the word if `REQUESTED` reads set. The stores and the
    /// read are sequentially consistent: a handler that stored into the word ahead of the clear stored
    /// `REQUESTED` ahead of the read.
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Other` without an OS error number if the scan finds each place taken when checked.
    pub fn registered() -> std::io::Result<Self> {
        for place in &OWNERS {
            if place.taken.swap(true, Ordering::SeqCst) {
                continue;
            }
            place.word.store(false, Ordering::SeqCst);
            #[cfg(test)]
            if let Some(cleared) = CLEARED.get() {
                cleared();
            }
            if REQUESTED.load(Ordering::SeqCst) {
                place.word.store(true, Ordering::SeqCst);
            }
            return Ok(Self(place));
        }
        Err(std::io::Error::other(
            "every stop word of the process stands registered",
        ))
    }

    pub fn flag(&self) -> &AtomicBool {
        &self.0.word
    }
}

impl Drop for StopWord {
    fn drop(&mut self) {
        self.0.taken.store(false, Ordering::SeqCst);
    }
}

/// The stop request of a lab owner process: the guard of the process's SIGTERM, with SIGINT and SIGHUP where
/// neither was inherited ignored, and the flag its handler sets.
/// While the value lives, SIGTERM's action is the close handler and the signal is open on the thread that
/// installed it. The value is neither `Send` nor `Sync`: its drop runs on the installing thread, where it
/// blocks the signal again if that thread had it blocked and then tries to put back the action the install
/// replaced. The drop reports no failure of either call, so a refused one leaves the mask or the action as
/// the guard had it. At most one guard of the process holds the disposition, the crate's own serving guard
/// among them.
///
/// What stands behind the drop follows from those two calls. Where the restore took effect, a later SIGTERM
/// meets the action the install replaced, whatever it was, as the signal's delivery and the threads' masks
/// have it: the default action ends the process once a thread has the signal open, an ignored signal does
/// nothing, and a handler does what it does, which can be to end the process or, for the close handler that
/// an earlier guard's refused restore left as the action, to set the request word. Where the restore was
/// refused, the close handler stays the signal's action with no guard to read its flag. A caller that takes
/// custody of a device installs the guard ahead of that custody and keeps it until its last release has
/// ended.
///
/// A statement that checks the install's result and binds no guard drops the guard where the statement ends,
/// and the drop gives the signal up again. The type is `must_use`, so a build that denies unused values
/// refuses the statement that leaves the value unused, `LabStop::install()?;`, as the second block below
/// shows. It does not refuse `let _ = LabStop::install()?;`: the lint takes the value of a `let` statement
/// as used, and the pattern `_` binds nothing, so that statement compiles, drops the guard where it ends
/// and has the drop try to put back the replaced action. The guard holds the signal only while a binding
/// with a name keeps it, as `_stop` does in the first block. Both blocks are compiled where this item is,
/// under the lab cfg alone, so a run of the documentation's cases without that cfg holds neither:
///
/// ```no_run
/// #![deny(unused_must_use)]
/// fn held() -> std::io::Result<()> {
///     let _stop = kestrike::host::lab::LabStop::install()?;
///     Ok(())
/// }
/// ```
///
/// ```compile_fail
/// #![deny(unused_must_use)]
/// fn dropped() -> std::io::Result<()> {
///     kestrike::host::lab::LabStop::install()?;
///     Ok(())
/// }
/// ```
#[must_use = "a dropped guard no longer holds SIGTERM: keep it until the last release has ended"]
#[cfg(kestrike_lab)]
pub struct LabStop {
    /// The guard's [`StopWord`], which reserves one table entry until drop.
    word: StopWord,
    /// Its drop tries to put back the action the install replaced.
    _serving: Serving,
}

#[cfg(kestrike_lab)]
impl LabStop {
    /// Installs the close handler for SIGTERM and opens the signal on the calling thread. The install clears
    /// the flag; a SIGTERM pending for the thread runs the handler inside the install, so the flag can read set
    /// at the return.
    ///
    /// # Errors
    ///
    /// - `ErrorKind::Other`, with no error number, while the process's one registration is held: by another
    ///   install on its way, by a live guard, by a guard's drop that has not ended, or by the claim under which
    ///   a start of a hosted client's dataplane sets the signal's action. The refusal says nothing of that
    ///   action, which the holder may still install, fail to install or put back. The refused call returns no
    ///   guard and no flag, and it leaves a guard its caller already holds, with that guard's flag and the
    ///   request it reads, as they stood.
    /// - The error number of a refused `sigaction`, behind which the signal's action stands as it stood.
    /// - The error number of a refused `pthread_sigmask`, behind which the close handler was installed and
    ///   the install has tried to put the replaced action back, with no report of that attempt.
    /// - If [`StopWord::registered`] fails, `install` drops `serving` before returning the registration error.
    pub fn install() -> std::io::Result<Self> {
        let serving = Serving::try_installed()?;
        let word = StopWord::registered()?;
        Ok(Self {
            word,
            _serving: serving,
        })
    }

    /// The flag the handler sets: it reads `true` once a SIGTERM reached the handler since the install. The
    /// borrow ends with the guard, so no caller reads the flag through it behind the drop. The end of the
    /// borrow says nothing of the handler: one that a SIGTERM started ahead of the drop's restore can set the
    /// word behind the drop, and so can a later SIGTERM where that restore was refused. The word itself is
    /// the guard's own [`StopWord`], which [`StopWord::registered`] clears. A handler that a SIGTERM started on
    /// another thread under an earlier guard, this type's or the crate's own serving guard, can set the word
    /// behind that clear, so the flag of a later guard of one process can read a request that an earlier
    /// guard's handler took. A process with one guard in its whole life has no such handler. No count of
    /// guards dates a request to a guard's life: a SIGTERM that was pending for the installing thread when the
    /// install opened the signal reaches the handler inside the install, and the flag reads it, and one
    /// pending for the process does so while every other thread blocks it and no signal wait or `signalfd`
    /// read on another thread takes it first. A SIGTERM pending for another thread stays pending there, so a
    /// flag that reads unset at the install's return shows that no handler ran, and not that no SIGTERM is
    /// pending.
    pub fn flag(&self) -> &AtomicBool {
        self.word.flag()
    }
}

/// The stop request of a program that holds a hosted client: the guard of the process's SIGTERM, and of each of
/// SIGINT and SIGHUP that the install does not find ignored, with the record of which signal first asked the
/// program to stop. While the value lives, the action of each signal it took is the close handler, which sets
/// the record and ends no process, and the signal is open on the thread that installed the guard. The value is
/// neither `Send` nor `Sync`: its drop runs on the installing thread, where it blocks each signal again that the
/// thread had blocked and then tries to put back the action the install replaced. The drop reports no failure
/// of either call, so a refused one leaves the mask or the action as the guard had it. At most one guard of the
/// process holds the signals, the crate's own serving guard among them.
///
/// A program installs the guard ahead of its first custody, reads [`StopRequest::asked`] in its loop, leaves the
/// loop at a name, stops its client in ordinary code and keeps the guard until that stop has returned. Behind
/// the drop a signal meets the action the install replaced, and the default action of each of the three ends
/// the process with no stop. A park of a hosted client's runtime sets SIGINT and SIGHUP ignored for the process,
/// over the guard's handler as over any other, and the drop then leaves both as the park set them; SIGTERM
/// reaches the handler behind a park too, while the guard lives. An install behind such a park takes SIGTERM
/// alone.
///
/// A statement that checks the install's result and binds no guard drops the guard where the statement ends,
/// and so does `let _ = StopRequest::install()?;`, whose pattern binds nothing: the guard holds the signals only
/// while a binding with a name keeps it.
#[must_use = "a dropped guard no longer holds the stop signals: keep it until the client's stop has returned"]
pub struct StopRequest {
    /// Its drop tries to put back the actions the install replaced.
    _serving: Serving,
}

impl StopRequest {
    /// Installs the close handler for SIGTERM, and for each of SIGINT and SIGHUP whose action does not read
    /// ignored, and opens each signal it took on the calling thread. The install clears the record; a signal
    /// that was pending for the thread runs the handler inside the install, so [`StopRequest::asked`] can name
    /// it at the return.
    ///
    /// # Errors
    ///
    /// - `ErrorKind::Other`, with no error number, while the process's one registration is held: by another
    ///   install on its way, by a live guard, by a guard's drop that has not ended, or by the claim under which
    ///   a client program's start sets the signal's action. The refusal changes no action and no mask.
    /// - The error number of a refused `sigaction` or `pthread_sigmask`. Behind a refusal of SIGTERM's own
    ///   action the signals stand as they stood; behind every other one the install has tried to put back each
    ///   action it replaced, with no report of that attempt.
    pub fn install() -> std::io::Result<Self> {
        let serving = Serving::try_installed()?;
        Ok(Self { _serving: serving })
    }

    /// The name of the signal whose handler first recorded a request since the process's last install,
    /// `SIGTERM`, `SIGINT` or `SIGHUP`, and `None` while none has. The call reads the process's one record and
    /// borrows no guard, so a loop reads it under a guard that another frame holds. The record outlives the
    /// guard: behind the drop the call answers what the guard's life left, until the next install clears it,
    /// and in a process that never installed a guard it answers `None`. A signal that is pending and has not
    /// reached the handler is no request yet.
    pub fn asked() -> Option<&'static str> {
        Serving::requested().then(Serving::asked)
    }
}
