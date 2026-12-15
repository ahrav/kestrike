//! The watchdog releases a FIFO reader blocked waiting for a writer.

use std::fs::OpenOptions;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// How long [`within`] lets its subject run before it tries to release a reader of the FIFO.
pub(crate) const DEADLINE: Duration = Duration::from_secs(5);

/// `within` runs `subject` and returns its result with `false`. While `subject` still runs past
/// [`DEADLINE`], `within` checks every ten milliseconds whether `watched` names a FIFO and, if it
/// does, opens it for writing without waiting. That open succeeds once a reader has the FIFO open
/// or waits in its open of it; a waiting reader's open then returns, and `within` returns `true`
/// beside the result. A `true` reports the writer that `within` opened on a FIFO; a `false` sets no
/// bound on how long `subject` ran. The watchdog returns `false` if the channel disconnects before the
/// first probe or if no probe both opened `watched` for writing and confirmed that the opened file
/// was a FIFO. The watchdog misses a reader that opens and closes the FIFO between probes; a later
/// probe can still return `true`.
pub(crate) fn within<T>(watched: &Path, subject: impl FnOnce() -> T) -> (T, bool) {
    let (done, running) = channel::<()>();
    std::thread::scope(|scope| {
        let watch = scope.spawn(move || {
            let mut pause = DEADLINE;
            while running.recv_timeout(pause) == Err(RecvTimeoutError::Timeout) {
                pause = Duration::from_millis(10);
                let named = std::fs::symlink_metadata(watched);
                if !named.is_ok_and(|status| status.file_type().is_fifo()) {
                    continue;
                }
                let writer = OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(watched);
                let fifo = |writer: std::fs::File| {
                    writer
                        .metadata()
                        .is_ok_and(|status| status.file_type().is_fifo())
                };
                if writer.is_ok_and(fifo) {
                    return true;
                }
            }
            false
        });
        let result = subject();
        drop(done);
        (result, watch.join().expect("the watch ends"))
    })
}
