//! A bound on a probe that blocks when the rule it tests breaks, so such a case fails at the bound
//! where it would hang the run.

use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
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

fn released_within<T: Send + 'static>(
    bound: Duration,
    what: &str,
    probe: impl FnOnce() -> T + Send + 'static,
    release: impl FnOnce(),
) -> T {
    let (sender, receiver) = channel();
    let worker = thread::spawn(move || {
        let _ = sender.send(probe());
    });
    match receiver.recv_timeout(bound) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            release();
            let ended = receiver.recv_timeout(bound).is_ok();
            if ended {
                let _ = worker.join();
            }
            panic!("{what} did not end within {bound:?}; it ended once released: {ended}")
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

/// After a successful `open` of the watched path, [`Opens::any`] can observe the notification
/// immediately. Inotify may coalesce identical unread notifications, so the queue shows whether an
/// open happened.
pub(super) struct Opens(File);

impl Opens {
    pub(super) fn of(path: &Path) -> Self {
        let name = CString::new(path.as_os_str().as_bytes()).expect("a path without a NUL byte");
        // SAFETY: `inotify_init1` accepts these flags by value and transfers descriptor ownership
        // to the caller on success.
        let queue = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(queue >= 0, "inotify_init1: {}", io::Error::last_os_error());
        // SAFETY: `queue` is the open descriptor that `inotify_init1` returned, owned here alone.
        let queue = unsafe { OwnedFd::from_raw_fd(queue) };
        // SAFETY: `queue` is open, and `name` is a NUL-terminated string that outlives the call.
        let watch =
            unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), libc::IN_OPEN) };
        assert!(
            watch >= 0,
            "inotify_add_watch: {}",
            io::Error::last_os_error()
        );
        Self(File::from(queue))
    }

    /// Only `WouldBlock` establishes an empty queue: any other read error and a read of zero bytes
    /// fail the case.
    pub(super) fn any(&mut self) -> bool {
        let mut records = [0_u8; 4096];
        match self.0.read(&mut records) {
            Ok(read) => {
                assert!(read > 0, "the watch's queue ended");
                true
            }
            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::WouldBlock, "{error}");
                false
            }
        }
    }
}

/// The probe enters its blocking open of the FIFO after the first bound has expired. The release
/// lets the worker finish reading before `released_within` panics.
#[test]
fn a_release_reaches_a_probe_that_blocks_behind_the_bound() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let scratch = crate::paths::tests::Scratch::new("within-release");
    let pipe = scratch.0.join("fifo");
    fifo(&pipe);
    let ended = Arc::new(AtomicBool::new(false));
    let (late, flag) = (pipe.clone(), Arc::clone(&ended));
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        released_within(
            Duration::from_millis(50),
            "a late open",
            move || {
                thread::sleep(Duration::from_millis(200));
                let read = File::open(&late).and_then(|mut file| file.read_to_end(&mut Vec::new()));
                flag.store(read.is_ok(), Ordering::SeqCst);
            },
            || partner(&pipe),
        );
    }));
    assert!(
        failed.is_err(),
        "a probe that ends only once released fails the case"
    );
    assert!(
        ended.load(Ordering::SeqCst),
        "the worker ended before the case failed"
    );
}
