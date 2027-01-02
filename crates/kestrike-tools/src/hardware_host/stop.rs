//! [`Custody::hold`] sends SIGSTOP to the group of a [`Leader`] and walks the process table it is
//! given until no member runs or the limit has passed. Each signal goes to the group of a child
//! that its caller holds unreaped as the leader of a group of its
//! own. The walks match the entries of that table against the IDs that `getpgid` and `killpg` give
//! and take. [`group_running`], the walk of the stop proof, reads an absent record as a process gone
//! and returns a member's record, a task list or a task's record that it cannot read for another
//! cause as an error, so such a read that failed proves no member stopped. Its two reads for a
//! core dump are lenient: a member's `status` that cannot be read counts as one with no dump
//! flagged, and a record that cannot be read behind that flag gives the signal's number 0. The
//! census of [`Custody::mark_custody`] and of [`group_dumping`] reads an absent record as a
//! process gone and returns an unreadable one as an error, so neither writes or reports a list
//! that leaves a possible member out; [`group_alive`] reads an absent record as a process gone and
//! returns an unreadable one as an error where no member proved the group alive. A caller that stops a
//! live group passes a procfs mount for its own PID namespace that exposes every member of the group to
//! the caller. A hidden member can make a running group appear stopped or a live group appear gone.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::Duration;

use super::POLL;
use super::clock::Clocks;
use super::custody::{
    CustodyError, absent, group_census, held_marker, is_pid_name, listed, marker_at, member,
    number, pid, present_fields, process_root, pure, read_closed, stat_fields, unread,
};
use super::marker::{
    MarkerError, admitted, create_custody_marker, too_deep, unmark_custody, write_custody_marker,
};
use crate::fis_controller::SystemError;
use crate::hardware_lane::STOP_SECONDS;
use crate::host_stop::{Delivered, Interrupted, Record};
use crate::json::{Integer, Object, Value};
use crate::python::{self, repr_float};
use crate::text::{Text, text};

/// The child whose process group [`Custody::hold`] stops, admitted by [`Leader::new`].
#[derive(Debug)]
pub struct Leader<'a> {
    child: &'a Child,
    pgid: libc::pid_t,
}

impl<'a> Leader<'a> {
    /// Admits `child` where its process group ID equals its PID; an exited child that is still unreaped
    /// qualifies. The caller remains the child's sole waiter from spawn through the last signal, with
    /// `SIGCHLD` set to `SIG_DFL` or a handler and `SA_NOCLDWAIT` clear, and keeps the child unreaped
    /// while the `Leader` stands, so its PID names its group: the shared borrow keeps `wait` and
    /// `try_wait` off `child`, and the caller prevents other waits from reaping `child`, any-child waits
    /// included. `Leader::new` checks the group once; if `child` later changes groups, `hold` stops
    /// the group it led.
    ///
    /// # Errors
    ///
    /// [`StopError::Refused`] where SIGCHLD is ignored or carries `SA_NOCLDWAIT`, under which the
    /// kernel reaps each child as it ends, where the child's process group cannot be read, and where
    /// that group's ID differs from the child's PID.
    pub fn new(child: &'a Child) -> Result<Self, StopError> {
        crate::process::refuse_ignored_sigchld().map_err(StopError::Refused)?;
        let id = child.id();
        let pid = libc::pid_t::try_from(id)
            .map_err(|_| StopError::Refused(format!("the pid {id} is out of range")))?;
        // SAFETY: `getpgid` takes `pid` by value and reads no memory of the caller.
        let group = unsafe { libc::getpgid(pid) };
        if group == pid {
            return Ok(Self { child, pgid: pid });
        }
        Err(StopError::Refused(if group < 0 {
            let error = io::Error::last_os_error();
            format!("the process group of the child {id} cannot be read: {error}")
        } else {
            format!("the child {id} is in the process group {group}, which it does not lead")
        }))
    }

    /// The child's PID, which equaled its process group ID when `Leader::new` admitted it.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

/// [`Leader::new`], [`stopped`], [`Custody::hold`] and [`Custody::mark_custody`] report failures
/// through `StopError`.
#[derive(Debug)]
pub enum StopError {
    /// `Leader::new` refuses the child with this sentence.
    Refused(String),
    /// The kernel refused the group signal with an error other than `ESRCH`.
    Signal(i32, io::Error),
    /// The process table path is empty, listing the table failed, a read of a record or of a task
    /// list failed for another cause than its absence, or a record holds invalid UTF-8 behind its
    /// command or a
    /// malformed integer field.
    Processes(CustodyError),
    /// A reading of the monotonic clock failed.
    Clock(io::Error),
    /// The [`Clocks`] implementation's sleep returned a signal on the unarmed record that [`stopped`]
    /// hands it.
    Interrupted(Interrupted),
    /// `Entry` names the missing member or identifies `custody` when its value has a type other than
    /// text.
    Entry(&'static str),
}

impl fmt::Display for StopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(sentence) => write!(f, "{sentence}"),
            Self::Signal(signal, error) => {
                match *signal {
                    libc::SIGSTOP => f.write_str("SIGSTOP"),
                    libc::SIGTERM => f.write_str("SIGTERM"),
                    libc::SIGKILL => f.write_str("SIGKILL"),
                    n => write!(f, "signal {n}"),
                }?;
                write!(f, " to the case's process group failed: {error}")
            }
            Self::Processes(error) => write!(f, "{error}"),
            Self::Clock(error) => write!(f, "the monotonic clock cannot be read: {error}"),
            Self::Interrupted(signal) => write!(f, "the stop proof's sleep ended by {signal}"),
            Self::Entry(member) => write!(f, "the case's entry holds no text {member}"),
        }
    }
}

impl std::error::Error for StopError {}

/// The outcome of [`Custody::mark_custody`].
#[must_use = "a failed marker write is reported through this value alone"]
#[derive(Debug, PartialEq)]
pub enum Marked {
    Written,
    /// The entry's custody names the failed write.
    Noted,
    /// After a marker write failure, `Failed` carries the caller's error message when the entry lacks
    /// `custody`.
    Failed(Text),
}

/// `group_running` returns the PIDs of `pgid` members in `proc` with a task in a state other than
/// `T`, `t`, `Z` or `X`, by ascending pid. A process is a member where its `stat` record holds three
/// fields or more behind the command and the third is `pgid`. The scan checks the state in the
/// member's own `stat` and in each task record under `<pid>/task/`. A record or a task list that is
/// absent, its read failing with `ENOENT` or `ESRCH`, is a process, a task or a task list that is
/// gone: such an entry is no member, such a task is passed over, and with no task list the member's
/// own `stat` determines whether it runs. `pgid` and the returned PIDs use the PID
/// namespace of `proc`. A member for which [`dumping`] returns `Some` counts its `S` and `I` tasks as
/// at rest too.
///
/// # Errors
///
/// [`CustodyError::Processes`] for an empty `proc` and for a failed `proc` listing, and
/// [`CustodyError::Unread`], with the path, for a read of a PID entry's record, of a member's task
/// list or of a task's record that fails for another cause
/// than its absence, as at the caller's limit of open files: the walk then shows nothing of that
/// entry, and a list that left it out would read as a group in which it had stopped.
/// [`CustodyError::Undecodable`] for invalid UTF-8, and [`CustodyError::Number`] if parsing a group
/// field or a running member's name as an integer fails.
pub fn group_running(pgid: u32, proc: &Path) -> Result<Vec<Integer>, CustodyError> {
    let pgid = Integer::from(u64::from(pgid));
    let root = process_root(proc)?;
    let mut running = Vec::new();
    for (text, entry, fields) in group(&root, &pgid)? {
        let at_rest = match pid(&text)?.to_string().parse() {
            Ok(member) if dumping(member, &root)?.is_some() => "TtZXSI",
            _ => "TtZX",
        };
        let tasks = tasks(&entry)?;
        let runs = std::iter::once(&fields)
            .chain(tasks.iter().flatten())
            .filter_map(|task| task.first())
            .any(|state| !state.to_str().is_some_and(|state| at_rest.contains(state)));
        if runs {
            running.push(pid(&text)?);
        }
    }
    running.sort();
    Ok(running)
}

/// `dumping` returns `None` for `pid` under `proc` unless a `status` line splits into exactly
/// `CoreDumping:` and `1`; otherwise it returns the low seven bits of field 52 of the `stat`
/// record, or `0` if field 52 is missing. A `status` that is absent is a process that has gone,
/// which the kernel does not dump. The signal's number is words for a line: a `stat` record
/// that cannot be read gives `0`.
///
/// # Errors
///
/// [`CustodyError::Unread`], with the path, for a `status` whose read fails with an error that
/// is no absence: the read decides nothing of a dump, and a caller that sends a kill or proves
/// a stop by its answer has none. `dumping` propagates [`stat_fields`] errors and returns
/// [`CustodyError::Number`] if field 52 does not parse as a signed 64-bit integer.
pub fn dumping(pid: u32, proc: &Path) -> Result<Option<i64>, CustodyError> {
    let entry = proc.join(pid.to_string());
    let flag = entry.join("status");
    let status = match read_closed(&flag) {
        Ok(bytes) => Text::from(String::from_utf8_lossy(&bytes).into_owned()),
        Err(error) if absent(&error) => return Ok(None),
        Err(error) => return Err(CustodyError::Unread(flag, error)),
    };
    let marked = status
        .splitlines()
        .iter()
        .any(|line| line.split() == [Text::from("CoreDumping:"), Text::from("1")]);
    if !marked {
        return Ok(None);
    }
    let Some(fields) = stat_fields(&entry.join("stat"))?.filter(|fields| fields.len() >= 50) else {
        return Ok(Some(0));
    };
    let status = number(&fields[49])?;
    let status: i64 = status
        .to_string()
        .parse()
        .map_err(|_| CustodyError::Number(fields[49].clone()))?;
    Ok(Some(status & 0x7F))
}

/// `group_dumping` returns the PIDs of members of `pgid` that [`group_census`] lists and for which
/// [`dumping`] returns `Some`, by ascending pid.
///
/// # Errors
///
/// `group_dumping` propagates errors from `process_root`, [`group_census`] and [`dumping`].
pub fn group_dumping(pgid: u32, proc: &Path) -> Result<Vec<Integer>, CustodyError> {
    let root = process_root(proc)?;
    let mut dumped = Vec::new();
    for (member, _) in group_census(&root, &Integer::from(u64::from(pgid)))? {
        if let Ok(number) = member.to_string().parse()
            && dumping(number, &root)?.is_some()
        {
            dumped.push(member);
        }
    }
    dumped.sort();
    Ok(dumped)
}

/// `stop_proved` formats a case record's `stopped` line: a nonempty `running` names the members that
/// still ran [`STOP_SECONDS`] after SIGSTOP; otherwise the line names `before` as the next step and
/// lists a nonempty `dumped` as the members the proof left out.
pub fn stop_proved(running: &[Integer], dumped: &[Integer], before: &str) -> Text {
    let listed = |pids: &[Integer]| {
        python::repr(&Value::Array(
            pids.iter().cloned().map(Value::Integer).collect(),
        ))
    };
    if !running.is_empty() {
        let seconds = repr_float(STOP_SECONDS);
        return text!(
            "members ",
            listed(running),
            " still running ",
            seconds,
            " s after SIGSTOP"
        );
    }
    if !dumped.is_empty() {
        return text!(
            "every member but ",
            listed(dumped),
            ", whose core the kernel still dumps, stopped before ",
            before
        );
    }
    text!("every member stopped before ", before)
}

/// `stopped` calls [`group_running`] until a walk finds no running member or a reading finds the
/// elapsed monotonic time at `limit` or past it. A walk that finds no running member returns its
/// empty list. Behind the reading that finds the limit reached, `stopped` walks once more, with no
/// sleep and no reading between the two, and returns that walk's list. A list that names a member
/// therefore comes from a walk begun behind that reading, and a member that stopped between the
/// walk ahead of the reading and the reading is not listed. One reading ahead of the first walk
/// sets the deadline and one reading follows each earlier walk that found a member running; a
/// sleep of [`POLL`] separates two of those walks. A walk runs whole once started, so the return
/// can lie one sleep and two walks past `limit`.
///
/// # Errors
///
/// `stopped` maps errors from [`group_running`], the last walk's included, to
/// [`StopError::Processes`], a failed clock reading to [`StopError::Clock`], and a signal the sleep
/// returns to [`StopError::Interrupted`]. A walk's read of a member's record, of a task list or of
/// a task's record that fails for another cause than the absence of what it reads is such an
/// error of [`group_running`], at the first walk that meets it: the proof then gives no list, so
/// its caller records no member as stopped and asks no controller. The walk's two reads for a
/// core dump, of a member's `status` and of its record behind the flag ([`dumping`]), give no
/// such error.
pub fn stopped(
    pgid: u32,
    limit: Duration,
    proc: &Path,
    clocks: &mut impl Clocks,
) -> Result<Vec<Integer>, StopError> {
    let start = clocks.monotonic_ns().map_err(StopError::Clock)?;
    let deadline = u128::from(start) + limit.as_nanos();
    // The record stays unarmed, so a delivered signal waits for the caller.
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    loop {
        let running = group_running(pgid, proc).map_err(StopError::Processes)?;
        if running.is_empty() {
            return Ok(running);
        }
        let now = clocks.monotonic_ns().map_err(StopError::Clock)?;
        if u128::from(now) >= deadline {
            return group_running(pgid, proc).map_err(StopError::Processes);
        }
        clocks
            .sleep(&mut record, POLL)
            .map_err(StopError::Interrupted)?;
    }
}

/// `group_alive` returns whether a member of `leader`'s group lives in `proc`; the group's ID is the
/// held leader's PID. It makes one pass over `proc`, and a second where the first found no living
/// member:
///
/// 1. A pass lists `proc` once and reads the `stat` record of each listed entry whose name reads as a
///    PID. The pass skips records that return `ENOENT` or `ESRCH`. For every other error, a failed
///    listing of `proc` and a record containing invalid UTF-8 behind its command or a non-integer group
///    field among
///    them, the pass keeps only the first error and continues. An entry whose group field equals the
///    leader's
///    PID lives where its name reads as another PID, in any state, or where its name reads as the
///    leader's PID and its state is other than exactly `Z` or `X`. For such a leader entry in state `Z`
///    or `X`, the pass lists `<entry>/task/` and reads each task record the same way, and a task in a
///    state other than exactly `Z` or `X` lives; a listing that fails with `ENOENT` or `ESRCH` holds no
///    task. The pass handles other task-listing errors like record-read errors. If `proc` lists no name
///    that reads as the leader's PID, the pass reads the plain decimal name the same way. The pass ends
///    at the first living entry or task.
/// 2. `group_alive` returns `true` where a pass found a living entry or task, otherwise the first
///    error either pass kept, otherwise `false`.
///
/// The second pass narrows the window in which a member that hands over to a successor between a
/// listing and a read goes unseen; a table that changes between the two passes can still hide such a
/// handoff. For a live group, `proc` is the procfs of the caller's own PID namespace, mounted so that
/// the caller sees every process of the group.
///
/// # Errors
///
/// `group_alive` returns [`CustodyError::Processes`] immediately if `proc` is empty. If neither pass
/// finds a living member, it returns the first error a pass kept: [`CustodyError::Processes`] for a
/// failed listing or read, [`CustodyError::Undecodable`] for a record containing invalid UTF-8 behind
/// its command and
/// [`CustodyError::Number`] for a non-integer group field.
pub fn group_alive(leader: &Leader<'_>, proc: &Path) -> Result<bool, CustodyError> {
    let root = process_root(proc)?;
    let pgid = Integer::from(u64::from(leader.pid()));
    let plain = leader.pid().to_string();
    let mut failure = None;
    for _ in 0..2 {
        if pass(&root, &pgid, &plain, &mut failure) {
            return Ok(true);
        }
    }
    failure.map_or(Ok(false), Err)
}

fn pass(root: &Path, pgid: &Integer, plain: &str, failure: &mut Option<CustodyError>) -> bool {
    let listing = listed(root).map_err(CustodyError::Processes);
    let Some(names) = kept(listing, failure) else {
        return false;
    };
    let mut listed_leader = false;
    for name in names {
        let text = Text::from_os(&name);
        if !is_pid_name(&text) {
            continue;
        }
        let Some(number) = kept(pid(&text), failure) else {
            continue;
        };
        let is_leader = number == *pgid;
        listed_leader |= is_leader;
        if lives(&root.join(&name), pgid, is_leader, failure) {
            return true;
        }
    }
    !listed_leader && lives(&root.join(plain), pgid, true, failure)
}

/// `is_leader` says whether the name of `entry` reads as the leader's PID.
fn lives(
    entry: &Path,
    pgid: &Integer,
    is_leader: bool,
    failure: &mut Option<CustodyError>,
) -> bool {
    let Some(Some(fields)) = kept(present_fields(&entry.join("stat")), failure) else {
        return false;
    };
    if fields.len() < 3 || kept(number(&fields[2]), failure).as_ref() != Some(pgid) {
        return false;
    }
    if !is_leader || !gone(&fields[0]) {
        return true;
    }
    let tasks = entry.join("task");
    let names = match listed(&tasks) {
        Ok(names) => names,
        Err(error) => {
            if !absent(&error) {
                failure.get_or_insert(CustodyError::Processes(error));
            }
            return false;
        }
    };
    names.into_iter().any(|name| {
        let task = kept(present_fields(&tasks.join(name).join("stat")), failure).flatten();
        task.is_some_and(|task| task.first().is_some_and(|state| !gone(state)))
    })
}

fn kept<T>(result: Result<T, CustodyError>, failure: &mut Option<CustodyError>) -> Option<T> {
    result
        .map_err(|error| {
            failure.get_or_insert(error);
        })
        .ok()
}

fn gone(state: &Text) -> bool {
    *state == "Z" || *state == "X"
}

/// `group` returns the name, the path and the fields of each PID entry in `proc` whose `stat` record
/// has at least three fields after the command, the third equal to `pgid`. It reads each record
/// through [`present_fields`]: an entry whose record is absent is no member, and a record whose
/// read fails otherwise is the walk's error, [`CustodyError::Unread`] with the record's path.
fn group(proc: &Path, pgid: &Integer) -> Result<Vec<(Text, PathBuf, Vec<Text>)>, CustodyError> {
    let names = listed(proc).map_err(CustodyError::Processes)?;
    let mut members = Vec::new();
    for name in names {
        let entry = proc.join(&name);
        let found =
            member(proc, &name, pgid, 3, present_fields).map_err(unread(&entry.join("stat")))?;
        if let Some((text, fields)) = found {
            members.push((text, entry, fields));
        }
    }
    Ok(members)
}

/// The record of each task of the process at `entry`, none for a task whose record is absent.
/// A task list that is absent holds no task. A task list or a task's record whose read fails
/// for another cause is the walk's error, [`CustodyError::Unread`] with its path.
fn tasks(entry: &Path) -> Result<Vec<Option<Vec<Text>>>, CustodyError> {
    let tasks = entry.join("task");
    let names = match listed(&tasks) {
        Ok(names) => names,
        Err(error) if absent(&error) => return Ok(Vec::new()),
        Err(error) => return Err(CustodyError::Unread(tasks, error)),
    };
    names
        .into_iter()
        .map(|name| {
            let record = tasks.join(name).join("stat");
            present_fields(&record).map_err(unread(&record))
        })
        .collect()
}

/// The custody directory, the process table and the boot identity's path that [`Custody::hold`] and
/// [`Custody::mark_custody`] read, and the `episode`, `profile` and `role` that each marker records.
#[derive(Debug)]
pub struct Custody {
    directory: PathBuf,
    proc: PathBuf,
    boot: PathBuf,
    episode: Text,
    profile: Text,
    role: Text,
}

impl Custody {
    /// Writes the marker `<pgid>.json` of a group. Where `written` holds, the file at that
    /// name is the one that this process wrote for this case, and the write goes into it.
    /// Otherwise the write makes the file. A file that holds the host at the name, as that
    /// of an earlier group of the same number whose recorded member still lives, stays as it
    /// stood, and the write fails with its line. A file there that holds nothing goes as an
    /// admission removes it. The file is then made exclusively, so the write never cuts a
    /// file that it did not make.
    fn marked(&self, pgid: u32, record: &Object, written: bool) -> Result<(), Text> {
        let name = pgid.to_string();
        let sentence = |error: MarkerError| error.sentence();
        if written {
            return write_custody_marker(&self.directory, &name, record, &self.boot)
                .map_err(sentence);
        }
        // An entry at the name that is no regular file is refused as each write of a marker
        // refuses it.
        let path = pure(&self.directory.join(format!("{name}.json")));
        if path.symlink_metadata().is_ok_and(|entry| !entry.is_file()) {
            return Err(sentence(MarkerError::Irregular(Text::from_os(
                path.as_os_str(),
            ))));
        }
        match held_marker(&self.directory, &name, &self.proc, &self.boot) {
            Ok(None) => unmark_custody(&self.directory, pgid),
            Ok(Some(held)) => {
                return Err(text!(
                    "a file holds the host at the marker's name, ",
                    name.as_str(),
                    ".json: ",
                    held
                ));
            }
            Err(error) => {
                return Err(text!(
                    "the file at the marker's name cannot be judged: ",
                    error.to_string()
                ));
            }
        }
        create_custody_marker(&self.directory, &name, record, &self.boot).map_err(sentence)
    }
    /// `directory` holds the markers, `proc` is the root of the process table and `boot` the path of
    /// the boot identity; `new` stores the three paths as given. For a live group, `proc` is the procfs
    /// of the PID namespace the caller signals from, mounted to expose every member of the group to the
    /// caller.
    pub fn new(
        directory: &Path,
        proc: &Path,
        boot: &Path,
        episode: Text,
        profile: Text,
        role: Text,
    ) -> Self {
        Self {
            directory: directory.to_owned(),
            proc: proc.to_owned(),
            boot: boot.to_owned(),
            episode,
            profile,
            role,
        }
    }

    /// `hold` sends SIGSTOP to `leader`'s process group, then calls [`stopped`] with a limit of
    /// [`STOP_SECONDS`]. Where `entry` holds no `stopped`, it gains `members <list> still running 10.0 s
    /// after SIGSTOP` or `every member stopped before custody was reported`. Where [`group_alive`]
    /// returns `Ok(true)`, `hold` sets `custody` according to whether `running` is nonempty, to
    /// `unknown: members <list> of process group <pgid> still ran after SIGSTOP; the group is left for
    /// an operator` or `held: process group <pgid> stopped until an operator contains it`, where a
    /// member [`group_dumping`] lists turns `held` into `unknown` with a part that names the dump.
    /// Either text takes the entry's `device_stop` as [`with_device_stop`] gives it, ahead of the
    /// clause that a failed marker write adds. `hold` calls
    /// [`Custody::mark_custody`] to attempt the marker write, then reads `custody` back from `entry`
    /// into `held`. On `Ok(false)`, `hold` returns before setting `custody`.
    ///
    /// # Errors
    ///
    /// `hold` returns [`StopError::Processes`] for an empty process table path before it sends
    /// SIGSTOP, and [`StopError::Signal`] if SIGSTOP fails with an error other than `ESRCH`. It wraps
    /// [`group_alive`] errors in [`StopError::Processes`] and propagates errors from [`stopped`] and
    /// [`Custody::mark_custody`]. On error, `hold` leaves `held` as it stood and the group as the send
    /// left it, which may be stopped; `entry` may already hold `stopped`, and `custody` once the group
    /// read as alive. After an error, the caller keeps the group's marker until it reads the group as
    /// ended.
    pub fn hold(
        &self,
        leader: &Leader<'_>,
        entry: &mut Object,
        held: &mut Vec<(u32, Text)>,
        clocks: &mut impl Clocks,
    ) -> Result<(), StopError> {
        let pgid = leader.pid();
        process_root(&self.proc).map_err(StopError::Processes)?;
        send(leader, libc::SIGSTOP)?;
        let limit = Duration::from_secs_f64(STOP_SECONDS);
        let running = stopped(pgid, limit, &self.proc, clocks)?;
        let dumped = group_dumping(pgid, &self.proc).map_err(StopError::Processes)?;
        let pids = running.iter().cloned().map(Value::Integer).collect();
        let members = python::repr(&Value::Array(pids));
        if entry.get("stopped").is_none() {
            let line = stop_proved(&running, &dumped, "custody was reported");
            entry.insert("stopped", Value::String(line));
        }
        if !group_alive(leader, &self.proc).map_err(StopError::Processes)? {
            return Ok(());
        }
        let group = Integer::from(u64::from(pgid));
        let mut unknown = Vec::new();
        if !running.is_empty() {
            unknown.push(text!(
                "members ",
                &members,
                " of process group ",
                &group,
                " still ran after SIGSTOP"
            ));
        }
        if !dumped.is_empty() {
            let dumped = python::repr(&Value::Array(
                dumped.into_iter().map(Value::Integer).collect(),
            ));
            unknown.push(text!(
                "the kernel still dumps the core of members ",
                dumped,
                " of process group ",
                &group,
                ", which keep their memory until the dump ends"
            ));
        }
        let custody = if unknown.is_empty() {
            text!(
                "held: process group ",
                &group,
                " stopped until an operator contains it"
            )
        } else {
            text!(
                "unknown: ",
                Text::join("; ", &unknown),
                "; the group is left for an operator"
            )
        };
        let custody = with_device_stop(custody, entry);
        entry.insert("custody", Value::String(custody));
        // Because `entry` holds a text `custody`, `mark_custody` records a failed write there and
        // returns `Marked::Noted`.
        let _ = self.mark_custody(pgid, entry, None)?;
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
    /// written under <directory> (<error>), so take this host offline`. Where `custody` is `Some` and
    /// the entry holds no `custody`, such a failure returns `Marked::Failed` containing `<id>'s custody
    /// marker could not be written under <directory>: <error>`, where `<id>` is `the case whose id
    /// nests <MAX_DEPTH> levels or more` for an `id` that nests [`crate::json::MAX_DEPTH`] levels or
    /// more and the `id` written out otherwise.
    ///
    /// # Errors
    ///
    /// `mark_custody` returns [`StopError::Entry`] for `custody` where `custody` is `None` and the
    /// entry lacks `custody`, before filesystem access, and where the process-table listing or the
    /// marker write fails and the entry's `custody` is no text. It returns `Entry` for `id` where the
    /// entry lacks `id`: behind a successful census and before any write, or behind a process-table
    /// listing failure when `custody` is `Some` and the entry holds no `custody`. It returns
    /// [`StopError::Processes`] for an empty process table path, and where the census meets a record
    /// or a task list that fails to read with an error that is no absence, a record
    /// of invalid UTF-8 after its command or a malformed integer field, before any write. `Entry` behind
    /// a failed write leaves the custody directory as the write left it, with `<pgid>.json` possibly
    /// cut short.
    pub fn mark_custody(
        &self,
        pgid: u32,
        entry: &mut Object,
        custody: Option<&Text>,
    ) -> Result<Marked, StopError> {
        if custody.is_none() && entry.get("custody").is_none() {
            return Err(StopError::Entry("custody"));
        }
        // The write of a case's start gives the custody text; each later one reads the
        // entry's.
        let start = custody.is_some();
        let group = Integer::from(u64::from(pgid));
        let proc = process_root(&self.proc).map_err(StopError::Processes)?;
        let failure = match group_census(&proc, &group) {
            Err(CustodyError::Processes(error)) => {
                Text::from(SystemError::of(&error, &[&proc]).to_string())
            }
            Err(error) => return Err(StopError::Processes(error)),
            Ok(census) => {
                let case = entry.get("id").ok_or(StopError::Entry("id"))?;
                let kept = if custody.is_none() {
                    entry.get("custody")
                } else {
                    None
                };
                let deep = [("case", Some(case)), ("custody", kept)]
                    .into_iter()
                    .find(|(_, value)| value.is_some_and(too_deep));
                if let Some((member, _)) = deep {
                    let member = Text::from(member);
                    let name = pgid.to_string();
                    let shallow = Value::Null;
                    admitted(&name, [(&member, &shallow)], &self.boot)
                        .err()
                        .unwrap_or(MarkerError::Depth(member))
                        .sentence()
                } else {
                    let custody = match (custody, kept) {
                        (Some(custody), _) => Value::String(custody.clone()),
                        (None, kept) => kept.cloned().ok_or(StopError::Entry("custody"))?,
                    };
                    // The census of the start is what the marker records of the group. A later
                    // write adds the members it finds and replaces none: a member that the
                    // start recorded and that left the group is asked for by its recorded
                    // number and start time for as long as the marker stands.
                    let name = pgid.to_string();
                    let own = u64::from(std::process::id());
                    let standing = if start {
                        None
                    } else {
                        marker_at(&self.directory, &name)
                    };
                    // The file of this case: the one that this process wrote for this
                    // episode and case.
                    let written = standing.as_ref().is_some_and(|record| {
                        record.get("supervisor") == Some(&Value::Integer(Integer::from(own)))
                            && record.get("episode") == Some(&Value::String(self.episode.clone()))
                            && record.get("case") == Some(case)
                    });
                    let mut members =
                        match standing.as_ref().and_then(|record| record.get("members")) {
                            Some(Value::Object(recorded)) if written => recorded.clone(),
                            _ => Object::new(),
                        };
                    for (pid, started) in census {
                        let pid = pid.to_string();
                        if members.get(pid.as_str()).is_none() {
                            members.insert(pid, Value::Integer(started));
                        }
                    }
                    let mut record = Object::new();
                    record.insert("pgid", Value::Integer(group));
                    // The process that supervises the group's case: a lane of another
                    // process takes the marker for that of a live peer by it, and the
                    // removal of the marker asks for it.
                    record.insert("supervisor", Value::Integer(Integer::from(own)));
                    record.insert("members", Value::Object(members));
                    record.insert("episode", Value::String(self.episode.clone()));
                    record.insert("profile", Value::String(self.profile.clone()));
                    record.insert("role", Value::String(self.role.clone()));
                    record.insert("case", case.clone());
                    record.insert("custody", custody);
                    match self.marked(pgid, &record, written) {
                        Ok(()) => return Ok(Marked::Written),
                        Err(failure) => failure,
                    }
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
                // `python::str_of` recurses once per level of `id`, so an `id` that `too_deep`
                // refuses gets the label `the case whose id nests <MAX_DEPTH> levels or more`.
                let named = if too_deep(id) {
                    text!(
                        "the case whose id nests ",
                        &Text::from(crate::json::MAX_DEPTH.to_string()),
                        " levels or more"
                    )
                } else {
                    python::str_of(id)
                };
                Ok(Marked::Failed(text!(
                    &named,
                    "'s custody marker could not be written under ",
                    &directory,
                    ": ",
                    &failure
                )))
            }
        }
    }
}

/// The caller is the leader's sole waiter. It keeps the group ID reserved through delivery of
/// SIGSTOP, SIGTERM or SIGKILL. A missing group has already ended.
pub(crate) fn send(leader: &Leader<'_>, signal: i32) -> Result<(), StopError> {
    // SAFETY: `killpg` reads its two integer arguments alone. `leader.pgid` is the pid of the child
    // `leader` borrows, which `Leader::new` admitted as its group's leader. The caller, as the child's
    // one waiter, holds it unreaped while the borrow stands, so `leader.pgid` stays reserved and names
    // that group or, once every member ended, no group.
    if unsafe { libc::killpg(leader.pgid, signal) } == 0 {
        return Ok(());
    }
    refused(signal, io::Error::last_os_error())
}

/// `custody` with the sentence of `entry`'s `device_stop` behind it, after `; `, where `entry`
/// holds that member as a text: the lane's close leaves it for a ready case that outlived its
/// grace behind SIGTERM, so the group's marker and the role's custody line name the unproven stop.
/// Any other entry gives `custody` back as it is.
pub fn with_device_stop(custody: Text, entry: &Object) -> Text {
    match entry.get("device_stop") {
        Some(Value::String(unproven)) => text!(custody, "; ", unproven),
        _ => custody,
    }
}

fn refused(signal: i32, error: io::Error) -> Result<(), StopError> {
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(StopError::Signal(signal, error))
    }
}

#[cfg(test)]
#[path = "stop_tests.rs"]
mod tests;
