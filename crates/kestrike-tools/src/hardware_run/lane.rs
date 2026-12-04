use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::hardware_host::{
    Clocks, Custody, CustodyError, EventError, Observer, ObserverError, POLL, StopError,
};
use crate::hardware_lane::OBSERVER_SECONDS;
use crate::host_stop::{Delivered, Interrupted, Record};
use crate::json::{Object, Value};
use crate::process::{Interrupt, own_view};
use crate::test_run::{REJECTED, Stop};
use crate::text::{Text, text};

/// The custody directory, the process table, the boot identity's path and the observer directory
/// that a [`Lane`] reads and writes. An empty `observer` names no log.
#[derive(Clone, Copy, Debug)]
pub struct Host<'p> {
    pub custody: &'p Path,
    pub proc: &'p Path,
    pub boot: &'p Path,
    pub observer: &'p OsStr,
}

/// The episode, profile and role a lane's cases run under, with the role's readiness line, its kill
/// point in seconds behind readiness, and the role it starts behind.
#[derive(Clone, Debug)]
pub struct Role {
    pub(super) episode: OsString,
    pub(super) profile: Text,
    pub(super) name: Text,
    pub(super) ready: Option<Text>,
    pub(super) kill: Option<f64>,
    pub(super) after: Option<Text>,
}

impl Role {
    /// `new` reads `ready`, `kill` and `after` from the role's manifest `declaration`. An absent or
    /// null `ready` and an empty one name no readiness line; an absent or null `after` names no role.
    ///
    /// # Errors
    ///
    /// `new` returns a [`REJECTED`] refusal when `ready` or `after` holds a value other than text or
    /// null, or when a supplied `kill` is not a finite number of 0 seconds or more beside a readiness
    /// line.
    pub fn new(
        episode: &OsStr,
        profile: Text,
        name: Text,
        declaration: &Object,
    ) -> Result<Self, Error> {
        let refused = |member: &str, kind: &str| {
            Error::refused(text!("the role ", &name, "'s ", member, " is no ", kind))
        };
        let ready = match declaration.get("ready") {
            None | Some(Value::Null) => None,
            Some(Value::String(line)) => Some(line.clone()).filter(|line| !line.is_empty()),
            Some(_) => return Err(refused("ready", "text")),
        };
        let kill = match declaration.get("kill") {
            None => None,
            Some(value) => Some(
                seconds_of(value)
                    .filter(|kill| *kill >= 0.0 && ready.is_some())
                    .ok_or_else(|| {
                        refused("kill", "count of 0 seconds or more behind a readiness line")
                    })?,
            ),
        };
        let after = match declaration.get("after") {
            None | Some(Value::Null) => None,
            Some(Value::String(after)) => Some(after.clone()),
            Some(_) => return Err(refused("after", "text")),
        };
        Ok(Self {
            episode: episode.to_owned(),
            profile,
            name,
            ready,
            kill,
            after,
        })
    }
}

/// One case of a role: its `id` and its deadline in seconds from the start.
#[derive(Clone, Debug)]
pub struct Case {
    pub(super) id: Text,
    pub(super) deadline: f64,
}

impl Case {
    /// `new` reads `id` and `deadline` from the case's manifest object.
    ///
    /// # Errors
    ///
    /// `new` returns a [`REJECTED`] refusal unless `id` is text and `deadline` is a finite number
    /// above 0.
    pub fn new(case: &Object) -> Result<Self, Error> {
        let Some(Value::String(id)) = case.get("id") else {
            return Err(Error::refused(Text::from("a case's id is no text")));
        };
        let deadline = case
            .get("deadline")
            .and_then(seconds_of)
            .filter(|deadline| *deadline > 0.0)
            .ok_or_else(|| {
                Error::refused(text!(id, "'s deadline is no count of seconds above 0"))
            })?;
        Ok(Self {
            id: id.clone(),
            deadline,
        })
    }
}

/// Why a lane's step ended without its result.
#[derive(Debug)]
pub enum Error {
    Refused {
        code: i32,
        reason: Text,
    },
    /// The shared start refused the case's files, its command or the SIGCHLD action.
    Start(Stop),
    /// The spawn failed, or an environment name holds `=` after its first byte.
    Unstarted(io::Error),
    /// An observer error that `Lane::supervise` leaves to the ending step, or one of `wait_after`'s
    /// reads and append.
    Observer(ObserverError),
    /// A custody marker's census, the group's admission as a leader or its hold failed.
    Custody(StopError),
    /// A read of the process table failed.
    Processes(CustodyError),
    /// A read of the case's leader, or the stop that reaps it, failed.
    Process(io::Error),
    /// A reading of the monotonic clock failed.
    Clock(io::Error),
    /// A sleep returned a signal.
    Sleep(Interrupted),
    /// The entry's `observed` holds a value other than an array.
    Entry,
}

impl Error {
    pub(super) fn refused(reason: Text) -> Self {
        Self::Refused {
            code: REJECTED,
            reason,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused { reason, .. } => write!(f, "{reason}"),
            Self::Start(stop) => write!(f, "{stop}"),
            Self::Unstarted(error) => write!(f, "the case cannot be started: {error}"),
            Self::Observer(error) => write!(f, "{error}"),
            Self::Custody(error) => write!(f, "{error}"),
            Self::Processes(error) => write!(f, "{error}"),
            Self::Process(error) => {
                write!(f, "the case's leader cannot be read or stopped: {error}")
            }
            Self::Clock(error) => write!(f, "the monotonic clock cannot be read: {error}"),
            Self::Sleep(signal) => write!(f, "the lane's sleep ended by {signal}"),
            Self::Entry => write!(f, "the case's entry holds no list observed"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Start(stop) => Some(stop),
            Self::Unstarted(error) | Self::Process(error) | Self::Clock(error) => Some(error),
            Self::Observer(error) => Some(error),
            Self::Custody(error) => Some(error),
            Self::Processes(error) => Some(error),
            Self::Refused { .. } | Self::Sleep(_) | Self::Entry => None,
        }
    }
}

pub struct Lane<'a, C: Clocks> {
    pub(super) custody: Custody,
    pub(super) directory: PathBuf,
    pub(super) proc: PathBuf,
    pub(super) boot: PathBuf,
    pub(super) role: Role,
    pub(super) observer: Observer,
    pub(super) interrupt: &'a Interrupt,
    pub(super) clocks: C,
    pub(super) held: Vec<(u32, Text)>,
    pub(super) first_failure: Option<Text>,
    pub(super) running: Option<u32>,
}

impl<'a, C: Clocks> Lane<'a, C> {
    /// `new` checks that `host.proc` is the process table of this process's PID namespace, then makes
    /// the role's custody over `host`'s paths and its observer log under `host.observer`, whose lock
    /// waits last [`OBSERVER_SECONDS`].
    ///
    /// # Errors
    ///
    /// `new` returns a [`REJECTED`] refusal that names `host.proc` when its `self/status` holds an
    /// `NStgid` line other than this process's one id, before it writes any file.
    pub fn new(
        host: &Host<'_>,
        role: Role,
        interrupt: &'a Interrupt,
        clocks: C,
    ) -> Result<Self, Error> {
        own_view(host.proc, std::process::id()).map_err(|error| {
            Error::refused(text!(
                "the process table ",
                host.proc,
                " is refused: ",
                error.to_string()
            ))
        })?;
        let custody = Custody::new(
            host.custody,
            host.proc,
            host.boot,
            Text::from_os(&role.episode),
            role.profile.clone(),
            role.name.clone(),
        );
        let observer = Observer::new(
            host.observer,
            &role.episode,
            role.profile.clone(),
            role.name.clone(),
            Duration::from_secs_f64(OBSERVER_SECONDS),
        );
        Ok(Self {
            custody,
            directory: host.custody.to_owned(),
            proc: host.proc.to_owned(),
            boot: host.boot.to_owned(),
            role,
            observer,
            interrupt,
            clocks,
            held: Vec::new(),
            first_failure: None,
            running: None,
        })
    }

    /// The role's first failure: the first sentence [`Lane::fail`] was given.
    pub fn first_failure(&self) -> Option<&Text> {
        self.first_failure.as_ref()
    }

    /// Each group the lane holds, by its ID, with the custody its marker records.
    pub fn held(&self) -> &[(u32, Text)] {
        &self.held
    }

    pub fn fail(&mut self, reason: Text) {
        self.first_failure.get_or_insert(reason);
    }

    /// `wait_after` polls the `after` role for a `ready` event. Each poll, one [`POLL`] apart, reads
    /// one snapshot of the log's events of that role and this profile. `wait_after` acknowledges the
    /// snapshot's first `ready` event: it appends an `ack` with `acknowledges` set to that event's
    /// `ordinal` and `case` set to `case.id`, and returns the result of the append. It returns
    /// `Ok(None)` if a snapshot contains `end` but no `ready`, the clock reaches its first reading plus
    /// `wait`, the interrupt records a signal, or the role has no `after`.
    ///
    /// # Errors
    ///
    /// `wait_after` propagates observer errors, clock errors and a signal received during a sleep,
    /// and returns [`EventError::Missing`] if an event it examines lacks `kind` or the first `ready`
    /// event lacks `ordinal`.
    pub fn wait_after(&mut self, case: &Case, wait: Duration) -> Result<Option<Object>, Error> {
        let Some(after) = self.role.after.clone() else {
            return Ok(None);
        };
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let start = self.clocks.monotonic_ns().map_err(Error::Clock)?;
        let deadline = u128::from(start).saturating_add(wait.as_nanos());
        loop {
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            if u128::from(now) >= deadline || self.interrupt.recorded().is_some() {
                return Ok(None);
            }
            let events = self
                .observer
                .events(&mut self.clocks, &mut record)
                .map_err(Error::Observer)?;
            let mut ended = false;
            for event in self
                .observer
                .role_events(&events, &after)
                .map_err(Error::Observer)?
            {
                match member(&event, "kind")? {
                    Value::String(kind) if *kind == "ready" => {
                        let mut fields = Object::new();
                        fields.insert("acknowledges", member(&event, "ordinal")?.clone());
                        fields.insert("case", Value::String(case.id.clone()));
                        return self
                            .observer
                            .append(&mut self.clocks, &mut record, "ack", fields)
                            .map_err(Error::Observer);
                    }
                    Value::String(kind) if *kind == "end" => ended = true,
                    _ => {}
                }
            }
            if ended {
                return Ok(None);
            }
            self.clocks.sleep(&mut record, POLL).map_err(Error::Sleep)?;
        }
    }

    /// `relay` reads each stream of `relayed` past its offset, moves the offset past the last line
    /// feed it read, and replaces invalid UTF-8 sequences with U+FFFD as it decodes the bytes up to
    /// there. `relay` calls [`Observer::append_after`] for each `splitlines` line that starts with
    /// `observe: `, and splits the rest at its first space into the event's `name` and `detail`; a
    /// rest without a space supplies the whole `name` and an empty `detail`. When the append returns
    /// `Some(event)`, `relay` returns `Error::Entry` if `observed` holds a non-array value.
    /// Otherwise, `relay` adds `event` to the array, creating it if the member is missing. `relay`
    /// skips a stream when opening, seeking or reading fails.
    ///
    /// # Errors
    ///
    /// `relay` returns [`Error::Observer`] on the first append failure, with the offset already past
    /// every complete line of that read.
    pub(super) fn relay(
        &mut self,
        case: &Case,
        entry: &mut Object,
        relayed: &mut [(PathBuf, u64)],
    ) -> Result<(), Error> {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        for (stream, offset) in relayed.iter_mut() {
            let Some(data) = past(stream, *offset) else {
                continue;
            };
            let complete = data
                .iter()
                .rposition(|&byte| byte == b'\n')
                .map_or(&data[..0], |last| &data[..=last]);
            let length = u64::try_from(complete.len()).unwrap_or(u64::MAX);
            *offset = offset.saturating_add(length);
            let text = Text::from(String::from_utf8_lossy(complete).into_owned());
            for line in text.splitlines() {
                let Some(observed) = line
                    .to_str()
                    .and_then(|line| line.strip_prefix("observe: "))
                else {
                    continue;
                };
                let (name, detail) = observed.split_once(' ').unwrap_or((observed, ""));
                let mut fields = Object::new();
                fields.insert("name", Value::String(Text::from(name)));
                fields.insert("detail", Value::String(Text::from(detail)));
                fields.insert("case", Value::String(case.id.clone()));
                let appended = self
                    .observer
                    .append_after(&mut self.clocks, &mut record, "observed", fields)
                    .map_err(Error::Observer)?;
                if let Some(event) = appended {
                    match entry.get_mut("observed") {
                        Some(Value::Array(events)) => events.push(Value::Object(event)),
                        Some(_) => return Err(Error::Entry),
                        None => entry.insert("observed", Value::Array(vec![Value::Object(event)])),
                    }
                }
            }
        }
        Ok(())
    }
}

/// `failure` returns `true` for observer errors the lane records as the case's stop: `Directory`,
/// `Open`, `Lock`, `Held`, `Clock`, `Read`, `Node` and `Write`.
pub(super) fn failure(error: &ObserverError) -> bool {
    match error {
        ObserverError::Directory(_)
        | ObserverError::Open(_)
        | ObserverError::Lock(_)
        | ObserverError::Held { .. }
        | ObserverError::Clock(_)
        | ObserverError::Read(_)
        | ObserverError::Node(_)
        | ObserverError::Write(_) => true,
        ObserverError::Interrupted(_)
        | ObserverError::Undecodable { .. }
        | ObserverError::Malformed { .. }
        | ObserverError::Line { .. }
        | ObserverError::Depth { .. }
        | ObserverError::Event(_) => false,
    }
}

fn member<'e>(event: &'e Object, name: &'static str) -> Result<&'e Value, Error> {
    event
        .get(name)
        .ok_or(Error::Observer(ObserverError::Event(EventError::Missing(
            name,
        ))))
}

fn past(stream: &Path, offset: u64) -> Option<Vec<u8>> {
    let mut file = File::open(stream).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).ok()?;
    Some(data)
}

fn seconds_of(value: &Value) -> Option<f64> {
    let seconds = match value {
        Value::Integer(integer) => integer.to_string().parse().ok()?,
        Value::Float(float) => *float,
        _ => return None,
    };
    seconds.is_finite().then_some(seconds)
}

#[cfg(test)]
#[path = "lane_tests.rs"]
pub(super) mod tests;
