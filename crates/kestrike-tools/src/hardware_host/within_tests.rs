//! A bound on a probe that blocks when the rule it tests breaks, so such a case fails at the bound
//! where it would hang the run.

use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

/// The bound: long enough that a probe that does not block ends within it on a loaded host.
pub(super) const BOUND: Duration = Duration::from_secs(10);

/// Runs `probe` on a thread of its own and gives its result, failing the case with `what` when the
/// probe has not ended within [`BOUND`]. A blocked `probe` retains the descriptors and locks it still
/// owns at [`BOUND`], including any open FIFO end; a case that wants a blocked probe released keeps
/// the holder on the test thread and drops it there.
pub(super) fn within<T: Send + 'static>(
    what: &str,
    probe: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let _ = sender.send(probe());
    });
    match receiver.recv_timeout(BOUND) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => panic!("{what} did not end within {BOUND:?}"),
        Err(RecvTimeoutError::Disconnected) => panic!("{what} panicked"),
    }
}

/// If the first [`BOUND`] expires, the test thread calls `release`. `released` then waits one more
/// [`BOUND`] for the probe and fails the case with whether the probe ended.
pub(super) fn released<T: Send + 'static>(
    what: &str,
    probe: impl FnOnce() -> T + Send + 'static,
    release: impl FnOnce(),
) -> T {
    released_within(BOUND, what, probe, release)
}

/// [`released`] with `first` as its wait ahead of the release. The wait behind the release is
/// [`BOUND`] whatever `first` is.
fn released_within<T: Send + 'static>(
    first: Duration,
    what: &str,
    probe: impl FnOnce() -> T + Send + 'static,
    release: impl FnOnce(),
) -> T {
    let (sender, receiver) = channel();
    let worker = thread::spawn(move || {
        let _ = sender.send(probe());
    });
    match receiver.recv_timeout(first) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            release();
            let ended = receiver.recv_timeout(BOUND).is_ok();
            if ended {
                let _ = worker.join();
            }
            panic!("{what} did not end within {first:?}; it ended once released: {ended}")
        }
        Err(RecvTimeoutError::Disconnected) => panic!("{what} panicked"),
    }
}

pub(super) fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path without a NUL byte");
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `mkfifo` reads it alone.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
}

/// The write-only open fails with `ENXIO` until a reader has the FIFO open or waits in its open, so
/// a successful open unblocks a waiting reader. Once the last writer closes, the reader sees EOF
/// after draining any buffered data.
pub(super) fn partner(path: &Path) {
    let end = Instant::now() + BOUND;
    while Instant::now() < end {
        let writer = File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        if writer.is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

/// The probe blocks in its read-only open of the FIFO until a writer opens it, and the release is
/// the one writer, so the probe's result cannot come ahead of the release: the first wait, 50 ms,
/// always expires, and on an idle host the probe enters its open behind it. The case asserts the
/// order it observes, the release begun and then the probe's read ended, and the failure's
/// sentence, which names a probe that ended once released. The wait behind the release is
/// [`BOUND`].
#[test]
fn a_release_reaches_a_probe_that_blocks_behind_the_bound() {
    use std::sync::{Arc, Mutex, PoisonError};

    let scratch = crate::paths::tests::Scratch::new("within-release");
    let pipe = scratch.0.join("fifo");
    fifo(&pipe);
    let order = Arc::new(Mutex::new(Vec::new()));
    let noted = |order: &Mutex<Vec<&'static str>>, step| {
        order
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(step);
    };
    let (late, reads, releases) = (pipe.clone(), Arc::clone(&order), Arc::clone(&order));
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        released_within(
            Duration::from_millis(50),
            "a late open",
            move || {
                thread::sleep(Duration::from_millis(200));
                let read = File::open(&late).and_then(|mut file| file.read_to_end(&mut Vec::new()));
                if read.is_ok() {
                    noted(&reads, "the probe's read ended");
                }
            },
            || {
                noted(&releases, "the release began");
                partner(&pipe);
            },
        );
    }));
    let message = failed.expect_err("a probe that ends only once released fails the case");
    assert_eq!(
        message.downcast_ref::<String>().map(String::as_str),
        Some("a late open did not end within 50ms; it ended once released: true")
    );
    assert_eq!(
        *order.lock().unwrap_or_else(PoisonError::into_inner),
        ["the release began", "the probe's read ended"]
    );
}
