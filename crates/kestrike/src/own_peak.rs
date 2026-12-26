//! A runner-launched test executable reports its own peak resident memory at
//! normal exit.
//!
//! The tools crate's `peak-rss run` names a file in `PEAK_RSS_OWN` and its
//! process ID in `PEAK_RSS_RUNNER`. [`arrange`] runs from `.init_array` and
//! registers [`write_own`] with `atexit` where both are set and the runner is
//! this process's parent. `write_own` formats `ru_maxrss` from
//! `getrusage(RUSAGE_SELF)` with [`line`] and sends the result to the
//! existing file in one `write`.
//!
//! `RUSAGE_SELF` counts this process alone. The runner's wait reports the
//! largest peak RSS across the test process and the descendants whose usage
//! the test process collected through `wait`. A compiler whose usage the test
//! collects can raise the runner's maximum.
//!
//! Invariant: only the process the runner started writes the file. The
//! parent-PID check restricts registration to a direct child of the named
//! runner. `write_own` writes only under the process ID that registered it,
//! so a forked child in the same PID namespace returns early. The file stays empty if a signal
//! terminates the test process or the process exits without running its
//! `atexit` handlers, and the runner records an empty file as a missing
//! figure.
//!
//! `arrange` sets glibc's trim threshold to [`TRIM_THRESHOLD`] to reduce the
//! process's own peak RSS.

use std::ffi::CStr;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

/// The NUL-terminated path [`write_own`] opens. The registering process
/// retains the path until exit.
static PLACE: AtomicPtr<libc::c_char> = AtomicPtr::new(std::ptr::null_mut());

/// The process ID under which [`arrange`] registered [`write_own`].
static REGISTERED: AtomicI32 = AtomicI32::new(0);

/// The length of [`line`]'s buffer: the 20 digits of `u64::MAX` and a line
/// feed.
pub(crate) const LINE_MAX: usize = 21;

/// glibc's initial trim threshold in bytes. `mallopt` with this value keeps the threshold fixed.
#[cfg(target_env = "gnu")]
const TRIM_THRESHOLD: libc::c_int = 128 << 10;

/// `process_id` accepts one to ten ASCII digits representing a positive
/// `pid_t`.
pub(crate) fn process_id(text: &[u8]) -> Option<libc::pid_t> {
    if !(1..=10).contains(&text.len()) {
        return None;
    }
    let mut id: libc::pid_t = 0;
    for byte in text {
        let digit = byte.checked_sub(b'0').filter(|digit| *digit <= 9)?;
        id = id.checked_mul(10)?.checked_add(libc::pid_t::from(digit))?;
    }
    (id > 0).then_some(id)
}

/// `line` returns the decimal digits of `peak` and a line feed at the
/// buffer's end, with the index of the first digit.
pub(crate) fn line(mut peak: u64) -> ([u8; LINE_MAX], usize) {
    let mut bytes = [0; LINE_MAX];
    let mut first = LINE_MAX - 1;
    bytes[first] = b'\n';
    loop {
        first -= 1;
        bytes[first] = b'0' + (peak % 10) as u8;
        peak /= 10;
        if peak == 0 {
            return (bytes, first);
        }
    }
}

extern "C" fn write_own() {
    let place = PLACE.load(Ordering::Relaxed);
    // SAFETY: `getpid` has no caller-side preconditions.
    if place.is_null() || unsafe { libc::getpid() } != REGISTERED.load(Ordering::Relaxed) {
        return;
    }
    let mut usage = MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `getrusage` writes one `rusage` through a pointer to `usage`.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return;
    }
    // SAFETY: `getrusage` returned 0, so it filled `usage`.
    let Ok(peak) = u64::try_from(unsafe { usage.assume_init() }.ru_maxrss) else {
        return;
    };
    let (bytes, first) = line(peak);
    let digits = &bytes[first..];
    // SAFETY: `place` is `arrange`'s NUL-terminated copy.
    shielded(|| unsafe { sent(place, digits) });
}

/// `sent` attempts one `write` of `digits` if `place` opens, `fstat` identifies a regular file
/// and the soft `RLIMIT_FSIZE` admits `digits.len()` bytes. It returns true only if that
/// `write` fails with `EFBIG`.
///
/// # Safety
///
/// `place` points to a NUL-terminated path.
pub(crate) unsafe fn sent(place: *const libc::c_char, digits: &[u8]) -> bool {
    let flags =
        libc::O_WRONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    // SAFETY: `place` is NUL-terminated. `fstat` writes one `stat` through a pointer to
    // `status` and `getrlimit` one `rlimit` through a pointer to `limit`. `write` reads
    // `digits.len()` bytes of `digits`. `close` takes the descriptor `open` returned.
    unsafe {
        let file = libc::open(place, flags);
        if file < 0 {
            return false;
        }
        let mut status = MaybeUninit::<libc::stat>::zeroed();
        let regular = libc::fstat(file, status.as_mut_ptr()) == 0
            && status.assume_init().st_mode & libc::S_IFMT == libc::S_IFREG;
        let mut limit = MaybeUninit::<libc::rlimit>::zeroed();
        let admitted = libc::getrlimit(libc::RLIMIT_FSIZE, limit.as_mut_ptr()) == 0 && {
            let soft = limit.assume_init().rlim_cur;
            soft == libc::RLIM_INFINITY
                || (digits.len() as libc::rlim_t..=i64::MAX as libc::rlim_t).contains(&soft)
        };
        let raised = regular
            && admitted
            && libc::write(file, digits.as_ptr().cast(), digits.len()) < 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EFBIG);
        libc::close(file);
        raised
    }
}

/// `shielded` blocks `SIGXFSZ` in the calling thread and runs `write`. If the signal was
/// unblocked at entry, `shielded` polls once for `SIGXFSZ` when `write` returns true, then
/// unblocks `SIGXFSZ` alone. A poll that fails with an error other than `EAGAIN` leaves the
/// signal blocked.
pub(crate) fn shielded(write: impl FnOnce() -> bool) {
    let mut limit = MaybeUninit::<libc::sigset_t>::zeroed();
    let mut held = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: `sigemptyset` initializes `limit` before `sigaddset` uses it. `pthread_sigmask`
    // fills `held` with the previous signal mask before `sigismember` reads it.
    unsafe {
        if libc::sigemptyset(limit.as_mut_ptr()) != 0
            || libc::sigaddset(limit.as_mut_ptr(), libc::SIGXFSZ) != 0
            || libc::pthread_sigmask(libc::SIG_BLOCK, limit.as_ptr(), held.as_mut_ptr()) != 0
        {
            return;
        }
        let raised = write();
        if libc::sigismember(held.as_ptr(), libc::SIGXFSZ) == 0 {
            if raised {
                let none = libc::timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                };
                let polled =
                    libc::sigtimedwait(limit.as_ptr(), std::ptr::null_mut(), &raw const none);
                let failed = std::io::Error::last_os_error().raw_os_error();
                if polled < 0 && failed != Some(libc::EAGAIN) {
                    return;
                }
            }
            libc::pthread_sigmask(libc::SIG_UNBLOCK, limit.as_ptr(), std::ptr::null_mut());
        }
    }
}

extern "C" fn arrange() {
    // SAFETY: each name is a NUL-terminated literal. `.init_array` functions
    // run on the process's first thread, ahead of `main`.
    let (place, runner) = unsafe {
        (
            libc::getenv(c"PEAK_RSS_OWN".as_ptr()),
            libc::getenv(c"PEAK_RSS_RUNNER".as_ptr()),
        )
    };
    if place.is_null() || runner.is_null() {
        return;
    }
    // SAFETY: `runner` is non-null, and `getenv` returns NUL-terminated values.
    let runner = process_id(unsafe { CStr::from_ptr(runner) }.to_bytes());
    // SAFETY: `getppid` has no caller-side preconditions.
    if runner != Some(unsafe { libc::getppid() }) {
        return;
    }
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_TRIM_THRESHOLD, TRIM_THRESHOLD);
    }
    // SAFETY: `write_own` is an `extern "C"` function without arguments, the
    // form `atexit` calls.
    if unsafe { libc::atexit(write_own) } != 0 {
        return;
    }
    // SAFETY: `place` is non-null and NUL-terminated.
    let copy = unsafe { libc::strdup(place) };
    // SAFETY: `getpid` has no caller-side preconditions.
    REGISTERED.store(unsafe { libc::getpid() }, Ordering::Relaxed);
    PLACE.store(copy, Ordering::Relaxed);
}

// SAFETY: the C library calls each `.init_array` function once, on the
// process's first thread, ahead of `main`. `arrange` ignores the arguments
// it passes.
#[used]
#[unsafe(link_section = ".init_array")]
static ARRANGE: extern "C" fn() = arrange;
