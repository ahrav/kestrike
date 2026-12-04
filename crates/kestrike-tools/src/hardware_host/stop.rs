//! Every signal of this module goes to the group of a [`Leader`], a child that its caller holds
//! unreaped as the leader of a group of its own. [`Custody::hold`] sends SIGSTOP alone.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::Duration;

use super::POLL;
use super::clock::Clocks;
use super::custody::{CustodyError, ended, group_census, is_pid_name, number, pure, stat_fields};
use super::marker::write_custody_marker;
use crate::fis_controller::SystemError;
use crate::hardware_lane::STOP_SECONDS;
use crate::host_stop::{Delivered, Interrupted, Record};
use crate::json::{Integer, Object, Value};
use crate::python::{self, repr_float};
use crate::text::{Text, text};

#[derive(Debug)]
pub struct Leader<'a> {
    child: &'a Child,
}

impl<'a> Leader<'a> {
    /// `child` must be unreaped and lead a process group whose ID equals its PID: each earlier
    /// `try_wait` on it returned `Ok(None)`. The shared borrow keeps `wait` and `try_wait` off `child`
    /// while the `Leader` stands, so the unreaped child keeps its group's ID from reuse.
    pub fn new(child: &'a Child) -> Self {
        Self { child }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

/// [`Custody::hold`] and [`Custody::mark_custody`] report failures through `StopError`.
#[derive(Debug)]
pub enum StopError {
    /// The kernel refused SIGSTOP with an error other than `ESRCH`.
    Signal(io::Error),
    Processes(CustodyError),
    Clock(io::Error),
    Interrupted(Interrupted),
    /// `Entry` names the missing member or identifies `custody` when its value has a type other than
    /// text.
    Entry(&'static str),
}

impl fmt::Display for StopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Signal(error) => write!(f, "SIGSTOP to the case's process group failed: {error}"),
            Self::Processes(error) => write!(f, "{error}"),
            Self::Clock(error) => write!(f, "the monotonic clock cannot be read: {error}"),
            Self::Interrupted(signal) => write!(f, "the stop proof's sleep ended by {signal}"),
            Self::Entry(member) => write!(f, "the case's entry holds no text {member}"),
        }
    }
}

impl std::error::Error for StopError {}

#[derive(Debug, PartialEq)]
pub enum Marked {
    Written,
    /// The entry's custody names the failed write.
    Noted,
    /// After a marker write failure, `Failed` carries the caller's error message when the entry lacks
    /// `custody`.
    Failed(Text),
}

/// The members of the group `pgid` under the process table `proc` with a task in a state other than
/// `T`, `t`, `Z` or `X`, by ascending pid. A process is a member where its `stat` record holds three
/// fields or more behind the command and the third is `pgid`. The scan checks the state in the
/// member's own `stat` and in readable task records under `<pid>/task/`. If the task listing fails,
/// the member's own `stat` still determines whether it runs.
///
/// # Errors
///
/// [`CustodyError::Processes`] for a listing of `proc` that fails, [`CustodyError::Undecodable`],
/// and [`CustodyError::Number`] if parsing a group field or a running member's name as an integer
/// fails.
pub fn group_running(pgid: u32, proc: &Path) -> Result<Vec<Integer>, CustodyError> {
    let pgid = Integer::from(u64::from(pgid));
    let mut running = Vec::new();
    for (text, entry, fields) in group(&pure(proc), &pgid)? {
        let tasks = tasks(&entry)?;
        let runs = std::iter::once(&fields)
            .chain(tasks.iter().flatten())
            .filter_map(|task| task.first())
            .any(|state| !stopped_state(state));
        if runs {
            running.push(pid(&text)?);
        }
    }
    running.sort();
    Ok(running)
}

/// Walks [`group_running`] until no member runs or `limit` has passed on the monotonic clock, and
/// returns the last walk's list. One reading ahead of the first walk sets the deadline and one reading
/// follows each walk that found a member running; a sleep of [`POLL`] separates two walks. A walk runs
/// whole once started, so the return can lie one sleep and one walk past `limit`.
///
/// # Errors
///
/// The errors of [`group_running`] as [`StopError::Processes`], a failed reading as
/// [`StopError::Clock`], and a signal the sleep returns as [`StopError::Interrupted`].
pub fn stopped(
    pgid: u32,
    limit: Duration,
    proc: &Path,
    clocks: &mut impl Clocks,
) -> Result<Vec<Integer>, StopError> {
    let start = clocks.monotonic_ns().map_err(StopError::Clock)?;
    let deadline = u128::from(start) + limit.as_nanos();
    // The record stays unarmed, so a delivered signal waits for the caller and the sleep runs whole.
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    loop {
        let running = group_running(pgid, proc).map_err(StopError::Processes)?;
        if running.is_empty() {
            return Ok(running);
        }
        let now = clocks.monotonic_ns().map_err(StopError::Clock)?;
        if u128::from(now) >= deadline {
            return Ok(running);
        }
        clocks
            .sleep(&mut record, POLL)
            .map_err(StopError::Interrupted)?;
    }
}

/// Whether the process table `proc` shows a member of the group `pgid`, by the membership rule of
/// [`group_running`]. Every member other than `leader` counts in any state. The member `leader` counts
/// while its `stat` record or one of its tasks reads a state other than `Z` or `X`: a thread group
/// whose first thread ended keeps its other threads running under a leader that reads `Z`.
///
/// # Errors
///
/// The errors of [`group_running`].
pub fn group_alive(pgid: u32, leader: u32, proc: &Path) -> Result<bool, CustodyError> {
    let (pgid, leader) = (
        Integer::from(u64::from(pgid)),
        Integer::from(u64::from(leader)),
    );
    for (text, entry, fields) in group(&pure(proc), &pgid)? {
        if pid(&text)? != leader {
            return Ok(true);
        }
        let tasks = tasks(&entry)?;
        let living = std::iter::once(&fields)
            .chain(tasks.iter().flatten())
            .filter_map(|task| task.first())
            .any(|state| !ended(state));
        if living {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Each entry of `proc` whose name is a pid and whose `stat` record holds three fields or more behind
/// the command with `pgid` third: its name, its path and those fields.
fn group(proc: &Path, pgid: &Integer) -> Result<Vec<(Text, PathBuf, Vec<Text>)>, CustodyError> {
    let names = fs::read_dir(proc)
        .and_then(|listing| {
            listing
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<io::Result<Vec<_>>>()
        })
        .map_err(CustodyError::Processes)?;
    let mut members = Vec::new();
    for name in names {
        let text = Text::from_os(&name);
        if !is_pid_name(&text) {
            continue;
        }
        let entry = proc.join(&name);
        let Some(fields) = stat_fields(&entry.join("stat"))? else {
            continue;
        };
        if fields.len() >= 3 && number(&fields[2])? == *pgid {
            members.push((text, entry, fields));
        }
    }
    Ok(members)
}

/// The fields of each `stat` record under `<entry>/task/`, or an empty list if the task listing fails.
fn tasks(entry: &Path) -> Result<Vec<Option<Vec<Text>>>, CustodyError> {
    let Ok(names) = fs::read_dir(entry.join("task")).and_then(|listing| {
        listing
            .map(|task| task.map(|task| task.file_name()))
            .collect::<io::Result<Vec<_>>>()
    }) else {
        return Ok(Vec::new());
    };
    names
        .into_iter()
        .map(|name| stat_fields(&entry.join("task").join(name).join("stat")))
        .collect()
}

/// Whether a state field is a substring of `TtZX`: stopped, stopped by a tracer, a zombie or dead.
fn stopped_state(state: &Text) -> bool {
    state.to_str().is_some_and(|state| "TtZX".contains(state))
}

fn pid(name: &Text) -> Result<Integer, CustodyError> {
    name.to_str()
        .and_then(|digits| python::decimal(digits).ok())
        .ok_or_else(|| CustodyError::Number(name.clone()))
}

/// `listed` formats all `pids` in order using Python's list `repr`.
fn listed(pids: &[Integer]) -> Text {
    let mut text = Text::from("[");
    for (at, pid) in pids.iter().enumerate() {
        if at > 0 {
            text.push_str(", ");
        }
        text.push_str(&pid.to_string());
    }
    text.push_str("]");
    text
}

#[derive(Debug)]
pub struct Custody {
    directory: PathBuf,
    boot: PathBuf,
    proc: PathBuf,
    episode: Text,
    profile: Text,
    role: Text,
}

impl Custody {
    pub fn new(
        directory: &Path,
        boot: &Path,
        proc: &Path,
        episode: Text,
        profile: Text,
        role: Text,
    ) -> Self {
        Self {
            directory: directory.to_owned(),
            boot: boot.to_owned(),
            proc: proc.to_owned(),
            episode,
            profile,
            role,
        }
    }

    /// Sends SIGSTOP to the group of `leader`, then runs [`stopped`] with a limit of
    /// [`STOP_SECONDS`]. Where `entry` holds no `stopped`, it gains `members <list> still running 10.0 s
    /// after SIGSTOP` or `every member stopped before custody was reported`. Where [`group_alive`]
    /// returns `Ok(true)`, `hold` sets `custody` according to whether `running` is nonempty, to
    /// `unknown: members <list> of process group <pgid> still ran after SIGSTOP; the group is left for
    /// an operator` or `held: process group <pgid> stopped until an operator contains it`. `hold` calls
    /// [`Custody::mark_custody`] to attempt the marker write, then reads `custody` back from `entry`
    /// into `held`. On `Ok(false)`, `hold` returns before setting `custody`.
    ///
    /// # Errors
    ///
    /// `hold` returns [`StopError::Signal`] if SIGSTOP fails with an error other than `ESRCH`. It wraps
    /// [`group_alive`] errors in [`StopError::Processes`] and propagates errors from [`stopped`] and
    /// [`Custody::mark_custody`].
    pub fn hold(
        &self,
        leader: &Leader<'_>,
        entry: &mut Object,
        held: &mut Vec<(u32, Text)>,
        clocks: &mut impl Clocks,
    ) -> Result<(), StopError> {
        let pgid = leader.pid();
        stop(leader)?;
        let limit = Duration::from_secs_f64(STOP_SECONDS);
        let running = stopped(pgid, limit, &self.proc, clocks)?;
        let members = listed(&running);
        if entry.get("stopped").is_none() {
            let line = if running.is_empty() {
                Text::from("every member stopped before custody was reported")
            } else {
                let seconds = repr_float(STOP_SECONDS);
                text!(
                    "members ",
                    &members,
                    " still running ",
                    &seconds,
                    " s after SIGSTOP"
                )
            };
            entry.insert("stopped", Value::String(line));
        }
        if !group_alive(pgid, pgid, &self.proc).map_err(StopError::Processes)? {
            return Ok(());
        }
        let group = Integer::from(u64::from(pgid));
        let custody = if running.is_empty() {
            text!(
                "held: process group ",
                &group,
                " stopped until an operator contains it"
            )
        } else {
            text!(
                "unknown: members ",
                &members,
                " of process group ",
                &group,
                " still ran after SIGSTOP; the group is left for an operator"
            )
        };
        entry.insert("custody", Value::String(custody));
        self.mark_custody(pgid, entry, None)?;
        let Some(Value::String(custody)) = entry.get("custody") else {
            return Err(StopError::Entry("custody"));
        };
        held.push((pgid, custody.clone()));
        Ok(())
    }

    /// `mark_custody` writes `<pgid>.json` with `pgid`, `members` (each non-zombie group member's PID
    /// string maps to its integer start time), `episode`, `profile`, `role`, `case` (the entry's `id`)
    /// and `custody` (the argument's text for `Some`, the entry's `custody` value for `None`). If the
    /// process-table listing or the write fails, the entry's custody gains `; its marker could not be
    /// written under <directory> (<error>), so take this host offline`. If the entry lacks `custody`,
    /// `mark_custody` returns `Marked::Failed` containing `<id>'s custody marker could not be written
    /// under <directory>: <error>`.
    ///
    /// # Errors
    ///
    /// `mark_custody` returns [`StopError::Entry`] if the census succeeds and the entry lacks `id`, if
    /// `custody` is `None` and the entry lacks `custody`, or if the process-table listing or marker
    /// write fails and the entry's `custody` value is not text. `mark_custody` returns
    /// [`StopError::Processes`] if the census encounters an invalid UTF-8 process record or an
    /// unparseable integer field.
    pub fn mark_custody(
        &self,
        pgid: u32,
        entry: &mut Object,
        custody: Option<&Text>,
    ) -> Result<Marked, StopError> {
        let custody = match custody {
            Some(custody) => Value::String(custody.clone()),
            None => entry
                .get("custody")
                .cloned()
                .ok_or(StopError::Entry("custody"))?,
        };
        let group = Integer::from(u64::from(pgid));
        let proc = pure(&self.proc);
        let failure = match group_census(&proc, &group) {
            Err(CustodyError::Processes(error)) => SystemError::of(&error, &[&proc]).to_string(),
            Err(error) => return Err(StopError::Processes(error)),
            Ok(census) => {
                let case = entry.get("id").cloned().ok_or(StopError::Entry("id"))?;
                let mut members = Object::new();
                for (pid, started) in census {
                    members.insert(pid.to_string(), Value::Integer(started));
                }
                let mut record = Object::new();
                record.insert("pgid", Value::Integer(group));
                record.insert("members", Value::Object(members));
                record.insert("episode", Value::String(self.episode.clone()));
                record.insert("profile", Value::String(self.profile.clone()));
                record.insert("role", Value::String(self.role.clone()));
                record.insert("case", case);
                record.insert("custody", custody);
                let name = pgid.to_string();
                match write_custody_marker(&self.directory, &name, &record, &self.boot) {
                    Ok(()) => return Ok(Marked::Written),
                    Err(error) => error.to_string(),
                }
            }
        };
        let directory = Text::from_os(self.directory.as_os_str());
        match entry.get_mut("custody") {
            Some(Value::String(custody)) => {
                custody.push_text(&text!(
                    "; its marker could not be written under ",
                    &directory,
                    " (",
                    &failure,
                    "), so take this host offline"
                ));
                Ok(Marked::Noted)
            }
            Some(_) => Err(StopError::Entry("custody")),
            None => {
                let id = entry.get("id").ok_or(StopError::Entry("id"))?;
                Ok(Marked::Failed(text!(
                    &python::str_of(id),
                    "'s custody marker could not be written under ",
                    &directory,
                    ": ",
                    &failure
                )))
            }
        }
    }
}

/// Sends `SIGSTOP` to `leader`'s process group. An `ESRCH` from `killpg` counts as success.
fn stop(leader: &Leader<'_>) -> Result<(), StopError> {
    let pgid = libc::pid_t::try_from(leader.pid())
        .map_err(|_| StopError::Signal(io::Error::from_raw_os_error(libc::EINVAL)))?;
    // SAFETY: `killpg` reads its two integer arguments alone. `pgid` is the pid of the child `leader`
    // borrows. The child leads its own group and stays unreaped throughout the borrow, preventing
    // reuse of `pgid` before `killpg` signals the group.
    if unsafe { libc::killpg(pgid, libc::SIGSTOP) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(StopError::Signal(error))
    }
}

#[cfg(test)]
#[path = "stop_tests.rs"]
mod tests;
