//! [`Channel::open`] makes two FIFOs in the run directory and starts a thread that relays the
//! case's request to the controller. The case writes `contain <endpoint>` and a line feed to the
//! requests FIFO. The relay asks the controller through [`ask_marked`] under the lane's [`Gate`]
//! and writes `contained <endpoint>` and a line feed to the acknowledgements FIFO once the
//! controller exits 0 with each line of [`CONTAINED`] for that endpoint. [`Channel::close`] joins
//! the relay, passes each [`Left`] to the lane, then attempts to remove both FIFOs.
//!
//! The relay records one exchange per frame and relays the first frame alone. It ends at a frame
//! of [`FRAME`] bytes or more, at a second frame, and at a failed read or acknowledgement.

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use super::controller::{Gate, Left, Marks, ask_marked};
use super::lane::{Case, Lane, transcript};
use super::role::Execution;
use crate::environ::{self, Environ};
use crate::hardware_host::{Clocks, POLL};
use crate::hardware_lane::CHANNEL;
use crate::json::{Object, Value};
use crate::python::repr;
use crate::text::{Text, text};

/// `FRAME` is the largest read of the requests FIFO in bytes. A frame of `FRAME` bytes or more
/// ends the relay.
const FRAME: usize = 4096;

/// The relay acknowledges once the controller exits with status 0 and its standard output
/// contains each `CONTAINED` entry on a line of its own, followed by a space and the endpoint.
const CONTAINED: [&str; 4] = ["fenced", "device contained", "host contained", "contained"];

/// This input names the single endpoint the relay asks the controller to contain.
const ENDPOINT: &str = "KESTRIKE_MAPPINGS";

pub(super) struct Channel {
    paths: Vec<PathBuf>,
    done: Arc<AtomicBool>,
    relay: JoinHandle<Relayed>,
    /// Duplicates of the relay's two FIFO descriptors. `close` drops them behind the relay's
    /// join, so a case's end reads no end of file and gets no `EPIPE` when the relay returns
    /// before `close`.
    ends: [File; 2],
}

#[derive(Default)]
struct Relayed {
    exchanges: Vec<Value>,
    left: Vec<Left>,
}

struct Relay {
    controller: Text,
    seconds: f64,
    marks: Marks,
    gate: Arc<Gate>,
    case: Text,
    endpoint: Option<Text>,
    requests: File,
    acks: File,
    streams: [PathBuf; 2],
    done: Arc<AtomicBool>,
}

impl Execution<'_> {
    #[expect(clippy::too_many_arguments)]
    pub(super) fn open_channel(
        &mut self,
        case: &Case,
        dir: &Path,
        stem: &Text,
        inputs: &mut Object,
        env: &mut Environ,
        stdout: &Path,
        stderr: &Path,
    ) -> io::Result<Channel> {
        let controller = self.args.controller.clone().unwrap_or_default();
        let seconds = self.args.controller_seconds;
        let lane = self.lane.as_mut().expect("the lane stands ahead of a case");
        let streams = [stdout.to_owned(), stderr.to_owned()];
        Channel::open(
            lane, controller, seconds, case, dir, stem, inputs, env, streams,
        )
    }

    pub(super) fn close_channel(&mut self, channel: Channel) -> Vec<Value> {
        let lane = self.lane.as_mut().expect("the lane stands ahead of a case");
        channel.close(lane)
    }
}

impl Channel {
    /// `open` makes `<dir>/<stem>.requests` and `<dir>/<stem>.acks` as FIFOs of mode 0600 and
    /// opens each for reading and writing, so each open returns before the case opens its end.
    /// It starts the relay with `controller`, the window `seconds` and the output files
    /// `streams`, then sets both paths in `inputs` and `env` under the names of [`CHANNEL`] and
    /// replaces the lane's gate with a clear one that the relay shares.
    ///
    /// # Errors
    ///
    /// Before returning a `mkfifo`, open, or thread-start error, `open` attempts to remove each
    /// FIFO it made. `inputs`, `env` and the lane's gate stay as they stood.
    #[expect(clippy::too_many_arguments)]
    pub(super) fn open<C: Clocks>(
        lane: &mut Lane<'_, C>,
        controller: Text,
        seconds: f64,
        case: &Case,
        dir: &Path,
        stem: &Text,
        inputs: &mut Object,
        env: &mut Environ,
        streams: [PathBuf; 2],
    ) -> io::Result<Self> {
        let [requests_path, acks_path] = CHANNEL.map(|name| {
            let suffix = name.rsplit('_').next().unwrap_or(name).to_lowercase();
            dir.join(format!("{stem}.{suffix}"))
        });
        let requests = fifo(&requests_path)?;
        let acks = match fifo(&acks_path) {
            Ok(acks) => acks,
            Err(error) => {
                drop(requests);
                removed(&[requests_path]);
                return Err(error);
            }
        };
        let paths = vec![requests_path, acks_path];
        let ends = match requests
            .try_clone()
            .and_then(|first| Ok([first, acks.try_clone()?]))
        {
            Ok(ends) => ends,
            Err(error) => {
                drop((requests, acks));
                removed(&paths);
                return Err(error);
            }
        };
        let gate = Arc::new(Gate::default());
        let done = Arc::new(AtomicBool::new(false));
        let endpoint = match inputs.get(ENDPOINT) {
            Some(Value::String(endpoint)) => Some(endpoint.clone()),
            _ => None,
        };
        let relay = Relay {
            controller,
            seconds,
            marks: lane.marks.clone(),
            gate: Arc::clone(&gate),
            case: case.id.clone(),
            endpoint,
            requests,
            acks,
            streams,
            done: Arc::clone(&done),
        };
        let relay = match std::thread::Builder::new()
            .name("containment-relay".to_owned())
            .spawn(move || relay.run())
        {
            Ok(relay) => relay,
            Err(error) => {
                removed(&paths);
                return Err(error);
            }
        };
        for (name, path) in CHANNEL.iter().zip(&paths) {
            inputs.insert(*name, Value::String(Text::from_os(path.as_os_str())));
            environ::set(env, name, path.clone().into_os_string());
        }
        lane.gate = gate;
        Ok(Self {
            paths,
            done,
            relay,
            ends,
        })
    }

    /// `close` sets `done` and joins the relay, which first reads the frames that stand in the
    /// requests FIFO. `close` passes each [`Left`] to the lane, attempts to remove the
    /// acknowledgements FIFO and then the requests FIFO, and records a removal that fails as a
    /// failure of the role. It returns the exchanges in the order of their frames. A relay that
    /// panicked gives one exchange whose answer starts with `not relayed: the relay panicked: `.
    /// `close` appends the panic payload if it is an `&str` or `String`.
    pub(super) fn close<C: Clocks>(self, lane: &mut Lane<'_, C>) -> Vec<Value> {
        self.done.store(true, Ordering::SeqCst);
        let relayed = self.relay.join().unwrap_or_else(|panic| {
            let message = panic
                .downcast_ref::<&str>()
                .map(|message| (*message).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            Relayed {
                exchanges: vec![unrelayed(
                    Text::new(),
                    text!("not relayed: the relay panicked: ", message),
                )],
                left: Vec::new(),
            }
        });
        for left in relayed.left {
            lane.left(left);
        }
        let [requests, acks] = self.ends;
        for (path, end) in self.paths.iter().rev().zip([acks, requests]) {
            drop(end);
            if let Err(error) = fs::remove_file(path) {
                lane.fail(text!(
                    "the containment channel's FIFO ",
                    path,
                    " could not be removed: ",
                    error.to_string()
                ));
            }
        }
        relayed.exchanges
    }
}

fn fifo(path: &Path) -> io::Result<File> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `name` is a NUL-terminated string that outlives the call, which reads it alone.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } < 0 {
        return Err(io::Error::last_os_error());
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .inspect_err(|_| removed(&[path.to_owned()]))
}

fn removed(paths: &[PathBuf]) {
    for path in paths.iter().rev() {
        let _ = fs::remove_file(path);
    }
}

fn unrelayed(request: Text, answer: Text) -> Value {
    let mut exchange = Object::new();
    exchange.insert("request", Value::String(request));
    exchange.insert("census", Value::Array(Vec::new()));
    exchange.insert("acknowledged", Value::Bool(false));
    exchange.insert("answer", Value::String(answer));
    Value::Object(exchange)
}

impl Relay {
    /// `run` polls the requests FIFO for [`POLL`] at a time and splits what it reads at line
    /// feeds. Each complete line, and a pending line of [`FRAME`] bytes or more, is one frame for
    /// [`Relay::frame`]. Once `done` is set, `run` reads without waiting until the FIFO is empty,
    /// records pending bytes as `unterminated at the case's exit` and returns. `run` retries
    /// `Interrupted` errors. For any other poll or read error, `run` records an exchange and
    /// returns.
    fn run(mut self) -> Relayed {
        let mut relayed = Relayed::default();
        let mut pending = Vec::new();
        loop {
            let stopping = self.done.load(Ordering::SeqCst);
            let mut frame = [0; FRAME];
            let read = self.readable(stopping).and_then(|readable| {
                if readable {
                    self.requests.read(&mut frame).map(Some)
                } else {
                    Ok(None)
                }
            });
            match read {
                Ok(Some(count)) => pending.extend_from_slice(&frame[..count]),
                Ok(None) if stopping => {
                    if !pending.is_empty() {
                        relayed.exchanges.push(unrelayed(
                            lossy(&pending),
                            Text::from("unterminated at the case's exit"),
                        ));
                    }
                    return relayed;
                }
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    relayed.exchanges.push(unrelayed(
                        lossy(&pending),
                        text!(
                            "not relayed: the channel cannot be read: ",
                            error.to_string()
                        ),
                    ));
                    return relayed;
                }
            }
            let mut lines: Vec<Vec<u8>> = pending
                .split(|byte| *byte == b'\n')
                .map(<[u8]>::to_vec)
                .collect();
            pending = lines.pop().unwrap_or_default();
            if pending.len() >= FRAME {
                lines.push(pending[..FRAME].to_vec());
            }
            for line in lines {
                if self.frame(&line, stopping, &mut relayed) {
                    return relayed;
                }
            }
        }
    }

    fn readable(&self, stopping: bool) -> io::Result<bool> {
        let mut entry = libc::pollfd {
            fd: self.requests.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = if stopping {
            0
        } else {
            i32::try_from(POLL.as_millis()).unwrap_or(i32::MAX)
        };
        // SAFETY: `entry` is one initialized poll entry that stays writable until the call returns.
        if unsafe { libc::poll(&mut entry, 1, wait) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(entry.revents != 0)
    }

    /// `frame` records one exchange: the first [`FRAME`] bytes of `line` decoded with
    /// replacement characters, the lines of both output files that hold `census`, and the
    /// answer. A census is of both streams or of none: where the reader does not return a
    /// stream, the exchange records no line, and a frame that would be relayed is not, by an
    /// answer that names the stream, so no controller is asked to contain an endpoint on the
    /// lines of one stream alone. `frame` calls [`Relay::asked`] if the first frame is shorter
    /// than [`FRAME`] bytes,
    /// reads `contain ` followed by the endpoint of the case's inputs, and arrives while
    /// `stopping` is clear. `frame` returns `true` where the relay ends: at a frame of [`FRAME`]
    /// bytes or more, at a second frame, and at a failed acknowledgement write.
    fn frame(&mut self, line: &[u8], stopping: bool, relayed: &mut Relayed) -> bool {
        let request = lossy(&line[..line.len().min(FRAME)]);
        let texts: Vec<Option<Text>> = self.streams.iter().map(|at| transcript(at)).collect();
        let unread = self
            .streams
            .iter()
            .zip(&texts)
            .find(|(_, text)| text.is_none());
        let unread = unread.map(|(stream, _)| Text::from_os(stream.as_os_str()).repr());
        let census: Vec<Value> = match unread {
            Some(_) => Vec::new(),
            None => texts
                .into_iter()
                .flatten()
                .flat_map(|text| text.splitlines())
                .filter(|row| row.contains(&Text::from("census")))
                .map(Value::String)
                .collect(),
        };
        let mut exchange = Object::new();
        exchange.insert("request", Value::String(request.clone()));
        exchange.insert("census", Value::Array(census.clone()));
        exchange.insert("acknowledged", Value::Bool(false));
        let named = request
            .to_str()
            .and_then(|request| request.strip_prefix("contain "))
            .filter(|named| !named.is_empty())
            .map(Text::from);
        let mut ends = false;
        let answer = if line.len() >= FRAME {
            ends = true;
            text!("not relayed: frame past ", FRAME, " bytes")
        } else if !relayed.exchanges.is_empty() {
            ends = true;
            Text::from("not relayed: a second exchange")
        } else if stopping {
            Text::from("not relayed")
        } else if let Some(named) = named {
            if self.endpoint.as_ref() != Some(&named) {
                text!("not relayed: endpoint is not ", ENDPOINT)
            } else if let Some(stream) = unread {
                text!(
                    "not relayed: the case's output at ",
                    stream,
                    " cannot be read"
                )
            } else {
                let (answer, failed) = self.asked(&named, census, &mut exchange, relayed);
                ends = failed;
                answer
            }
        } else {
            Text::from("not relayed")
        };
        exchange.insert("answer", Value::String(answer));
        relayed.exchanges.push(Value::Object(exchange));
        ends
    }

    /// `asked` sends the controller the verb `contain-endpoint` with the lane's identity, the
    /// case, the endpoint and the census, and appends `asked.left` to `relayed.left`. When the
    /// controller exits with status 0 and each [`CONTAINED`] entry followed by a space and the
    /// endpoint matches a full line of its output, `asked` attempts to write
    /// `contained <endpoint>` and a line feed and sets `acknowledged` in `exchange` on success.
    /// It returns the answer's text and whether that write failed.
    fn asked(
        &mut self,
        endpoint: &Text,
        census: Vec<Value>,
        exchange: &mut Object,
        relayed: &mut Relayed,
    ) -> (Text, bool) {
        let mut request = Object::new();
        request.insert("episode", Value::String(self.marks.episode.clone()));
        request.insert("profile", Value::String(self.marks.profile.clone()));
        request.insert("role", Value::String(self.marks.role.clone()));
        request.insert("case", Value::String(self.case.clone()));
        request.insert("endpoint", Value::String(endpoint.clone()));
        request.insert("census", Value::Array(census));
        let asked = ask_marked(
            self.controller.clone(),
            self.seconds,
            Text::from("contain-endpoint"),
            request,
            &self.marks,
            Some(&self.gate),
        );
        relayed.left.extend(asked.left);
        let Some(code) = asked.code else {
            return (Text::from(asked.out), false);
        };
        let said: Vec<Text> = asked.out.split('\n').map(Text::from).collect();
        let contained = code == 0
            && CONTAINED
                .iter()
                .all(|word| said.contains(&text!(*word, " ", endpoint)));
        let lines = Value::Array(said.into_iter().map(Value::String).collect());
        let answer = text!("exit ", code, ": ", repr(&lines));
        if !contained {
            return (answer, false);
        }
        let written = text!("contained ", endpoint, "\n")
            .to_os()
            .ok_or_else(|| io::Error::other("the endpoint cannot be encoded"))
            .and_then(|line| self.acks.write_all(line.as_bytes()));
        match written {
            Ok(()) => {
                exchange.insert("acknowledged", Value::Bool(true));
                (answer, false)
            }
            Err(error) => (
                text!(
                    answer,
                    "; the acknowledgement could not be written: ",
                    error.to_string()
                ),
                true,
            ),
        }
    }
}

fn lossy(bytes: &[u8]) -> Text {
    Text::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod tests;
