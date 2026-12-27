//! fio's program: the form of its path, its digest, and its place apart from the state directory's reserved entries. Each refusal names `KESTRIKE_CELL_FIO`, and stands ahead of a start of `fio-run`, whose own refusal reads as a writer that may still run.

use std::ffi::OsString;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::super::cell::inputs::{Inputs, Reader};
use super::super::cell::measure::{collides, inside, regular};
use super::super::cell::tools::{Clock, Hashed, sha256_within};
use super::cell_form::{misplaced, refused};
use super::reserved::{aliased_input, locked_input, reserved};

/// The most bytes of fio's program that a read hashes. A longer file is refused from its length, with no byte read.
const FIO_BYTES: u64 = 1 << 28;

/// The digest of the regular file with an execute bit at `path`, read through one descriptor to at most the file's length at its opening, with `timely` asked ahead of each block. `None` for another entry, for a file above [`FIO_BYTES`] and for one that cannot be read.
fn executable_sha256(path: &Path, timely: &mut dyn FnMut() -> bool) -> Option<Hashed> {
    // A FIFO at the name does not hold the open.
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path);
    let file = opened.ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 || meta.len() > FIO_BYTES {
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
    let refused = |rule: &str| refused("FIO", &path.display().to_string(), rule);
    match executable_sha256(&path, &mut || inside(clock(), limit_us)) {
        Some(Hashed::Whole(sha256)) => Ok((path, sha256)),
        Some(Hashed::Late) => {
            Err("KESTRIKE_CELL_LIMIT_S: the limit passed in the read of fio's program".to_owned())
        }
        Some(Hashed::Longer) => Err(refused("a file that keeps its length under the read")),
        None => Err(refused(&format!(
            "a regular file with an execute bit of at most {FIO_BYTES} bytes that the command reads"
        ))),
    }
}

/// Holds `path` clear of each name that the cell's run or the kind's measure case writes in the state directory `state`. A path that the check cannot walk is refused as one that is not clear, and a state directory that does not resolve is refused by its own variable.
pub(super) fn fio_placed(state: &Path, path: &Path) -> Result<(), String> {
    let unresolved = |error: std::io::Error| misplaced(state, error.kind());
    let named = std::fs::canonicalize(state).map_err(unresolved)?;
    let refused = |rule: &str| Err(refused("FIO", &path.display().to_string(), rule));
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

/// Refuses the first of the shared inputs, and then `fio`, whose path leads to or through a reserved entry of the state directory `held` or an entry of the cell's device directory, by device and inode.
pub(super) fn aliased(
    var: &dyn Fn(&str) -> Option<OsString>,
    inputs: &Inputs,
    held: &Path,
    fio: &Path,
) -> Result<(), String> {
    let rule = "a path that the check reads to an entry apart from each entry the run reserves in the state directory and in the device directory";
    compared(inputs, fio, rule, |inputs| aliased_input(var, inputs, held))
}

/// Refuses the first of the shared inputs, and then `fio`, whose path leads to or through the owner lock's file in `held`, by device and inode.
pub(super) fn unlocked(
    var: &dyn Fn(&str) -> Option<OsString>,
    inputs: &Inputs,
    held: &Path,
    fio: &Path,
) -> Result<(), String> {
    let rule = "a path that the check reads to an entry other than the owner lock's file in the state directory";
    compared(inputs, fio, rule, |inputs| locked_input(var, inputs, held))
}

/// The refusal of the first input that `taken` names, of `inputs` and then of `fio`. `taken` reads fio's program in the workload's place, so a refusal of that place is stated under fio's variable with `rule`.
fn compared(
    inputs: &Inputs,
    fio: &Path,
    rule: &str,
    taken: impl Fn(&Inputs) -> Option<&'static str>,
) -> Result<(), String> {
    if let Some(name) = taken(inputs) {
        return Err(name.to_owned());
    }
    let placed = Inputs {
        workload: fio.to_owned(),
        ..inputs.clone()
    };
    match taken(&placed) {
        None => Ok(()),
        Some("KESTRIKE_CELL_WORKLOAD") => Err(refused("FIO", &fio.display().to_string(), rule)),
        Some(name) => Err(name.to_owned()),
    }
}

const MOUNTS: &str = "/proc/self/mountinfo";

/// The device number of each mount of type `proc` in `list`, the text of a mount list. A row in another form gives none.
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

/// Whether the resolution of the absolute `path` meets an entry on a device of `procfs`, at a level of the path or of a link's target. A walk that a lookup or the 41st link ends has met none: the open of such a path fails as well.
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

/// fio's path in the form `fio-run` takes, held against a fresh read of the process's mount list.
pub(super) fn fio_named(var: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
    fio_named_by(var, Path::new(MOUNTS))
}

/// [`fio_named`] over the mount list at `list`, through the cell's bounded read of a regular file.
fn fio_named_by(var: &dyn Fn(&str) -> Option<OsString>, list: &Path) -> Result<PathBuf, String> {
    fio_listed(var, regular(list))
}

/// [`fio_named`] over the read `list` of a mount list: an absolute path in UTF-8 with no `=`, which `/usr/bin/env` reads as an assignment, that leads through no mount of type `proc`. A list that was not read refuses the path.
fn fio_listed(
    var: &dyn Fn(&str) -> Option<OsString>,
    list: std::io::Result<Vec<u8>>,
) -> Result<PathBuf, String> {
    let path = Reader(var).path("FIO")?;
    let refused = |rule: &str| refused("FIO", &path.display().to_string(), rule);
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
