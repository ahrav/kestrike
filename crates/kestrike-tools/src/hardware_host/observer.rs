//! The observer log of one episode. Under an exclusive lock, [`Observer::append`] counts the log's
//! nonblank lines, numbers its event one past that count unless a caller's `ordinal` field replaces
//! the number, and writes the event and a line feed behind the log's last byte; a log that holds
//! text and does not end at a line boundary refuses the append, which then writes nothing. An
//! observer that was given the word of a run, by [`Observer::invoked`], writes that word into each
//! event it appends from then on, as the member `invocation`; a field of that key in an append
//! takes the word's place. Every
//! open of the log waits on no FIFO and takes a regular file alone, and every read of it stops at
//! the host module's budget of a log: a longer log is refused whole.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::clock::Clocks;
use super::facts::LOG_BYTES;
use crate::fixtures::close;
use crate::host_stop::{Interrupted, Record};
use crate::json::{self, Integer, Object, Value};
use crate::paths;
use crate::python::{self, repr_float};
use crate::text::{Text, newlines, strip_str};

/// The sleep between two attempts at a lock that another holder keeps, and between two walks of the
/// process table in [`stopped`](super::stopped).
pub const POLL: Duration = Duration::from_millis(50);

/// The path of the kernel's node name, which an append reads at each event for its `host`.
pub const NODE: &str = "/proc/sys/kernel/hostname";

/// The log of one episode under one profile and role, or no log when the directory text is empty.
#[derive(Clone, Debug)]
pub struct Observer {
    log: Option<Log>,
    episode: Text,
    profile: Text,
    role: Text,
    /// The word of the run that appends through this observer, and none for an observer that
    /// appends for no run of a role, as the fault controller's.
    invocation: Option<Text>,
    limit: Duration,
    /// The unlock of the log's descriptor, [`File::unlock`] from [`Observer::new`]; the field exists so
    /// that a case can make an unlock fail or be interrupted inside [`Observer::events`] and
    /// [`Observer::append`].
    unlock: Unlock,
}

/// The log's path as it is opened, and its text as an error names it.
#[derive(Clone, Debug)]
struct Log {
    path: PathBuf,
    text: Text,
}

/// Why a read or an append of the log ended without a result.
#[derive(Debug)]
pub enum ObserverError {
    /// Making the log's directory and its parents failed.
    Directory(io::Error),
    /// Opening the log failed, a link at its name included, or the opened log is no regular file:
    /// a directory by `EISDIR`, and every other entry, as a FIFO, by `ESPIPE`.
    Open(io::Error),
    /// A lock attempt failed other than by a lock another holder keeps, or the unlock failed behind a
    /// read that gave its text.
    Lock(io::Error),
    /// Another holder kept the lock until the deadline; `errno` is the refused attempt's.
    Held {
        log: Text,
        errno: i32,
        limit: Duration,
    },
    Interrupted(Interrupted),
    /// Reading the monotonic clock failed.
    Clock(io::Error),
    /// Reading the opened log, or closing it after a read, failed.
    Read(io::Error),
    /// The log's bytes are no UTF-8.
    Undecodable {
        log: Text,
    },
    /// The log holds more than `most` bytes, the reader's budget of a log; none of it is read as
    /// the log, and an append writes nothing.
    TooLong {
        log: Text,
        most: usize,
    },
    /// A nonempty line of a read is no JSON value.
    Malformed {
        log: Text,
        error: json::Error,
    },
    /// A nonblank line under an append is no JSON value, so no ordinal follows from the count.
    Line {
        log: Text,
        error: json::Error,
    },
    /// The log under an append holds text and does not end at a line boundary, so an event
    /// written behind it would join its last line; nothing is written.
    Unterminated {
        log: Text,
    },
    /// Reading [`NODE`] failed.
    Node(io::Error),
    /// Writing the event's line failed; the line may stand in part or not at all.
    Write(io::Error),
    /// The unlock or the close failed behind an append's write, which took every byte of the
    /// event's line with its line feed. It says nothing of a sync, or of what stood in the log
    /// ahead of the line. It holds the event of that line, as the append returns it where no
    /// step fails, so a caller that takes the line for the event it recorded has the event
    /// with no read of the log, and the failed step's error, [`ObserverError::Lock`] for the
    /// unlock and [`ObserverError::Write`] for the close. It is written by that error's words.
    Written {
        event: Object,
        error: Box<ObserverError>,
    },
    /// A field nests arrays and objects so deep that the event's line would pass [`json::MAX_DEPTH`],
    /// which a read refuses; nothing is written.
    Depth {
        key: Text,
    },
    /// An event of [`Observer::ready`]'s read lacks a shape the read needs.
    Event(EventError),
}

/// An event that [`Observer::ready`] cannot judge.
#[derive(Clone, Debug, PartialEq)]
pub enum EventError {
    /// The event is no object.
    NotObject(Value),
    /// The event lacks this member.
    Missing(&'static str),
    /// The `role` of an earlier event of this profile in [`Observer::append_after`]'s frontier is no
    /// JSON string. The value came through [`json::parse`], so its nesting stays within that reader's
    /// [`json::MAX_DEPTH`].
    Role(Value),
    /// [`Observer::ready`] orders an event's `ordinal` against the frontier when both are strings or
    /// both are numbers. For every other operand pair, it returns this error, whose fields name each
    /// operand's JSON type.
    Unordered {
        ordinal: &'static str,
        frontier: &'static str,
    },
}

impl fmt::Display for ObserverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Directory(error) => {
                write!(f, "the observer log's directory cannot be made: {error}")
            }
            Self::Open(error) => write!(f, "the observer log cannot be opened: {error}"),
            Self::Lock(error) => write!(f, "the flock of the observer log failed: {error}"),
            Self::Held { log, limit, .. } => write!(
                f,
                "the observer log {log} stayed locked for {} s",
                repr_float(limit.as_secs_f64())
            ),
            Self::Interrupted(signal) => {
                write!(f, "{signal} arrived during a call on the observer log")
            }
            Self::Clock(error) => write!(f, "the monotonic clock cannot be read: {error}"),
            Self::Read(error) => write!(f, "the observer log cannot be read: {error}"),
            Self::Undecodable { log } => write!(f, "the observer log {log} is no UTF-8"),
            Self::TooLong { log, most } => {
                write!(f, "the observer log {log} is longer than {most} bytes")
            }
            Self::Malformed { log, error } => {
                write!(f, "the observer log {log} is malformed: {error}")
            }
            Self::Line { log, error } => {
                write!(f, "a line of the observer log {log} is no JSON: {error}")
            }
            Self::Unterminated { log } => {
                write!(
                    f,
                    "the observer log {log} ends in a line that no line feed ends"
                )
            }
            Self::Node(error) => write!(f, "{NODE} cannot be read: {error}"),
            Self::Write(error) => write!(f, "the observer log cannot be written: {error}"),
            Self::Written { error, .. } => write!(f, "{error}"),
            Self::Depth { key } => write!(
                f,
                "the observer event's field {} would nest the event's line past {} levels",
                key.repr(),
                json::MAX_DEPTH
            ),
            Self::Event(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ObserverError {}

impl fmt::Display for EventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotObject(event) => {
                write!(f, "an observer event is no object: {}", python::repr(event))
            }
            Self::Missing(member) => write!(f, "an observer event has no member {member:?}"),
            Self::Role(role) => {
                write!(
                    f,
                    "an observer event's role is no text: {}",
                    python::repr(role)
                )
            }
            Self::Unordered { ordinal, frontier } => write!(
                f,
                "an observer event's ordinal, of type {ordinal}, has no order beside its frontier, of \
                 type {frontier}"
            ),
        }
    }
}

impl Observer {
    /// The log `<directory>/<episode>.jsonl`, its path text in the form of [`paths::pure_bytes`], or no
    /// log when `directory` is empty. `limit` sets the deadline of each wait for the log's lock.
    ///
    /// The episode is joined as a path and checked nowhere here: an episode that starts with `/`
    /// replaces the directory and a `..` component stays, so a caller passes an episode of one file
    /// name component, and validates an episode it takes from outside before passing it.
    pub fn new(
        directory: &OsStr,
        episode: &OsStr,
        profile: Text,
        role: Text,
        limit: Duration,
    ) -> Self {
        let log = (!directory.is_empty()).then(|| {
            let mut name = episode.as_bytes().to_vec();
            name.extend_from_slice(b".jsonl");
            let pure = paths::pure_bytes(&paths::join(directory.as_bytes(), &name));
            let path = OsStr::from_bytes(&pure);
            Log {
                path: PathBuf::from(path),
                text: Text::from_os(path),
            }
        });
        Self {
            log,
            episode: Text::from_os(episode),
            profile,
            role,
            invocation: None,
            limit,
            unlock: File::unlock,
        }
    }

    /// This observer with `invocation` as the word of its run: each event it appends from then
    /// on holds the word as its member `invocation`, but for an append whose `fields` hold a
    /// member of that key, which takes the word's place as a field takes the place of any
    /// member of its key. The hardware lane and the fault controller give no field of that
    /// key, so the events of a run of the lane that hold the run's word are the ones it
    /// appends behind a successful call of `Execution::invoke` (`hardware_run/role.rs`),
    /// which gives the run its word. The hardware lane draws
    /// one word for each
    /// run of a role that reaches its first case, ahead of that case, and gives it to both
    /// observers of that run,
    /// so the events of two runs of a
    /// role under one episode differ in it, and the lane's judge holds a release's events,
    /// and a recorded kill's where its run left a word, to
    /// the copy of the word that the lane writes into the run's directory.
    #[must_use]
    pub fn invoked(mut self, invocation: Text) -> Self {
        self.invocation = Some(invocation);
        self
    }

    pub fn path(&self) -> Option<&Path> {
        self.log.as_ref().map(|log| log.path.as_path())
    }

    /// This observer with `unlock` in the place of [`File::unlock`], for a case of another module
    /// that makes an unlock fail behind an append's write.
    #[cfg(test)]
    pub(crate) fn unlocking(mut self, unlock: fn(&File) -> io::Result<()>) -> Self {
        self.unlock = unlock;
        self
    }

    /// Every event of the log, in order, from one read under the shared lock: the nonempty lines, split
    /// at Python's line boundaries once `\r\n` and `\r` read as `\n`. No log and an absent file give none.
    /// The open does not wait on a FIFO, and an entry at the log's name that is no regular file is
    /// refused by [`ObserverError::Open`].
    /// Behind the read, whatever it gave, this function unlocks through the log's descriptor, then
    /// closes the log once, and parses lines only after a successful unlock and close. An unlock that
    /// succeeds ends the lock for every copy of that descriptor, a forked child's included. A close
    /// error takes precedence over the error of a read that failed or gave bytes outside UTF-8, and the
    /// unlock's own failure is then dropped; behind a read that gave its text, an unlock error takes
    /// precedence over a close error.
    ///
    /// # Errors
    ///
    /// [`ObserverError::Open`], the shared lock's [`ObserverError::Lock`], [`ObserverError::Held`],
    /// [`ObserverError::Interrupted`] and [`ObserverError::Clock`], [`ObserverError::Read`] for a failed
    /// read or close, [`ObserverError::TooLong`] for a log past [`LOG_BYTES`], [`ObserverError::Undecodable`] for invalid UTF-8, [`ObserverError::Lock`] for a
    /// failed unlock behind a read that gave its text, and [`ObserverError::Malformed`] for the first
    /// nonempty line that fails to parse as JSON.
    pub fn events(
        &self,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
    ) -> Result<Vec<Value>, ObserverError> {
        let Some(log) = &self.log else {
            return Ok(Vec::new());
        };
        let file = match log.open(OpenOptions::new().read(true)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(ObserverError::Open(error)),
        };
        let held = self.lock(&file, Share::Shared, log, clocks, record)?;
        let read = read_text(&file, log, LOG_BYTES);
        let unlocked = held.release();
        let closed = close(file);
        let text = settled(read, unlocked, closed)?;
        let mut events = Vec::new();
        for line in Text::from(text).splitlines() {
            let Some(line) = line.to_str().filter(|line| !line.is_empty()) else {
                continue;
            };
            events.push(json::parse(line).map_err(|error| ObserverError::Malformed {
                log: log.text.clone(),
                error,
            })?);
        }
        Ok(events)
    }

    /// Appends one event and returns it, or returns none when there is no log. A field whose nesting
    /// would pass [`json::MAX_DEPTH`] in the event's line refuses the append before anything is made.
    /// The directory is made with its parents; the log is opened for reading and appending, made with
    /// mode 0644 when absent, refused where it is no regular file, and locked exclusively. A log
    /// that holds text and does not end at a line boundary, a line feed or a carriage return, refuses
    /// the append with [`ObserverError::Unterminated`] ahead of the parse of its lines. The event's
    /// `ordinal` is one past the count of nonblank lines after `\r\n` and a lone `\r` are normalized to
    /// `\n`;
    /// `monotonic_ns`, `wall_diagnostic` and `host` are read under the lock. The event holds `episode`,
    /// `ordinal`, `profile`, `role`, `kind`, the readings and `host`, then `invocation` where the
    /// observer holds the word of a run, then each member of `fields`,
    /// which takes the place of a member of the same key, `ordinal` included. The line is the event as
    /// `json.dumps(event, sort_keys=True)` writes it, and a newline, written after the log's last byte,
    /// which ends a line or is absent. Behind the write this function unlocks through the log's descriptor,
    /// which on success ends the lock for every copy of that descriptor, a forked child's included;
    /// then the log is closed once and the close checked, and nothing is synced. An error behind the
    /// lock's taking returns as it is: the unlock is attempted before the descriptor closes, and its
    /// own failure and the close's are dropped.
    ///
    /// # Errors
    ///
    /// [`ObserverError::Depth`], the directory, the open, the lock, the read,
    /// [`ObserverError::TooLong`] for a log past [`LOG_BYTES`],
    /// [`ObserverError::Undecodable`], [`ObserverError::Unterminated`], [`ObserverError::Line`] for
    /// the first nonblank line that is no
    /// JSON value, the clock, [`NODE`]'s read, the write, and [`ObserverError::Written`] behind a
    /// write that took the whole line, with the event of that line: over
    /// [`ObserverError::Lock`] for a failed unlock, which returns ahead of the close, and over
    /// [`ObserverError::Write`] for a failed close.
    ///
    /// The calling process must ignore `SIGXFSZ`, so that a write past the soft file size limit fails
    /// with `EFBIG`. A write that stores part of the line before it fails leaves that part in the log.
    /// [`Observer::append_after`] computes its frontier after the parse of the earlier lines and
    /// before the clock's reading.
    pub fn append(
        &self,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
        kind: &str,
        fields: Object,
    ) -> Result<Option<Object>, ObserverError> {
        self.append_with(clocks, record, kind, fields, json::line_sorted)
    }

    /// `append_after` appends as [`Observer::append`] does. Before it builds the event, it sets
    /// `fields["after"]` to the frontier, which replaces a caller's `after`. The frontier maps the
    /// `role` of each earlier event whose `profile` is this observer's text profile and whose `role`
    /// differs from this observer's role to that event's `ordinal`; for each role the last such event
    /// gives the value. `append_after` computes the frontier under the exclusive lock, after it parses
    /// every nonblank line and before it reads the clock.
    ///
    /// # Errors
    ///
    /// The errors of [`Observer::append`]; [`ObserverError::Event`] with [`EventError::NotObject`]
    /// when an earlier line parses as a JSON scalar or array, with [`EventError::Missing`] for an
    /// event of this profile that lacks `role`, or another role's event that lacks `ordinal`, and with
    /// [`EventError::Role`] when an event of this profile has a null, boolean, number, array or object
    /// as its `role`; and [`ObserverError::Depth`] for a frontier that nests [`json::MAX_DEPTH`]
    /// levels or more.
    pub fn append_after(
        &self,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
        kind: &str,
        mut fields: Object,
    ) -> Result<Option<Object>, ObserverError> {
        if let Some(after) = fields.get_mut("after") {
            discard(std::mem::replace(after, Value::Null));
        }
        self.appended(
            clocks,
            record,
            kind,
            fields,
            Frontier::After,
            json::line_sorted,
        )
    }

    /// `role_events` returns, in order, the events of `events` whose `profile` is this observer's
    /// text profile and whose `role` equals the text `role`. It reads only the given `events`, which
    /// the caller takes from [`Observer::events`]: that parse bounds each event's nesting, and so the
    /// depth of the copy an error holds.
    ///
    /// # Errors
    ///
    /// [`ObserverError::Event`] with [`EventError::NotObject`] at the first event that is a JSON
    /// scalar or array, and with [`EventError::Missing`] for `role` at the first event of this profile
    /// that lacks it.
    pub(crate) fn role_events<'e>(
        &self,
        events: &'e [Value],
        role: &Text,
    ) -> Result<Vec<&'e Object>, ObserverError> {
        let profile = Value::String(self.profile.clone());
        let role = Value::String(role.clone());
        let mut ours = Vec::new();
        for event in events {
            let Value::Object(event) = event else {
                return Err(ObserverError::Event(EventError::NotObject(event.clone())));
            };
            if event.get("profile") == Some(&profile) && member(event, "role")? == &role {
                ours.push(event);
            }
        }
        Ok(ours)
    }

    fn append_with(
        &self,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
        kind: &str,
        fields: Object,
        format: impl FnOnce(&Value) -> String,
    ) -> Result<Option<Object>, ObserverError> {
        self.appended(clocks, record, kind, fields, Frontier::None, format)
    }

    fn appended(
        &self,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
        kind: &str,
        mut fields: Object,
        frontier: Frontier,
        format: impl FnOnce(&Value) -> String,
    ) -> Result<Option<Object>, ObserverError> {
        let deep = fields
            .iter()
            .find(|(_, value)| nesting(value) >= json::MAX_DEPTH)
            .map(|(key, _)| key.clone());
        if let Some(key) = deep {
            discard(Value::Object(fields));
            return match self.log {
                Some(_) => Err(ObserverError::Depth { key }),
                None => Ok(None),
            };
        }
        let Some(log) = &self.log else {
            return Ok(None);
        };
        if let Some(parent) = log.path.parent() {
            fs::create_dir_all(parent).map_err(ObserverError::Directory)?;
        }
        let file = log
            .open(
                OpenOptions::new()
                    .read(true)
                    .append(true)
                    .create(true)
                    .mode(0o644),
            )
            .map_err(ObserverError::Open)?;
        let held = self.lock(&file, Share::Exclusive, log, clocks, record)?;
        let text = read_text(&file, log, LOG_BYTES)?;
        if !text.is_empty() && !text.ends_with('\n') {
            return Err(ObserverError::Unterminated {
                log: log.text.clone(),
            });
        }
        let mut count: usize = 0;
        let mut earlier = Vec::new();
        for line in text.split('\n') {
            if strip_str(line).is_empty() {
                continue;
            }
            let event = json::parse(line).map_err(|error| ObserverError::Line {
                log: log.text.clone(),
                error,
            })?;
            count += 1;
            if let Frontier::After = frontier {
                earlier.push(event);
            }
        }
        if let Frontier::After = frontier {
            let after = Value::Object(self.frontier(earlier)?);
            if nesting(&after) >= json::MAX_DEPTH {
                return Err(ObserverError::Depth {
                    key: Text::from("after"),
                });
            }
            fields.insert("after", after);
        }
        let monotonic = clocks.monotonic_ns().map_err(ObserverError::Clock)?;
        let wall = clocks.wall();
        let host = node()?;
        let mut event = Object::new();
        event.insert("episode", Value::String(self.episode.clone()));
        event.insert("ordinal", Value::Integer(Integer::from(count + 1)));
        event.insert("profile", Value::String(self.profile.clone()));
        event.insert("role", Value::String(self.role.clone()));
        event.insert("kind", Value::String(Text::from(kind)));
        event.insert("monotonic_ns", Value::Integer(Integer::from(monotonic)));
        event.insert("wall_diagnostic", Value::Float(wall));
        event.insert("host", Value::String(host));
        if let Some(invocation) = &self.invocation {
            event.insert("invocation", Value::String(invocation.clone()));
        }
        // A field takes the place of a member of its key, the run's word among them. No caller
        // of the hardware lane or of the fault controller gives a field `invocation`.
        for (key, value) in fields.iter() {
            event.insert(key.clone(), value.clone());
        }
        let mut line = format(&Value::Object(event.clone()));
        line.push('\n');
        // If `record.read()` fails after formatting, the log receives no bytes from the formatted
        // line.
        record.read().map_err(ObserverError::Interrupted)?;
        Write::write_all(&mut &file, line.as_bytes()).map_err(ObserverError::Write)?;
        let ended = match held.release() {
            Ok(()) => close(file).map_err(ObserverError::Write),
            Err(error) => Err(ObserverError::Lock(error)),
        };
        match ended {
            Ok(()) => Ok(Some(event)),
            Err(error) => Err(ObserverError::Written {
                event,
                error: Box::new(error),
            }),
        }
    }

    /// `frontier` maps each other role of this profile among `earlier` to its last ordinal. For an
    /// event of this profile it reads `role`, and reads `ordinal` only where that role is another's.
    fn frontier(&self, earlier: Vec<Value>) -> Result<Object, ObserverError> {
        let profile = Value::String(self.profile.clone());
        let own = Value::String(self.role.clone());
        let mut after = Object::new();
        for event in earlier {
            let Value::Object(event) = event else {
                return Err(ObserverError::Event(EventError::NotObject(event)));
            };
            if event.get("profile") != Some(&profile) {
                continue;
            }
            let role = member(&event, "role")?;
            if role == &own {
                continue;
            }
            let ordinal = member(&event, "ordinal")?;
            let Value::String(role) = role else {
                return Err(ObserverError::Event(EventError::Role(role.clone())));
            };
            after.insert(role.clone(), ordinal.clone());
        }
        Ok(after)
    }

    /// `ready` returns, in log order, the earliest event that matches the observer's `profile`, the
    /// given `role` and the `kind` `"ready"`, and whose `ordinal` is greater than `after`, or none when
    /// no event matches.
    ///
    /// To wait for a new case, the caller takes the frontier `after` from the log before it starts the
    /// case and passes that same value at every poll; a frontier read later can already include the
    /// ready event being awaited.
    ///
    /// Two strings compare lexicographically by code point. For numeric comparisons, `false` counts
    /// as 0 and `true` as 1. Numbers compare by exact value, including integer–float pairs, and a
    /// NaN on either side gives no match for that event.
    ///
    /// # Errors
    ///
    /// `ready` propagates errors from [`Observer::events`]. It returns [`ObserverError::Event`]
    /// with [`EventError::NotObject`] when the event has a type other than `Object`, and with
    /// [`EventError::Missing`] when an event of the profile lacks `role` or an event of the role,
    /// up to the one returned, either lacks `kind` or has `kind` equal to `"ready"` and lacks
    /// `ordinal`. [`EventError::Unordered`] means the ordinal and frontier fall outside both
    /// supported comparison categories: two strings or two numeric operands (including booleans).
    pub fn ready(
        &self,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
        role: &Text,
        after: &Value,
    ) -> Result<Option<Object>, ObserverError> {
        let profile = Value::String(self.profile.clone());
        let role = Value::String(role.clone());
        let mut ours = Vec::new();
        for event in self.events(clocks, record)? {
            let Value::Object(event) = event else {
                return Err(ObserverError::Event(EventError::NotObject(event)));
            };
            if event.get("profile") == Some(&profile) && member(&event, "role")? == &role {
                ours.push(event);
            }
        }
        for event in ours {
            if !matches!(member(&event, "kind")?, Value::String(kind) if *kind == "ready") {
                continue;
            }
            if past(member(&event, "ordinal")?, after)? {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    /// Takes the lock under the observer's deadline, one monotonic reading before the first attempt plus
    /// the limit, summed without overflow. Each attempt refused by another holder is followed by one
    /// reading: a reading at or past the deadline ends the wait, and one below it sleeps [`POLL`] and
    /// tries again. The deadline is read after refusals alone, so a sleep that starts just below it
    /// runs whole and the attempt after it can take the lock past the deadline. On signal
    /// interruption, the loop retries `flock` directly. The lock belongs to `file`'s open file
    /// description, and a child that another thread forks holds a copy of `file` until its exec. The
    /// returned [`Held`] unlocks through `file` before the caller closes it, and an unlock that
    /// succeeds ends the lock for every copy.
    fn lock<'f>(
        &self,
        file: &'f File,
        share: Share,
        log: &Log,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
    ) -> Result<Held<'f>, ObserverError> {
        let start = clocks.monotonic_ns().map_err(ObserverError::Clock)?;
        let deadline = u128::from(start) + self.limit.as_nanos();
        loop {
            let attempt = match share {
                Share::Shared => file.try_lock_shared(),
                Share::Exclusive => file.try_lock(),
            };
            match attempt {
                Ok(()) => return Ok(Held(file, self.unlock)),
                Err(TryLockError::WouldBlock) => {
                    let reading = clocks.monotonic_ns().map_err(ObserverError::Clock)?;
                    if u128::from(reading) >= deadline {
                        // A signal that the armed record holds outranks `Held`.
                        record.read().map_err(ObserverError::Interrupted)?;
                        return Err(ObserverError::Held {
                            log: log.text.clone(),
                            errno: libc::EWOULDBLOCK,
                            limit: self.limit,
                        });
                    }
                    clocks
                        .sleep(record, POLL)
                        .map_err(ObserverError::Interrupted)?;
                }
                Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(TryLockError::Error(error)) => return Err(ObserverError::Lock(error)),
            }
        }
    }
}

impl Log {
    /// Opens the log with `options` and `O_NOFOLLOW`, so a link at its name is refused, and with
    /// `O_NONBLOCK | O_NOCTTY`, so the open of a FIFO does not wait for the other end and a
    /// terminal's open leaves the process's controlling terminal as it was. The opened descriptor
    /// decides what stands there: a directory is refused with `EISDIR` and every other entry that
    /// is no regular file, a FIFO among them, with `ESPIPE`. An open with `O_NONBLOCK` fails at
    /// once with `EWOULDBLOCK` where another process holds a lease on the file that the open
    /// conflicts with, where a blocking open waited for the lease to break: a write lease
    /// conflicts with every open, and a read lease lets an open for reading alone through.
    fn open(&self, options: &mut OpenOptions) -> io::Result<File> {
        let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
        let file = options.custom_flags(flags).open(&self.path)?;
        let kind = file.metadata()?.file_type();
        match (kind.is_file(), kind.is_dir()) {
            (true, _) => Ok(file),
            (_, true) => Err(io::Error::from_raw_os_error(libc::EISDIR)),
            _ => Err(io::Error::from_raw_os_error(libc::ESPIPE)),
        }
    }
}

/// The deepest nesting of arrays and objects in `value`, the value itself counted when it is one;
/// the walk keeps its own stack, so a value of any depth is measured.
pub(super) fn nesting(value: &Value) -> usize {
    let mut deepest = 0;
    let mut pending = vec![(value, 1)];
    while let Some((value, depth)) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(items.iter().map(|item| (item, depth + 1))),
            Value::Object(members) => {
                pending.extend(members.iter().map(|(_, member)| (member, depth + 1)));
            }
            _ => continue,
        }
        deepest = deepest.max(depth);
    }
    deepest
}

/// `discard` drops `value` iteratively through `pending`, so a value nested past the stack's reach
/// is freed: [`Object::into_members`] moves out each member, the members under keys with a
/// surrogate included.
fn discard(value: Value) {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(
                items
                    .into_iter()
                    .filter(|item| matches!(item, Value::Array(_) | Value::Object(_))),
            ),
            Value::Object(members) => pending.extend(
                members
                    .into_members()
                    .map(|(_, member)| member)
                    .filter(|member| matches!(member, Value::Array(_) | Value::Object(_))),
            ),
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
enum Share {
    Shared,
    Exclusive,
}

#[derive(Clone, Copy)]
enum Frontier {
    None,
    After,
}

/// The unlock of a locked log's descriptor.
type Unlock = fn(&File) -> io::Result<()>;

/// A taken lock of the log. [`Held::release`] unlocks through the log's descriptor, again while a
/// signal interrupts the unlock, and gives the last result; a value dropped unreleased, as on an
/// error or a panic under the lock, makes the same attempts and drops the result.
#[must_use]
struct Held<'a>(&'a File, Unlock);

impl Held<'_> {
    fn release(self) -> io::Result<()> {
        let unlocked = self.unlock();
        std::mem::forget(self);
        unlocked
    }

    fn unlock(&self) -> io::Result<()> {
        loop {
            match (self.1)(self.0) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                unlocked => return unlocked,
            }
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.unlock();
    }
}

/// The text of a read once its unlock and its close have ended: behind a read that gave its text, the
/// unlock's failure and then the close's; behind any other read, the close's failure and then the read's.
fn settled(
    read: Result<String, ObserverError>,
    unlocked: io::Result<()>,
    closed: io::Result<()>,
) -> Result<String, ObserverError> {
    if read.is_ok() {
        unlocked.map_err(ObserverError::Lock)?;
    }
    closed.map_err(ObserverError::Read)?;
    read
}

/// The file from its start as UTF-8, with `\r\n` and `\r` read as `\n`, through a read that stops
/// one byte past `most`: a log of more bytes is [`ObserverError::TooLong`], whatever it holds.
fn read_text(file: &File, log: &Log, most: usize) -> Result<String, ObserverError> {
    let past = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    file.take(past)
        .read_to_end(&mut bytes)
        .map_err(ObserverError::Read)?;
    if bytes.len() > most {
        return Err(ObserverError::TooLong {
            log: log.text.clone(),
            most,
        });
    }
    String::from_utf8(bytes)
        .map(newlines)
        .map_err(|_| ObserverError::Undecodable {
            log: log.text.clone(),
        })
}

/// The kernel's node name: [`NODE`] less its final line feed.
fn node() -> Result<Text, ObserverError> {
    let mut bytes = fs::read(NODE).map_err(ObserverError::Node)?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    Ok(Text::from_os(OsStr::from_bytes(&bytes)))
}

fn member<'a>(event: &'a Object, name: &'static str) -> Result<&'a Value, ObserverError> {
    event
        .get(name)
        .ok_or(ObserverError::Event(EventError::Missing(name)))
}

/// `past` holds when `ordinal` is greater than `after`, comparing two strings by code point and two
/// numbers by value; it returns `Ok(false)` when either numeric operand is a NaN.
pub(crate) fn past(ordinal: &Value, after: &Value) -> Result<bool, ObserverError> {
    if let (Value::String(ordinal), Value::String(after)) = (ordinal, after) {
        return Ok(ordinal > after);
    }
    match (number(ordinal), number(after)) {
        (Some(ordinal), Some(after)) => Ok(compare(&ordinal, &after) == Some(Ordering::Greater)),
        _ => Err(ObserverError::Event(EventError::Unordered {
            ordinal: kind(ordinal),
            frontier: kind(after),
        })),
    }
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Object(_) => "object",
        Value::Array(_) => "array",
        Value::String(_) => "string",
        Value::Integer(_) => "integer",
        Value::Float(_) => "float",
        Value::Bool(_) => "boolean",
        Value::Null => "null",
    }
}

/// A JSON number, a boolean read as the integer 0 or 1.
enum Number {
    Integer(Integer),
    Float(f64),
}

fn number(value: &Value) -> Option<Number> {
    match value {
        Value::Integer(integer) => Some(Number::Integer(integer.clone())),
        Value::Bool(flag) => Some(Number::Integer(Integer::from(u64::from(*flag)))),
        Value::Float(value) => Some(Number::Float(*value)),
        _ => None,
    }
}

/// The order of two numbers by their exact values, none where either is a NaN.
fn compare(left: &Number, right: &Number) -> Option<Ordering> {
    match (left, right) {
        (Number::Integer(left), Number::Integer(right)) => Some(left.cmp(right)),
        (Number::Float(left), Number::Float(right)) => left.partial_cmp(right),
        (Number::Integer(left), Number::Float(right)) => integer_float(left, *right),
        (Number::Float(left), Number::Integer(right)) => {
            integer_float(right, *left).map(Ordering::reverse)
        }
    }
}

/// The order of `integer` beside `float` by exact value: the integer against the float's whole part
/// toward zero, and on a tie against the fraction's sign.
fn integer_float(integer: &Integer, float: f64) -> Option<Ordering> {
    if float.is_nan() {
        return None;
    }
    if float.is_infinite() {
        return Some(if float > 0.0 {
            Ordering::Less
        } else {
            Ordering::Greater
        });
    }
    let whole = python::int(&Value::Float(float)).expect("a finite float has a whole part");
    match integer.cmp(&whole) {
        Ordering::Equal => 0.0_f64.partial_cmp(&(float - float.trunc())),
        unequal => Some(unequal),
    }
}

#[cfg(test)]
#[path = "observer_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "observer_frontier_tests.rs"]
mod frontier;
