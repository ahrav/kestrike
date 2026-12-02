//! The watchdog releases a FIFO reader blocked waiting for a writer.

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// How long [`within`] lets its subject run before it tries to release a reader of the FIFO.
pub(crate) const DEADLINE: Duration = Duration::from_secs(5);

/// `within` runs `subject` and returns its result with `false`. While `subject` still runs past
/// [`DEADLINE`], `within` opens `fifo` for writing every ten milliseconds without waiting. That open
/// succeeds once a reader waits in its open of `fifo`; the reader's open then returns, and `within`
/// returns `true` beside the result.
pub(crate) fn within<T>(fifo: &Path, subject: impl FnOnce() -> T) -> (T, bool) {
    let (done, running) = channel::<()>();
    std::thread::scope(|scope| {
        let watch = scope.spawn(move || {
            let mut pause = DEADLINE;
            while running.recv_timeout(pause) == Err(RecvTimeoutError::Timeout) {
                let writer = OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(fifo);
                if writer.is_ok() {
                    return true;
                }
                pause = Duration::from_millis(10);
            }
            false
        });
        let result = subject();
        drop(done);
        (result, watch.join().expect("the watch ends"))
    })
}
