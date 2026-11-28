//! The marks of an episode, three files under the resolved artifacts directory that the case reads:
//! `fis-<episode>.started`, `fis-<episode>.ended` and `fis-<episode>.abandoned`; and [`event`], the
//! read of the observer log that finds a case's event.
//!
//! A mark of the fault's start or end takes three steps in order: it appends one event to the observer
//! log, records the event's ordinal in the section's `effect_window`, then writes the ordinal's digits
//! to the mark's file through [`write_file`]. A failed append leaves the section and the mark's file
//! as they were, while the log may hold what the append made of it: its directory, an empty log, or
//! part or all of the event's line. A failed write leaves the ordinal recorded. The start's mark is the one step that makes `effect_window`. The abandon mark
//! holds the text `abandoned`.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::failure::{Failure, SystemError, observer_failure};
use super::section::Section;
use super::whole::{episode_file, write_file};
use crate::hardware_host::{Clocks, EventError, Observer};
use crate::host_stop::{Files, Record};
use crate::json::{Integer, Object, Value};
use crate::paths;
use crate::python;
use crate::text::Text;

/// The role under which the controller appends to the observer log.
pub const ROLE: &str = "fis";

/// The limit of each wait for the observer log's lock, in seconds: the lane's own limit.
pub const OBSERVER_SECONDS: f64 = 5.0;

/// The kind of the event that marks the fault's start.
pub const FAULT_START: &str = "fault-start";

/// The kind of the event that marks the fault's end.
pub const FAULT_END: &str = "fault-end";

/// The controller's observer log of `episode` under the lane's `profile`: [`ROLE`] as its role and
/// [`OBSERVER_SECONDS`] as its lock's limit.
pub fn observer(directory: &OsStr, episode: &OsStr, profile: Text) -> Observer {
    Observer::new(
        directory,
        episode,
        profile,
        Text::from(ROLE),
        Duration::from_secs_f64(OBSERVER_SECONDS),
    )
}

/// The three marks of one episode.
#[derive(Clone, Debug)]
pub struct Marks {
    started: PathBuf,
    ended: PathBuf,
    abandoned: PathBuf,
}

impl Marks {
    /// The marks of `episode` under `artifacts` resolved, the mark's own name kept, so a link at a
    /// mark's name stands as a link. The episode is joined as a path, so a caller passes an episode
    /// of one file name component.
    ///
    /// # Errors
    ///
    /// The error of the resolve: an unreadable working directory for a relative path, a link that
    /// cannot be read, links nested too deep, or a link loop.
    pub fn new(artifacts: &Path, episode: &OsStr) -> Result<Self, SystemError> {
        let resolved = paths::resolve(artifacts).map_err(|error| SystemError::of(&error, &[]))?;
        let mark = |suffix| episode_file(resolved.as_os_str().as_bytes(), episode, suffix);
        Ok(Self {
            started: mark(".started"),
            ended: mark(".ended"),
            abandoned: mark(".abandoned"),
        })
    }

    pub fn started(&self) -> &Path {
        &self.started
    }

    pub fn ended(&self) -> &Path {
        &self.ended
    }

    pub fn abandoned(&self) -> &Path {
        &self.abandoned
    }

    /// Marks the fault's start of `experiment`: appends a [`FAULT_START`] event with `experiment`,
    /// sets the section's `effect_window` to `{"start_ordinal": <ordinal>}` and writes the ordinal to
    /// the started mark. Returns the ordinal.
    ///
    /// # Errors
    ///
    /// The append's failure, with the section unchanged; [`Failure::Unreadable`] where the episode has
    /// no observer log, with nothing changed; the write's system error, with `effect_window` set.
    pub fn start(
        &self,
        files: &impl Files,
        observer: &Observer,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
        section: &mut Section,
        experiment: &Text,
    ) -> Result<Integer, Failure> {
        let ordinal = append(observer, clocks, record, FAULT_START, experiment)?;
        let mut window = Object::new();
        window.insert("start_ordinal", Value::Integer(ordinal.clone()));
        section
            .insert("effect_window", Value::Object(window))
            .expect("effect_window is no key the rules own");
        write_file(files, &self.started, &ordinal.to_string())?;
        Ok(ordinal)
    }

    /// Marks the fault's end of `experiment`: appends a [`FAULT_END`] event with `experiment`, sets
    /// `end_ordinal` in the section's `effect_window` and writes the ordinal to the ended mark.
    /// Returns the ordinal.
    ///
    /// # Errors
    ///
    /// The append's failure, with the section unchanged; [`Failure::Unreadable`] where the episode has
    /// no observer log, with nothing changed, and where the section holds no `effect_window` object,
    /// after the event was appended; the write's system error, with `end_ordinal` set.
    pub fn end(
        &self,
        files: &impl Files,
        observer: &Observer,
        clocks: &mut impl Clocks,
        record: &mut Record<'_>,
        section: &mut Section,
        experiment: &Text,
    ) -> Result<Integer, Failure> {
        let ordinal = append(observer, clocks, record, FAULT_END, experiment)?;
        let Some(Value::Object(window)) = section.get_mut("effect_window") else {
            return Err(Failure::Unreadable(Text::from(
                "the section records no effect window to end",
            )));
        };
        window.insert("end_ordinal", Value::Integer(ordinal.clone()));
        write_file(files, &self.ended, &ordinal.to_string())?;
        Ok(ordinal)
    }

    /// Writes the abandon mark, which holds `abandoned`.
    ///
    /// # Errors
    ///
    /// The write's system error.
    pub fn abandon(&self, files: &impl Files) -> Result<(), SystemError> {
        write_file(files, &self.abandoned, "abandoned")
    }
}

/// Appends one event of `kind` with `experiment` and returns its `ordinal`, the integer the append
/// assigns; the record is read first, so a stored signal under an armed record appends nothing.
fn append(
    observer: &Observer,
    clocks: &mut impl Clocks,
    record: &mut Record<'_>,
    kind: &str,
    experiment: &Text,
) -> Result<Integer, Failure> {
    record.read()?;
    let mut fields = Object::new();
    fields.insert("experiment", Value::String(experiment.clone()));
    let appended = observer
        .append(clocks, record, kind, fields)
        .map_err(|error| observer_failure(error, observer))?;
    let Some(event) = appended else {
        return Err(Failure::Unreadable(Text::from(
            "the episode has no observer log, so a mark has no ordinal",
        )));
    };
    match event.get("ordinal") {
        Some(Value::Integer(ordinal)) => Ok(ordinal.clone()),
        _ => Err(Failure::Unreadable(Text::from(
            "the appended event holds no integer ordinal",
        ))),
    }
}

/// The first event of one read of the log whose `name` is `name`, whose `ordinal` is past `after`, and
/// whose `profile` and `role` are the lane's. The read decodes the whole log first, so a line that is
/// no JSON anywhere in it fails the read; the members of each event are then compared in that order,
/// and the search ends at the first event that matches. `after` is a frontier a caller took from the
/// log: its own mark's ordinal or a found event's. The record is read before the log, so a stored
/// signal under an armed record raises before any read. The ordinal and the frontier compare by their
/// exact values, a boolean counting as 0 or 1, and a NaN on either side is past nothing; two strings
/// compare by code point. Any other pair is refused as unordered, two arrays among them, which
/// Python would order as lists.
///
/// # Errors
///
/// The read's failure, and [`Failure::Unreadable`] for an event up to the one found that is no object,
/// and for one whose name matches with no `ordinal`, or with an ordinal and a frontier that are
/// neither two numbers nor two strings.
pub fn event(
    observer: &Observer,
    clocks: &mut impl Clocks,
    record: &mut Record<'_>,
    name: &str,
    after: &Value,
    profile: &Text,
    role: &Text,
) -> Result<Option<Object>, Failure> {
    let refused = |error: EventError| Failure::Unreadable(Text::from(error.to_string()));
    record.read()?;
    let events = observer
        .events(clocks, record)
        .map_err(|error| observer_failure(error, observer))?;
    for event in events {
        let Value::Object(event) = event else {
            return Err(refused(EventError::NotObject(event)));
        };
        if !matches!(event.get("name"), Some(Value::String(found)) if *found == name) {
            continue;
        }
        let Some(ordinal) = event.get("ordinal") else {
            return Err(refused(EventError::Missing("ordinal")));
        };
        if !past(ordinal, after).map_err(refused)? {
            continue;
        }
        let ours = |key: &str, want: &Text| matches!(event.get(key), Some(Value::String(found)) if found == want);
        if ours("profile", profile) && ours("role", role) {
            return Ok(Some(event));
        }
    }
    Ok(None)
}

/// A number of the log: an integer, borrowed, a boolean as 0 or 1, or a float.
enum Number<'a> {
    Whole(Cow<'a, Integer>),
    Float(f64),
}

fn number(value: &Value) -> Option<Number<'_>> {
    match value {
        Value::Integer(whole) => Some(Number::Whole(Cow::Borrowed(whole))),
        Value::Bool(flag) => Some(Number::Whole(Cow::Owned(Integer::from(u64::from(*flag))))),
        Value::Float(float) => Some(Number::Float(*float)),
        _ => None,
    }
}

/// Whether `ordinal` is greater than `after`: two strings by code point, two numbers by exact value.
fn past(ordinal: &Value, after: &Value) -> Result<bool, EventError> {
    if let (Value::String(ordinal), Value::String(after)) = (ordinal, after) {
        return Ok(ordinal > after);
    }
    let (Some(left), Some(right)) = (number(ordinal), number(after)) else {
        return Err(EventError::Unordered {
            ordinal: kind(ordinal),
            frontier: kind(after),
        });
    };
    Ok(match (left, right) {
        (Number::Whole(ordinal), Number::Whole(after)) => ordinal > after,
        (Number::Float(ordinal), Number::Float(after)) => ordinal > after,
        (Number::Float(ordinal), Number::Whole(after)) => {
            against(ordinal, &after) == Some(Ordering::Greater)
        }
        (Number::Whole(ordinal), Number::Float(after)) => {
            against(after, &ordinal) == Some(Ordering::Less)
        }
    })
}

/// The JSON type of `value`, as a refusal names it.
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

/// The order of `float` beside `whole` by exact value, or none for a NaN.
fn against(float: f64, whole: &Integer) -> Option<Ordering> {
    if float.is_nan() {
        return None;
    }
    if float.is_infinite() {
        return Some(if float > 0.0 {
            Ordering::Greater
        } else {
            Ordering::Less
        });
    }
    let truncated = python::int(&Value::Float(float)).ok()?;
    Some(
        truncated
            .cmp(whole)
            .then(float.partial_cmp(&float.trunc())?),
    )
}
