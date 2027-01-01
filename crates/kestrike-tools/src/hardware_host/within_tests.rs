//! A bound on a probe that blocks when the rule it tests breaks, so such a case fails at the bound
//! where it would hang the run, and a count of the bytes that a probe's reads took, so a case holds a
//! bounded read to its length.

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
pub(crate) const BOUND: Duration = Duration::from_secs(10);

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
pub(crate) fn released<T: Send + 'static>(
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

pub(crate) fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path without a NUL byte");
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `mkfifo` reads it alone.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
}

/// The write-only open fails with `ENXIO` until a reader has the FIFO open or waits in its open, so
/// a successful open unblocks a waiting reader. Once the last writer closes, the reader sees EOF
/// after draining any buffered data.
pub(crate) fn partner(path: &Path) {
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

/// Runs `probe` on the calling thread and gives its result with the bytes that read calls
/// returned to this thread while it ran: the growth of `rchar` in `/proc/thread-self/io`, the
/// count that a Linux kernel built with task I/O accounting keeps for each thread, less the
/// length of the record read ahead of `probe`, which the kernel adds to the count once that read
/// returns. A case holds a bounded read to the bytes it took with this count: a read to the
/// file's end that turns the file down by its length afterwards gives each caller the same
/// answer, and is counted here. `None` on a system other than Linux, which keeps no such record.
///
/// # Panics
///
/// On Linux, where the record cannot be read or holds no `rchar`: the case needs a kernel that
/// keeps the count.
pub(crate) fn returned_during<T>(probe: impl FnOnce() -> T) -> (T, Option<u64>) {
    let before = returned();
    let result = probe();
    let read = before
        .zip(returned())
        .map(|((start, record), (end, _))| end - start - record);
    (result, read)
}

/// The room that a case leaves, beside the bytes of the one file it holds a read to, for the
/// other reads of the same call: a boot identity or a short record, and the one byte that the C
/// library's allocator reads of a kernel setting once in a process.
pub(crate) const BESIDE: u64 = 4096;

/// The calling thread's `rchar` and the length of the record read for it, or none off Linux.
fn returned() -> Option<(u64, u64)> {
    const RECORD: &str = "/proc/thread-self/io";
    if !cfg!(target_os = "linux") {
        return None;
    }
    let record = std::fs::read_to_string(RECORD).unwrap_or_else(|error| {
        panic!("{RECORD} reads on a Linux kernel with task I/O accounting: {error}")
    });
    let count = record
        .lines()
        .find_map(|line| line.strip_prefix("rchar: "))
        .and_then(|count| count.parse().ok())
        .unwrap_or_else(|| panic!("{RECORD} holds rchar: {record:?}"));
    let length = u64::try_from(record.len()).expect("a length fits 64 bits");
    Some((count, length))
}

/// The probe blocks in its read-only open of the FIFO until a writer opens it, so its result
/// cannot come ahead of the release, and the first wait, 50 ms, always expires. The release opens
/// a writer again and again until the probe's open has returned, so a reader of another process
/// that takes one writer leaves the next for the probe. Behind its open the probe sleeps 200 ms
/// before it reads, so its result comes later than a second wait of 50 ms would hold: the
/// failure's sentence names a probe that ended once released only where the wait behind the
/// release is [`BOUND`]. The case asserts that sentence and that the probe's read returned.
#[test]
fn a_release_reaches_a_probe_that_blocks_behind_the_bound() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let scratch = crate::paths::tests::Scratch::new("within-release");
    let pipe = scratch.0.join("fifo");
    fifo(&pipe);
    let (opened, read) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (late, entered, ended) = (pipe.clone(), Arc::clone(&opened), Arc::clone(&read));
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        released_within(
            Duration::from_millis(50),
            "a late open",
            move || {
                thread::sleep(Duration::from_millis(200));
                let file = File::open(&late);
                entered.store(true, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(200));
                let bytes = file.and_then(|mut file| file.read_to_end(&mut Vec::new()));
                ended.store(bytes.is_ok(), Ordering::SeqCst);
            },
            || {
                let end = Instant::now() + BOUND;
                while !opened.load(Ordering::SeqCst) && Instant::now() < end {
                    drop(
                        File::options()
                            .write(true)
                            .custom_flags(libc::O_NONBLOCK)
                            .open(&pipe),
                    );
                    thread::sleep(Duration::from_millis(1));
                }
            },
        );
    }));
    let message = failed.expect_err("a probe that ends only once released fails the case");
    assert_eq!(
        message.downcast_ref::<String>().map(String::as_str),
        Some("a late open did not end within 50ms; it ended once released: true")
    );
    assert!(
        read.load(Ordering::SeqCst),
        "the probe's read returned before the case failed"
    );
}

/// The rule of an open of a run's file that does not wait, held to `open`, which says whether it
/// gave a file. Beside a FIFO with no other end the open returns within [`BOUND`] and gives no
/// file: an open that waits for the FIFO's other end fails the case there, and is released by a
/// reader and a writer of the FIFO. A directory gives no file, and a regular file gives the
/// file. `what` names the open in a failure. Each open of a run's file that does not go through
/// [`open_regular`](crate::ownership::open_regular) has a case that calls this, but for the
/// fault controller's open of its case log, which stands behind a whole run and is held by a
/// case of its own; the row of the opener in "Rules held twice" of `docs/agents/tools.md` names
/// them.
pub(crate) fn waits_for_no_end(what: &str, open: impl Fn(&Path) -> bool + Send + Sync + 'static) {
    let scratch = crate::paths::tests::Scratch::new("no-wait-open");
    let (pipe, directory, file) = (
        scratch.0.join("fifo"),
        scratch.0.join("directory"),
        scratch.0.join("file"),
    );
    fifo(&pipe);
    std::fs::create_dir(&directory).expect("the directory is made");
    std::fs::write(&file, "bytes\n").expect("the file is written");
    let open = std::sync::Arc::new(open);
    let (probe, at, held) = (std::sync::Arc::clone(&open), pipe.clone(), pipe.clone());
    let gave = released(
        &format!("{what} beside a FIFO with no other end"),
        move || probe(&at),
        move || {
            let reader = File::options()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&held);
            partner(&held);
            drop(reader);
        },
    );
    assert!(!gave, "{what} gives a FIFO with no other end as a file");
    assert!(!open(&directory), "{what} gives a directory as a file");
    assert!(open(&file), "{what} gives no file of a regular file");
}

/// The opener of the tools crate, which the lane's reads of a run's files go through, holds the
/// rule by itself.
#[test]
fn the_shared_opener_waits_for_no_end_and_gives_a_regular_file_alone() {
    use crate::ownership::{Opened, open_regular};
    waits_for_no_end("open_regular", |path| {
        matches!(open_regular(path), Ok(Opened::File(_)))
    });
}
