//! The shared inputs held apart from the entries a run reserves in its state directory and in the cell's device directory.
//!
//! - NO-INPUT-RESERVED: at the check, no input that these checks pass leads to or through a name that the cell reserves in the state directory or the kind's measure case publishes its capture samples under, by the spelling of its path, or through an entry of [`reserved_numbers`] or of [`acquired_numbers`], by the device and inode of each level it leads through. The second are compared ahead of the owner lock's acquisition, which can remove or move such an entry. An entry that takes one of their names between the comparison and the acquisition is not compared. A level that cannot be read, otherwise than as a missing entry, is held as taken. A reserved name whose entry neither set reads is held by its spelling alone, so a hard link of it passes: among them are the tools' outputs `cell-tape` and `cell-measures` and, in this tree's cell alone, the aside names of the record and the samples. The names that a characterization's own `fio-run` writes, its job, its output and its receipt with the receipt's `.part` form, are held by no check here.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::super::cell::binding;
use super::super::cell::exercise::OWNER_LOCK;
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::collides;
use super::super::cell::record::{self, SAMPLES};
use super::super::cell::state;
use super::super::cell::units::digest_formed;
use super::cell_form::refused;

/// The name the kind's measure case publishes its capture samples under. That case's next run removes the entry as an earlier run's output.
const CAPTURE_SAMPLES: &str = "cell-samples-capture";

/// Whether `error` reads a missing entry: nothing at the name, or a level above it that is no directory.
fn missing(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

/// `path` with its longest leading part that resolves in its resolved form, links followed, and the rest of the path below it. That part can be the whole path, and it can lead to a file. `None` where a level cannot be resolved for another reason than a missing entry.
fn resolved(path: &Path) -> Option<PathBuf> {
    for above in path.ancestors() {
        let here = above.as_os_str().is_empty();
        match std::fs::canonicalize(if here { Path::new(".") } else { above }) {
            Ok(real) => return Some(real.join(path.strip_prefix(above).ok()?)),
            Err(error) if missing(&error) => {}
            Err(_) => return None,
        }
    }
    Some(path.to_owned())
}

/// Whether `own` holds for an entry that `path` leads through: each level, with its parent resolved and no link followed at the level, and each level of a link's target, to `links` links nested one in another. A missing level is asked of `own` by its spelling. A path past that count, and a level that cannot be read for another reason than a missing entry, count as held.
fn walked(path: &Path, links: usize, own: &dyn Fn(&Path) -> bool) -> bool {
    let levels: Vec<&Path> = path.ancestors().collect();
    levels.into_iter().rev().any(|level| {
        let (Some(parent), Some(name)) = (level.parent(), level.file_name()) else {
            return false;
        };
        let Some(parent) = resolved(parent) else {
            return true;
        };
        let entry = parent.join(name);
        let target = match std::fs::read_link(&entry) {
            Ok(target) => target,
            Err(error) if error.raw_os_error() == Some(libc::EINVAL) || missing(&error) => {
                return own(&entry);
            }
            Err(_) => return true,
        };
        let through = |fewer| walked(&parent.join(&target), fewer, own);
        own(&entry) || links.checked_sub(1).is_none_or(through)
    })
}

/// Whether `path` stands at or below [`CAPTURE_SAMPLES`] in `state`, or that name with `.tmp` behind it, by its spelling and through its links. A path that [`walked`] counts as held stands there too, and so does each path where `state` or the path does not resolve for another reason than a missing entry. The cell's own check reserves the names its run writes, and this name is none of them.
pub(super) fn reserved(state: &Path, path: &Path) -> bool {
    let Some(state) = resolved(state) else {
        return true;
    };
    let own = |entry: &Path| {
        let first = (entry.strip_prefix(&state).ok()).and_then(|below| below.components().next());
        (first.and_then(|first| first.as_os_str().to_str()))
            .is_some_and(|name| name.strip_suffix(".tmp").unwrap_or(name) == CAPTURE_SAMPLES)
    };
    resolved(path).is_none_or(|path| own(&path)) || walked(path, 40, &own)
}

/// The variable that names the serial of the volume the run's caller admits.
pub(super) const SERIAL_VARIABLE: &str = "KESTRIKE_CELL_ADMITTED_SERIAL";

/// The variables of `var` as the shared input check reads them behind the admission's one read of the serial: [`SERIAL_VARIABLE`] gives that reading, `serial`, its absence included, and every other variable still comes from the caller. So the input check and the comparison with the volume take one serial, also where the caller would answer a second read otherwise.
pub(super) fn serial_reader<'a>(
    var: &'a dyn Fn(&str) -> Option<std::ffi::OsString>,
    serial: Option<&'a str>,
) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'a {
    move |name| match name {
        SERIAL_VARIABLE => serial.map(std::ffi::OsString::from),
        _ => var(name),
    }
}

/// The six input paths with their variables' names. `targets` is the path the variable gives, since the checked inputs name a sealed copy in its place.
fn given<'i>(
    targets: Option<&'i PathBuf>,
    inputs: &'i Inputs,
) -> [(&'static str, Option<&'i PathBuf>); 6] {
    [
        ("KESTRIKE_CELL_WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("KESTRIKE_CELL_WORKLOAD", Some(&inputs.workload)),
        ("KESTRIKE_CELL_TOOLS", Some(&inputs.tools)),
        ("KESTRIKE_CELL_TOP", Some(&inputs.top)),
        ("KESTRIKE_CELL_TARGETS", targets),
        ("KESTRIKE_CELL_SHAPE", inputs.shape.as_ref()),
    ]
}

/// The variable of the first input that [`reserved`] holds of the run's state directory.
pub(super) fn reserved_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
) -> Option<&'static str> {
    let targets = var("KESTRIKE_CELL_TARGETS").map(PathBuf::from);
    let held = |(name, path): &(&'static str, Option<&PathBuf>)| {
        path.is_some_and(|path| reserved(&inputs.state, path))
            .then_some(*name)
    };
    given(targets.as_ref(), inputs).iter().find_map(held)
}

/// The variable of the first input at or below a name the cell's run writes in the state directory, by the cell's own check over the directory that `inputs.state` resolves to: given through the owner lock's descriptor, that is the locked directory, whatever the state path leads to. An input that the check cannot walk counts as taken. The state's variable where the state does not resolve.
pub(super) fn colliding_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
) -> Option<&'static str> {
    let Ok(state) = std::fs::canonicalize(&inputs.state) else {
        return Some("KESTRIKE_CELL_STATE");
    };
    let targets = var("KESTRIKE_CELL_TARGETS").map(PathBuf::from);
    let taken = |(name, path): &(&'static str, Option<&PathBuf>)| {
        path.is_some_and(|path| collides(&state, path).unwrap_or(true))
            .then_some(*name)
    };
    given(targets.as_ref(), inputs).iter().find_map(taken)
}

/// The entries that the cell's release unlinks inside a handoff directory. The cell keeps these names private.
const HANDED: [&str; 3] = ["mappings", "mappings.tmp", "bind.lock"];

/// Device and inode numbers. They are a set since a store can hold thousands of records and each level of each input is compared with them.
type Reserved = std::collections::HashSet<(u64, u64)>;

/// The numbers of the entries that the check by device and inode reserves: in the state directory `held` the names below with their `.tmp` forms, the [`HANDED`] entries of the handoff directory, each entry whose name is UTF-8 and is the soak store's ahead of its first dot, and the records of the store's directories; and every entry of `device`, the cell's device directory. The aside names of the record and the samples are not read. A name with no entry gives no numbers.
///
/// # Errors
///
/// The error of a listing, and that of a lookup or an open that reads other than a missing entry. An entry that is no directory at a name of the store is no error: it has no records. At the device directory's name it is one.
fn reserved_numbers(held: &Path, device: &Path) -> std::io::Result<Reserved> {
    reserved_numbers_by(held, device, &|dir| std::fs::read_dir(dir))
}

/// [`reserved_numbers`] with `listing` as the read of a directory's entries.
fn reserved_numbers_by(
    held: &Path,
    device: &Path,
    listing: &dyn Fn(&Path) -> std::io::Result<std::fs::ReadDir>,
) -> std::io::Result<Reserved> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let numbers = |entry: &std::fs::Metadata| (entry.dev(), entry.ino());
    let mut named = Vec::new();
    let store = crate::soak::STORE_DIR;
    let (kept, removed) = (format!("{store}.kept"), format!("{store}.removed"));
    let (retiring, keeping) = (format!("{store}.retiring"), format!("{store}.keeping"));
    let compared = [
        record::RECORD,
        SAMPLES,
        CAPTURE_SAMPLES,
        record::IDENTITY,
        crate::bind::MAPPINGS_NAME,
        "cell-unstopped",
        state::OWNER,
        state::SCOPE,
        binding::HANDOFF,
        "cell-discard",
        store,
        &kept,
        &removed,
        &retiring,
        &keeping,
    ];
    for name in compared {
        for entry in [held.join(name), held.join(format!("{name}.tmp"))] {
            match std::fs::symlink_metadata(entry) {
                Ok(entry) => named.push(numbers(&entry)),
                Err(error) if error.kind() == NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    let handed = held.join(binding::HANDOFF);
    for name in HANDED {
        match std::fs::symlink_metadata(handed.join(name)) {
            Ok(entry) => named.push(numbers(&entry)),
            Err(error) if matches!(error.kind(), NotFound | NotADirectory) => {}
            Err(error) => return Err(error),
        }
    }
    // An entry can leave its directory between the listing and its read.
    let mut listed = |dir: &Path, reserved: &dyn Fn(&std::ffi::OsStr) -> bool| {
        for entry in listing(dir)? {
            let entry = entry?;
            if !reserved(&entry.file_name()) {
                continue;
            }
            match entry.metadata() {
                Ok(entry) => named.push(numbers(&entry)),
                Err(error) if error.kind() == NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    };
    let stored = |name: &std::ffi::OsStr| {
        let first = name.to_str().and_then(|name| name.split('.').next());
        first == Some(store)
    };
    listed(held, &stored)?;
    // Each directory is listed through one descriptor opened with no link followed, so a link put at its name names no other directory's entries.
    let stores = [store, &kept, &removed].map(|name| (held.join(name), true));
    let mut through = Vec::new();
    for (dir, of_store) in stores.into_iter().chain([(device.to_owned(), false)]) {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(dir);
        let other = |error: &std::io::Error| {
            of_store && matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP))
        };
        match opened {
            Ok(dir) => through.push(dir),
            Err(error) if error.kind() == NotFound || other(&error) => {}
            Err(error) => return Err(error),
        }
    }
    for dir in &through {
        let through = Path::new("/proc/thread-self/fd").join(dir.as_raw_fd().to_string());
        listed(&through, &|_| true)?;
    }
    Ok(named.into_iter().collect())
}

/// The variable of the first input that leads to or through a reserved entry of the state directory `held` or an entry of the cell's device directory, by device and inode. [`aliased_beside`] and [`aliased_among`] state what an entry that cannot be read gives.
fn aliased_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    held: &Path,
) -> Option<&'static str> {
    let device = Path::new(super::super::cell::device::DEVICE_DIR);
    aliased_beside(var, inputs, held, device)
}

/// [`aliased_input`] with `device` as the cell's device directory. The state's variable where a reserved entry cannot be read.
fn aliased_beside(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    held: &Path,
    device: &Path,
) -> Option<&'static str> {
    let Ok(named) = reserved_numbers(held, device) else {
        return Some("KESTRIKE_CELL_STATE");
    };
    aliased_among(var, inputs, &named)
}

/// The variable of the first input that leads to or through an entry of `named`, or that has a level which cannot be read for another reason than a missing entry. Each level of the path as given is read by the kernel's own lookup with links followed as well as with none followed: a descriptor's link in `/proc` leads to the entry its reader opens where the link's text leads elsewhere. A level of a link's target is read with none followed.
fn aliased_among(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    named: &std::collections::HashSet<(u64, u64)>,
) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    let numbered = |read: std::io::Result<std::fs::Metadata>| match read {
        Ok(found) => named.contains(&(found.dev(), found.ino())),
        Err(error) => !missing(&error),
    };
    let taken = |entry: &Path| numbered(std::fs::symlink_metadata(entry));
    // The empty ancestor of a relative path denotes the working directory.
    let given_as = |level: &Path| {
        let here = level.as_os_str().is_empty();
        let level = if here { Path::new(".") } else { level };
        numbered(std::fs::metadata(level)) || taken(level)
    };
    let targets = var("KESTRIKE_CELL_TARGETS").map(PathBuf::from);
    let aliased = |(name, path): &(&'static str, Option<&PathBuf>)| {
        let path = (*path)?;
        let through = path.ancestors().any(given_as)
            || resolved(path).is_none_or(|real| taken(&real))
            || walked(path, 40, &taken);
        through.then_some(*name)
    };
    given(targets.as_ref(), inputs).iter().find_map(aliased)
}

/// The bind's discarded record in the state directory, which an acquisition of the owner lock in this tree can move back to the record's name. The start commit's cell has no such name, so it is spelled here.
const DISCARD: &str = "cell-discard";

/// Whether `name` is the staged form of a record of the bind, which an acquisition of the owner lock in this tree sweeps from the state directory. The match is by name alone, so an entry that the sweep would keep, as one with a second link, counts too. The start commit's acquisition sweeps and moves nothing, and the comparison there is the same.
fn swept(name: &std::ffi::OsStr) -> bool {
    use crate::bind::{
        AUTHORITY_NAME, MAPPINGS_NAME, REFUSAL_PREFIX, STAGING_SUFFIX, UNCONFIRMED_PREFIX,
    };
    let record = |name: &str| {
        let of_digest = [REFUSAL_PREFIX, UNCONFIRMED_PREFIX].map(|ahead| name.strip_prefix(ahead));
        [MAPPINGS_NAME, AUTHORITY_NAME].contains(&name)
            || of_digest.into_iter().flatten().any(digest_formed)
    };
    let staged = name
        .to_str()
        .and_then(|name| name.strip_suffix(STAGING_SUFFIX));
    staged.is_some_and(record)
}

/// The numbers of each entry of `held` that an acquisition of the owner lock can act on: the lock's own file, whose mode it can change, [`DISCARD`], and each entry that [`swept`] names. The first two are looked up by name, as the acquisition looks them up, and give no numbers where nothing stands.
///
/// # Errors
///
/// The error of the listing, that of a lookup by name that reads other than a missing entry, and that of the lookup of a listed entry, a missing one among them: the directory changed under the scan.
fn acquired_numbers(held: &Path) -> std::io::Result<Reserved> {
    use std::os::unix::fs::MetadataExt;
    let numbers = |name: &std::ffi::OsStr| -> std::io::Result<(u64, u64)> {
        let entry = std::fs::symlink_metadata(held.join(name))?;
        Ok((entry.dev(), entry.ino()))
    };
    let mut named = Reserved::new();
    for name in [OWNER_LOCK, DISCARD] {
        match numbers(name.as_ref()) {
            Ok(entry) => drop(named.insert(entry)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    for entry in std::fs::read_dir(held)? {
        let name = entry?.file_name();
        if swept(&name) {
            named.insert(numbers(&name)?);
        }
    }
    Ok(named)
}

/// The variable of the first input that leads to or through an entry of [`acquired_numbers`] in `held`, as [`aliased_among`] compares them, and the state's variable where those entries cannot be read. Where no lock file stands, the acquisition makes a file of its own.
fn locked_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    held: &Path,
) -> Option<&'static str> {
    let Ok(named) = acquired_numbers(held) else {
        return Some("KESTRIKE_CELL_STATE");
    };
    aliased_among(var, inputs, &named)
}

/// Refuses the first of the shared inputs, and then `fio`, whose path leads to or through a reserved entry of the state directory `held` or an entry of the cell's device directory, by device and inode as [`aliased_among`] compares them. A reserved entry that cannot be read refuses by the state's variable.
pub(super) fn aliased(
    var: &dyn Fn(&str) -> Option<OsString>,
    inputs: &Inputs,
    held: &Path,
    fio: &Path,
) -> Result<(), String> {
    let rule = "a path that the check reads to an entry apart from each entry the run reserves in the state directory and in the device directory";
    compared(inputs, fio, rule, |inputs| aliased_input(var, inputs, held))
}

/// Refuses the first of the shared inputs, and then `fio`, whose path leads to or through the owner lock's file in `held` or an entry there that the lock's acquisition can remove or move, by device and inode as [`aliased_among`] compares them. Where those entries cannot be read, the refusal is by the state's variable.
pub(super) fn unlocked(
    var: &dyn Fn(&str) -> Option<OsString>,
    inputs: &Inputs,
    held: &Path,
    fio: &Path,
) -> Result<(), String> {
    let rule = "a path that the check reads to an entry apart from the owner lock's file and from each entry of the state directory that the lock's acquisition can remove or move";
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
