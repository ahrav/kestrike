use std::fmt::Display;
use std::io::Write;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use kept_threads::Kept;

use crate::storage::device::connect::file_size_signal_blocked;

pub(super) static WRITERS: Kept<()> = Kept::new();

const PAUSE: Duration = Duration::from_millis(1);

pub(super) trait Output: Write + Send + 'static {
    fn classify(&mut self) {}

    /// On success, `attempt` returns the length of the prefix of `part` it wrote.
    fn attempt(&mut self, part: &[u8]) -> std::io::Result<usize> {
        self.write(part)
    }

    /// `ready` returns `true` when `attempt` may be called again and `false` once `until` has passed. A `true`
    /// result permits a retry; the next `attempt` can return `WouldBlock` or another error.
    fn ready(&self, until: Instant) -> std::io::Result<bool>;
}

fn wrote<W: Output>(writer: &mut W, record: &[u8], until: Instant) -> std::io::Result<bool> {
    let mut rest = record;
    while !rest.is_empty() {
        if Instant::now() >= until {
            return Ok(false);
        }
        match writer.attempt(&rest[..rest.len().min(libc::PIPE_BUF)]) {
            Ok(0) => {
                let short = "failed to write whole buffer";
                return Err(std::io::Error::new(std::io::ErrorKind::WriteZero, short));
            }
            Ok(taken) => rest = &rest[taken..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(PAUSE);
                if !writer.ready(until)? {
                    return Ok(false);
                }
            }
            Err(error) => return Err(error),
        }
    }
    writer.flush().map(|()| true)
}

pub(super) fn delivered<W: Output>(
    writer: &mut W,
    record: &[u8],
    until: Instant,
) -> std::io::Result<bool> {
    let written = wrote(writer, record, until);
    if Instant::now() > until {
        Ok(false)
    } else {
        written
    }
}

pub(super) struct Descriptor {
    file: std::fs::File,
    nowait: bool,
}

impl Descriptor {
    pub(super) fn new(file: std::fs::File) -> Self {
        Self {
            file,
            nowait: false,
        }
    }

    fn polled(&self, wait: libc::c_int) -> std::io::Result<bool> {
        let mut descriptor = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `descriptor` is one initialized `pollfd` that names this file's open descriptor, and `poll`
        // reads and writes that one entry.
        match unsafe { libc::poll(&raw mut descriptor, 1, wait) } {
            -1 => Err(std::io::Error::last_os_error()),
            ready => Ok(ready > 0),
        }
    }
}

impl Write for Descriptor {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.file.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Output for Descriptor {
    fn classify(&mut self) {
        use std::os::unix::fs::FileTypeExt;
        self.nowait = (self.file.metadata()).is_ok_and(|metadata| metadata.file_type().is_fifo());
    }

    fn attempt(&mut self, part: &[u8]) -> std::io::Result<usize> {
        if self.nowait {
            let vector = libc::iovec {
                iov_base: part.as_ptr().cast_mut().cast(),
                iov_len: part.len(),
            };
            // SAFETY: `vector` names the `part.len()` readable bytes of `part`, and `pwritev2` reads that one
            // `iovec` and those bytes during the call.
            let taken = unsafe {
                libc::pwritev2(
                    self.file.as_raw_fd(),
                    &raw const vector,
                    1,
                    -1,
                    libc::RWF_NOWAIT,
                )
            };
            if let Ok(taken) = usize::try_from(taken) {
                return Ok(taken);
            }
            let error = std::io::Error::last_os_error();
            if !matches!(error.raw_os_error(), Some(libc::EOPNOTSUPP | libc::ENOSYS)) {
                return Err(error);
            }
            self.nowait = false;
        }
        if self.polled(0)? {
            self.file.write(part)
        } else {
            Err(std::io::ErrorKind::WouldBlock.into())
        }
    }

    fn ready(&self, until: Instant) -> std::io::Result<bool> {
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            let wait = i32::try_from(left.as_millis().saturating_add(1)).unwrap_or(i32::MAX);
            match self.polled(wait) {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// `print` returns once the write of `record` has ended or the sink's bound has passed.
pub(super) trait Sink {
    fn print(&mut self, record: String) -> std::io::Result<()>;
}

/// One output thread owns `writer` and drops it on exit. The output thread blocks `SIGXFSZ` so a file write at the
/// size limit can report `EFBIG`, and calls `Output::classify` once before it takes its first record.
pub(super) struct Threaded {
    records: Option<std::sync::mpsc::Sender<(String, Instant)>>,
    written: std::sync::mpsc::Receiver<std::io::Result<bool>>,
    patience: Duration,
    writer: Option<std::thread::JoinHandle<()>>,
}

impl Threaded {
    pub(super) fn new<W: Output>(mut writer: W, patience: Duration) -> std::io::Result<Self> {
        let (records, queued) = std::sync::mpsc::channel::<(String, Instant)>();
        let (ended, written) = std::sync::mpsc::channel();
        let writer = std::thread::Builder::new()
            .name("soak-output".to_owned())
            .spawn(move || {
                let blocked = file_size_signal_blocked();
                writer.classify();
                for (record, until) in queued {
                    let result = if blocked {
                        delivered(&mut writer, record.as_bytes(), until)
                    } else {
                        Err(std::io::Error::other(
                            "the output thread could not block SIGXFSZ",
                        ))
                    };
                    if ended.send(result).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            records: Some(records),
            written,
            patience,
            writer: Some(writer),
        })
    }

    #[cfg(test)]
    pub(super) fn patience(&self) -> Duration {
        self.patience
    }

    pub(super) fn heard(&mut self, until: Instant) -> std::io::Result<()> {
        let left = until.saturating_duration_since(Instant::now());
        match self.written.recv_timeout(left) {
            Ok(Ok(true)) => Ok(()),
            Ok(Err(error)) => Err(error),
            Ok(Ok(false)) | Err(RecvTimeoutError::Timeout) => {
                self.records = None;
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("the write did not end within {:?}", self.patience),
                ))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.records = None;
                Err(std::io::Error::other("the writer ended with no result"))
            }
        }
    }
}

impl Drop for Threaded {
    fn drop(&mut self) {
        self.records = None;
        WRITERS.keep_and_join_finished(self.writer.take(), kept_threads::forget_payload);
    }
}

impl Sink for Threaded {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        let records = (self.records.as_ref())
            .ok_or_else(|| std::io::Error::other("an earlier write outlasted its bound"))?;
        let until = Instant::now().checked_add(self.patience).ok_or_else(|| {
            let unbounded = "the write's bound is past the clock's range";
            std::io::Error::new(std::io::ErrorKind::InvalidInput, unbounded)
        })?;
        let unheard = |_| std::io::Error::other("the writer ended with no result");
        records.send((record, until)).map_err(unheard)?;
        self.heard(until)
    }
}

pub(super) fn sink(stream: BorrowedFd<'_>, patience: Duration) -> std::io::Result<Threaded> {
    let duplicate = std::fs::File::from(stream.try_clone_to_owned()?);
    Threaded::new(Descriptor::new(duplicate), patience)
}

pub(super) fn said(
    stream: BorrowedFd<'_>,
    line: &dyn Display,
    patience: Duration,
) -> std::io::Result<()> {
    sink(stream, patience)?.print(format!("{line}\n"))
}
