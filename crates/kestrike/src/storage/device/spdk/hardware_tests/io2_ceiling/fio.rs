//! fio's program: the form of its path, its digest, and its place apart from the names that the cell's run and the kind's measure case write in the state directory. Its refusals stand ahead of a start of `fio-run`, whose own refusal reads as a writer that may still run.

use std::ffi::OsString;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::super::cell::inputs::Reader;
use super::super::cell::measure::{collides, inside, regular};
use super::super::cell::tools::{Clock, Hashed, sha256_within};
use super::cell_form;
use super::reserved::reserved;

/// The most bytes of fio's program that a read hashes. A longer file is refused from its length, with no byte read.
const FIO_BYTES: u64 = 1 << 28;

/// The digest of the regular file with an execute bit at `path`, whose type is read ahead of its open for data, and which is read through one descriptor to at most the file's length at its opening, with `timely` asked ahead of each block. [`Hashed::Longer`] is a file that gave a byte past that length, which enters no digest, and [`Hashed::Late`] a read that `timely` ended. `None` for another entry, for a file that [`cell_form::supplied`] does not take of its owner and mode, for a file above [`FIO_BYTES`] and for one that cannot be read.
pub(super) fn executable_sha256(path: &Path, timely: &mut dyn FnMut() -> bool) -> Option<Hashed> {
    // An open for data runs a device's driver, so the entry's type is read on a pin that opens nothing for data, and the pinned entry is the one that is opened.
    let mut options = std::fs::OpenOptions::new();
    let pin = options.read(true).custom_flags(libc::O_PATH).open(path);
    let pin = pin.ok()?;
    if !pin.metadata().ok()?.is_file() {
        return None;
    }
    let path = Path::new("/proc/thread-self/fd").join(pin.as_raw_fd().to_string());
    // The open waits on no lease of the file.
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path);
    let file = opened.ok()?;
    let meta = file.metadata().ok()?;
    // SAFETY: `geteuid` has no precondition.
    let caller = unsafe { libc::geteuid() };
    let supplied = cell_form::supplied(meta.uid(), meta.mode(), caller);
    if !meta.is_file() || meta.mode() & 0o111 == 0 || !supplied || meta.len() > FIO_BYTES {
        return None;
    }
    sha256_within(&file, meta.len(), timely).ok()
}

/// fio's program as the variable names it, with its digest: the path in the form [`fio_named`] takes, clear of the state directory `state` by [`fio_placed`], and the file read under the clock and its limit. A read that the limit ends is refused by the limit's variable.
pub(super) fn fio_of(
    var: &dyn Fn(&str) -> Option<OsString>,
    state: &Path,
    (clock, limit_us): Clock<'_>,
) -> Result<(PathBuf, String), String> {
    let path = fio_named(var)?;
    fio_placed(state, &path)?;
    let refused = |rule: &str| cell_form::refused("FIO", &path.display().to_string(), rule);
    match executable_sha256(&path, &mut || inside(clock(), limit_us)) {
        Some(Hashed::Whole(sha256)) => Ok((path, sha256)),
        Some(Hashed::Late) => {
            Err("KESTRIKE_CELL_LIMIT_S: the limit passed in the read of fio's program".to_owned())
        }
        Some(Hashed::Longer) => Err(refused("a file that keeps its length under the read")),
        None => Err(refused(&format!(
            "a regular file with an execute bit of at most {FIO_BYTES} bytes that root or the command's user owns, that neither its group nor others can write and that the command reads"
        ))),
    }
}

/// Holds `path` clear of each name that the cell's run or the kind's measure case writes in the state directory `state`. A path that the check cannot walk is refused as one that is not clear, and a state directory that does not resolve is refused by its own variable.
pub(super) fn fio_placed(state: &Path, path: &Path) -> Result<(), String> {
    let unresolved = |error: std::io::Error| cell_form::misplaced(state, error.kind());
    let named = std::fs::canonicalize(state).map_err(unresolved)?;
    let refused = |rule: &str| Err(cell_form::refused("FIO", &path.display().to_string(), rule));
    match collides(&named, path) {
        Ok(true) => {
            refused("a path at or below no name the cell's run writes in the state directory")
        }
        Err(error) => refused(&format!(
            "a path the check walks against the names the cell's run writes in the state directory: the walk gave {:?}",
            error.kind()
        )),
        Ok(false) if reserved(state, path) => refused(
            "a path at or below neither name of the measure case's capture samples in the state directory",
        ),
        Ok(false) => Ok(()),
    }
}

const MOUNTS: &str = "/proc/self/mountinfo";

/// The device number of each mount of type `proc` in `list`, the text of a mount list. A row in another form gives none, so a device that is absent here is not shown to be outside procfs.
fn procfs_devices(list: &[u8]) -> Vec<u64> {
    let device = |row: &str| {
        let (ahead, behind) = row.split_once(" - ")?;
        let (major, minor) = ahead.split(' ').nth(2)?.split_once(':')?;
        let (major, minor) = (major.parse().ok()?, minor.parse().ok()?);
        (behind.split(' ').next() == Some("proc")).then(|| libc::makedev(major, minor))
    };
    let list = String::from_utf8_lossy(list);
    list.lines().filter_map(device).collect()
}

/// Whether the resolution of the absolute `path` meets an entry on a device of `procfs`, at a level of the path or of a link's target. `false` is no proof that the path is clear of procfs: a failed lookup, a failed read of a link and the 41st link end the walk with it, and a level on a device that `procfs` does not name is passed over. `fio-run` walks the path again ahead of its start of fio.
fn through_procfs(path: &Path, procfs: &[u64]) -> bool {
    let parts = |path: &Path| -> Vec<OsString> {
        let parts = path.components().rev();
        parts.map(|part| part.as_os_str().to_owned()).collect()
    };
    let (mut pending, mut at) = (parts(path), PathBuf::from("/"));
    let (mut directory, mut links) = (true, 0);
    while let Some(part) = pending.pop() {
        match part.to_str() {
            Some("/") => at = PathBuf::from("/"),
            Some(".") => {}
            Some("..") if !directory || std::fs::symlink_metadata(at.join(".")).is_err() => {
                return false;
            }
            Some("..") => drop(at.pop()),
            _ => at.push(&part),
        }
        let Ok(entry) = std::fs::symlink_metadata(&at) else {
            return false;
        };
        if procfs.contains(&entry.dev()) {
            return true;
        }
        directory = entry.is_dir();
        if entry.file_type().is_symlink() {
            links += 1;
            let Ok(target) = std::fs::read_link(&at) else {
                return false;
            };
            if links > 40 {
                return false;
            }
            at.pop();
            directory = true;
            pending.extend(parts(&target));
        }
    }
    false
}

/// fio's path in the form `fio-run` takes, held against a fresh read of the process's mount list. `fio-run` makes a walk of its own and can still refuse it.
pub(super) fn fio_named(var: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
    fio_named_by(var, Path::new(MOUNTS))
}

/// [`fio_named`] over the mount list at `list`, through the cell's bounded read of a regular file.
fn fio_named_by(var: &dyn Fn(&str) -> Option<OsString>, list: &Path) -> Result<PathBuf, String> {
    fio_listed(var, regular(list))
}

/// [`fio_named`] over the read `list` of a mount list: an absolute path in UTF-8 with no `=`, which `/usr/bin/env` reads as an assignment, that [`through_procfs`] finds on no mount of type `proc` in the list. A list that was not read refuses the path, and a path that the walk could not classify passes.
fn fio_listed(
    var: &dyn Fn(&str) -> Option<OsString>,
    list: std::io::Result<Vec<u8>>,
) -> Result<PathBuf, String> {
    let path = Reader(var).path("FIO")?;
    let refused = |rule: &str| cell_form::refused("FIO", &path.display().to_string(), rule);
    let unlisted = |error: std::io::Error| {
        let kind = error.kind();
        refused(&format!(
            "a path held against the process's mount list {MOUNTS}: the read gave {kind:?}"
        ))
    };
    let procfs = list.map_err(unlisted)?;
    if path.as_os_str().as_encoded_bytes().contains(&b'=') {
        return Err(refused(
            "a path with no =, which /usr/bin/env reads as an assignment",
        ));
    }
    match through_procfs(&path, &procfs_devices(&procfs)) {
        true => Err(refused("a path that leads through no procfs mount")),
        false => Ok(path),
    }
}
