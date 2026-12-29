//! The owner's socket channel: one JSON line per request and per reply between the exercise commands and the serving owner.
//!
//! The owner serves one connection and one operation at a time; while an operation is in flight it reads no further request. Every reply names the owner's session and the request's id.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::ops::{Op, Ops, Outcome, Request, Verified};
use super::owner::FORM;
use crate::storage::recovery::Session;

pub(crate) const SOCKET: &str = "owner.sock";
const MAX_REQUEST: usize = 1024;
const WAIT: Duration = Duration::from_millis(20);
/// The capacity of [`Remote`]'s receive buffer, in bytes.
pub(super) const BLOCK: usize = 65536;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    form: u64,
    id: u64,
    run: String,
    cycle: u64,
    op: String,
    key: u64,
    version: u64,
    class: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Told {
    form: u64,
    id: u64,
    session: u64,
    outcome: String,
    version: Option<u64>,
    at_us: Option<u64>,
    host_time: Option<bool>,
    bytes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refused_as: Option<String>,
}

/// `host_time == true` identifies `at_us` as a reading in the host's time namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub(crate) at_us: u64,
    pub(crate) host_time: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Replied {
    Acked,
    Hit {
        version: u64,
        bytes: Vec<u8>,
        at_us: Option<u64>,
        judged_error: bool,
    },
    Miss,
    Refused,
    Error,
    /// The `mismatched` reply conveys the owner's `Mismatched` judgment for the read.
    Mismatched,
    Foreign,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) session: u64,
    pub(crate) replied: Replied,
}

pub(crate) trait Call {
    fn call(&mut self, request: Request) -> Result<Reply, String>;

    #[cfg(test)]
    fn refused_as(&self) -> Option<&str> {
        None
    }

    /// `called` is `call` with the caller's hook `sent`, which it runs at most once. Over the cell's connection a run says that the whole request was written and that the wait for its reply begins, and a call that returns with no run wrote no whole request, so the owner takes no act of it. The provided body runs `sent` ahead of `call`: there a run says that the call began, so a `Call` that wraps another keeps the connection's meaning only where its own body hands `sent` to `called` of the one it wraps.
    #[cfg(test)]
    fn called(&mut self, request: Request, sent: &mut dyn FnMut()) -> Result<Reply, String> {
        sent();
        self.call(request)
    }

    /// `ending` hands out a look at whether the connection's peer has ended. Another thread than the caller's may
    /// take the look while a call is outstanding: it reads none of the connection's bytes and waits for nothing.
    /// A look gives `Ok(false)` for a peer that has not ended, `Ok(true)` for one that has, and its words where
    /// it could not tell: a look that fails is no knowledge that the peer stands. `None` where the connection
    /// gives no such look.
    #[cfg(test)]
    fn ending(&self) -> Option<Box<dyn Fn() -> Result<bool, String> + Send>> {
        None
    }
}

/// Whether the peer of `stream` has closed its end, or the socket holds an error, asked with no read and no
/// wait: bytes that the peer wrote ahead of its close stay with the stream's reader. Only a poll that reports no
/// event reads as a peer that has not ended.
///
/// # Errors
///
/// The kind of the poll's error, an interrupted poll's among them, which is not asked again; and the events of a
/// poll that reports the descriptor as not open, an event that is none of an end's three, or none.
#[cfg(test)]
pub(super) fn hung_up(stream: &UnixStream) -> Result<bool, String> {
    use std::os::fd::AsRawFd;
    let gone = libc::POLLRDHUP | libc::POLLHUP | libc::POLLERR;
    let mut asked = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: `asked` is one initialized entry that lives through the call, and the count passed is 1.
    let polled = unsafe { libc::poll(&raw mut asked, 1, 0) };
    if polled < 0 {
        let kind = std::io::Error::last_os_error().kind();
        return Err(format!("the poll of the connection: {kind:?}"));
    }
    let events = asked.revents;
    match polled {
        0 => Ok(false),
        _ if events & !gone != 0 || events & gone == 0 => {
            Err(format!("the poll of the connection: events {events:#06x}"))
        }
        _ => Ok(true),
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
    let lower = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    if !text.len().is_multiple_of(2) || !text.bytes().all(|byte| lower(&byte)) {
        return None;
    }
    (text.as_bytes().chunks(2))
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

const SESSION: &str = "session";
/// The session check's wire id.
const PROBE: u64 = u64::MAX;

/// Issues one connection's request ids in ascending order, each below [`PROBE`].
pub(super) struct Ids(pub(super) u64);

impl Ids {
    /// Returns `None` once every id below [`PROBE`] is issued.
    pub(super) fn take(&mut self) -> Option<u64> {
        let id = self.0;
        let next = id.checked_add(1)?;
        self.0 = next;
        Some(id)
    }
}

fn asked_line(
    id: u64,
    (run, cycle): (&str, u64),
    op: &str,
    (key, version, class): (u64, u64, u64),
) -> String {
    let asked = Asked {
        form: FORM,
        id,
        run: run.to_owned(),
        cycle,
        op: op.to_owned(),
        key,
        version,
        class,
    };
    let mut line = serde_json::to_string(&asked).unwrap_or_default();
    line.push('\n');
    line
}

pub(crate) fn request_line(id: u64, run: &str, cycle: u64, request: Request) -> String {
    let op = match request.op {
        Op::Fill => "fill",
        Op::Invalidate => "invalidate",
        Op::Get => "read",
    };
    let numbers = (request.key, request.version, request.class as u64);
    asked_line(id, (run, cycle), op, numbers)
}

fn object<'a, T: Deserialize<'a>>(line: &'a str) -> Result<T, String> {
    if !line.starts_with('{') {
        return Err("it is no JSON object".to_owned());
    }
    serde_json::from_str(line).map_err(|error| error.to_string())
}

#[cfg(test)]
pub(crate) fn parse_reply(line: &str, id: u64) -> Result<Reply, String> {
    stated_reply(line, id).map(|(reply, _)| reply)
}

pub(crate) fn stated_reply(line: &str, id: u64) -> Result<(Reply, Option<String>), String> {
    let told: Told = object(line).map_err(|error| format!("the reply: {error}"))?;
    if told.refused_as.is_some() && told.outcome != "refused" {
        return Err(format!(
            "the reply states a refusal's status beside the outcome {:?}",
            told.outcome
        ));
    }
    if told.form != FORM || told.id != id {
        return Err(format!(
            "the reply is of form {} and id {}",
            told.form, told.id
        ));
    }
    let stamp = (told.at_us, told.host_time);
    let replied = match (told.outcome.as_str(), told.version, stamp, &told.bytes) {
        ("acked", None, (None, None), None) => Replied::Acked,
        ("miss", None, (None, None), None) => Replied::Miss,
        ("refused", None, (None, None), None) => Replied::Refused,
        ("error", None, (None, None), None) => Replied::Error,
        ("mismatched", None, (None, None), None) => Replied::Mismatched,
        ("foreign", None, (None, None), None) => Replied::Foreign,
        ("hit" | "error", Some(version), (Some(_), _) | (None, None), Some(bytes)) => {
            Replied::Hit {
                version,
                at_us: told.at_us.filter(|_| told.host_time == Some(true)),
                bytes: unhex(bytes).ok_or("the reply's bytes")?,
                judged_error: told.outcome == "error",
            }
        }
        _ => return Err(format!("the reply's outcome {:?}", told.outcome)),
    };
    let reply = Reply {
        session: told.session,
        replied,
    };
    Ok((reply, told.refused_as))
}

/// `Desk` checks each request's form, run, and cycle before starting the requested operation.
pub(crate) struct Desk {
    run: String,
    cycle: u64,
    session: u64,
    flight: Option<u64>,
    refused_as: Option<String>,
}

impl Desk {
    pub(crate) fn new(run: &str, cycle: u64, session: u64) -> Self {
        Self {
            run: run.to_owned(),
            cycle,
            session,
            flight: None,
            refused_as: None,
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.flight.is_some()
    }

    #[cfg(test)]
    pub(crate) fn stating(&mut self, refused_as: Option<String>) {
        self.refused_as = refused_as;
    }

    fn told(&self, id: u64, outcome: &str, hit: Option<(Verified, Option<Stamp>)>) -> String {
        let (version, stamp, bytes) = match hit {
            Some((verified, stamp)) => (
                Some(verified.version),
                stamp,
                Some(super::tools::hex(&verified.bytes)),
            ),
            None => (None, None, None),
        };
        let told = Told {
            form: FORM,
            id,
            session: self.session,
            outcome: outcome.to_owned(),
            version,
            at_us: stamp.map(|stamp| stamp.at_us),
            host_time: stamp.map(|stamp| stamp.host_time),
            bytes,
            refused_as: (self.refused_as.clone()).filter(|_| outcome == "refused"),
        };
        let mut line = serde_json::to_string(&told).unwrap_or_default();
        line.push('\n');
        line
    }

    pub(crate) fn request(
        &mut self,
        line: &str,
        ops: &mut impl Ops,
    ) -> Result<Option<String>, String> {
        let asked: Asked = object(line).map_err(|error| format!("the request: {error}"))?;
        if asked.form != FORM || self.flight.is_some() {
            return Err("the request is of another form or arrived during an operation".to_owned());
        }
        if asked.run != self.run || asked.cycle != self.cycle {
            return Ok(Some(self.told(asked.id, "foreign", None)));
        }
        let op = match asked.op.as_str() {
            "fill" => Op::Fill,
            "invalidate" => Op::Invalidate,
            "read" => Op::Get,
            _ => return Err(format!("the request's op {:?}", asked.op)),
        };
        let request = Request {
            op,
            key: asked.key,
            version: asked.version,
            class: usize::try_from(asked.class).map_err(|_| "the request's class")?,
        };
        self.flight = Some(asked.id);
        super::holds::asked(asked.id, request);
        Ok(ops
            .start(asked.id, request)
            .map(|outcome| self.ended(outcome, None, None)))
    }

    /// An `error` reply carries the version and bytes when `verified` is present. For a `Mismatched` get, `ended` sends that reply when `verified` is `Some` and `mismatched` when `verified` is `None`.
    pub(crate) fn ended(
        &mut self,
        outcome: Outcome,
        verified: Option<Verified>,
        stamp: Option<Stamp>,
    ) -> String {
        let id = self.flight.take().unwrap_or(0);
        let line = match (verified, outcome) {
            (Some(verified), Outcome::Hit) => self.told(id, "hit", Some((verified, stamp))),
            (Some(verified), Outcome::Error | Outcome::Mismatched) => {
                self.told(id, "error", Some((verified, stamp)))
            }
            (_, Outcome::Acked) => self.told(id, "acked", None),
            (_, Outcome::Miss) => self.told(id, "miss", None),
            (_, Outcome::Refused) => self.told(id, "refused", None),
            (None, Outcome::Mismatched) => self.told(id, "mismatched", None),
            (None, Outcome::Hit | Outcome::Error) => self.told(id, "error", None),
        };
        self.refused_as = None;
        line
    }
}

pub(crate) struct Server {
    listener: UnixListener,
    path: PathBuf,
    entry: std::fs::File,
    stream: Option<UnixStream>,
    inbox: Vec<u8>,
    outbox: Vec<u8>,
    sent: usize,
    desk: Desk,
}

impl Server {
    /// Binds `owner.sock` in `dir` at mode 0600. The caller holds the state directory's owner lock from before the bind until the server drops, so a socket entry found at the name is a dead owner's and is replaced; any other entry fails with `AlreadyExists`. The dead owner's socket is removed by `retired`, so an entry that takes the name behind the check of that socket is not unlinked.
    pub(crate) fn bind(dir: &Path, desk: Desk) -> std::io::Result<Self> {
        let path = dir.join(SOCKET);
        let socket = |path: &Path| Ok(std::fs::symlink_metadata(path)?.file_type().is_socket());
        match retired(&path, &socket) {
            Ok(true) => {}
            Ok(false) => return Err(ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(&path)?;
        let entry = socket_held(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            path,
            entry,
            stream: None,
            inbox: Vec::with_capacity(MAX_REQUEST),
            outbox: Vec::new(),
            sent: 0,
            desk,
        })
    }

    fn hang_up(&mut self) {
        self.stream = None;
        self.inbox.clear();
        self.outbox.clear();
        self.sent = 0;
        super::holds::left();
    }

    #[cfg(test)]
    pub(crate) fn stating(&mut self, refused_as: Option<String>) {
        self.desk.stating(refused_as);
    }

    /// Queues the reply of the operation in flight on the connection that asked it. Where that client left, the write fails and `hang_up` drops the reply.
    pub(crate) fn ended(
        &mut self,
        outcome: Outcome,
        verified: Option<Verified>,
        stamp: Option<Stamp>,
    ) {
        let flight = self.desk.flight;
        let reply = self.desk.ended(outcome, verified, stamp);
        let queued = self.stream.is_some();
        if queued {
            self.outbox = reply.into_bytes();
            self.sent = 0;
        }
        super::holds::answered(flight, outcome, queued.then_some(self.outbox.len()));
    }

    fn accepted(&mut self) -> std::io::Result<()> {
        if self.stream.is_some() {
            return Ok(());
        }
        match self.listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(true)?;
                self.stream = Some(stream);
                Ok(())
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn turn(&mut self, ops: &mut impl Ops) -> std::io::Result<()> {
        self.accepted()?;
        self.served(ops);
        Ok(())
    }

    fn served(&mut self, ops: &mut impl Ops) {
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        if self.sent < self.outbox.len() {
            match stream.write(&self.outbox[self.sent..]) {
                Ok(0) => return self.hang_up(),
                Ok(sent) if self.sent + sent == self.outbox.len() => {
                    self.outbox.clear();
                    self.sent = 0;
                    super::holds::written();
                }
                Ok(sent) => self.sent += sent,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return self.hang_up(),
            }
            return;
        }
        if self.desk.busy() {
            return;
        }
        let mut byte = [0u8; 1];
        loop {
            match stream.read(&mut byte) {
                Ok(0) => return self.hang_up(),
                Ok(_) if byte[0] == b'\n' => break,
                Ok(_) if self.inbox.len() < MAX_REQUEST => self.inbox.push(byte[0]),
                Ok(_) => return self.hang_up(),
                Err(error) if error.kind() == ErrorKind::WouldBlock => return,
                Err(error) if error.kind() == ErrorKind::Interrupted => return,
                Err(_) => return self.hang_up(),
            }
        }
        let line = std::mem::take(&mut self.inbox);
        let reply = (std::str::from_utf8(&line).map_err(|_| "the request's text".to_owned()))
            .and_then(|line| self.desk.request(line, ops));
        match reply {
            Ok(Some(reply)) => {
                self.outbox = reply.into_bytes();
                self.sent = 0;
            }
            Ok(None) => {}
            Err(_) => self.hang_up(),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = retired(&self.path, &|path| same_entry(path, &self.entry));
    }
}

#[cfg(test)]
type Retiring = Box<dyn FnMut(bool)>;

#[cfg(test)]
thread_local! {
    /// `RETIRING` runs in `retired`: with `false` between the first check of the entry at the socket's name and
    /// the rename of that entry, and with `true` between that rename and the check of the moved entry.
    pub(crate) static RETIRING: std::cell::RefCell<Option<Retiring>> =
        const { std::cell::RefCell::new(None) };
}

/// `retired` removes the entry at `path` where `own` reads true for it and returns whether it removed one. It
/// never unlinks `path`. Behind a first check it renames the entry to `<path>.<pid>.aside` by `state::aside`,
/// which replaces nothing, checks the moved entry and unlinks it at that name. A moved entry that `own` reads
/// false for, or cannot read, returns to `path` by the same rename; where another entry took `path` meanwhile,
/// the moved entry stays at the aside name and the call returns that rename's error.
fn retired(path: &Path, own: &dyn Fn(&Path) -> std::io::Result<bool>) -> std::io::Result<bool> {
    if !own(path)? {
        return Ok(false);
    }
    #[cfg(test)]
    let hook = |moved: bool| {
        RETIRING.with_borrow_mut(|hook| {
            if let Some(hook) = hook {
                hook(moved);
            }
        });
    };
    #[cfg(test)]
    hook(false);
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".{}.aside", std::process::id()));
    let aside = PathBuf::from(aside);
    super::state::aside(path, &aside)?;
    #[cfg(test)]
    hook(true);
    match own(&aside) {
        Ok(true) => std::fs::remove_file(&aside).map(|()| true),
        unowned => {
            super::state::aside(&aside, path)?;
            unowned
        }
    }
}

pub(crate) fn socket_held(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let entry = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)?;
    if !entry.metadata()?.file_type().is_socket() {
        return Err(ErrorKind::AlreadyExists.into());
    }
    // The descriptor's number resolves in the calling thread's table, the table the open used.
    let held = Path::new("/proc/thread-self/fd").join(entry.as_raw_fd().to_string());
    std::fs::set_permissions(held, std::fs::Permissions::from_mode(0o600))?;
    Ok(entry)
}

pub(crate) fn same_entry(path: &Path, entry: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let (named, held) = (std::fs::symlink_metadata(path)?, entry.metadata()?);
    Ok((named.dev(), named.ino()) == (held.dev(), held.ino()))
}

fn broken(error: std::io::Error) -> String {
    format!("the channel: {:?}", error.kind())
}

const ENDED: &str = "the channel failed on an earlier operation";

fn armed(clock: &mut impl FnMut() -> Option<u64>, span_us: u64) -> Result<u64, String> {
    let now = clock().ok_or("the clock is unreadable")?;
    now.checked_add(span_us)
        .ok_or_else(|| "the limit overflows the clock".to_owned())
}

/// Returns the time left before `end_us`, capped at [`WAIT`]. It returns an error when `clock()` yields `None` or `now >= end_us`.
fn left(clock: &mut impl FnMut() -> Option<u64>, end_us: u64) -> Result<Duration, String> {
    let now = clock().ok_or("the clock is unreadable")?;
    match end_us.checked_sub(now) {
        Some(left) if left > 0 => Ok(WAIT.min(Duration::from_micros(left))),
        _ => Err("the owner did not answer inside the limit".to_owned()),
    }
}

/// Connects a nonblocking socket to `path` and returns it blocking. A full backlog returns `WouldBlock` at once, so the caller's loop bounds the wait for it.
pub(crate) fn dial(path: &Path) -> std::io::Result<UnixStream> {
    use std::os::fd::{FromRawFd, OwnedFd};
    let address = addressed(path)?;
    let kind = libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;
    // SAFETY: `socket` takes integers alone, and its result is checked before use.
    let fd = unsafe { libc::socket(libc::AF_UNIX, kind, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `socket` returned a fresh open `fd`. `OwnedFd::from_raw_fd` takes sole ownership.
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    let length = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
    // SAFETY: `address` is a valid `sockaddr_un` that outlives the call, and `length` is its size.
    if unsafe { libc::connect(fd, (&raw const address).cast(), length) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let stream = UnixStream::from(socket);
    stream.set_nonblocking(false)?;
    Ok(stream)
}

fn addressed(path: &Path) -> std::io::Result<libc::sockaddr_un> {
    use std::os::unix::ffi::OsStrExt;
    let name = path.as_os_str().as_bytes();
    // SAFETY: `sockaddr_un` holds integers and byte arrays alone, for which all-zero bytes are a valid value.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if name.len() >= address.sun_path.len() || name.contains(&0) {
        return Err(ErrorKind::InvalidInput.into());
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (slot, &byte) in address.sun_path.iter_mut().zip(name) {
        *slot = byte as libc::c_char;
    }
    Ok(address)
}

/// The client side of the owner's socket, with one operation pending at a time.
pub(crate) struct Remote<C: FnMut() -> Option<u64>> {
    stream: Option<UnixStream>,
    run: String,
    cycle: u64,
    session: u64,
    next: Ids,
    pending: Option<(u64, u64, Op)>,
    max_reply: usize,
    block: Vec<u8>,
    clock: C,
    span_us: u64,
    end_us: u64,
    #[cfg(test)]
    refused_as: Option<String>,
}

impl<C: FnMut() -> Option<u64>> Remote<C> {
    pub(crate) fn connect(
        dir: &Path,
        (run, cycle, session): (&str, u64, u64),
        largest: usize,
        (clock, span): (C, Duration),
    ) -> Result<Self, String> {
        Self::dialed(dir, (run, cycle, Some(session)), largest, (clock, span))
    }

    pub(crate) fn adopt(
        dir: &Path,
        (run, cycle): (&str, u64),
        largest: usize,
        (clock, span): (C, Duration),
    ) -> Result<Self, String> {
        Self::dialed(dir, (run, cycle, None), largest, (clock, span))
    }

    fn dialed(
        dir: &Path,
        (run, cycle, session): (&str, u64, Option<u64>),
        largest: usize,
        (clock, span): (C, Duration),
    ) -> Result<Self, String> {
        let mut clock = clock;
        let max_reply = (largest.checked_mul(2))
            .and_then(|twice| twice.checked_add(MAX_REQUEST))
            .ok_or("the largest record leaves no bound for a reply")?;
        let span_us = u64::try_from(span.as_micros()).map_err(|_| "the limit overflows")?;
        let end_us = armed(&mut clock, span_us)?;
        let path = dir.join(SOCKET);
        let stream = loop {
            let wait = left(&mut clock, end_us)?;
            let dialed = match addressed(&path).and_then(|_| std::fs::symlink_metadata(&path)) {
                Ok(entry) if entry.file_type().is_socket() => dial(&path),
                Ok(_) => return Err("the entry at the owner's socket name is no socket".to_owned()),
                Err(error) => Err(error),
            };
            match dialed {
                Ok(stream) => break stream,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::NotFound
                            | ErrorKind::ConnectionRefused
                            | ErrorKind::WouldBlock
                            | ErrorKind::Interrupted
                    ) =>
                {
                    std::thread::sleep(wait)
                }
                Err(error) => return Err(format!("the owner's socket: {:?}", error.kind())),
            }
        };
        let mut remote = Self {
            stream: Some(stream),
            run: run.to_owned(),
            cycle,
            session: session.unwrap_or(0),
            next: Ids(0),
            pending: None,
            max_reply,
            block: vec![0u8; BLOCK],
            clock,
            span_us,
            end_us,
            #[cfg(test)]
            refused_as: None,
        };
        remote.sent(asked_line(PROBE, ("", cycle), SESSION, (0, 0, 0)).as_bytes())?;
        let probed = remote.unchecked(PROBE)?;
        match session {
            Some(session) if session != probed.session => {
                return Err(format!("the reply is of session {}", probed.session));
            }
            None if !Session::is_activated(probed.session) => {
                let session = probed.session;
                return Err(format!(
                    "the owner answers under session {session}, which no tenure activated"
                ));
            }
            _ => {}
        }
        remote.session = probed.session;
        match probed.replied {
            Replied::Foreign => Ok(remote),
            other => Err(format!("the owner answered {other:?} to the session check")),
        }
    }

    /// `queued` returns `None` when the read would block and `Some(0)` at EOF. A `Some(1)` result means `queued` consumed one byte and the caller must end the exchange.
    fn queued(&mut self) -> Result<Option<usize>, String> {
        let stream = self.stream.as_mut().ok_or(ENDED)?;
        stream.set_nonblocking(true).map_err(broken)?;
        let read = loop {
            match stream.read(&mut self.block[..1]) {
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                read => break read,
            }
        };
        stream.set_nonblocking(false).map_err(broken)?;
        match read {
            Ok(read) => Ok(Some(read)),
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(broken(error)),
        }
    }

    /// Every reply follows its request, so input queued before a request is written is an unsolicited reply.
    fn sent(&mut self, line: &[u8]) -> Result<(), String> {
        match self.queued()? {
            None => {}
            Some(0) => return Err("the channel ended".to_owned()),
            Some(_) => return Err("the channel holds a reply no request asked for".to_owned()),
        }
        let stream = self.stream.as_mut().ok_or(ENDED)?;
        let mut at = 0;
        while at < line.len() {
            let wait = left(&mut self.clock, self.end_us)?;
            stream.set_write_timeout(Some(wait)).map_err(broken)?;
            match stream.write(&line[at..]) {
                Ok(0) => return Err("the channel ended".to_owned()),
                Ok(sent) => at += sent,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(broken(error)),
            }
        }
        Ok(())
    }

    fn line(&mut self, id: u64) -> Result<Reply, String> {
        let reply = self.unchecked(id)?;
        if reply.session != self.session {
            return Err(format!("the reply is of session {}", reply.session));
        }
        Ok(reply)
    }

    fn unchecked(&mut self, id: u64) -> Result<Reply, String> {
        let mut line = Vec::new();
        loop {
            let stream = self.stream.as_mut().ok_or(ENDED)?;
            let wait = left(&mut self.clock, self.end_us)?;
            stream.set_read_timeout(Some(wait)).map_err(broken)?;
            let read = match stream.read(&mut self.block) {
                Ok(0) => return Err("the channel ended".to_owned()),
                Ok(read) => read,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(broken(error)),
            };
            let fresh = &self.block[..read];
            let end = fresh.iter().position(|&byte| byte == b'\n');
            let text = line.len().checked_add(end.unwrap_or(read));
            if text.is_none_or(|text| text > self.max_reply) {
                return Err("the reply is longer than its bound".to_owned());
            }
            line.extend_from_slice(fresh);
            match end {
                Some(at) if at + 1 == read => break,
                Some(_) => return Err("the reply holds more than one line".to_owned()),
                None => {}
            }
        }
        if self.queued()?.is_some_and(|read| read > 0) {
            return Err("the reply holds more than one line".to_owned());
        }
        line.pop();
        let text = std::str::from_utf8(&line).map_err(|_| "the reply's text")?;
        let (reply, _stated) = stated_reply(text, id)?;
        #[cfg(test)]
        {
            self.refused_as = _stated;
        }
        Ok(reply)
    }

    fn received(&mut self, id: u64) -> Result<Reply, String> {
        let reply = self.line(id)?;
        if reply.replied == Replied::Foreign {
            return Err("the owner is of another run or cycle".to_owned());
        }
        Ok(reply)
    }
}

impl<C: FnMut() -> Option<u64>> Remote<C> {
    /// `Ops` and `Call` share one wire id sequence per `Remote`, so each returned id identifies a single request for reply matching.
    fn send(&mut self, request: Request) -> Result<u64, String> {
        if self.pending.is_some() {
            return Err("an operation is pending on the channel".to_owned());
        }
        if self.stream.is_none() {
            return Err(ENDED.to_owned());
        }
        let Some(id) = self.next.take() else {
            self.stream = None;
            return Err("the channel's ids are spent".to_owned());
        };
        let line = request_line(id, &self.run, self.cycle, request);
        let sent = armed(&mut self.clock, self.span_us).and_then(|end_us| {
            self.end_us = end_us;
            self.sent(line.as_bytes())
        });
        if sent.is_err() {
            self.stream = None;
        }
        sent.map(|()| id)
    }

    fn reply(&mut self, id: u64) -> Result<Reply, String> {
        let reply = self.received(id);
        if reply.is_err() {
            self.stream = None;
        }
        reply
    }
}

impl<C: FnMut() -> Option<u64>> Ops for Remote<C> {
    /// `settle` pairs the caller's `id` with the outcome in `ended`; `send` assigns the wire id. A get ends `Mismatched` when its reply is an `error` with a version and bytes, or a `mismatched`.
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        match self.send(request) {
            Ok(wire) => {
                self.pending = Some((id, wire, request.op));
                None
            }
            Err(_) => Some(Outcome::Error),
        }
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let Some((id, wire, op)) = self.pending.take() else {
            return;
        };
        let outcome = match self.reply(wire) {
            Ok(reply) => outcome(op, &reply.replied),
            Err(_) => Outcome::Error,
        };
        ended.push((id, outcome));
    }
}

pub(crate) fn outcome(op: Op, replied: &Replied) -> Outcome {
    let read = op == Op::Get;
    match replied {
        Replied::Acked if !read => Outcome::Acked,
        Replied::Hit {
            bytes,
            judged_error: false,
            ..
        } if read && !bytes.is_empty() => Outcome::Hit,
        Replied::Hit {
            judged_error: true, ..
        } if read => Outcome::Mismatched,
        Replied::Mismatched if read => Outcome::Mismatched,
        Replied::Miss if read => Outcome::Miss,
        Replied::Refused => Outcome::Refused,
        _ => Outcome::Error,
    }
}

impl<C: FnMut() -> Option<u64>> Call for Remote<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        #[cfg(test)]
        {
            self.refused_as = None;
        }
        let id = self.send(request)?;
        self.reply(id)
    }

    #[cfg(test)]
    fn refused_as(&self) -> Option<&str> {
        self.refused_as.as_deref()
    }

    #[cfg(test)]
    fn called(&mut self, request: Request, sent: &mut dyn FnMut()) -> Result<Reply, String> {
        self.refused_as = None;
        let id = self.send(request)?;
        sent();
        self.reply(id)
    }

    /// The look of a remote whose call ended its stream reads as ended: the remote closed that connection
    /// itself. A stream whose descriptor cannot be copied for the look gives a look that fails with the copy's
    /// error each time it is asked.
    #[cfg(test)]
    fn ending(&self) -> Option<Box<dyn Fn() -> Result<bool, String> + Send>> {
        let Some(stream) = self.stream.as_ref() else {
            return Some(Box::new(|| Ok(true)));
        };
        match stream.try_clone() {
            Ok(stream) => Some(Box::new(move || hung_up(&stream))),
            Err(error) => {
                let kind = error.kind();
                let uncopied = move || {
                    Err(format!(
                        "the connection's descriptor was not copied: {kind:?}"
                    ))
                };
                Some(Box::new(uncopied))
            }
        }
    }
}
