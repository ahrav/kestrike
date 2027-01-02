//! The custody markers of a host, each a JSON file `<directory>/<name>.json` that quarantines the host
//! while the process group it names still holds memory, and the boot identity that dates a marker.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::facts::bytes_within;
use crate::fixtures::{close, drained};
use crate::json::{self, Integer, Object, Value};
use crate::paths;
use crate::python::{self, isdigit};
use crate::text::{Text, text};

/// Where the kernel gives its boot identity.
pub const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";

/// Why [`held_custody`] gave no judgment, or why a walk of the process table by the stop proof or the
/// marker census ended.
#[derive(Debug)]
pub enum CustodyError {
    /// The custody directory scan encounters a metadata error, a non-directory path, or a listing
    /// error.
    Listing(io::Error),
    /// The path of the process table is empty, or a listing of the table or a read in it failed.
    Processes(io::Error),
    /// The read at this path, of a `stat` record or of a `task` list that a census of a group or
    /// a walk of the stop proof needs, failed with this error, which is no absence: the read
    /// cannot tell whether the process lives, or which group it is in.
    Unread(PathBuf, io::Error),
    /// The fields after the command in a process's `stat` record contain invalid UTF-8.
    Undecodable(PathBuf),
    /// A member key of a marker holds more digits than an integer holds, or an entry name of the process
    /// table or a field of a `stat` record holds digits that read as no integer.
    Number(Text),
}

impl fmt::Display for CustodyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Listing(error) => write!(f, "the custody directory cannot be listed: {error}"),
            Self::Processes(error) => write!(f, "the process table cannot be listed: {error}"),
            Self::Unread(path, error) => write!(f, "{} cannot be read: {error}", path.display()),
            Self::Undecodable(path) => write!(f, "{} is no UTF-8", path.display()),
            Self::Number(text) => write!(f, "{} reads as no integer", text.repr()),
        }
    }
}

impl std::error::Error for CustodyError {}

/// The boot identity at `path`, opened in the form of [`paths::pure_bytes`]: its text, decoded with each
/// undecodable byte replaced and stripped of Python's whitespace, when that text is a lower-case UUID as
/// the kernel prints it; none for a file that cannot be read or closed, or another shape.
pub fn boot_id(path: &Path) -> Option<Text> {
    let bytes = read_closed(&pure(path)).ok()?;
    let identity = Text::from(String::from_utf8_lossy(&bytes).into_owned()).strip();
    is_identity(&identity).then_some(identity)
}

/// Whether `text` is eight, four, four, four and twelve lower-case hexadecimal digits joined by `-`.
fn is_identity(text: &Text) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(at, &byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// The texts of the markers under `directory` that hold the host, with the markers that hold nothing
/// removed. `proc` is the process table and `boot` the path of the boot identity.
///
/// Every entry whose name ends in `.json` is judged, in the order of the names, and the first state
/// that fits decides: a marker that cannot be read, is no JSON, is no object or lacks `pgid` holds; a
/// truthy `durable` holds; with no current boot identity, or a recorded `boot` of another shape, it
/// holds; a marker of another boot is removed; a `pgid` of null holds, as does a `pgid` that is no
/// positive integer and `members` that are no map from a pid's digits to a positive start time; a group
/// that still holds memory holds; a group of which the census could not decide holds; every other
/// marker is removed. A removal that fails is passed over.
/// `held_custody` returns an empty result for a missing `directory` and for a path that names another
/// kind of entry.
///
/// The line of a marker with a null `pgid` names its nonempty text `release` as the marker's removal
/// condition, and `its case is contained` where it records none.
///
/// A group still holds memory while a recorded member lives with its recorded start time. Once none
/// does, `held_custody` attempts to remove the marker in two cases: the group has no live process, or
/// the marker records members and the live process whose pid is the group's number is not one of
/// them, by its pid or by its start time. `held_custody` treats the mismatch as PID reuse.
///
/// Each of those judgments rests on reads of the process table that tell an absent entry from every
/// other error. A `stat` record or a `task` list that is absent, by `ENOENT` or `ESRCH`, is a process
/// or a task that has ended. One that fails with another error leaves its process possibly alive
/// and possibly a member of the group, so the census could not decide: unless a recorded member is
/// shown alive, which holds the marker by the group's own line, the marker stays and its line reads
/// `process group <pgid> of <place>; the census could not decide whether the group is gone, so
/// <marker> is judged held: <path> cannot be read: <error>`, with the path of the first read that
/// so failed. The markers behind such a marker are judged as ever. An operator who reads that line
/// shows that no process of the group is left and that no process lives, in whatever group, under
/// a recorded pid with its recorded start time, and then removes the marker, or boots the host
/// anew; where either is not shown, the marker stays.
///
/// The judgment admits work only under the host reservation: a caller takes [`reserve_host`] before
/// this read and holds it, itself or through a child, while the cases it admits run, and reads an empty
/// result as a free host only once it has checked that the directory can be listed and written.
/// Removal is by name, so a marker written under the same name between its read and its removal is
/// removed on the earlier marker's judgment. The reservation keeps out the writers of every other
/// holder. Three writers share the caller's reservation: a child started with it, a descendant of
/// that child that inherits the descriptor and runs after the child ends, and another thread of the
/// caller. A caller must call `held_custody` before it starts a child that writes markers, call it
/// again only after that child and every process that inherited the descriptor from it have ended,
/// and call it only while no other thread of the caller writes a marker.
///
/// A start time is field 22 of a `stat` record, in clock ticks since boot as the reader's PID view of
/// `proc` and its time namespace's boottime offset give it. The start times a marker records compare
/// with the ones read here only where this read shares the marker writer's PID view and boottime
/// offset; a matching boot identity alone does not make them comparable.
///
/// `held_custody` uses [`paths::pure_bytes`] to open `proc`, each marker, and the boot identity; the
/// check that `directory` is a directory takes its spelling as given.
///
/// [`reserve_host`]: super::reserve_host
pub fn held_custody(directory: &Path, proc: &Path, boot: &Path) -> Result<Vec<Text>, CustodyError> {
    held(proc, boot, || markers(directory))
}

/// [`held_custody`] with each failure of the scan of `directory` returned as an error. The scan
/// reads the status of `directory` by its spelling as given and lists it in the form of
/// [`paths::pure_bytes`], as [`held_custody`] does.
///
/// # Errors
///
/// [`CustodyError::Listing`] for a status that cannot be read, for a path that is not a
/// directory, with `ENOTDIR`, and for every failure of the listing, a refused permission among
/// them. An empty `proc` yields [`CustodyError::Processes`] before the scan; marker judgment
/// propagates the same errors as [`held_custody`].
pub fn held_custody_strict(
    directory: &Path,
    proc: &Path,
    boot: &Path,
) -> Result<Vec<Text>, CustodyError> {
    held(proc, boot, || strict_markers(directory))
}

/// The markers of `directory` as the strict reading lists them: every failure of the scan is an
/// error.
fn strict_markers(directory: &Path) -> Result<Vec<PathBuf>, CustodyError> {
    let status = fs::metadata(directory).map_err(CustodyError::Listing)?;
    if !status.is_dir() {
        let refused = io::Error::from_raw_os_error(libc::ENOTDIR);
        return Err(CustodyError::Listing(refused));
    }
    let names = listed(&pure(directory)).map_err(CustodyError::Listing)?;
    Ok(ordered(directory, names))
}

/// One file of a custody directory that holds the host, as [`holding_custody`] gives it.
#[derive(Debug)]
pub struct Holding {
    /// The file's name in the custody directory.
    pub name: Text,
    /// The line by which an admission reports the file.
    pub line: Text,
    /// The file's record, where it reads as one.
    record: Option<Object>,
}

impl Holding {
    /// The process that the file's record names as its `supervisor`, with the start time that
    /// the record gives for it as `supervisor_started`, where it gives one.
    pub fn supervisor(&self) -> Option<(Integer, Option<Integer>)> {
        let record = self.record.as_ref()?;
        let Some(Value::Integer(supervisor)) = record.get("supervisor") else {
            return None;
        };
        let started = match record.get("supervisor_started") {
            Some(Value::Integer(started)) => Some(started.clone()),
            _ => None,
        };
        Some((supervisor.clone(), started))
    }

    /// Whether the file's record names a process group.
    pub fn names_group(&self) -> bool {
        let group = self.record.as_ref().and_then(|record| record.get("pgid"));
        matches!(group, Some(Value::Integer(_)))
    }

    /// Whether the file's record carries the word `held`, which the end of a lane's ending
    /// step writes into a fence that it leaves for a hold.
    pub fn held_end(&self) -> bool {
        let word = self.record.as_ref().and_then(|record| record.get("held"));
        word.is_some_and(python::truthy)
    }
}

/// The files under `directory` that hold the host, in the order of their names, by the judgment
/// of [`held_custody_strict`], with nothing removed: a reading for a caller beside which other
/// holders of the reservation may write, as a lane ahead of a case's start and a sweep behind a
/// batch of its roles.
///
/// # Errors
///
/// Those of [`held_custody_strict`].
pub fn holding_custody(
    directory: &Path,
    proc: &Path,
    boot: &Path,
) -> Result<Vec<Holding>, CustodyError> {
    let proc = process_root(proc)?;
    let current = boot_id(boot);
    let mut holding = Vec::new();
    for marker in strict_markers(directory)? {
        if let Some(line) = judged(&marker, current.as_ref(), &proc, boot)? {
            let name = marker.file_name().unwrap_or_default();
            holding.push(Holding {
                name: Text::from_os(name),
                line,
                record: marker_record(&marker).map(|(record, _)| record),
            });
        }
    }
    Ok(holding)
}

/// The line by which the one marker `<directory>/<name>.json` holds the host, by the judgment
/// of [`held_custody`]: none where no entry stands at the name, and none where the marker
/// holds nothing. Nothing is removed.
///
/// # Errors
///
/// [`CustodyError::Listing`] for a `name` that holds `/`, which names no marker of the
/// directory, and the errors of the marker's judgment.
pub fn held_marker(
    directory: &Path,
    name: &str,
    proc: &Path,
    boot: &Path,
) -> Result<Option<Text>, CustodyError> {
    if name.contains('/') {
        let refused = io::Error::from(io::ErrorKind::InvalidInput);
        return Err(CustodyError::Listing(refused));
    }
    let marker = pure(&directory.join(format!("{name}.json")));
    // No entry stands at the name, or at a name under a path that is no directory.
    match marker.symlink_metadata() {
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ENOTDIR) =>
        {
            return Ok(None);
        }
        _ => {}
    }
    let proc = process_root(proc)?;
    judged(&marker, boot_id(boot).as_ref(), &proc, boot)
}

/// Whether `proc` shows the process `pid` alive with the start time `started`, as the judgment
/// of a marker shows a recorded member alive.
///
/// # Errors
///
/// Those of the read of the process's record and of its tasks.
pub fn alive_since(proc: &Path, pid: &Integer, started: &Integer) -> Result<bool, CustodyError> {
    shown_alive(&process_root(proc)?.join(pid.to_string()), started)
}

/// The start time of this process, field 22 of its own record in the kernel's process table,
/// or none where the record does not read so.
pub fn own_start() -> Option<Integer> {
    let fields = present_fields(Path::new(OWN_RECORD)).ok()??;
    number(fields.get(19)?).ok()
}

/// The record of the calling process in the kernel's process table.
const OWN_RECORD: &str = "/proc/self/stat";

fn held(
    proc: &Path,
    boot: &Path,
    markers: impl FnOnce() -> Result<Vec<PathBuf>, CustodyError>,
) -> Result<Vec<Text>, CustodyError> {
    let proc = process_root(proc)?;
    let mut held = Vec::new();
    let current = boot_id(boot);
    for marker in markers()? {
        match judged(&marker, current.as_ref(), &proc, boot)? {
            Some(holding) => held.push(holding),
            None => {
                let _ = fs::remove_file(&marker);
            }
        }
    }
    Ok(held)
}

/// The record of the marker at `marker` with its `pgid`, read through [`marker_bytes`]: none for a
/// marker that gives no bytes, bytes that are no UTF-8 or no object, and a record with no `pgid`.
fn marker_record(marker: &Path) -> Option<(Object, Value)> {
    let content = String::from_utf8(marker_bytes(marker)?).ok()?;
    let Value::Object(record) = json::parse(&content).ok()? else {
        return None;
    };
    let pgid = record.get("pgid")?.clone();
    Some((record, pgid))
}

/// The record of the marker `<directory>/<name>.json`, or none where no marker reads as a
/// record there.
pub(super) fn marker_at(directory: &Path, name: &str) -> Option<Object> {
    let marker = pure(&directory.join(format!("{name}.json")));
    marker_record(&marker).map(|(record, _)| record)
}

/// Whether the marker `<directory>/<name>.json` reads, to the reader by which [`held_custody`]
/// judges a marker, as one that holds the host in the running boot with no process group: it
/// stands, it is a record whose `pgid` is null, and it records the boot identity that `boot` gives
/// at this call. A lane that hands its hold of a host over to such a marker reads it so ahead of
/// giving its own up.
///
/// # Errors
///
/// The words that say which of these did not hold, for a sentence that names the marker ahead of
/// them.
pub fn holds_with_no_group(directory: &Path, name: &str, boot: &Path) -> Result<(), &'static str> {
    // A name of more than one component names no marker of the directory, which a listing
    // of the directory would never give.
    if name.contains('/') {
        return Err("names no marker of the custody directory");
    }
    let marker = pure(&directory.join(format!("{name}.json")));
    let Some((record, pgid)) = marker_record(&marker) else {
        return Err(match marker.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => "is missing",
            _ => "does not read as a marker",
        });
    };
    if pgid != Value::Null {
        return Err("names a process group");
    }
    let recorded = match record.get("boot") {
        Some(Value::String(recorded)) if is_identity(recorded) => recorded,
        _ => return Err("records no boot identity"),
    };
    match boot_id(boot) {
        Some(current) if current == *recorded => Ok(()),
        Some(_) => Err("records another boot"),
        None => Err("cannot be held to the boot identity, which does not read"),
    }
}

/// The text by which one marker holds the host, or none for a marker of another boot or of a group that
/// holds no memory, which is removed. The marker is read through [`marker_bytes`], so its open waits
/// for no writer of a FIFO; a marker that gives no bytes, or bytes that are no record, holds the host
/// as unreadable. A marker whose judgment [`still_held`] returns as [`CustodyError::Unread`] holds the
/// host by a line that names that read, and is no error of `judged`.
fn judged(
    marker: &Path,
    current: Option<&Text>,
    proc: &Path,
    boot: &Path,
) -> Result<Option<Text>, CustodyError> {
    let text = &Text::from_os(marker.as_os_str());
    let Some((record, pgid)) = marker_record(marker) else {
        return Ok(Some(text!(text, " (unreadable)")));
    };
    let field = |name: &str| {
        record
            .get(name)
            .map_or_else(|| Text::from("None"), python::str_of)
    };
    let place = text!(
        &field("profile"),
        "/",
        &field("role"),
        " (episode ",
        &field("episode"),
        "): ",
        &field("custody")
    );
    if record.get("durable").is_some_and(python::truthy) {
        return Ok(Some(text!(
            &place,
            "; remove ",
            text,
            " once the hazard is confirmed over"
        )));
    }
    let recorded_boot = match record.get("boot") {
        Some(Value::String(recorded)) if is_identity(recorded) => Some(recorded),
        _ => None,
    };
    let (Some(current), Some(recorded_boot)) = (current, recorded_boot) else {
        return Ok(Some(text!(
            text,
            " (the boot identity at ",
            boot,
            " or the one the marker records is unreadable, so the marker is judged held)"
        )));
    };
    if recorded_boot != current {
        return Ok(None);
    }
    let pgid = match pgid {
        Value::Null => {
            let release = match record.get("release") {
                Some(Value::String(release)) if !release.is_empty() => release.clone(),
                _ => Text::from("its case is contained"),
            };
            return Ok(Some(text!(
                "an unknown group of ",
                &place,
                "; remove ",
                text,
                " once ",
                release
            )));
        }
        Value::Integer(pgid) if pgid > Integer::from(0u64) => pgid,
        other => {
            return Ok(Some(text!(
                text,
                " (unreadable process group ",
                python::repr(&other).as_str(),
                ")"
            )));
        }
    };
    let Some(members) = members(&record)? else {
        return Ok(Some(text!(text, " (unreadable members)")));
    };
    let undecided = match still_held(proc, &pgid, &members) {
        Ok(true) => None,
        Ok(false) => return Ok(None),
        Err(unread @ CustodyError::Unread(..)) => Some(unread),
        Err(error) => return Err(error),
    };
    let mut line = text!("process group ", &pgid, " of ", &place);
    if let Some(unread) = undecided {
        line.push_text(&text!(
            "; the census could not decide whether the group is gone, so ",
            text,
            " is judged held: ",
            unread.to_string()
        ));
    } else if members.is_empty() {
        line.push_text(&text!(
            "; ",
            text,
            " records no member, so identify the group before containing it"
        ));
    }
    Ok(Some(line))
}

/// `path` in the form of [`paths::pure_bytes`], the spelling by which an entry is opened.
pub(super) fn pure(path: &Path) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(&paths::pure_bytes(
        path.as_os_str().as_bytes(),
    )))
}

/// The most bytes of a custody marker that the lane's tools accept. The census's reader takes one
/// byte more to decide, and a longer marker reads as one that cannot be read, which holds the
/// host. A supervisor's sentinel has a bound of its own, below this one, in the marker's module.
/// A marker is one JSON record: names of the lane's or the controller's for a case, a custody
/// text, the boot identity, a process group and one member for each process of that group, a pid
/// with its start time. The bound stands far above the markers of the lane's own cases: the
/// names of a case and a custody text take some hundreds of bytes, and a member some twenty. No
/// writer holds a record to the bound: the marker's writer holds a record to the depth its reader
/// takes and to no length, and a group's marker lists every member recorded, so the marker of a
/// group of tens of thousands of processes passes the bound and holds the host as one that
/// cannot be read. The number is the lane's for its own listing of a case, and a guard of the
/// census's memory, not a model of a marker: a case that runs as the lane's user can write a file
/// of any length at a marker's name, and the census reads it while a sweep or the fault
/// controller holds the host's reservation.
pub(super) const MARKER_BYTES: usize = 1 << 20;

/// The bytes of the custody marker at `path`, or none for a marker that cannot be read. The read
/// goes through the host module's bounded reader, [`bytes_within`], which opens by the crate's
/// opener, reads one byte past [`MARKER_BYTES`] and checks its close: a case that runs as the
/// lane's user can leave a FIFO at a marker's name, and a plain open of it would hold the census
/// until a writer came. A sweep takes the census at its reservation and the fault controller at
/// its admission, each under no deadline. A path that holds no entry, an entry that is no regular
/// file, a marker longer than the bound, an error of the opener, a failed read and a failed
/// close each give none.
fn marker_bytes(path: &Path) -> Option<Vec<u8>> {
    bytes_within(path, MARKER_BYTES).ok().flatten()
}

/// The whole file at `path`, read through one descriptor that is closed once before its bytes are
/// given; a failed close fails the read. The open is a plain one: the boot identity and the records
/// of the process table are read through it, which a host's callers name under the kernel's `/proc`.
pub(super) fn read_closed(path: &Path) -> io::Result<Vec<u8>> {
    drained(File::open(path)?, close)
}

pub(super) fn listed(directory: &Path) -> io::Result<Vec<OsString>> {
    fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect()
}

fn ordered(directory: &Path, mut names: Vec<OsString>) -> Vec<PathBuf> {
    names.retain(|name| name.as_bytes().ends_with(b".json"));
    names.sort_by_cached_key(|name| Text::from_os(name));
    names
        .into_iter()
        .map(|name| pure(&directory.join(name)))
        .collect()
}

/// The path of each entry of `directory` whose name ends in `.json`, in the order of the names, in the
/// form of [`paths::pure_bytes`].
fn markers(directory: &Path) -> Result<Vec<PathBuf>, CustodyError> {
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let names = listed(&pure(directory)).map_err(CustodyError::Listing)?;
    Ok(ordered(directory, names))
}

/// The recorded members of a marker, each a pid and its start time, or none when `members` is no object
/// whose keys are ASCII digits without a leading zero and whose values are positive integers. Every key
/// is checked before the first is read as a number.
///
/// # Errors
///
/// A key of more digits than an integer holds.
fn members(record: &Object) -> Result<Option<Vec<(Integer, Integer)>>, CustodyError> {
    let Some(Value::Object(members)) = record.get("members") else {
        return Ok(None);
    };
    let zero = Integer::from(0u64);
    let checked: Option<Vec<(&str, &Integer)>> = members
        .iter()
        .map(|(pid, started)| {
            let digits = pid.to_str().filter(|digits| {
                !digits.is_empty()
                    && digits.bytes().all(|byte| byte.is_ascii_digit())
                    && !digits.starts_with('0')
            })?;
            match started {
                Value::Integer(started) if *started > zero => Some((digits, started)),
                _ => None,
            }
        })
        .collect();
    let Some(checked) = checked else {
        return Ok(None);
    };
    checked
        .into_iter()
        .map(|(pid, started)| {
            Integer::from_digits(false, pid)
                .map(|pid| (pid, started.clone()))
                .ok_or_else(|| CustodyError::Number(Text::from(pid)))
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

/// Whether the group `pgid`, whose members at marking time were `recorded`, still holds memory: a
/// recorded member lives, or the group has a live member while the process `pgid` is absent or is the
/// recorded one. Linux keeps a pid number while a task uses it as a pid, a process group or a session,
/// so a group whose leader ended lives on in its descendants; a process `pgid` with another start time
/// reused the number. With no recorded member, any live member holds the group.
///
/// # Errors
///
/// [`CustodyError::Unread`] where no recorded member is shown alive and a read that the judgment
/// rests on failed with an error that is no absence: the first such read among the recorded members'
/// records and task lists, or else the one that ended [`group_census`]. A recorded member that is
/// shown alive gives `true` whatever else did not read. Every other error of a read ends the
/// judgment where it arises.
fn still_held(
    proc: &Path,
    pgid: &Integer,
    recorded: &[(Integer, Integer)],
) -> Result<bool, CustodyError> {
    let mut unread = None;
    for (pid, started) in recorded {
        match shown_alive(&proc.join(pid.to_string()), started) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(error @ CustodyError::Unread(..)) => {
                unread.get_or_insert(error);
            }
            Err(error) => return Err(error),
        }
    }
    if let Some(unread) = unread {
        return Err(unread);
    }
    let leader = match group_members(proc, pgid)? {
        Group::Empty => return Ok(false),
        _ if recorded.is_empty() => return Ok(true),
        Group::Leaderless => return Ok(true),
        Group::Led(started) => started,
    };
    let recorded_leader = recorded
        .iter()
        .find(|(pid, _)| pid == pgid)
        .map(|(_, started)| started);
    Ok(recorded_leader == Some(&leader))
}

/// Whether the `/proc` entry `entry` shows a process that started at `started` and holds memory:
/// its `stat` record holds twenty fields or more behind the command, field 22 of the record
/// equals `started`, and [`holds_memory`], which is asked only of a record whose start time
/// matches. An absent record is a process that has ended, and a record of fewer fields or of
/// another start time shows no such process.
///
/// # Errors
///
/// [`CustodyError::Unread`] for a record that fails to read with an error that is no absence,
/// [`CustodyError::Number`] for a field 22 that reads as no integer, and the errors of
/// [`holds_memory`].
fn shown_alive(entry: &Path, started: &Integer) -> Result<bool, CustodyError> {
    let record = entry.join("stat");
    let Some(fields) = present_fields(&record).map_err(unread(&record))? else {
        return Ok(false);
    };
    Ok(fields.len() >= 20 && number(&fields[19])? == *started && holds_memory(entry, &fields)?)
}

/// Whether an entry name of the process table is one or more digits of Unicode 13.0.
pub(crate) fn is_pid_name(name: &Text) -> bool {
    isdigit(name.code_points()) && !name.code_points().any(python::is_later_digit)
}

/// What one listing of the process table shows of the processes of a group that hold memory.
enum Group {
    /// No process of the group lives.
    Empty,
    /// Processes of the group live, and the process whose pid is the group's number is not among them.
    Leaderless,
    /// The process whose pid is the group's number lives, with this start time.
    Led(Integer),
}

/// What the processes of the group `pgid` that hold memory show: none, some without the process
/// `pgid`, or the process `pgid` with its start time, which names one process for as long as this
/// reader's PID view and boottime offset stand; a later entry of the same pid takes the place of an
/// earlier one.
fn group_members(proc: &Path, pgid: &Integer) -> Result<Group, CustodyError> {
    let census = group_census(proc, pgid)?;
    let leader = census
        .iter()
        .rev()
        .find(|(pid, _)| pid == pgid)
        .map(|(_, started)| started.clone());
    Ok(match (census.is_empty(), leader) {
        (true, _) => Group::Empty,
        (false, None) => Group::Leaderless,
        (false, Some(started)) => Group::Led(started),
    })
}

/// Each process of the group `pgid` that [`holds_memory`], in the order of the listing, with its pid and its
/// start time, field 22 of its `stat` record. A process that ends between the listing and its read is
/// no member: its record is absent. `group_census` reads the entire listing and closes its descriptor
/// before opening the first `stat` record.
///
/// # Errors
///
/// [`CustodyError::Processes`] for a listing that fails, [`CustodyError::Unread`] for a record of a
/// listed process, or a task list or a task's record of a member, that fails with an error that is no
/// absence, [`CustodyError::Undecodable`] for invalid UTF-8 in the fields after the command, and
/// [`CustodyError::Number`] for a group field, start time or entry name that reads as no integer. A
/// process whose record cannot be read can be a member, so the census gives no list that leaves it
/// out.
pub(crate) fn group_census(
    proc: &Path,
    pgid: &Integer,
) -> Result<Vec<(Integer, Integer)>, CustodyError> {
    let names = listed(proc).map_err(CustodyError::Processes)?;
    let mut census = Vec::new();
    for name in names {
        let entry = proc.join(&name);
        let found =
            member(proc, &name, pgid, 20, present_fields).map_err(unread(&entry.join("stat")))?;
        let Some((text, fields)) = found else {
            continue;
        };
        if holds_memory(&entry, &fields)? {
            let started = number(&fields[19])?;
            census.push((pid(&text)?, started));
        }
    }
    Ok(census)
}

/// `holds_memory` is whether the process of the `/proc` entry `entry`, whose `stat` record holds
/// `fields`, has a task outside `Z` and `X`. Under SIGKILL the main thread reads `Z` while another
/// task of the process still runs and the process keeps its memory, so each task under `task`
/// counts; an absent `task` directory holds no task, and an absent record is a task that has ended.
/// A task's record that cannot be read decides nothing of that task, and a task listed behind it
/// can still show the process alive: `holds_memory` reads every task and answers `true` where
/// one of them is outside `Z` and `X`.
///
/// # Errors
///
/// [`CustodyError::Unread`] for a `task` directory that cannot be listed with an error that is no
/// absence, and, where no task is shown outside `Z` and `X`, for the first task's record in the
/// order of the listing that cannot be read with such an error: a task of the process may run.
/// [`CustodyError::Undecodable`] for a task's record of invalid UTF-8 behind its command.
pub(crate) fn holds_memory(entry: &Path, fields: &[Text]) -> Result<bool, CustodyError> {
    if !ended(&fields[0]) {
        return Ok(true);
    }
    let tasks = entry.join("task");
    let names = match listed(&tasks) {
        Ok(names) => names,
        Err(error) if absent(&error) => return Ok(false),
        Err(error) => return Err(CustodyError::Unread(tasks, error)),
    };
    let mut undecided = None;
    for name in names {
        let record = tasks.join(name).join("stat");
        match present_fields(&record).map_err(unread(&record)) {
            Ok(Some(task)) if task.first().is_some_and(|state| !ended(state)) => return Ok(true),
            Ok(_) => {}
            Err(error @ CustodyError::Unread(..)) => {
                undecided.get_or_insert(error);
            }
            Err(error) => return Err(error),
        }
    }
    undecided.map_or(Ok(false), Err)
}

/// The name of the process-table entry `name` as text with the fields of its `stat` record, where
/// the name reads as a pid and the record holds `least` fields or more, three at the least, the third
/// of them `pgid`; none for every other entry. `read` reads the record: [`present_fields`], which
/// returns an error that is no absence, or [`stat_fields`], which reads every failed read as an
/// absent record.
///
/// # Errors
///
/// The errors of `read`, and [`CustodyError::Number`] for a group field that reads as no integer.
pub(super) fn member(
    proc: &Path,
    name: &OsStr,
    pgid: &Integer,
    least: usize,
    read: fn(&Path) -> Result<Option<Vec<Text>>, CustodyError>,
) -> Result<Option<(Text, Vec<Text>)>, CustodyError> {
    let text = Text::from_os(name);
    if !is_pid_name(&text) {
        return Ok(None);
    }
    let Some(fields) = read(&proc.join(name).join("stat"))? else {
        return Ok(None);
    };
    Ok((fields.len() >= least.max(3) && number(&fields[2])? == *pgid).then_some((text, fields)))
}

pub(crate) fn pid(name: &Text) -> Result<Integer, CustodyError> {
    name.to_str()
        .and_then(|digits| python::decimal(digits).ok())
        .ok_or_else(|| CustodyError::Number(name.clone()))
}

pub(super) fn process_root(proc: &Path) -> Result<PathBuf, CustodyError> {
    if proc.as_os_str().is_empty() {
        return Err(CustodyError::Processes(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path of the process table is empty",
        )));
    }
    Ok(pure(proc))
}

/// The fields after the command of a `stat` record, split at Python's whitespace, or none when the
/// record cannot be read or closed for any reason, an absent process and an error of another kind
/// alike.
///
/// # Errors
///
/// Invalid UTF-8 in the bytes after the last `)`, or in the whole record when it has no `)`.
pub(crate) fn stat_fields(path: &Path) -> Result<Option<Vec<Text>>, CustodyError> {
    let Ok(bytes) = read_closed(path) else {
        return Ok(None);
    };
    decoded_fields(path, bytes).map(Some)
}

/// `present_fields` returns the fields of the record at `path` as [`stat_fields`] splits them, and none
/// where `read_closed` fails with an error that is [`absent`].
///
/// # Errors
///
/// [`CustodyError::Processes`] for every other error of `read_closed`, and
/// [`CustodyError::Undecodable`] for invalid UTF-8 in the fields that follow the command.
pub(super) fn present_fields(path: &Path) -> Result<Option<Vec<Text>>, CustodyError> {
    match read_closed(path) {
        Ok(bytes) => decoded_fields(path, bytes).map(Some),
        Err(error) if absent(&error) => Ok(None),
        Err(error) => Err(CustodyError::Processes(error)),
    }
}

/// Whether `error` says that no entry stands at the path: `NotFound`, or `ESRCH`, which the read of
/// a record gives once its process has been reaped. Every other error leaves open what stands there.
pub(super) fn absent(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

/// The error of a read at `path` as a census of a group and a walk of the stop proof return it: the
/// error of a read that failed
/// with no absence, which [`present_fields`] gives as [`CustodyError::Processes`], names `path` as
/// [`CustodyError::Unread`], and every other error stands as it is.
pub(super) fn unread(path: &Path) -> impl Fn(CustodyError) -> CustodyError + '_ {
    move |error| match error {
        CustodyError::Processes(error) => CustodyError::Unread(path.to_owned(), error),
        other => other,
    }
}

fn decoded_fields(path: &Path, bytes: Vec<u8>) -> Result<Vec<Text>, CustodyError> {
    let start = bytes
        .iter()
        .rposition(|&byte| byte == b')')
        .map_or(0, |end| end + 1);
    let fields = std::str::from_utf8(&bytes[start..])
        .map_err(|_| CustodyError::Undecodable(path.to_owned()))?;
    Ok(Text::from(fields).split())
}

/// Whether a state field is a substring of `ZX`: a zombie or a dead task, read as holding no memory. The
/// leader of a thread group whose other threads still run reads `Z` too, so [`holds_memory`] reads the
/// state of each task of a process.
pub(super) fn ended(state: &Text) -> bool {
    state.to_str().is_some_and(|state| "ZX".contains(state))
}

pub(super) fn number(field: &Text) -> Result<Integer, CustodyError> {
    crate::args::integer(field).map_err(|_| CustodyError::Number(field.clone()))
}

#[cfg(test)]
#[path = "custody_tests.rs"]
mod tests;
