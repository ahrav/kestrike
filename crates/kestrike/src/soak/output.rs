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

const STEP: Duration = Duration::from_millis(10);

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Pipe,
    Socket,
    Polled,
}

pub(super) fn writes(flags: libc::c_int) -> bool {
    matches!(flags & libc::O_ACCMODE, libc::O_WRONLY | libc::O_RDWR)
}

pub(super) fn unix_stream(domain: libc::c_int, socket: libc::c_int) -> bool {
    domain == libc::AF_UNIX && socket == libc::SOCK_STREAM
}

pub(super) fn poll_wait(left: Duration) -> libc::c_int {
    libc::c_int::try_from(left.as_micros().div_ceil(1000)).unwrap_or(libc::c_int::MAX)
}

pub(super) struct Descriptor {
    file: std::fs::File,
    kind: Option<Kind>,
    empties: bool,
    partial: Option<Partial>,
    #[cfg(test)]
    ahead: std::cell::RefCell<Option<Ahead>>,
    // Rust drops fields in declaration order, so `file` and `partial` close before `_lock` does.
    _lock: Option<OwnerLockShare>,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attempt {
    Kind,
    Emptying,
    Part,
    Wait,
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
            kind: None,
            empties: false,
            partial: None,
            #[cfg(test)]
            ahead: std::cell::RefCell::new(AHEAD.take()),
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
    pub(super) fn kind(&self) -> Option<Kind> {
        self.kind
    }

    #[cfg(test)]
    fn reached(&self, attempt: Attempt) -> std::io::Result<()> {
        match &mut *self.ahead.borrow_mut() {
            Some(ahead) => ahead(attempt),
            None => Ok(()),
        }
    }

    fn writable(&self) -> std::io::Result<bool> {
        // SAFETY: `self.file` supplies a live descriptor, and `fcntl` requires only the descriptor and command for
        // `F_GETFL`.
        let flags = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_GETFL) };
        if flags == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(writes(flags))
    }

    fn option(&self, name: libc::c_int) -> std::io::Result<libc::c_int> {
        let mut value: libc::c_int = 0;
        let mut length = libc::socklen_t::try_from(size_of::<libc::c_int>())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        // SAFETY: `self.file` supplies a live descriptor, and `value` and `length` remain valid for the call, which
        // writes at most `length` bytes to `value`.
        let read = unsafe {
            libc::getsockopt(
                self.file.as_raw_fd(),
                libc::SOL_SOCKET,
                name,
                (&raw mut value).cast(),
                &raw mut length,
            )
        };
        match read {
            0 => Ok(value),
            _ => Err(std::io::Error::last_os_error()),
        }
    }

    pub(super) fn unix_stream(&self) -> std::io::Result<bool> {
        Ok(unix_stream(
            self.option(libc::SO_DOMAIN)?,
            self.option(libc::SO_TYPE)?,
        ))
    }

    fn sent(&self, part: &[u8]) -> std::io::Result<usize> {
        let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
        // SAFETY: `self.file` supplies a live descriptor, and `part.as_ptr()` remains valid for reads of up to
        // `part.len()` bytes during the call.
        let taken = unsafe {
            libc::send(
                self.file.as_raw_fd(),
                part.as_ptr().cast(),
                part.len(),
                flags,
            )
        };
        usize::try_from(taken).map_err(|_| std::io::Error::last_os_error())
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
        let Some(kind) = self.kind else {
            if !self.writable()? {
                return Err(std::io::Error::from_raw_os_error(libc::EBADF));
            }
            #[cfg(test)]
            self.reached(Attempt::Kind)?;
            let file = self.file.metadata()?.file_type();
            self.kind = Some(if file.is_fifo() {
                Kind::Pipe
            } else if file.is_socket() && self.unix_stream()? {
                Kind::Socket
            } else {
                Kind::Polled
            });
            self.empties &= file.is_file();
            if !file.is_file() {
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
        if kind == Kind::Socket {
            return self.sent(part);
        }
        if kind == Kind::Pipe {
            let vector = libc::iovec {
                iov_base: part.as_ptr().cast_mut().cast(),
                iov_len: part.len(),
            };
            // SAFETY: `self.file` supplies a live descriptor, and `vector` names the `part.len()` readable bytes of
            // `part`, which `pwritev2` reads through that one `iovec` during the call. The `iovec` field takes a
            // mutable pointer, which `pwritev2` uses only to read from `part`.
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
            self.kind = Some(Kind::Polled);
        }
        if self.polled(0)? {
            self.file.write(part)
        } else {
            Err(std::io::ErrorKind::WouldBlock.into())
        }
    }

    fn ready(&self, until: Instant) -> std::io::Result<bool> {
        // A pipe write with `RWF_NOWAIT` can append to a mergeable last page even when every slot is occupied;
        // `poll` reports `POLLOUT` for a pipe only when a slot is free. A Unix stream socket can accept a send
        // with `POLLOUT` clear.
        let unwaited = matches!(self.kind, Some(Kind::Pipe | Kind::Socket));
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            let left = if unwaited { left.min(STEP) } else { left };
            let wait = poll_wait(left);
            #[cfg(test)]
            let reported = self.reached(Attempt::Wait).and_then(|()| self.polled(wait));
            #[cfg(not(test))]
            let reported = self.polled(wait);
            match reported {
                Ok(true) => return Ok(true),
                Ok(false) if unwaited => return Ok(true),
                Ok(false) => {}
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                    if unwaited {
                        return Ok(true);
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn publish(&mut self, admitted: &dyn Fn() -> bool) -> std::io::Result<()> {
        let Some(staged) = &self.partial else {
            return Ok(());
        };
        #[cfg(test)]
        let mut hook = self.ahead.borrow_mut();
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

const OUTLASTED: &str = "an earlier write outlasted its bound";

const UNHEARD: &str = "the writer ended with no result";

/// One output thread owns `writer` and drops it on exit. The output thread blocks `SIGXFSZ`, `SIGPIPE` and
/// `SIGTTOU` before its first write and keeps them blocked until exit.
pub(super) struct Threaded {
    records: Result<std::sync::mpsc::Sender<(String, Instant, bool)>, &'static str>,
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
            records: Ok(records),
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

    /// `begin` queues `record` behind every record already begun. The output thread sends one verdict per record
    /// in that order. When `heard` or `ended` receives a verdict, it consumes the next one in `begin` order.
    pub(super) fn begin(&mut self, record: String) -> std::io::Result<Instant> {
        self.queued(record, false)
    }

    /// The writer calls [`Output::publish`] after writing the complete final `record`. The admission callback
    /// checks the deadline before attempting to settle [`ADMITTED`].
    pub(super) fn conclude(&mut self, record: String) -> std::io::Result<Instant> {
        self.queued(record, true)
    }

    fn queued(&mut self, record: String, last: bool) -> std::io::Result<Instant> {
        let records = (self.records.as_ref()).map_err(|ended| std::io::Error::other(*ended))?;
        let until = Instant::now().checked_add(self.patience).ok_or_else(|| {
            let unbounded = "the write's bound is past the clock's range";
            std::io::Error::new(std::io::ErrorKind::InvalidInput, unbounded)
        })?;
        let unheard = |_| std::io::Error::other(UNHEARD);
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

    fn closed(&mut self, reason: &'static str) {
        if self.records.is_ok() {
            self.records = Err(reason);
        }
    }

    fn judged(
        &mut self,
        heard: Result<std::io::Result<bool>, RecvTimeoutError>,
    ) -> std::io::Result<()> {
        match heard {
            Ok(Ok(true)) => Ok(()),
            Ok(Err(error)) => Err(error),
            Ok(Ok(false)) | Err(RecvTimeoutError::Timeout) => {
                self.closed(OUTLASTED);
                self.commit.settle(GIVEN_UP);
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("the write did not end within {:?}", self.patience),
                ))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.closed(UNHEARD);
                Err(std::io::Error::other(UNHEARD))
            }
        }
    }
}

impl Drop for Threaded {
    fn drop(&mut self) {
        self.records = Err(UNHEARD);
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
