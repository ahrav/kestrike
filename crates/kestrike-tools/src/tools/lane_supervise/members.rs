//! `live` scans a procfs for the running members of a process group.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::process::own_view;

/// `FIELDS` is the count of fields behind the command name of a `/proc/<pid>/stat` record, from
/// the state to the exit code: Linux 3.5 and later write 52 fields, the process ID and the
/// command name first.
const FIELDS: usize = 50;

/// `member` returns whether `stat`, the `/proc/<pid>/stat` record of a process other than the
/// leader, names `group` as its process group while the process runs: a state other than `Z`, or
/// `Z` with more than one thread. The command name ends at the last `)`. `member` returns `None`
/// unless the record ends in a line feed and holds exactly [`FIELDS`] fields behind the command
/// name, each of a byte or more, so a record that a read cut short gives no answer.
fn member(stat: &[u8], group: u32) -> Option<bool> {
    let close = stat.iter().rposition(|&byte| byte == b')')?;
    let rest = stat[close + 1..].strip_prefix(b" ")?.strip_suffix(b"\n")?;
    let fields: Vec<&[u8]> = rest.split(|&byte| byte == b' ').collect();
    if fields.len() != FIELDS || fields.iter().any(|field| field.is_empty()) {
        return None;
    }
    let number = |at: usize| {
        std::str::from_utf8(fields.get(at)?)
            .ok()?
            .parse::<i64>()
            .ok()
    };
    let state = match fields.first()? {
        [state] => *state,
        _ => return None,
    };
    let (named, threads) = (number(2)?, number(17)?);
    Some(named == i64::from(group) && (state != b'Z' || threads > 1))
}

/// `getpgid` reads 0 as the calling process, so `grouped` refuses 0 with `EINVAL`, as it refuses
/// an ID that `pid_t` cannot hold. A failed call returns its OS error, which is `ESRCH` where no
/// process holds the ID.
fn grouped(pid: u32) -> io::Result<u32> {
    let id = libc::pid_t::try_from(pid)
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let group = unsafe { libc::getpgid(id) };
    u32::try_from(group).map_err(|_| io::Error::last_os_error())
}

/// `record` checks the file type and reads the `stat` bytes through the same descriptor. With
/// `O_NONBLOCK`, the open of a FIFO returns while the FIFO has no writer. With `O_NOCTTY`,
/// opening a terminal preserves the process's controlling terminal.
///
/// # Errors
///
/// `record` propagates open, metadata and read errors. It returns `InvalidData` when the
/// descriptor refers to a nonregular file.
fn record(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    if !file.metadata()?.is_file() {
        let text = "the record is no regular file";
        return Err(io::Error::new(io::ErrorKind::InvalidData, text));
    }
    let mut stat = Vec::new();
    file.read_to_end(&mut stat)?;
    Ok(stat)
}

/// `live` returns whether a process other than `leader` runs in the process group `leader` leads,
/// by one pass over the numeric entries of `root`, where the `NStgid` line of `<root>/self/status`
/// holds only `own`. `live` reads `<root>/<pid>/stat` through [`record`] when `getpgid` names
/// `leader`'s group for a nonleader PID, and skips the PID when `getpgid` reports `ESRCH` or names
/// another group. When the `stat` read fails with `ENOENT` or `ESRCH`, `live` calls `getpgid` again
/// and skips the PID only on `ESRCH` or another group.
///
/// # Errors
///
/// `live` returns an error if `own_view(root, own)` fails, listing `root` fails, `getpgid` fails
/// other than with `ESRCH`, a `stat` file is missing while `getpgid` still names `leader`'s
/// group, or a `stat` file does not parse. `live` propagates every [`record`] error except
/// `ENOENT` and `ESRCH`.
pub(crate) fn live(root: &Path, own: u32, leader: u32) -> io::Result<bool> {
    pass(root, own, leader, &grouped)
}

fn pass(
    root: &Path,
    own: u32,
    leader: u32,
    group: &dyn Fn(u32) -> io::Result<u32>,
) -> io::Result<bool> {
    let joined = |pid: u32| match group(pid) {
        Ok(named) => Ok(named == leader),
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(false),
        Err(error) => {
            let text = format!("the process group of {pid}: {error}");
            Err(io::Error::new(error.kind(), text))
        }
    };
    own_view(root, own)?;
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let Some(pid) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        if pid == leader || !joined(pid)? {
            continue;
        }
        let path = root.join(&name).join("stat");
        let stat = match record(&path) {
            Ok(stat) => stat,
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => {
                if joined(pid)? {
                    let text = format!(
                        "{}: {error}, and the kernel names {pid} in the group of {leader}",
                        path.display()
                    );
                    return Err(io::Error::new(error.kind(), text));
                }
                continue;
            }
            Err(error) => {
                let text = format!("{}: {error}", path.display());
                return Err(io::Error::new(error.kind(), text));
            }
        };
        match member(&stat, leader) {
            Some(true) => return Ok(true),
            Some(false) => {}
            None => {
                let text = format!("{} holds no state, group or thread count", path.display());
                return Err(io::Error::new(io::ErrorKind::InvalidData, text));
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "members_tests.rs"]
mod tests;
