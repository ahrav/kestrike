//! [`Channel::open`] makes a case's containment channel ahead of the case's start: the FIFOs
//! `<stem>.requests` and `<stem>.acks` in the run directory its caller names, written with the
//! caller's authority, and a thread that reads the requests end. The thread relays the first frame,
//! which requests containment of the case's own endpoint, to the controller through [`ask`], and
//! writes `contained <endpoint>` to the acks end once the controller's answer proves the containment.
//! [`Channel::end`] stops and joins the thread, closes both ends, removes both FIFOs and writes the
//! exchanges into the case's entry.

use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use super::controller::{Asked, Controller, ask};
use super::lane::{Case, Error, Role};
use crate::environ::{self, Environ};
use crate::hardware_host::{self, Clocks, POLL};
use crate::hardware_lane::{CHANNEL, artifact_name};
use crate::json::{Object, Value};
use crate::python;
use crate::text::{Text, text};

/// The thread reads at most `FRAME` bytes at a time and refuses a frame of `FRAME` bytes or more.
const FRAME: usize = 4096;

/// The words that a proving answer puts ahead of the endpoint, one line each.
const CONTAINED: [&str; 4] = ["fenced", "device contained", "host contained", "contained"];

/// The run directory that holds the channel's FIFOs, and the case's standard output and standard
/// error files, whose lines that hold `census` each exchange records.
#[derive(Clone, Copy, Debug)]
pub struct Files<'f> {
    pub directory: &'f Path,
    pub stdout: &'f Path,
    pub stderr: &'f Path,
}

/// The open channel of one case. [`Channel::end`] closes it and records its exchanges; a channel
/// dropped without that call closes the same way and drops the exchanges.
#[must_use = "the channel's thread, ends and FIFOs stay until its end"]
#[derive(Debug)]
pub struct Channel {
    requests: Option<End>,
    acks: Option<End>,
    done: Arc<AtomicBool>,
    thread: Option<JoinHandle<Bridged>>,
}

/// `relay` holds the error that ended the thread, if any, and `closing` the first close or removal
/// that failed.
#[must_use = "an error of the relay or of the close goes unreported"]
#[derive(Debug)]
pub struct Closed {
    pub relay: Option<Error>,
    pub closing: Option<Error>,
}

#[derive(Debug)]
struct End {
    path: PathBuf,
    file: Arc<File>,
}

/// The thread's exchanges and the error that ended it, given back at its join.
#[derive(Debug)]
struct Bridged {
    exchanges: Vec<Value>,
    error: Option<Error>,
}

/// The case's identity for the controller's request, the endpoint the case may ask to contain, the
/// controller with the clock its window runs on, and the case's two output files.
struct Bridge<K> {
    role: Role,
    case: Text,
    endpoint: Option<Text>,
    controller: Controller,
    clocks: K,
    streams: [PathBuf; 2],
}

impl Channel {
    /// `open` makes `<stem>.requests` and then `<stem>.acks` in `files.directory`, `<stem>` being
    /// [`artifact_name`] of the case's id, each by [`made`], an open for reading and writing, which
    /// on a FIFO returns with no other end open, and [`checked`]. It sets each path, the
    /// requests first, in `environ` and in the entry's `inputs` under the names of [`CHANNEL`], sets
    /// the entry's `channel` to an empty list, and starts the thread with a clone of `role`, the
    /// case's id, the `KESTRIKE_MAPPINGS` text of `inputs` as the endpoint, `controller` and `clocks`.
    ///
    /// # Errors
    ///
    /// `open` returns [`Error::Channel`] if the entry contains a non-object `inputs` value, the case's
    /// id names no file, a FIFO's name is taken, an open or its check fails, or the thread does not
    /// start; `environ` and the entry stay as they were.
    pub fn open<K: Clocks + Send + 'static>(
        role: &Role,
        case: &Case,
        files: &Files<'_>,
        controller: Controller,
        clocks: K,
        environ: &mut Environ,
        entry: &mut Object,
    ) -> Result<Self, Error> {
        let endpoint = match entry.get("inputs") {
            Some(Value::Object(inputs)) => match inputs.get("KESTRIKE_MAPPINGS") {
                Some(Value::String(endpoint)) => Some(endpoint.clone()),
                _ => None,
            },
            None => None,
            Some(_) => return Err(fault("the case's entry holds inputs that are no object")),
        };
        let stem = artifact_name(&case.id)
            .to_os()
            .ok_or_else(|| fault("the case's id names no file"))?;
        let mut channel = Self {
            requests: None,
            acks: None,
            done: Arc::new(AtomicBool::new(false)),
            thread: None,
        };
        let requests = fifo(files.directory, &stem, "requests")?;
        let (reading, requests_path) = (Arc::clone(&requests.file), requests.path.clone());
        channel.requests = Some(requests);
        let acks = fifo(files.directory, &stem, "acks")?;
        let (writing, acks_path) = (Arc::clone(&acks.file), acks.path.clone());
        channel.acks = Some(acks);
        let done = Arc::clone(&channel.done);
        let bridge = Bridge {
            role: role.clone(),
            case: case.id.clone(),
            endpoint,
            controller,
            clocks,
            streams: [files.stdout.to_owned(), files.stderr.to_owned()],
        };
        let spawned = thread::Builder::new()
            .name(String::from("containment channel"))
            .spawn(move || bridge.run(&reading, &writing, &done))
            .map_err(Error::Channel)?;
        channel.thread = Some(spawned);
        let paths = [(CHANNEL[0], requests_path), (CHANNEL[1], acks_path)];
        let fill = |inputs: &mut Object| {
            for (name, path) in &paths {
                inputs.insert(*name, Value::String(Text::from_os(path.as_os_str())));
            }
        };
        match entry.get_mut("inputs") {
            Some(Value::Object(inputs)) => fill(inputs),
            _ => {
                let mut inputs = Object::new();
                fill(&mut inputs);
                entry.insert("inputs", Value::Object(inputs));
            }
        }
        for (name, path) in paths {
            environ::set(environ, name, path.into_os_string());
        }
        entry.insert("channel", Value::Array(Vec::new()));
        Ok(channel)
    }

    /// `end` sets the stop flag, joins the thread with no limit of its own, closes the acks end and
    /// removes its FIFO, then closes the requests end and removes its FIFO, and sets the entry's
    /// `channel` to the thread's exchanges. A call of [`ask`] in flight holds the join for up to the
    /// controller's window and its reap's bound. `end` runs all four closes and removals whatever
    /// fails; a panic of the thread resumes behind them, ahead of the write of `channel`.
    pub fn end(mut self, entry: &mut Object) -> Closed {
        let (joined, closed) = self.shut();
        let bridged = match joined {
            Some(Ok(bridged)) => bridged,
            Some(Err(panic)) => std::panic::resume_unwind(panic),
            None => Bridged {
                exchanges: Vec::new(),
                error: None,
            },
        };
        entry.insert("channel", Value::Array(bridged.exchanges));
        Closed {
            relay: bridged.error,
            closing: closed.err().map(Error::Channel),
        }
    }

    /// A second `shut` finds `thread`, `acks` and `requests` empty and returns `(None, Ok(()))`.
    fn shut(&mut self) -> (Option<thread::Result<Bridged>>, io::Result<()>) {
        self.done.store(true, Ordering::Release);
        let joined = self.thread.take().map(JoinHandle::join);
        let mut closed = Ok(());
        for end in [self.acks.take(), self.requests.take()]
            .into_iter()
            .flatten()
        {
            let shut = close(end.file);
            let removed = fs::remove_file(&end.path);
            if closed.is_ok() {
                closed = shut.and(removed).map_err(|error| named(&end.path, &error));
            }
        }
        (joined, closed)
    }
}

impl Drop for Channel {
    /// `drop` calls `shut` and discards both the join result and the cleanup result, including during
    /// unwinding.
    fn drop(&mut self) {
        let _ = self.shut();
    }
}

const PAST: &str = "not relayed: frame past 4096 bytes";
const _: () = assert!(FRAME == 4096);
const SECOND: &str = "not relayed: a second exchange";
const SKIPPED: &str = "not relayed";
const OTHER: &str = "not relayed: endpoint is not KESTRIKE_MAPPINGS";
const UNTERMINATED: &str = "unterminated at the case's exit";

impl<K: Clocks> Bridge<K> {
    fn run(mut self, requests: &File, acks: &File, done: &AtomicBool) -> Bridged {
        let mut exchanges = Vec::new();
        let error = self.relayed(requests, acks, done, &mut exchanges).err();
        Bridged { exchanges, error }
    }

    /// `relayed` reads and writes through blocking descriptors. A write of the acknowledgement into
    /// a full acks pipe waits until a reader takes bytes from it, and a read of the requests end that
    /// another reader emptied after the poll waits for the next frame; the join waits as long.
    fn relayed(
        &mut self,
        requests: &File,
        acks: &File,
        done: &AtomicBool,
        exchanges: &mut Vec<Value>,
    ) -> Result<(), Error> {
        let mut pending = Vec::new();
        loop {
            let stopping = done.load(Ordering::Acquire);
            let wait = if stopping { 0 } else { POLL.as_millis() };
            if readable(requests, wait).map_err(Error::Channel)? {
                let mut chunk = [0; FRAME];
                let read = read(requests, &mut chunk).map_err(Error::Channel)?;
                pending.extend_from_slice(&chunk[..read]);
            } else if stopping {
                if !pending.is_empty() {
                    let mut exchange = exchange_of(Text::from(decoded(&pending)), Vec::new());
                    exchange.insert("answer", Value::String(Text::from(UNTERMINATED)));
                    exchanges.push(Value::Object(exchange));
                }
                return Ok(());
            }
            let mut lines = Vec::new();
            while let Some(at) = pending.iter().position(|&byte| byte == b'\n') {
                lines.push(pending[..at].to_vec());
                pending.drain(..=at);
            }
            if pending.len() >= FRAME {
                lines.push(pending[..FRAME].to_vec());
            }
            for line in lines {
                if !self.answered(&line, stopping, acks, exchanges)? {
                    return Ok(());
                }
            }
        }
    }

    /// `answered` appends the exchange of `line` to `exchanges` and returns whether the relay reads
    /// on. Where [`Bridge::contained`] fails, `answered` appends the exchange before it returns the
    /// error.
    fn answered(
        &mut self,
        line: &[u8],
        stopping: bool,
        acks: &File,
        exchanges: &mut Vec<Value>,
    ) -> Result<bool, Error> {
        let text = decoded(&line[..line.len().min(FRAME)]);
        let census = self.census();
        let mut exchange = exchange_of(Text::from(text.as_str()), census.clone());
        let named = text
            .strip_prefix("contain ")
            .filter(|named| !named.is_empty());
        let reads_on = match named {
            _ if line.len() >= FRAME => answered_with(&mut exchange, PAST, false),
            _ if !exchanges.is_empty() => answered_with(&mut exchange, SECOND, false),
            None => answered_with(&mut exchange, SKIPPED, true),
            Some(_) if stopping => answered_with(&mut exchange, SKIPPED, true),
            Some(named)
                if self
                    .endpoint
                    .as_ref()
                    .is_none_or(|endpoint| *endpoint != named) =>
            {
                answered_with(&mut exchange, OTHER, true)
            }
            Some(named) => self
                .contained(named, census, acks, &mut exchange)
                .map(|()| true),
        };
        exchanges.push(Value::Object(exchange));
        reads_on
    }

    /// `contained` asks the controller to contain `endpoint` and sets the exchange's `answer`. It
    /// writes the acknowledgement, then sets `acknowledged`, where the controller exited 0 and its
    /// output split at line feeds holds each line of [`CONTAINED`] with the endpoint.
    fn contained(
        &mut self,
        endpoint: &str,
        census: Vec<Text>,
        acks: &File,
        exchange: &mut Object,
    ) -> Result<(), Error> {
        let (code, output) = match self.asked(endpoint, census)? {
            Asked::Unanswered(reason) => {
                exchange.insert("answer", Value::String(reason));
                return Ok(());
            }
            Asked::Answer { code, output } => (code, output),
        };
        let said: Vec<Text> = output
            .to_str()
            .unwrap_or_default()
            .split('\n')
            .map(Text::from)
            .collect();
        let lines = Value::Array(said.iter().cloned().map(Value::String).collect());
        let answer = text!("exit ", code.to_string(), ": ", python::repr(&lines));
        exchange.insert("answer", Value::String(answer));
        let proven = |word: &&str| said.contains(&text!(*word, " ", endpoint));
        if code == 0 && CONTAINED.iter().all(proven) {
            let mut written = acks;
            written
                .write_all(format!("contained {endpoint}\n").as_bytes())
                .map_err(Error::Channel)?;
            exchange.insert("acknowledged", Value::Bool(true));
        }
        Ok(())
    }

    /// `census` returns the lines that hold `census` from the case's standard output first, then from
    /// its standard error. It reads each stream at call time with [`hardware_host::read`] and splits
    /// the result with [`Text::splitlines`].
    fn census(&self) -> Vec<Text> {
        let word = Text::from("census");
        self.streams
            .iter()
            .flat_map(|stream| hardware_host::read(stream).unwrap_or_default().splitlines())
            .filter(|line| line.contains(&word))
            .collect()
    }

    fn asked(&mut self, endpoint: &str, census: Vec<Text>) -> Result<Asked, Error> {
        let mut request = Object::new();
        let episode = Text::from_os(&self.role.episode);
        request.insert("episode", Value::String(episode));
        request.insert("profile", Value::String(self.role.profile.clone()));
        request.insert("role", Value::String(self.role.name.clone()));
        request.insert("case", Value::String(self.case.clone()));
        request.insert("endpoint", Value::String(Text::from(endpoint)));
        let census = census.into_iter().map(Value::String).collect();
        request.insert("census", Value::Array(census));
        let request = Value::Object(request);
        ask(
            &self.controller,
            "contain-endpoint",
            &request,
            &mut self.clocks,
        )
    }
}

fn exchange_of(request: Text, census: Vec<Text>) -> Object {
    let mut exchange = Object::new();
    exchange.insert("request", Value::String(request));
    let census = census.into_iter().map(Value::String).collect();
    exchange.insert("census", Value::Array(census));
    exchange.insert("acknowledged", Value::Bool(false));
    exchange
}

fn decoded(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn answered_with(exchange: &mut Object, answer: &str, reads_on: bool) -> Result<bool, Error> {
    exchange.insert("answer", Value::String(Text::from(answer)));
    Ok(reads_on)
}

/// `fifo` creates and opens `<stem>.<suffix>` in `directory`. If the open fails, `fifo` attempts to
/// remove the FIFO and returns the open error; a file that [`checked`] refuses stays at the name.
fn fifo(directory: &Path, stem: &OsStr, suffix: &str) -> Result<End, Error> {
    let mut name = stem.to_owned();
    name.push(".");
    name.push(suffix);
    let path = directory.join(name);
    made(&path).map_err(|error| Error::Channel(named(&path, &error)))?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|error| {
            let _ = fs::remove_file(&path);
            Error::Channel(named(&path, &error))
        })?;
    let file = checked(file).map_err(|error| Error::Channel(named(&path, &error)))?;
    Ok(End {
        path,
        file: Arc::new(file),
    })
}

fn fault(reason: &str) -> Error {
    Error::Channel(io::Error::new(io::ErrorKind::InvalidInput, reason))
}

fn named(path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// `made` makes a FIFO at `path` with mode 0600 less the umask; `mkfifo` fails with `EEXIST` where
/// the name is taken, whatever kind of file holds it.
fn made(path: &Path) -> io::Result<()> {
    let name = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the path holds a NUL byte"))?;
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `mkfifo` only reads it.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `checked` returns `InvalidInput` if the opened descriptor's own status names a file type other
/// than a FIFO.
fn checked(file: File) -> io::Result<File> {
    if file.metadata()?.file_type().is_fifo() {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the opened file is no FIFO",
        ))
    }
}

fn close(file: Arc<File>) -> io::Result<()> {
    let file = Arc::try_unwrap(file).map_err(|_| io::Error::other("the end is still shared"))?;
    let fd = file.into_raw_fd();
    // SAFETY: `fd` is the descriptor `into_raw_fd` released, which nothing else owns or closes.
    if unsafe { libc::close(fd) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `readable` polls `file` for up to `wait` milliseconds and counts any returned event as readable,
/// so the following read can report a pending error. It retries with the full timeout when `poll`
/// returns `Interrupted`.
fn readable(file: &File, wait: u128) -> io::Result<bool> {
    let timeout = libc::c_int::try_from(wait).unwrap_or(libc::c_int::MAX);
    let mut polled = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, whose count is 1.
        if unsafe { libc::poll(&raw mut polled, 1, timeout) } >= 0 {
            return Ok(polled.revents != 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn read(mut file: &File, chunk: &mut [u8]) -> io::Result<usize> {
    loop {
        match file.read(chunk) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            read => return read,
        }
    }
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod tests;
