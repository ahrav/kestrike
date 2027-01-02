//! The writer updates `<directory>/<name>.json` in place. It opens the path for writing with
//! `O_NOFOLLOW`, `O_NONBLOCK` and `O_NOCTTY`, creating the file with mode `0666` masked by the umask
//! if needed, and checks that the descriptor refers to a regular file before truncating, writing and
//! closing the file. A write that fails after truncation leaves the file short, and
//! [`held_custody`](super::held_custody) reads such a file as unreadable, which holds the host.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::custody::{boot_id, pure};
use super::observer::nesting;
use crate::fis_controller::SystemError;
use crate::fixtures::close;
use crate::json::{self, Integer, Object, Value};
use crate::text::{Text, text};

/// [`write_custody_marker`] can return an error after creating the directory or truncating the marker
/// file.
#[derive(Debug)]
pub enum MarkerError {
    /// `write_custody_marker` returns `Boot(path)` if it cannot read a boot identity in the kernel's
    /// format from `path`. The boot check precedes directory and marker creation.
    Boot(Text),
    /// `write_custody_marker` returns `System` when directory creation fails, when the open fails
    /// with an error other than `EISDIR`, `ELOOP` and `ENXIO` (`EACCES` at an entry of any type
    /// among them), or when the marker file fails to report its status, truncate, write or close.
    System(SystemError),
    /// The open at this path failed with `EISDIR`, `ELOOP` or `ENXIO`, or the opened entry is no
    /// regular file.
    Irregular(Text),
    /// `write_custody_marker` refuses a `name` that holds `/` after the boot check and before it makes
    /// any directory.
    Name(Text),
    /// `write_custody_marker` refuses a record whose member of this name nests [`json::MAX_DEPTH`]
    /// levels or more, after the name check and before it makes any directory.
    Depth(Text),
}

impl fmt::Display for MarkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.sentence())
    }
}

impl MarkerError {
    /// The returned `Text` preserves each undecodable path byte as its surrogate code point; `Display`
    /// writes that byte as a backslash escape.
    pub fn sentence(&self) -> Text {
        match self {
            Self::Boot(path) => text!(
                "the boot identity at ",
                path,
                " is unreadable, so no custody marker can be written"
            ),
            Self::System(error) => Text::from(error.to_string()),
            Self::Irregular(path) => text!(
                path,
                " is no regular file, so no custody marker is written there"
            ),
            Self::Name(name) => text!(
                &name.repr(),
                " holds a '/', so no custody marker is written under it"
            ),
            Self::Depth(member) => text!(
                &member.repr(),
                " nests ",
                &Text::from(json::MAX_DEPTH.to_string()),
                " levels or more, so no custody marker is written"
            ),
        }
    }
}

impl std::error::Error for MarkerError {}

/// Writes `record` to `<directory>/<name>.json` with a member `boot` that holds the identity read from
/// `boot`; a member `boot` of `record` replaces the identity. The line is
/// `json.dumps(..., sort_keys=True)` followed by a line feed. Before opening the marker, the function
/// creates the directory and any missing parents. The function uses [`pure`] to resolve `directory`,
/// which gives `.` for an empty one, so an empty `directory` writes in the working directory, where
/// [`held_custody`](super::held_custody) reads an empty `directory` as no directory; a caller that
/// means the working directory passes `.`, which both read as that directory.
///
/// # Errors
///
/// The function returns [`MarkerError::Boot`] if the boot identity is unreadable, then
/// [`MarkerError::Name`] for a `name` that holds `/` and [`MarkerError::Depth`] for a member that
/// [`too_deep`] refuses, each before any directory is made. The open of the marker gives
/// [`MarkerError::Irregular`] where it fails with `EISDIR`, `ELOOP` or `ENXIO` or the opened entry is
/// no regular file, and [`MarkerError::System`] for every other failure, `EACCES` at an entry of any
/// type among them; directory creation, truncation, the write and the close yield
/// [`MarkerError::System`].
pub fn write_custody_marker(
    directory: &Path,
    name: &str,
    record: &Object,
    boot: &Path,
) -> Result<(), MarkerError> {
    written(directory, name, record, boot, false)
}

/// [`write_custody_marker`] for a marker that its writer makes: the open creates the file and
/// fails where an entry of any kind stands at the name, so the writer never cuts a file that
/// another start of this boot left there.
///
/// # Errors
///
/// Those of [`write_custody_marker`], and [`MarkerError::System`] with the error `EEXIST` of
/// the open where an entry stands at the marker's name.
pub fn create_custody_marker(
    directory: &Path,
    name: &str,
    record: &Object,
    boot: &Path,
) -> Result<(), MarkerError> {
    written(directory, name, record, boot, true)
}

fn written(
    directory: &Path,
    name: &str,
    record: &Object,
    boot: &Path,
    new: bool,
) -> Result<(), MarkerError> {
    let identity = admitted(
        name,
        record.iter().map(|(member, value)| (member, value)),
        boot,
    )?;
    let directory = pure(directory);
    fs::create_dir_all(&directory)
        .map_err(|error| MarkerError::System(SystemError::of(&error, &[&directory])))?;
    let mut marker = Object::new();
    marker.insert("boot", Value::String(identity));
    for (key, value) in record.iter() {
        marker.insert(key.clone(), value.clone());
    }
    let mut line = json::line_sorted(&Value::Object(marker));
    line.push('\n');
    let path = marker_path(&directory, name);
    let mut options = OpenOptions::new();
    options.write(true).mode(0o666);
    if new {
        options.create_new(true);
    } else {
        options.create(true);
    }
    let mut file = opened(&path, &mut options)?;
    let system = |error: io::Error| MarkerError::System(SystemError::of(&error, &[]));
    let written = file
        .set_len(0)
        .and_then(|()| file.write_all(line.as_bytes()))
        .map_err(system);
    let closed = close(file).map_err(system);
    written.and(closed)
}

/// Writes `supervisor-<supervisor>.json` under `directory` for the role `label`, `<profile>/<role>`,
/// with `pgid` null, `supervisor`, `episode`, `profile`, `role` and `custody`, then attempts to remove
/// the sentinel `starting-<supervisor>.json`. Where the sentinel reads as a JSON object whose `case` is a
/// text, the marker holds that `case` and its custody gains `; <case> was starting`; a sentinel
/// longer than [`SENTINEL_BYTES`] reads as none. The lane leaves the sentinel standing from ahead
/// of a case's start until the end of the case's ending step lifts it, so the case that the
/// sentinel names was starting, running or ending when its supervisor ended. `boot` is the path
/// of the boot identity.
///
/// The function returns the line `- <label>: the custody marker could not be written under
/// <directory>: <error>` on write failure and leaves the sentinel in place. `None` indicates that the
/// write succeeded. The function then attempts to remove the sentinel and returns `None` even if
/// removal fails. So the sentinel's hold of the host passes to the marker only behind a write of the
/// marker that passed, and a write that failed leaves the sentinel to hold.
#[must_use = "the line is the one report of a failed write"]
pub fn mark_dead_supervisor(
    directory: &Path,
    label: &Text,
    supervisor: u32,
    episode: &Text,
    custody: &Text,
    boot: &Path,
) -> Option<Text> {
    let (profile, role) = label.partition(b'/');
    let sentinel = marker_path(directory, &format!("starting-{supervisor}"));
    let mut record = Object::new();
    record.insert("pgid", Value::Null);
    record.insert(
        "supervisor",
        Value::Integer(Integer::from(u64::from(supervisor))),
    );
    record.insert("episode", Value::String(episode.clone()));
    record.insert("profile", Value::String(profile));
    record.insert("role", Value::String(role));
    match sentinel_case(&sentinel) {
        Some(case) => {
            record.insert(
                "custody",
                Value::String(text!(custody, "; ", &case, " was starting")),
            );
            record.insert("case", Value::String(case));
        }
        None => record.insert("custody", Value::String(custody.clone())),
    }
    let name = format!("supervisor-{supervisor}");
    if let Err(error) = write_custody_marker(directory, &name, &record, boot) {
        return Some(text!(
            "- ",
            label,
            ": the custody marker could not be written under ",
            directory,
            ": ",
            &error.sentence()
        ));
    }
    let _ = fs::remove_file(&sentinel);
    None
}

/// Removes `<directory>/<pgid>.json`; a removal that fails leaves the entry as it stands. An empty
/// `directory` names the working directory, as for [`write_custody_marker`].
pub fn unmark_custody(directory: &Path, pgid: u32) {
    let _ = fs::remove_file(marker_path(directory, &pgid.to_string()));
}

/// Removes `<directory>/<pgid>.json` where its record is the one that this process's lane
/// wrote for the case: its `supervisor` is this process and its `episode` and `case` are the
/// given ones. A file at the name that reads as another record, as that of an earlier group
/// of the same number, or that does not read, stays. A removal that fails leaves the entry as
/// it stands.
pub fn unmark_own_custody(directory: &Path, pgid: u32, episode: &Text, case: &Text) {
    let path = marker_path(directory, &pgid.to_string());
    let Some(Value::Object(record)) = record_of(&path) else {
        return;
    };
    let own = Value::Integer(Integer::from(u64::from(std::process::id())));
    let named = |member: &str, value: &Text| matches!(record.get(member), Some(Value::String(text)) if text == value);
    if record.get("supervisor") == Some(&own) && named("episode", episode) && named("case", case) {
        let _ = fs::remove_file(path);
    }
}

/// Removes `<directory>/<sentinel>.json` and returns whether the removal left no entry at that
/// name: true where it removed the entry and where the name held none. A removal that fails for
/// another cause leaves the entry as it stands and returns false. A `sentinel` that holds `/`
/// removes nothing and returns true: [`write_custody_marker`] writes no marker under such a
/// name. An empty `directory` names the working directory, as for [`write_custody_marker`].
pub fn unmark_sentinel(directory: &Path, sentinel: &str) -> bool {
    if sentinel.contains('/') {
        return true;
    }
    match fs::remove_file(marker_path(directory, sentinel)) {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

fn marker_path(directory: &Path, stem: &str) -> PathBuf {
    pure(&directory.join(format!("{stem}.json")))
}

/// `admitted` returns the boot identity read from `boot` where the marker `name` with `members`
/// passes the refusals of [`write_custody_marker`], tried in its order: the boot identity, a `name`
/// that holds `/`, and a member that [`too_deep`] refuses.
///
/// # Errors
///
/// [`MarkerError::Boot`], [`MarkerError::Name`] or [`MarkerError::Depth`], the first that applies.
pub(super) fn admitted<'a>(
    name: &str,
    members: impl IntoIterator<Item = (&'a Text, &'a Value)>,
    boot: &Path,
) -> Result<Text, MarkerError> {
    let Some(identity) = boot_id(boot) else {
        return Err(MarkerError::Boot(Text::from_os(boot.as_os_str())));
    };
    if name.contains('/') {
        return Err(MarkerError::Name(Text::from(name)));
    }
    if let Some((member, _)) = members.into_iter().find(|(_, value)| too_deep(value)) {
        return Err(MarkerError::Depth(member.clone()));
    }
    Ok(identity)
}

/// Whether `value` nests [`json::MAX_DEPTH`] levels or more: under the level of the marker's own
/// object, such a member nests the marker past the levels that [`json::parse`] reads.
pub(super) fn too_deep(value: &Value) -> bool {
    nesting(value) >= json::MAX_DEPTH
}

/// The most bytes of a supervisor's sentinel that the sweep accepts; its read takes one byte more
/// to decide. The bound is the sentinel's own and stands below the marker's,
/// [`MARKER_BYTES`](super::custody::MARKER_BYTES): [`mark_dead_supervisor`] writes the sentinel's
/// `case` into the supervisor's marker twice, inside `custody` and as `case`, and the marker's line
/// writes each byte outside the printable ASCII as an escape, six bytes for a DEL byte. The two
/// copies of a `case` that fills this bound so take at most twelve times the bound, 384 KiB, of
/// the marker's 1 MiB. The bound limits the sentinel's share of a marker and no other part of it:
/// the custody sentence, the episode and the label that the sweep's caller hands in have no bound.
/// With those of the lane, some hundreds of bytes, the census reads the sweep's marker by its
/// profile and role whatever a case wrote at its supervisor's sentinel. A sentinel that the lane
/// writes holds the names of one case, some hundreds of bytes.
const SENTINEL_BYTES: usize = 32 << 10;

/// The text `case` of the sentinel at `path`, or none where the sentinel cannot be read, is no regular
/// file, is longer than [`SENTINEL_BYTES`], is no UTF-8 or no JSON, is no object, or holds a `case` of
/// another type. The read stops one byte past the bound on the sentinel's own descriptor: a case
/// that runs as the lane's user can write a file of any length at the name of its supervisor's
/// sentinel, and the sweep reads it while it holds the host's reservation.
fn sentinel_case(path: &Path) -> Option<Text> {
    let Value::Object(record) = record_of(path)? else {
        return None;
    };
    match record.get("case") {
        Some(Value::String(case)) => Some(case.clone()),
        _ => None,
    }
}

/// The JSON value of the file at `path`, or none where the file cannot be read, is no regular
/// file, is longer than [`SENTINEL_BYTES`], is no UTF-8 or no JSON. The read stops one byte
/// past the bound on the file's own descriptor.
fn record_of(path: &Path) -> Option<Value> {
    let file = opened(path, OpenOptions::new().read(true)).ok()?;
    let past = u64::try_from(SENTINEL_BYTES)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut bytes = Vec::new();
    let read = (&file).take(past).read_to_end(&mut bytes);
    let closed = close(file);
    read.and(closed).ok()?;
    if bytes.len() > SENTINEL_BYTES {
        return None;
    }
    json::parse(&String::from_utf8(bytes).ok()?).ok()
}

/// Opens `path` with `options`, `O_NOFOLLOW`, `O_NONBLOCK` and `O_NOCTTY`. `O_NOFOLLOW` turns a link
/// at the name into `ELOOP`, and `O_NONBLOCK` turns a FIFO with no reader into `ENXIO` for a write, so
/// the open returns at once; `EISDIR`, `ELOOP` and `ENXIO`, and a descriptor whose status is no
/// regular file, give [`MarkerError::Irregular`]. `O_NOCTTY` keeps a terminal at the name from
/// becoming the caller's controlling terminal. A file lease that another process holds fails the open
/// with `EWOULDBLOCK`: a read or write lease for a write, a write lease for a read.
fn opened(path: &Path, options: &mut OpenOptions) -> Result<File, MarkerError> {
    let irregular = || MarkerError::Irregular(Text::from_os(path.as_os_str()));
    let file = match options
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    {
        Ok(file) => file,
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::EISDIR | libc::ELOOP | libc::ENXIO)
            ) =>
        {
            return Err(irregular());
        }
        Err(error) => return Err(MarkerError::System(SystemError::of(&error, &[path]))),
    };
    let status = file
        .metadata()
        .map_err(|error| MarkerError::System(SystemError::of(&error, &[])))?;
    if status.is_file() {
        Ok(file)
    } else {
        Err(irregular())
    }
}

#[cfg(test)]
#[path = "marker_tests.rs"]
pub(super) mod tests;
