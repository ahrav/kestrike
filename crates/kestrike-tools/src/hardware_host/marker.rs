//! The writer updates `<directory>/<name>.json` in place. It opens the path for writing with
//! `O_NOFOLLOW` and `O_NONBLOCK`, creating the file with mode `0666` masked by the umask if needed,
//! and checks that the descriptor refers to a regular file before truncating, writing and closing the
//! file. A write that fails after truncation leaves the file short, and
//! [`held_custody`](super::held_custody) reads such a file as unreadable, which holds the host.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::custody::{boot_id, pure};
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
    /// `write_custody_marker` returns `System` when directory creation fails or when the marker file
    /// fails to open, report its status, truncate, write or close.
    System(SystemError),
    /// The entry at this path is a link, a directory, a FIFO, a socket or a device.
    Irregular(Text),
}

impl fmt::Display for MarkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boot(path) => write!(
                f,
                "the boot identity at {path} is unreadable, so no custody marker can be written"
            ),
            Self::System(error) => write!(f, "{error}"),
            Self::Irregular(path) => write!(
                f,
                "{path} is no regular file, so no custody marker is written there"
            ),
        }
    }
}

impl std::error::Error for MarkerError {}

/// Writes `record` to `<directory>/<name>.json` with a member `boot` that holds the identity read from
/// `boot`; a member `boot` of `record` replaces the identity. The line is
/// `json.dumps(..., sort_keys=True)` followed by a line feed. Before opening the marker, the function
/// creates the directory and any missing parents.
///
/// # Errors
///
/// The function returns [`MarkerError::Boot`] if the boot identity is unreadable and
/// [`MarkerError::Irregular`] for a link, directory, FIFO, socket or device at the marker path.
/// Directory creation and marker I/O failures yield [`MarkerError::System`].
pub fn write_custody_marker(
    directory: &Path,
    name: &str,
    record: &Object,
    boot: &Path,
) -> Result<(), MarkerError> {
    let Some(identity) = boot_id(boot) else {
        return Err(MarkerError::Boot(Text::from_os(boot.as_os_str())));
    };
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
    let path = directory.join(format!("{name}.json"));
    let mut file = opened(
        &path,
        OpenOptions::new().write(true).create(true).mode(0o666),
    )?;
    let system = |error: io::Error| MarkerError::System(SystemError::of(&error, &[]));
    let written = file
        .set_len(0)
        .and_then(|()| file.write_all(line.as_bytes()))
        .map_err(system);
    let closed = close(file).map_err(system);
    written.and(closed)
}

/// Writes `supervisor-<supervisor>.json` under `directory` for the role `label`, `<profile>/<role>`,
/// with `pgid` null, `supervisor`, `episode`, `profile`, `role` and `custody`, then removes the
/// sentinel `starting-<supervisor>.json`. Where the sentinel reads as a JSON object whose `case` is a
/// text, the marker holds that `case` and its custody gains `; <case> was starting`. `boot` is the path
/// of the boot identity.
///
/// The function returns the line `- <label>: the custody marker could not be written under
/// <directory>: <error>` where the write fails, and leaves the sentinel in place then.
pub fn mark_dead_supervisor(
    directory: &Path,
    label: &Text,
    supervisor: u32,
    episode: &Text,
    custody: &Text,
    boot: &Path,
) -> Option<Text> {
    let (profile, role) = label.partition(b'/');
    let sentinel = pure(directory).join(format!("starting-{supervisor}.json"));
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
            &error.to_string()
        ));
    }
    let _ = fs::remove_file(&sentinel);
    None
}

/// Removes `<directory>/<pgid>.json`; a removal that fails leaves the entry as it stands.
pub fn unmark_custody(directory: &Path, pgid: u32) {
    let _ = fs::remove_file(pure(directory).join(format!("{pgid}.json")));
}

/// Removes `<directory>/<sentinel>.json`; a removal that fails leaves the entry as it stands.
pub fn unmark_sentinel(directory: &Path, sentinel: &str) {
    let _ = fs::remove_file(pure(directory).join(format!("{sentinel}.json")));
}

/// The text `case` of the sentinel at `path`, or none where the sentinel cannot be read, is no regular
/// file, is no UTF-8 or no JSON, is no object, or holds a `case` of another type.
fn sentinel_case(path: &Path) -> Option<Text> {
    let mut file = opened(path, OpenOptions::new().read(true)).ok()?;
    let mut bytes = Vec::new();
    let read = file.read_to_end(&mut bytes);
    close(file).ok()?;
    read.ok()?;
    let Value::Object(record) = json::parse(&String::from_utf8(bytes).ok()?).ok()? else {
        return None;
    };
    match record.get("case") {
        Some(Value::String(case)) => Some(case.clone()),
        _ => None,
    }
}

/// Opens `path` with `options`, `O_NOFOLLOW` and `O_NONBLOCK`. `O_NOFOLLOW` turns a link at the name
/// into `ELOOP`, and `O_NONBLOCK` turns a FIFO with no reader into `ENXIO` for a write, so the open
/// returns at once; `EISDIR`, `ELOOP` and `ENXIO`, and a descriptor whose status is no regular file,
/// give [`MarkerError::Irregular`].
fn opened(path: &Path, options: &mut OpenOptions) -> Result<File, MarkerError> {
    let irregular = || MarkerError::Irregular(Text::from_os(path.as_os_str()));
    let file = match options
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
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
        let _ = close(file);
        Err(irregular())
    }
}

#[cfg(test)]
#[path = "marker_tests.rs"]
pub(super) mod tests;
