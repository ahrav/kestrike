//! The gate at the end of a process of the rig: a process that may still have a live controller does not end by
//! itself.
//!
//! - LIVE: [`attaching`] raises the process's count ahead of a line that attaches a controller, in a process
//!   whose gate is armed; five lines of the cell call it. A process with no armed gate counts nothing.
//!   [`unattached`] takes it back where that line answered an error and the registration's own count of devices
//!   stands where it stood, and [`shown`] takes it back at the proof of a stop. A step that fails behind the
//!   proof leaves it taken back, and every other answer leaves it raised.
//! - GATE: [`armed`] registers one exit function and one handler of `SIGABRT`, behind the library's own start
//!   and ahead of the first attach, so that both run ahead of each exit function that the start registered.
//!   With the count above zero each stands for good: the exit function parks by the connect module's `hold`,
//!   and the handler writes one fixed line and waits in `pause`, the two calls it makes beside its loads and
//!   its store. With the count at zero each returns, and the end goes on as it does with no gate.
//! - SIGNALS: [`signalled`] gives the same handler `SIGTERM`, `SIGINT`, `SIGHUP` and `SIGQUIT`, each where the
//!   default action stands and no other handler. An owner calls it ahead of its own handler of the stop
//!   request, which keeps its place for the time of the serving and whose drop puts the gate's back. With the
//!   gate armed and the count above zero the handler stands as it does at an abort. Otherwise it sets the
//!   default action again and raises the signal, so the process ends by that signal, with that status.
//! - THREAD: [`threaded`] makes one thread, ahead of the library's start, which seats its caller on the owner's
//!   processor: the thread keeps the processors that the process had ahead of that and leaves the owner's out
//!   of them, and it waits a second between two looks at its words unless a unit's bound is shorter than a
//!   half minute, so it does not wake on the owner's processor; it may wake on another that a run names. It
//!   acts behind a stand, and
//!   behind a stop that the owner took and that is not shown at half of the unit's stop bound. It asks the unit's manager for more time, lays the stop
//!   mark by `mark_written` until it stands, and writes [`PARKED`] beside it until it stands. Once it has asked,
//!   [`cut`] ends the cycle as a cut, also where the stop is shown later.
//!
//! The gate holds no end from outside: `SIGKILL`, another signal that the kernel acts on by ending the process,
//! the manager at its bound, and the kernel for want of memory end the process with its pages.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::super::super::connect::hold;
use super::extend::{Extending, NOTIFY_SOCKET};
use super::measure::{MARK_PAUSE, Stopped, mark_written};
use super::state;

/// The record that the gate's thread writes beside the stop mark: the boot, the start's ordinal where the owner
/// has one, and why the thread wrote it. `start`, `check` and `stop` end as a cut where it names the running
/// boot.
pub(crate) const PARKED: &str = "cell-parked";
/// The most bytes that a reader takes of [`PARKED`].
pub(crate) const PARKED_BYTES: usize = 1024;

/// The line of the exit function's stand, and of the record where the process stands.
pub(crate) const STANDS_AT_ITS_END: &str =
    "the process stands at its end: a controller of it is not shown stopped";
/// The record's word where a stop that the owner took runs past half of the unit's stop bound.
pub(crate) const STOP_RUNS_LONG: &str =
    "a stop ran past half of the unit's stop bound with a controller not shown stopped";
/// The line of the handler's stand at an abort, whole, as the handler writes it.
const STANDS_AT_ITS_ABORT: &[u8] = b"kestrike: the process stands at its abort: a controller of it is not shown stopped; custody stays held until the host is contained\n";
/// The line of the handler's stand at one of [`ENDING`], whole, as the handler writes it.
const STANDS_AT_A_SIGNAL: &[u8] = b"kestrike: the process stands at a signal to end it: a controller of it is not shown stopped; custody stays held until the host is contained\n";
/// The signals whose default action ends the process and that the gate's handler takes where that action
/// stands: the `SIGTERM` of the unit's manager, and the terminal's `SIGINT`, `SIGHUP` and `SIGQUIT`.
const ENDING: [libc::c_int; 4] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
/// The reason of a cycle that ends as a cut behind a shown stop.
pub(crate) const ASKED_AHEAD: &str =
    "the unit's manager was asked for more time ahead of the shown stop";

/// The shortest wait of the thread between two looks at its words; [`MARK_PAUSE`] is the longest.
const TICK: Duration = Duration::from_millis(50);

/// The controllers that this process attached, or may have attached, and has not seen stopped.
static LIVE: AtomicU32 = AtomicU32::new(0);
/// Whether the exit function or the handler stands.
static STANDS: AtomicBool = AtomicBool::new(false);
/// Whether the thread's asks to the unit's manager began.
static ASKED: AtomicBool = AtomicBool::new(false);
/// Whether [`armed`] registered the gate in this process.
static ARMED: Mutex<bool> = Mutex::new(false);
/// The gate's thread, once [`threaded`] made it.
static THREAD: Mutex<Option<std::thread::Thread>> = Mutex::new(None);
/// Whether the gate is registered, as [`attaching`] and the handler read it: ahead of that nothing is counted,
/// and a signal of [`ENDING`] ends the process as it does with no handler.
static GATED: AtomicBool = AtomicBool::new(false);
/// The directory and the boot of the last tenure's stop mark, with the start's ordinal where the owner has one.
static CUSTODY: Mutex<Option<Custody>> = Mutex::new(None);
/// The stop request and the stop bound of the unit that this process runs in.
static UNIT: Mutex<Option<Unit>> = Mutex::new(None);

#[derive(Clone)]
struct Custody {
    state: PathBuf,
    boot: String,
    ordinal: Option<u64>,
}

#[derive(Clone, Copy)]
struct Unit {
    stop_asked: fn() -> bool,
    bound: Duration,
}

/// Raises the count ahead of a line that can attach a controller, in a process whose gate is armed. The
/// cell's start arms the gate ahead of its first attach and attaches nothing where it cannot, so a process
/// with no gate is one that runs cases over a scripted driver, and it counts nothing: its cases share one
/// process, and a count that one of them left raised would answer for the others.
pub(crate) fn attaching() {
    if GATED.load(Ordering::SeqCst) {
        LIVE.fetch_add(1, Ordering::SeqCst);
    }
}

/// Takes the count back where a line that [`attaching`] stood ahead of answered an error and left no device
/// counted in its registration.
pub(crate) fn unattached() {
    taken_back();
}

/// Takes the count back at the proof of a controller's stop.
pub(crate) fn shown() {
    taken_back();
}

fn taken_back() {
    let mut live = LIVE.load(Ordering::SeqCst);
    while live > 0 {
        match LIVE.compare_exchange(live, live - 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return,
            Err(now) => live = now,
        }
    }
}

/// Whether a controller of this process may be live.
pub(crate) fn live() -> bool {
    LIVE.load(Ordering::SeqCst) > 0
}

/// The directory and the boot that the thread lays the stop mark with, as the tenure's custody begins.
pub(crate) fn custody(state: &Path, boot: &str) {
    let custody = Custody {
        state: state.to_owned(),
        boot: boot.to_owned(),
        ordinal: None,
    };
    *CUSTODY.lock().unwrap_or_else(PoisonError::into_inner) = Some(custody);
}

/// The ordinal of the start whose owner holds the custody that [`custody`] named.
pub(crate) fn named(ordinal: u64) {
    if let Some(custody) = &mut *CUSTODY.lock().unwrap_or_else(PoisonError::into_inner) {
        custody.ordinal = Some(ordinal);
    }
}

/// The stop request that the owner's signal handler sets, and the stop bound of the unit it runs in.
pub(crate) fn unit(stop_asked: fn() -> bool, bound: Duration) {
    *UNIT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Unit { stop_asked, bound });
    woken();
}

/// Ends the thread's wait, so that it looks at its words now.
fn woken() {
    if let Ok(thread) = THREAD.try_lock()
        && let Some(thread) = &*thread
    {
        thread.unpark();
    }
}

/// `stopped`, or the cut [`ASKED_AHEAD`] in the place of a clean stop once the thread's asks began: the unit's
/// manager would have ended that owner at its bound, so its cycle counts as no clean one.
pub(crate) fn cut(stopped: Stopped) -> Stopped {
    match stopped {
        Stopped::Clean if ASKED.load(Ordering::SeqCst) => {
            Stopped::Unfinished(ASKED_AHEAD.to_owned())
        }
        stopped => stopped,
    }
}

/// Makes the gate's thread, once in a process. A start calls it ahead of the library's start with `owner`, the
/// owner's processor, which the thread leaves out of its own where it has another.
///
/// # Errors
///
/// The thread that cannot be made, as text. The caller then starts no environment and attaches nothing.
pub(crate) fn threaded(owner: Option<u32>) -> Result<(), String> {
    let mut thread = THREAD.lock().unwrap_or_else(PoisonError::into_inner);
    if thread.is_some() {
        return Ok(());
    }
    let made = std::thread::Builder::new()
        .name("cell-gate".to_owned())
        .spawn(move || watched(owner));
    let made = made.map_err(|error| format!("the gate's thread: {:?}", error.kind()))?;
    *thread = Some(made.thread().clone());
    Ok(())
}

/// Registers the gate, once in a process, and makes its thread where [`threaded`] has not.
///
/// # Errors
///
/// The thread that cannot be made, the exit function or the handler that cannot be registered, as text. The
/// caller then attaches nothing.
pub(crate) fn armed() -> Result<(), String> {
    let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
    if *armed {
        return Ok(());
    }
    threaded(None)?;
    // SAFETY: `ended` is an `extern "C"` function that takes no argument, lives for the program, and never
    // unwinds: it parks or returns.
    if unsafe { libc::atexit(ended) } != 0 {
        return Err("the gate's exit function was not registered".to_owned());
    }
    // SAFETY: the action is [`action`]'s, and a null old action is valid.
    if unsafe { libc::sigaction(libc::SIGABRT, &action(aborted), std::ptr::null_mut()) } != 0 {
        return Err(unhandled());
    }
    signalled()?;
    GATED.store(true, Ordering::SeqCst);
    *armed = true;
    Ok(())
}

/// The action of a handler of the gate, with an empty mask and no flag.
fn action(handler: extern "C" fn(libc::c_int)) -> libc::sigaction {
    // SAFETY: all-zero bytes are a valid `sigaction`, `sigemptyset` initializes its mask, and the handler is
    // an `extern "C"` function of one integer that makes async-signal-safe calls alone.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        libc::sigemptyset(&raw mut action.sa_mask);
        action.sa_sigaction = handler as usize;
        action
    }
}

fn unhandled() -> String {
    format!(
        "the gate's handler: {:?}",
        std::io::Error::last_os_error().kind()
    )
}

/// Gives the gate's handler each signal of [`ENDING`] whose action is the default one. A signal that is
/// ignored, or that another handler holds, keeps its action: it does not end the process. An owner calls this
/// ahead of its own handler of the stop request, so that the drop of that handler puts the gate's back, and
/// [`armed`] calls it for a process with no such handler.
///
/// # Errors
///
/// The action of a signal that cannot be read or set, as text.
pub(crate) fn signalled() -> Result<(), String> {
    for signal in ENDING {
        if standing(signal).ok_or_else(unhandled)? != libc::SIG_DFL {
            continue;
        }
        // SAFETY: the action is [`action`]'s, and a null old action is valid.
        if unsafe { libc::sigaction(signal, &action(ending), std::ptr::null_mut()) } != 0 {
            return Err(unhandled());
        }
    }
    Ok(())
}

/// The handler word of the action that stands for `signal`, and none where the action cannot be read.
fn standing(signal: libc::c_int) -> Option<libc::sighandler_t> {
    // SAFETY: all-zero bytes are a valid `sigaction`, and `stands` is writable storage for the one that the read
    // fills; a null new action reads the action alone.
    unsafe {
        let mut stands: libc::sigaction = std::mem::zeroed();
        (libc::sigaction(signal, std::ptr::null(), &raw mut stands) == 0)
            .then_some(stands.sa_sigaction)
    }
}

/// Whether the action that stands for `signal` is the gate's handler of [`ENDING`], as a case reads it behind
/// an owner's end.
#[cfg(test)]
pub(crate) fn holds(signal: libc::c_int) -> bool {
    standing(signal) == Some(ending as extern "C" fn(libc::c_int) as usize)
}

/// The exit function: where a controller may be live it stands for good, behind one line.
extern "C" fn ended() {
    if live() {
        STANDS.store(true, Ordering::SeqCst);
        woken();
        hold(STANDS_AT_ITS_END);
    }
}

/// The handler of `SIGABRT`: where a controller may be live it writes its line and waits for good. It loads
/// and stores two atomics and calls `write` and `pause`, which a signal handler may call. Where no controller
/// may be live it returns, and the abort ends the process.
extern "C" fn aborted(_: libc::c_int) {
    if LIVE.load(Ordering::SeqCst) == 0 {
        return;
    }
    stood(STANDS_AT_ITS_ABORT)
}

/// The handler of each signal of [`ENDING`]: with the gate armed and a controller that may be live it writes its
/// line and waits for good, as [`aborted`] does. Otherwise it sets the signal's default action again and raises
/// the signal, two calls that a signal handler may make: the signal is delivered as the handler returns and
/// ends the process as it does with no handler.
extern "C" fn ending(signal: libc::c_int) {
    if GATED.load(Ordering::SeqCst) && LIVE.load(Ordering::SeqCst) > 0 {
        stood(STANDS_AT_A_SIGNAL)
    }
    // SAFETY: `SIG_DFL` selects the default action of `signal` alone, and `signal` and `raise` are
    // async-signal-safe.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

/// A handler's stand: one store, the write of `line`, and `pause` for good.
fn stood(line: &'static [u8]) -> ! {
    STANDS.store(true, Ordering::SeqCst);
    // SAFETY: `line` is a static byte string of `line.len()` bytes, and `write` is async-signal-safe.
    let _ = unsafe { libc::write(libc::STDERR_FILENO, line.as_ptr().cast(), line.len()) };
    loop {
        // SAFETY: `pause` takes no argument, is async-signal-safe, and returns only behind a handled signal.
        unsafe { libc::pause() };
    }
}

/// The thread's body: leaves `owner`, the owner's processor, out of its own where it has another, waits for a
/// stand or for a stop that runs long, then asks the unit's manager for more
/// time, lays the stop mark and writes [`PARKED`], each until it stands, and keeps the asks going for as long as
/// the process lives. It blocks the signals of [`ENDING`] on itself first, so that the handler's stand takes
/// another thread than the one that writes behind it.
fn watched(owner: Option<u32>) {
    // SAFETY: all-zero bytes are a valid `sigset_t`, `sigemptyset` and `sigaddset` initialize it, and a null old
    // mask is valid.
    unsafe {
        let mut ending: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut ending);
        for signal in ENDING {
            libc::sigaddset(&raw mut ending, signal);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &raw const ending, std::ptr::null_mut());
    }
    if let Some(owner) = owner.map(|owner| owner as usize)
        && owner < libc::CPU_SETSIZE as usize
    {
        let size = size_of::<libc::cpu_set_t>();
        // SAFETY: all-zero bytes are a valid `cpu_set_t` of `size` bytes, which the read fills for the calling
        // thread; `owner` is below the set's size, and the write gives the calling thread a set that holds a
        // processor.
        unsafe {
            let mut own: libc::cpu_set_t = std::mem::zeroed();
            let read = libc::sched_getaffinity(0, size, &raw mut own) == 0;
            if read && libc::CPU_ISSET(owner, &own) && libc::CPU_COUNT(&own) > 1 {
                libc::CPU_CLR(owner, &mut own);
                libc::sched_setaffinity(0, size, &raw const own);
            }
        }
    }
    let mut took: Option<Instant> = None;
    let why = loop {
        if STANDS.load(Ordering::SeqCst) {
            break STANDS_AT_ITS_END;
        }
        let unit = *UNIT.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(unit) = unit {
            if took.is_none() && (unit.stop_asked)() {
                took = Some(Instant::now());
            }
            if live() && took.is_some_and(|took| took.elapsed() >= unit.bound / 2) {
                break STOP_RUNS_LONG;
            }
        }
        let wait = unit.map_or(MARK_PAUSE, |unit| (unit.bound / 32).clamp(TICK, MARK_PAUSE));
        std::thread::park_timeout(wait);
    };
    let unit = *UNIT.lock().unwrap_or_else(PoisonError::into_inner);
    let asks = unit.map(|unit| {
        let socket = std::env::var_os(NOTIFY_SOCKET);
        Extending::begin(socket.as_deref(), unit.bound)
    });
    match &asks {
        Some(Ok(_)) => ASKED.store(true, Ordering::SeqCst),
        Some(Err(error)) => super::commands::told(format_args!(
            "the asks to extend the unit's stop timeout did not start: {:?}",
            error.kind()
        )),
        None => {}
    }
    let custody = loop {
        let custody = CUSTODY
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match custody {
            Some(custody) => break custody,
            None => std::thread::sleep(MARK_PAUSE),
        }
    };
    mark_written(
        &custody.state,
        || Some(custody.boot.clone()),
        || std::thread::sleep(MARK_PAUSE),
    );
    let record = parked_record(&custody.boot, custody.ordinal, why);
    let mut said = false;
    while let Err(error) = state::publish(&custody.state, PARKED, record.as_bytes()) {
        if !std::mem::replace(&mut said, true) {
            super::commands::told(format_args!(
                "{PARKED}: {:?}: the gate's thread writes it again",
                error.kind()
            ));
        }
        std::thread::sleep(MARK_PAUSE);
    }
    // The asks go on for as long as the process lives: `asks` is dropped nowhere.
    loop {
        std::thread::sleep(MARK_PAUSE);
    }
}

/// The line of [`PARKED`] for `boot`, `ordinal` and `why`.
pub(crate) fn parked_record(boot: &str, ordinal: Option<u64>, why: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({"boot_id": boot, "ordinal": ordinal, "park": why})
    )
}

/// The sentence of a command's cut over `dir` where [`PARKED`] names the boot that `boot` reads: the owner of
/// that directory stands over a stop that is not shown. A file that is missing, unread, malformed or of another
/// boot gives none, so nothing but a cut rests on it, and `boot` is read only where the file stands.
pub(crate) fn parked(dir: &Path, boot: impl FnOnce() -> Option<String>) -> Option<String> {
    let held = state::read_bounded(dir, PARKED, PARKED_BYTES).ok()??;
    let record: serde_json::Value = serde_json::from_slice(&held).ok()?;
    let boot = boot()?;
    if record["boot_id"].as_str() != Some(boot.as_str()) {
        return None;
    }
    let owner = match record["ordinal"].as_u64() {
        Some(ordinal) => format!("the owner of start {ordinal}"),
        None => "the owner".to_owned(),
    };
    let park = record["park"].as_str().unwrap_or("no reason is recorded");
    Some(format!(
        "{owner} stands over a stop that is not shown ({park}): {PARKED} names this boot, and nothing more is sent to this host"
    ))
}
