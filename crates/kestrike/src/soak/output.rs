use std::fmt::Display;
use std::io::Write;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use kept_threads::Kept;

use crate::bind::OwnerLockShare;
use crate::native::write_signals_blocked;

use super::partial::{Partial, Step};

pub(super) static WRITERS: Kept<()> = Kept::new();

const PAUSE: Duration = Duration::from_millis(1);

pub(super) trait Output: Write + Send + 'static {
    /// On success, `attempt` returns the length of the prefix of `part` it wrote.
    fn attempt(&mut self, part: &[u8]) -> std::io::Result<usize> {
        self.write(part)
    }

    /// `ready` returns `true` when `attempt` may be called again and `false` once `until` has passed. A `true`
    /// result permits a retry; the next `attempt` can return `WouldBlock` or another error.
    fn ready(&self, until: Instant) -> std::io::Result<bool>;

    /// The caller invokes `publish` after writing the complete final record. `publish` renames only after
    /// `admitted` returns `true`.
    fn publish(&mut self, _admitted: &dyn Fn() -> bool) -> std::io::Result<()> {
        Ok(())
    }
}

fn wrote<W: Output>(writer: &mut W, record: &[u8], until: Instant) -> std::io::Result<bool> {
    let mut rest = record;
    while !rest.is_empty() {
        if Instant::now() >= until {
            return Ok(false);
        }
        let part = &rest[..rest.len().min(libc::PIPE_BUF)];
        let whole = part.iter().rposition(|&byte| byte == b'\n');
        match writer.attempt(whole.map_or(part, |end| &part[..=end])) {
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
    nowait: Option<bool>,
    empties: bool,
    partial: Option<Partial>,
    #[cfg(test)]
    ahead: Option<Ahead>,
    // Rust drops fields in declaration order, so `file` and `partial` close before `_lock` does.
    _lock: Option<OwnerLockShare>,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attempt {
    Kind,
    Emptying,
    Part,
    Publish(Step),
}

#[cfg(test)]
pub(super) type Ahead = Box<dyn FnMut(Attempt) -> std::io::Result<()> + Send>;

#[cfg(test)]
thread_local! {
    pub(super) static AHEAD: std::cell::RefCell<Option<Ahead>> = const { std::cell::RefCell::new(None) };
}

impl Descriptor {
    pub(super) fn new(file: std::fs::File) -> Self {
        Self {
            file,
            nowait: None,
            empties: false,
            partial: None,
            #[cfg(test)]
            ahead: AHEAD.take(),
            _lock: None,
        }
    }

    pub(super) fn emptying(file: std::fs::File, lock: Option<OwnerLockShare>) -> Self {
        Self {
            empties: true,
            _lock: lock,
            ..Self::new(file)
        }
    }

    /// For a regular `file`, `partial.begin()` opens the partial file on the attempt after the file-type
    /// check.
    pub(super) fn publishing(
        file: std::fs::File,
        partial: Partial,
        lock: Option<OwnerLockShare>,
    ) -> Self {
        Self {
            partial: Some(partial),
            ..Self::emptying(file, lock)
        }
    }

    #[cfg(test)]
    fn reached(&mut self, attempt: Attempt) -> std::io::Result<()> {
        match &mut self.ahead {
            Some(ahead) => ahead(attempt),
            None => Ok(()),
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
    fn attempt(&mut self, part: &[u8]) -> std::io::Result<usize> {
        use std::os::unix::fs::FileTypeExt;
        let Some(nowait) = self.nowait else {
            #[cfg(test)]
            self.reached(Attempt::Kind)?;
            let kind = self.file.metadata()?.file_type();
            self.nowait = Some(kind.is_fifo());
            self.empties &= kind.is_file();
            if !kind.is_file() {
                self.partial = None;
            }
            return Err(std::io::ErrorKind::Interrupted.into());
        };
        if self.empties {
            #[cfg(test)]
            self.reached(Attempt::Emptying)?;
            match &mut self.partial {
                Some(staged) => {
                    let file = staged.begin()?;
                    staged.hold(std::mem::replace(&mut self.file, file));
                }
                None => self.file.set_len(0)?,
            }
            self.empties = false;
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        #[cfg(test)]
        self.reached(Attempt::Part)?;
        if nowait {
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
            self.nowait = Some(false);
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

    fn publish(&mut self, admitted: &dyn Fn() -> bool) -> std::io::Result<()> {
        let Some(staged) = &self.partial else {
            return Ok(());
        };
        #[cfg(test)]
        let hook = &mut self.ahead;
        staged.publish(&self.file, |step| {
            #[cfg(test)]
            if let Some(hook) = hook.as_mut() {
                hook(Attempt::Publish(step))?;
            }
            if step == Step::Rename && !admitted() {
                let ended = "the wait for the receipt's last line ended before its rename";
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, ended));
            }
            Ok(())
        })
    }
}

const GIVEN_UP: u8 = 1;
const ADMITTED: u8 = 2;

/// `settle` returns `true` exactly when the prior bitmask was zero. On timeout, the waiter attempts to settle
/// [`GIVEN_UP`]. Immediately before the rename, the output thread attempts to settle [`ADMITTED`].
#[derive(Clone, Default)]
struct Commit(std::sync::Arc<std::sync::atomic::AtomicU8>);

impl Commit {
    fn settle(&self, state: u8) -> bool {
        self.0.fetch_or(state, std::sync::atomic::Ordering::SeqCst) == 0
    }
}

/// `print` returns once the write of `record` has ended or the sink's bound has passed.
pub(super) trait Sink {
    fn print(&mut self, record: String) -> std::io::Result<()>;
}

/// One output thread owns `writer` and drops it on exit. The output thread blocks `SIGXFSZ`, `SIGPIPE` and
/// `SIGTTOU` before its first write and keeps them blocked until exit.
pub(super) struct Threaded {
    records: Option<std::sync::mpsc::Sender<(String, Instant, bool)>>,
    written: std::sync::mpsc::Receiver<std::io::Result<bool>>,
    patience: Duration,
    commit: Commit,
    writer: Option<std::thread::JoinHandle<()>>,
}

impl Threaded {
    pub(super) fn new<W: Output>(mut writer: W, patience: Duration) -> std::io::Result<Self> {
        let (records, queued) = std::sync::mpsc::channel::<(String, Instant, bool)>();
        let (ended, written) = std::sync::mpsc::channel();
        let commit = Commit::default();
        let admitting = commit.clone();
        let writer = std::thread::Builder::new()
            .name("soak-output".to_owned())
            .spawn(move || {
                let blocked = write_signals_blocked();
                for (record, until, last) in queued {
                    let result = if blocked {
                        delivered(&mut writer, record.as_bytes(), until).and_then(|whole| {
                            if !(whole && last) {
                                return Ok(whole);
                            }
                            let admitted = || Instant::now() <= until && admitting.settle(ADMITTED);
                            writer.publish(&admitted)?;
                            Ok(true)
                        })
                    } else {
                        Err(std::io::Error::other(
                            "the output thread could not block SIGXFSZ, SIGPIPE and SIGTTOU",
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
            commit,
            writer: Some(writer),
        })
    }

    #[cfg(test)]
    pub(super) fn patience(&self) -> Duration {
        self.patience
    }

    pub(super) fn begin(&mut self, record: String) -> std::io::Result<Instant> {
        self.queued(record, false)
    }

    /// The writer calls [`Output::publish`] after writing the complete final `record`. The admission callback
    /// checks the deadline before attempting to settle [`ADMITTED`].
    pub(super) fn conclude(&mut self, record: String) -> std::io::Result<Instant> {
        self.queued(record, true)
    }

    fn queued(&mut self, record: String, last: bool) -> std::io::Result<Instant> {
        let records = (self.records.as_ref())
            .ok_or_else(|| std::io::Error::other("an earlier write outlasted its bound"))?;
        let until = Instant::now().checked_add(self.patience).ok_or_else(|| {
            let unbounded = "the write's bound is past the clock's range";
            std::io::Error::new(std::io::ErrorKind::InvalidInput, unbounded)
        })?;
        let unheard = |_| std::io::Error::other("the writer ended with no result");
        records.send((record, until, last)).map_err(unheard)?;
        Ok(until)
    }

    pub(super) fn ended(&mut self, until: Instant) -> Option<std::io::Result<()>> {
        let ahead = Instant::now() < until;
        let heard = self.written.recv_timeout(Duration::ZERO);
        let working = ahead
            && heard
                .as_ref()
                .is_err_and(|error| *error == RecvTimeoutError::Timeout);
        (!working).then(|| self.judged(heard))
    }

    pub(super) fn heard(&mut self, until: Instant) -> std::io::Result<()> {
        let left = until.saturating_duration_since(Instant::now());
        let heard = self.written.recv_timeout(left);
        self.judged(heard)
    }

    fn judged(
        &mut self,
        heard: Result<std::io::Result<bool>, RecvTimeoutError>,
    ) -> std::io::Result<()> {
        match heard {
            Ok(Ok(true)) => Ok(()),
            Ok(Err(error)) => Err(error),
            Ok(Ok(false)) | Err(RecvTimeoutError::Timeout) => {
                self.records = None;
                self.commit.settle(GIVEN_UP);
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

/// `writers_joined` waits until every kept output thread has finished or `patience` has passed, joins the
/// finished threads, and returns the number of output threads still running.
#[cfg(test)]
pub(crate) fn writers_joined(patience: Duration) -> usize {
    let waiting = Instant::now();
    while WRITERS.unfinished() > 0 && waiting.elapsed() < patience {
        std::thread::sleep(PAUSE);
    }
    WRITERS.join_finished(kept_threads::forget_payload);
    WRITERS.unfinished()
}

impl Sink for Threaded {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        let until = self.begin(record)?;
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
