use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::ops::{Op, Ops, Outcome, Request, Verified};
use super::owner::FORM;

pub(crate) const SOCKET: &str = "owner.sock";
const MAX_REQUEST: usize = 1024;
const WAIT: Duration = Duration::from_millis(20);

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
    bytes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Replied {
    Acked,
    Hit {
        version: u64,
        bytes: Vec<u8>,
        at_us: u64,
    },
    Miss,
    Refused,
    Error,
    Foreign,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) session: u64,
    pub(crate) replied: Replied,
}

pub(crate) trait Call {
    fn call(&mut self, request: Request) -> Result<Reply, String>;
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

pub(crate) fn request_line(id: u64, run: &str, cycle: u64, request: Request) -> String {
    let asked = Asked {
        form: FORM,
        id,
        run: run.to_owned(),
        cycle,
        op: match request.op {
            Op::Fill => "fill",
            Op::Invalidate => "invalidate",
            Op::Get => "read",
        }
        .to_owned(),
        key: request.key,
        version: request.version,
        class: request.class as u64,
    };
    format!("{}\n", serde_json::to_string(&asked).unwrap_or_default())
}

pub(crate) fn parse_reply(line: &str, id: u64) -> Result<Reply, String> {
    let told: Told = serde_json::from_str(line).map_err(|error| format!("the reply: {error}"))?;
    if told.form != FORM || told.id != id {
        return Err(format!(
            "the reply is of form {} and id {}",
            told.form, told.id
        ));
    }
    let replied = match (told.outcome.as_str(), told.version, told.at_us, &told.bytes) {
        ("acked", None, None, None) => Replied::Acked,
        ("miss", None, None, None) => Replied::Miss,
        ("refused", None, None, None) => Replied::Refused,
        ("error", None, None, None) => Replied::Error,
        ("foreign", None, None, None) => Replied::Foreign,
        ("hit", Some(version), Some(at_us), Some(bytes)) => Replied::Hit {
            version,
            at_us,
            bytes: unhex(bytes).ok_or("the reply's bytes")?,
        },
        _ => return Err(format!("the reply's outcome {:?}", told.outcome)),
    };
    Ok(Reply {
        session: told.session,
        replied,
    })
}

pub(crate) struct Desk {
    run: String,
    cycle: u64,
    session: u64,
    flight: Option<u64>,
}

impl Desk {
    pub(crate) fn new(run: &str, cycle: u64, session: u64) -> Self {
        Self {
            run: run.to_owned(),
            cycle,
            session,
            flight: None,
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.flight.is_some()
    }

    fn told(&self, id: u64, outcome: &str, hit: Option<(Verified, u64)>) -> String {
        let (version, at_us, bytes) = match hit {
            Some((verified, at_us)) => (
                Some(verified.version),
                Some(at_us),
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
            at_us,
            bytes,
        };
        format!("{}\n", serde_json::to_string(&told).unwrap_or_default())
    }

    pub(crate) fn request(
        &mut self,
        line: &str,
        ops: &mut impl Ops,
    ) -> Result<Option<String>, String> {
        let asked: Asked =
            serde_json::from_str(line).map_err(|error| format!("the request: {error}"))?;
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
        Ok(ops
            .start(asked.id, request)
            .map(|outcome| self.ended(outcome, None, None)))
    }

    pub(crate) fn ended(
        &mut self,
        outcome: Outcome,
        verified: Option<Verified>,
        at_us: Option<u64>,
    ) -> String {
        let id = self.flight.take().unwrap_or(0);
        match (verified.zip(at_us), outcome) {
            (Some(hit), Outcome::Hit | Outcome::Error) => self.told(id, "hit", Some(hit)),
            (_, Outcome::Acked) => self.told(id, "acked", None),
            (_, Outcome::Miss) => self.told(id, "miss", None),
            (_, Outcome::Refused) => self.told(id, "refused", None),
            (_, Outcome::Hit | Outcome::Error) => self.told(id, "error", None),
        }
    }
}

pub(crate) struct Server {
    listener: UnixListener,
    path: PathBuf,
    stream: Option<UnixStream>,
    inbox: Vec<u8>,
    outbox: Vec<u8>,
    orphaned: bool,
    desk: Desk,
}

impl Server {
    pub(crate) fn bind(dir: &Path, desk: Desk) -> std::io::Result<Self> {
        let path = dir.join(SOCKET);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_socket() => std::fs::remove_file(&path)?,
            Ok(_) => return Err(ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            path,
            stream: None,
            inbox: Vec::with_capacity(MAX_REQUEST),
            outbox: Vec::new(),
            orphaned: false,
            desk,
        })
    }

    fn hang_up(&mut self) {
        self.orphaned = self.desk.busy();
        self.stream = None;
        self.inbox.clear();
        self.outbox.clear();
    }

    pub(crate) fn ended(
        &mut self,
        outcome: Outcome,
        verified: Option<Verified>,
        at_us: Option<u64>,
    ) {
        let reply = self.desk.ended(outcome, verified, at_us);
        if !std::mem::take(&mut self.orphaned) && self.stream.is_some() {
            self.outbox = reply.into_bytes();
        }
    }

    pub(crate) fn turn(&mut self, ops: &mut impl Ops) {
        if self.stream.is_none() {
            let Ok((stream, _)) = self.listener.accept() else {
                return;
            };
            if stream.set_nonblocking(true).is_err() {
                return;
            }
            self.stream = Some(stream);
        }
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        if !self.outbox.is_empty() {
            match stream.write(&self.outbox) {
                Ok(0) => return self.hang_up(),
                Ok(sent) => drop(self.outbox.drain(..sent)),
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
            Ok(Some(reply)) => self.outbox = reply.into_bytes(),
            Ok(None) => {}
            Err(_) => self.hang_up(),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub(crate) struct Remote<C: FnMut() -> Option<u64>> {
    stream: UnixStream,
    run: String,
    cycle: u64,
    session: u64,
    next: u64,
    sent: Option<u64>,
    max_reply: usize,
    clock: C,
    limit_us: u64,
    reply: Option<Result<Reply, String>>,
}

impl<C: FnMut() -> Option<u64>> Remote<C> {
    pub(crate) fn connect(
        dir: &Path,
        (run, cycle, session): (&str, u64, u64),
        largest: usize,
        (clock, limit_us): (C, u64),
    ) -> Result<Self, String> {
        let failed = |error: std::io::Error| format!("the owner's socket: {:?}", error.kind());
        let mut clock = clock;
        let stream = loop {
            match UnixStream::connect(dir.join(SOCKET)) {
                Ok(stream) => break stream,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::NotFound | ErrorKind::ConnectionRefused
                    ) && clock().is_some_and(|now| now < limit_us) =>
                {
                    std::thread::sleep(WAIT)
                }
                Err(error) => return Err(failed(error)),
            }
        };
        stream.set_read_timeout(Some(WAIT)).map_err(failed)?;
        stream.set_write_timeout(Some(WAIT)).map_err(failed)?;
        Ok(Self {
            stream,
            run: run.to_owned(),
            cycle,
            session,
            next: 0,
            sent: None,
            max_reply: largest.saturating_mul(2).saturating_add(MAX_REQUEST),
            clock,
            limit_us,
            reply: None,
        })
    }

    fn inside(&mut self) -> bool {
        (self.clock)().is_some_and(|now| now < self.limit_us)
    }

    fn sent(&mut self, line: &[u8]) -> Result<(), String> {
        let mut at = 0;
        while at < line.len() {
            match self.stream.write(&line[at..]) {
                Ok(0) => return Err("the channel ended".to_owned()),
                Ok(sent) => at += sent,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) && self.inside() => {}
                Err(error) => return Err(format!("the channel: {:?}", error.kind())),
            }
        }
        Ok(())
    }

    fn received(&mut self, id: u64) -> Result<Reply, String> {
        let (mut line, mut block) = (Vec::new(), vec![0u8; 65536]);
        loop {
            match self.stream.read(&mut block) {
                Ok(0) => return Err("the channel ended".to_owned()),
                Ok(read) => line.extend_from_slice(&block[..read]),
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) && self.inside() => {}
                Err(error) => return Err(format!("the channel: {:?}", error.kind())),
            }
            if line.last() == Some(&b'\n') {
                break;
            }
            if line.len() > self.max_reply || line.contains(&b'\n') {
                return Err("the reply is longer than one line of its bound".to_owned());
            }
        }
        let text = std::str::from_utf8(&line[..line.len() - 1]).map_err(|_| "the reply's text")?;
        let reply = parse_reply(text, id)?;
        if reply.session != self.session {
            return Err(format!("the reply is of session {}", reply.session));
        }
        Ok(reply)
    }
}

impl<C: FnMut() -> Option<u64>> Ops for Remote<C> {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        let line = request_line(id, &self.run, self.cycle, request);
        match self.sent(line.as_bytes()) {
            Ok(()) => {
                self.sent = Some(id);
                None
            }
            Err(error) => {
                self.reply = Some(Err(error));
                Some(Outcome::Error)
            }
        }
    }

    fn step(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let Some(id) = self.sent.take() else {
            return;
        };
        let reply = self.received(id);
        let outcome = match &reply {
            Ok(reply) => match reply.replied {
                Replied::Acked => Outcome::Acked,
                Replied::Hit { .. } => Outcome::Hit,
                Replied::Miss => Outcome::Miss,
                Replied::Refused | Replied::Foreign => Outcome::Refused,
                Replied::Error => Outcome::Error,
            },
            Err(_) => Outcome::Error,
        };
        self.reply = Some(reply);
        ended.push((id, outcome));
    }
}

impl<C: FnMut() -> Option<u64>> Call for Remote<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut ended = Vec::with_capacity(1);
        if self.start(self.next, request).is_none() {
            self.step(&mut ended);
        }
        self.next += 1;
        self.reply.take().unwrap_or(Err("no reply".to_owned()))
    }
}
