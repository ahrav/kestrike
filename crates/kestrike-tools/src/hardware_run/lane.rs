//! A [`Lane`] is the state of one role's cases on a host: the role's custody over the resolved
//! custody directory, its observer log, its clocks, the lane's recorded signal, the rows of what
//! it holds and the role's first failure. A row names a group that a hold found alive or, under
//! group 0, a host that a marker with no process group holds. [`Lane::wait_after`] waits for the
//! predecessor's readiness, and `relay` appends a case's observations to the log.
//!
//! Within a process, at most one lane holds a claim on each resolved custody directory, so only the
//! claiming lane writes the process's sentinel there. Every census of a lane reads the process
//! table that [`Lane::new`] checked.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::hardware_host::{
    Clocks, Custody, CustodyError, EventError, Observer, ObserverError, POLL, StopError,
    TRANSCRIPT_BYTES, read_within,
};
use crate::hardware_lane::{OBSERVER_SECONDS, is_episode_name};
use crate::host_stop::{Delivered, Interrupted, Record};
use crate::json::{Object, Value};
use crate::ownership::{Opened, open_regular};
use crate::paths::pure_bytes;
use crate::process::{Interrupt, own_view};
use crate::test_run::{REJECTED, Stop};
use crate::text::{Text, text};

/// The claims of [`Lane::new`]: the [`pure_bytes`] form of each custody directory that a lane of
/// this process holds. A sentinel's name holds the process's id alone, so two lanes of one process
/// over one directory would write one sentinel.
static CLAIMED: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

static LANES: AtomicU64 = AtomicU64::new(0);

/// The custody directory, the boot identity's path and the observer directory that a [`Lane`] reads
/// and writes. An empty `observer` names no log. The lane reads the kernel's process table,
/// `/proc`.
#[derive(Clone, Copy, Debug)]
pub struct Host<'p> {
    pub custody: &'p Path,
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
    /// `new` returns a [`REJECTED`] refusal when `episode` is no episode name, which keeps the log
    /// named for it one file name inside its directory, when `ready` or `after` holds a value other
    /// than text or null, or when a supplied `kill` is not a finite number of 0 seconds or more beside
    /// a readiness line.
    pub fn new(
        episode: &OsStr,
        profile: Text,
        name: Text,
        declaration: &Object,
    ) -> Result<Self, Error> {
        let named = Text::from_os(episode);
        if !is_episode_name(&named) {
            return Err(Error::refused(text!(named.repr(), " is no episode name")));
        }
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

/// The checked manifest fields used to supervise and close one case.
#[derive(Clone, Debug)]
pub struct Case {
    pub(super) id: Text,
    pub(super) deadline: f64,
    pub(super) grace: f64,
    pub(super) grace_shown: String,
    pub(super) closes_on_sigterm: bool,
    pub(super) restoration: Value,
}

impl Case {
    /// The caller supplies a checked manifest case within the JSON reader's nesting limit.
    /// The restoration value travels unchanged in the containment request.
    ///
    /// # Errors
    ///
    /// A missing field, a non-text ID, a non-boolean close declaration, or a deadline or grace
    /// outside the positive finite seconds gives a [`REJECTED`] refusal.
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
        let grace = case
            .get("grace")
            .and_then(seconds_of)
            .filter(|grace| *grace > 0.0)
            .ok_or_else(|| Error::refused(text!(id, "'s grace is no count of seconds above 0")))?;
        let Some(Value::Bool(closes_on_sigterm)) = case.get("closes_on_sigterm") else {
            return Err(Error::refused(text!(
                id,
                "'s closes_on_sigterm is no boolean"
            )));
        };
        let restoration = case
            .get("restoration")
            .ok_or_else(|| Error::refused(text!(id, " has no restoration")))?;
        Ok(Self {
            id: id.clone(),
            deadline,
            grace,
            grace_shown: case
                .get("grace")
                .map(crate::python::repr)
                .unwrap_or_default(),
            closes_on_sigterm: *closes_on_sigterm,
            restoration: restoration.clone(),
        })
    }
}

/// Why a lane's step ended without its result.
#[derive(Debug)]
pub enum Error {
    /// The step refused its input: `code` is the exit code a tool gives for the refusal and `reason`
    /// its sentence.
    Refused { code: i32, reason: Text },
    /// The shared start refused the case's files, its command or the SIGCHLD action.
    Start(Stop),
    /// The spawn failed, or an environment name holds `=` after its first byte.
    Unstarted(io::Error),
    /// An observer error that `Lane::supervise` leaves to the ending step, or one of `wait_after`'s
    /// reads and append.
    Observer(ObserverError),
    /// A custody census, leader check, group signal or stop proof failed.
    Custody(StopError),
    /// A read of the process table failed.
    Processes(CustodyError),
    /// A read of the case's leader, or the stop that reaps it, failed.
    Process(io::Error),
    /// A reading of the monotonic clock failed.
    Clock(io::Error),
    /// A sleep returned a signal.
    Sleep(Interrupted),
    /// A step of `Lane::supervise` behind the start panicked with this message.
    Panicked(Text),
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
            Self::Panicked(message) => write!(f, "the case's supervision panicked: {message}"),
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
            Self::Refused { .. } | Self::Sleep(_) | Self::Panicked(_) | Self::Entry => None,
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
    pub(super) guarded: Option<u32>,
    pub(super) claim: Vec<u8>,
    pub(super) id: u64,
    pub(super) relayed: Vec<(PathBuf, u64)>,
    /// A handle of each of the two transcripts the lane made for its last started case, standard
    /// output's first, kept from ahead of the case's start until the read behind the case takes
    /// them. While a handle is held its file keeps its device and inode numbers, so that read
    /// tells the file the lane made from another put at its name.
    pub(super) transcripts: Option<[File; 2]>,
    pub(super) gate: std::sync::Arc<super::controller::Gate>,
    pub(super) marks: super::controller::Marks,
}

impl<C: Clocks> Drop for Lane<'_, C> {
    /// A lane whose case is open, or whose sentinel stands as the only guard of a group its ending
    /// step did not reap, keeps its custody directory claimed for the rest of the process.
    fn drop(&mut self) {
        if self.running.is_none() && self.guarded.is_none() {
            let mut claimed = CLAIMED.lock().unwrap_or_else(PoisonError::into_inner);
            claimed.retain(|claim| *claim != self.claim);
        }
    }
}

impl<'a, C: Clocks> Lane<'a, C> {
    /// `new` checks that `self/status` of the kernel's process table, `/proc`, names this process's
    /// one id, and the lane's censuses read that table: a census sees a group member only where the
    /// mounted `/proc` lists it. The ending step's probe of the kernel after a reap finds a member
    /// that a census missed; the hold's stop proof and the marker's census read the mounted table
    /// alone. `new` resolves `host.custody` and claims it
    /// for this lane, then makes the role's custody over `host`'s paths, with the resolved custody
    /// directory, and its observer log under `host.observer`, whose lock waits last
    /// [`OBSERVER_SECONDS`]. The resolved directory is the longest leading part of
    /// `std::path::absolute(host.custody)` that exists, resolved through its links by
    /// `fs::canonicalize`, with the names behind it appended; the claim is `pure_bytes` of it, and
    /// every marker the lane writes or removes stands in it. `new` computes the claim once, from
    /// the path as it resolves during the call.
    ///
    /// # Errors
    ///
    /// `new` returns a [`REJECTED`] refusal before it writes any file: for an empty `host.custody`;
    /// one that names `/proc` where `own_view` refuses its `self/status` (unreadable, with no
    /// `NStgid` line, or with a line other than this process's one id); one that names
    /// `host.custody` where it cannot be resolved, a `..` among the names behind its existing part
    /// included; and one that names `host.custody` where another lane of this process holds the
    /// resolved directory.
    pub fn new(
        host: &Host<'_>,
        role: Role,
        interrupt: &'a Interrupt,
        clocks: C,
    ) -> Result<Self, Error> {
        Self::new_over(host, Path::new("/proc"), role, interrupt, clocks)
    }

    /// `new_over` is [`Lane::new`] over the process table `table`, which the module's cases build.
    pub(super) fn new_over(
        host: &Host<'_>,
        table: &Path,
        role: Role,
        interrupt: &'a Interrupt,
        clocks: C,
    ) -> Result<Self, Error> {
        if table.as_os_str().is_empty() || host.custody.as_os_str().is_empty() {
            return Err(Error::refused(Text::from(
                "the process table's or the custody directory's path is empty",
            )));
        }
        own_view(table, std::process::id()).map_err(|error| {
            Error::refused(text!(
                "the process table ",
                table,
                " is refused: ",
                error.to_string()
            ))
        })?;
        let directory = resolved(host.custody).map_err(|error| {
            Error::refused(text!(
                "the custody directory ",
                host.custody,
                " cannot be resolved: ",
                error.to_string()
            ))
        })?;
        let claim = pure_bytes(directory.as_os_str().as_bytes());
        {
            let mut claimed = CLAIMED.lock().unwrap_or_else(PoisonError::into_inner);
            if claimed.contains(&claim) {
                return Err(Error::refused(text!(
                    "the custody directory ",
                    host.custody,
                    " is held by another lane of this process"
                )));
            }
            claimed.push(claim.clone());
        }
        let marks = super::controller::Marks {
            directory: directory.clone(),
            boot: host.boot.to_owned(),
            episode: Text::from_os(&role.episode),
            profile: role.profile.clone(),
            role: role.name.clone(),
        };
        let custody = Custody::new(
            &directory,
            table,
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
            directory,
            proc: table.to_owned(),
            boot: host.boot.to_owned(),
            role,
            observer,
            interrupt,
            clocks,
            held: Vec::new(),
            first_failure: None,
            running: None,
            guarded: None,
            claim,
            id: LANES.fetch_add(1, Ordering::Relaxed),
            relayed: Vec::new(),
            transcripts: None,
            gate: std::sync::Arc::default(),
            marks,
        })
    }

    /// The role's first failure: the first sentence [`Lane::fail`] was given.
    pub fn first_failure(&self) -> Option<&Text> {
        self.first_failure.as_ref()
    }

    /// Each group whose hold found it alive, by its ID, with the custody text the hold set in the
    /// case's entry. The text can name a stop that the hold could not prove or a marker it could not
    /// write; the custody directory shows whether the marker exists. A row under group 0 names no
    /// group: it carries the custody text of a marker with a null `pgid`, a silent controller's
    /// or an unproven device stop's, which holds the host whatever process lives on it.
    pub fn held(&self) -> &[(u32, Text)] {
        &self.held
    }

    pub fn fail(&mut self, reason: Text) {
        self.first_failure.get_or_insert(reason);
    }

    /// `wait_after` polls the `after` role for a `ready` event. Each poll, one [`POLL`] apart, reads
    /// one snapshot of the log's events of that role and this profile. `wait_after` acknowledges the
    /// snapshot's first `ready` event: it appends an `ack` with `acknowledges` set to that event's
    /// `ordinal` and `case` set to `case.id`, and returns the result of the append as [`recorded`]
    /// reads it: an `ack` whose whole line stands in the log is the acknowledgement it returns,
    /// also where the append's unlock or close failed behind the line. It returns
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
                match member(event, "kind")? {
                    Value::String(kind) if *kind == "ready" => {
                        let mut fields = Object::new();
                        fields.insert("acknowledges", member(event, "ordinal")?.clone());
                        fields.insert("case", Value::String(case.id.clone()));
                        let appended =
                            self.observer
                                .append(&mut self.clocks, &mut record, "ack", fields);
                        return recorded(appended).map_err(Error::Observer);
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
    /// `Some(event)`, or fails at its unlock or its close behind the event's whole line, which
    /// [`recorded`] reads as that event, `relay` returns `Error::Entry` if `observed` holds a
    /// non-array value.
    /// Otherwise, `relay` adds `event` to the array, creating it if the member is missing. `relay`
    /// skips a stream when opening, seeking or reading fails, and one whose name holds no regular
    /// file: its open waits on no FIFO.
    ///
    /// No part of a line longer than a turn's read is an observation. Where the chunk a turn
    /// reads is of the full budget of a transcript and holds no line feed, `relay` moves the
    /// offset past the chunk. A turn reads the byte ahead of its offset with its chunk: where
    /// that byte is no line feed, the offset stands inside a line whose start an earlier turn
    /// passed, and `relay` moves past the bytes up to that line's line feed and reads none of
    /// them as a line. Behind a turn that moved past whole lines the byte is a line feed, so
    /// the offset alone says where the relay stands.
    ///
    /// That byte is one of the budget's count, so behind a stream's start a turn's new bytes
    /// are the budget less one: a line of exactly the budget's count of bytes with its line
    /// feed is relayed at a stream's start and passed over behind it. The lane's cases write
    /// no observation of that length; no rule here holds an observation's detail to one. A
    /// line that holds no line feed yet is read again from its start at each turn until its
    /// line feed comes or it fills a turn's new bytes. The turn that reads a passed line's
    /// line feed relays the observations behind it in the same call, and the lane relays once
    /// more when the case has ended. An observation stays unrelayed where that last turn does
    /// not reach the line feed of the long line ahead of it; the read of that transcript
    /// behind the case fails the role, since the stream is longer than the budget.
    ///
    /// # Errors
    ///
    /// `relay` returns [`Error::Observer`] on the first append error other than `Written`,
    /// with the offset already past every complete line of that read.
    pub(super) fn relay(
        &mut self,
        case: &Case,
        entry: &mut Object,
        relayed: &mut [(PathBuf, u64)],
    ) -> Result<(), Error> {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        for (stream, offset) in relayed.iter_mut() {
            let budget = u64::try_from(TRANSCRIPT_BYTES).unwrap_or(u64::MAX);
            let Some(data) = past(stream, offset.saturating_sub(1), budget) else {
                continue;
            };
            let moved = |bytes: usize| u64::try_from(bytes).unwrap_or(u64::MAX);
            let full = data.len() >= TRANSCRIPT_BYTES;
            let (ahead, read) = match (*offset, data.split_first()) {
                (0, _) => (b'\n', &data[..]),
                (_, Some((ahead, read))) => (*ahead, read),
                (_, None) => continue,
            };
            let inside = match (ahead, read.iter().position(|&byte| byte == b'\n')) {
                (b'\n', _) => 0,
                (_, Some(end)) => end + 1,
                (_, None) => {
                    *offset = offset.saturating_add(moved(read.len()));
                    continue;
                }
            };
            let lines = &read[inside..];
            let last = lines.iter().rposition(|&byte| byte == b'\n');
            let whole = last.map_or(0, |last| last + 1);
            let passed = match whole {
                0 if full && inside == 0 => lines.len(),
                whole => whole,
            };
            *offset = offset.saturating_add(moved(inside + passed));
            let text = Text::from(String::from_utf8_lossy(&lines[..whole]).into_owned());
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
                let appended =
                    self.observer
                        .append_after(&mut self.clocks, &mut record, "observed", fields);
                let appended = recorded(appended).map_err(Error::Observer)?;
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

/// `recorded` reads the result of an append as what the log holds of the event. An append
/// whose unlock or close failed behind the write of its whole line,
/// [`ObserverError::Written`], is an event that was recorded: `recorded` gives the event the
/// variant holds, which is the event of that line, and the lane stores it as it stores the
/// event of an append that returned. The lane makes no second append for it, which would be a
/// second event under another ordinal, and no read of the log, whose own unlock can fail as
/// the append's did. Every other result stays as the append gave it:
/// [`ObserverError::Write`] among them, behind which a part of the line may stand, so only
/// `Written` says that the whole line does. Each append whose result the lane reads goes
/// through this function ahead of what its caller stores and ahead of [`failure`].
pub(super) fn recorded(
    appended: Result<Option<Object>, ObserverError>,
) -> Result<Option<Object>, ObserverError> {
    match appended {
        Err(ObserverError::Written { event, .. }) => Ok(Some(event)),
        appended => appended,
    }
}

/// `failure` returns `true` for observer errors the lane records as the case's stop: `Directory`,
/// `Open`, `Lock`, `Held`, `Clock`, `Read`, `Node` and `Write`. `Written` is none of them: its
/// event's line stands, [`recorded`] reads it as that event ahead of this function, and a
/// caller that handed one over would end the role by the error, as a fault, where a stop
/// would say that the lane could not record an event that the log holds.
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
        ObserverError::Written { .. }
        | ObserverError::Interrupted(_)
        | ObserverError::Undecodable { .. }
        | ObserverError::TooLong { .. }
        | ObserverError::Malformed { .. }
        | ObserverError::Line { .. }
        | ObserverError::Unterminated { .. }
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

/// The bytes of `stream` from `offset` on, at most `most` of them, or none where
/// its open, its seek or its read fails or its name holds no regular file. The open goes through
/// [`open_regular`], which does not wait for a FIFO's writer and gives the file only where its
/// descriptor names a regular file. A stream that holds more behind the offset than `most`
/// gives the rest at its caller's next turns, from the offset the caller moves, and a stream
/// shorter than the offset gives no byte. The relay and the readiness search of
/// `hardware_run/supervise.rs` each read a case's streams through it, from an offset of their
/// own. [`Lane::relay`] reads [`TRANSCRIPT_BYTES`] at a turn and moves its offset past whole
/// lines, and past a chunk of the full budget that holds no line feed. The search reads one
/// byte past what the budget leaves behind its place.
pub(super) fn past(stream: &Path, offset: u64, most: u64) -> Option<Vec<u8>> {
    let Ok(Opened::File(file)) = open_regular(stream) else {
        return None;
    };
    past_in(&file, offset, most)
}

/// The bytes of the open `file` from `offset` on, at most `most` of them, or none where its
/// seek or its read fails. [`past`] and [`past_of`] read the file they opened through it.
fn past_in(mut file: &File, offset: u64, most: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut data = Vec::new();
    file.take(most).read_to_end(&mut data).ok()?;
    Some(data)
}

/// [`past`] of the file at `path`, only where `ours` holds of the device and inode of the
/// file that it opened and that file is a regular file. Both are read by one status call of
/// the open descriptor and not from the path, so the bytes are those of the compared file;
/// another file at the path gives none. The opener waits for no end of a FIFO and opens none.
/// The readiness search reads a case's readiness file through it and holds no descriptor
/// behind the call.
pub(super) fn past_of(
    path: &Path,
    ours: impl Fn((u64, u64)) -> bool,
    offset: u64,
    most: u64,
) -> Option<Vec<u8>> {
    let Ok(Opened::File(file)) = open_regular(path) else {
        return None;
    };
    let status = file.metadata().ok()?;
    if !status.is_file() || !ours((status.dev(), status.ino())) {
        return None;
    }
    past_in(&file, offset, most)
}

/// The text of a case's transcript at `path` for a read during the case, by the host module's
/// reader within [`TRANSCRIPT_BYTES`]: none for a transcript the reader does not return and for
/// one past the budget, of which the lane reads no part as the case's output.
pub(super) fn transcript(path: &Path) -> Option<Text> {
    read_within(path, TRANSCRIPT_BYTES).unwrap_or(None)
}

/// `resolved` canonicalizes the longest existing leading part of the absolute `custody` and appends
/// the remaining names; it returns `InvalidInput` where one of those names is `..` or a root, and
/// the canonicalization's `NotFound` where the directory entry of such a name exists, as a link
/// whose target is missing does. It asks for that entry by the parent joined with the bare name, so
/// the entry check detects a dangling final link even when `custody` ends in a slash.
fn resolved(custody: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(custody)?;
    let mut behind = Vec::new();
    let mut existing = absolute.as_path();
    loop {
        match std::fs::canonicalize(existing) {
            Ok(mut real) => {
                real.extend(behind.iter().rev());
                return Ok(real);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let (Some(name), Some(parent)) = (existing.file_name(), existing.parent()) else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "a name behind the existing directories is no plain name",
                    ));
                };
                match std::fs::symlink_metadata(parent.join(name)) {
                    Err(missing) if missing.kind() == io::ErrorKind::NotFound => {}
                    Ok(_) => return Err(error),
                    Err(unread) => return Err(unread),
                }
                behind.push(name);
                existing = parent;
            }
            Err(error) => return Err(error),
        }
    }
}

pub(super) fn seconds_of(value: &Value) -> Option<f64> {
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
