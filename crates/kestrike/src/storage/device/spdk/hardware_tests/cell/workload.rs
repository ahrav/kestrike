//! Opens and reads the exercise owner's workload file through descriptors.
//!
//! [`admitted`] walks from the root using directory descriptors and resolves symlink targets relative to their parent or the root. It keeps the state directory open and rejects any directory whose device and inode match that descriptor. [`captured`] reads from the descriptor returned by [`admitted`], so the check applies to the route used to open the file.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path};

use super::commands::{LINKS, within};
use super::exercise::WORKLOAD_BYTES;
use super::inputs::Reader;

#[cfg(test)]
pub(crate) type Step = Option<Box<dyn FnOnce()>>;

#[cfg(test)]
thread_local! {
    /// [`admitted`] opens `state` before the first hook and runs the second hook before opening the final name.
    pub(crate) static STEPS: std::cell::RefCell<[Step; 2]> =
        const { std::cell::RefCell::new([None, None]) };
}

#[cfg(test)]
fn stepped(step: usize) {
    if let Some(hook) = STEPS.with_borrow_mut(|steps| steps[step].take()) {
        hook();
    }
}

/// If `name` is a symlink in the directory `from`, the returned path descriptor identifies the symlink itself.
pub(crate) fn entry(from: &File, name: &OsStr) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(within(from).join(name))
}

/// Popping from `names` yields the queued components in traversal order.
pub(crate) fn queued(names: &mut Vec<OsString>, route: &Path) {
    for part in route.components().rev() {
        match part {
            Component::Normal(name) => names.push(name.to_owned()),
            Component::ParentDir => names.push("..".into()),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
}

/// `admitted` opens the final name for non-blocking reads with `O_NOFOLLOW`. The walk rejects any directory whose device and inode match `state`.
///
/// For a relative `path`, the walk traverses the current directory's path from the root first. Each `..` opens the held directory's parent. The walk follows at most `LINKS` symlinks, resolving absolute targets from the root and relative targets from the symlink's parent directory.
///
/// # Errors
///
/// A failure to open or inspect `state` produces an error naming `KESTRIKE_CELL_STATE`. Entering `state`, or opening it at the final name, produces `KESTRIKE_CELL_WORKLOAD: a path outside the state directory`. Other workload path resolution and open failures produce a `KESTRIKE_CELL_WORKLOAD` refusal that holds the path and the rule.
pub(crate) fn admitted(state: &Path, path: &Path) -> Result<File, String> {
    let route = routed(state, path, "WORKLOAD")?;
    let unproved = |error: io::Error| {
        let kind = error.kind();
        let rule = format!(
            "a file the command opens at the path's last name, with no link followed there: the open gave {kind:?}"
        );
        Reader::refused("WORKLOAD", &path.display().to_string(), &rule)
    };
    let held = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(route.named())
        .map_err(unproved)?;
    let meta = held.metadata().map_err(unproved)?;
    match (meta.dev(), meta.ino()) == route.owned {
        true => Err(format!(
            "{}: a path outside the state directory",
            Reader::name("WORKLOAD")
        )),
        false => Ok(held),
    }
}

/// `Route` pins the final component's resolved parent directory.
pub(crate) struct Route {
    owned: (u64, u64),
    _pinned: File,
    parent: File,
    last: OsString,
}

impl Route {
    pub(crate) fn named(&self) -> std::path::PathBuf {
        within(&self.parent).join(&self.last)
    }
}

/// `routed` resolves `path`'s parent and uses `Reader::name(short)` for input-path errors.
pub(crate) fn routed(state: &Path, path: &Path, short: &str) -> Result<Route, String> {
    let directory = |dir: &Path| {
        let flags = libc::O_PATH | libc::O_DIRECTORY;
        let held = OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(dir)?;
        let meta = held.metadata()?;
        Ok::<_, io::Error>(((meta.dev(), meta.ino()), held))
    };
    let (owned, pinned) = directory(state).map_err(|error| {
        let (name, kind) = (Reader::name("STATE"), error.kind());
        let state = state.display();
        format!("{name}: the state directory {state} does not resolve: {kind:?}")
    })?;
    let refused = |rule: &str| Reader::refused(short, &path.display().to_string(), rule);
    let unproved = |error: io::Error| {
        let kind = error.kind();
        refused(&format!(
            "a path whose every level the walk opens: the walk gave {kind:?}"
        ))
    };
    let placement = || {
        let name = Reader::name(short);
        format!("{name}: a path outside the state directory")
    };
    let outside = |held: File| {
        let meta = held.metadata().map_err(unproved)?;
        match (meta.is_dir(), (meta.dev(), meta.ino()) == owned) {
            (true, false) => Ok(held),
            (true, true) => Err(placement()),
            (false, _) => Err(refused(
                "a path whose every level above its last name is a directory",
            )),
        }
    };
    let root = || outside(directory(Path::new("/")).map_err(unproved)?.1);
    let ended = "a path that ends at its file's name";
    let last = path.file_name().ok_or_else(|| refused(ended))?;
    let spelled = path.as_os_str().as_encoded_bytes();
    if !spelled.ends_with(last.as_encoded_bytes()) {
        return Err(refused(ended));
    }
    let mut names = Vec::new();
    queued(&mut names, path.parent().unwrap_or(Path::new("")));
    if path.is_relative() {
        queued(&mut names, &std::env::current_dir().map_err(unproved)?);
    }
    #[cfg(test)]
    stepped(0);
    let (mut at, mut links) = (root()?, 0);
    while let Some(name) = names.pop() {
        let next = entry(&at, &name).map_err(unproved)?;
        if !next.metadata().map_err(unproved)?.is_symlink() {
            at = outside(next)?;
            continue;
        }
        links += 1;
        if links > LINKS {
            return Err(refused(&format!(
                "a path that crosses at most {LINKS} symbolic links"
            )));
        }
        let target = std::fs::read_link(within(&at).join(&name)).map_err(unproved)?;
        if target.is_absolute() {
            at = root()?;
        }
        queued(&mut names, &target);
    }
    #[cfg(test)]
    stepped(1);
    Ok(Route {
        owned,
        _pinned: pinned,
        parent: at,
        last: last.to_owned(),
    })
}

pub(crate) fn captured(held: &File) -> Result<Vec<u8>, String> {
    let read = || {
        let meta = held.metadata()?;
        if !meta.is_file() || meta.len() > WORKLOAD_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        #[cfg(test)]
        super::exercise::SNAPSHOTS.set(super::exercise::SNAPSHOTS.get() + 1);
        let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        held.take(WORKLOAD_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)?;
        match bytes.len() as u64 > WORKLOAD_BYTES {
            true => Err(io::ErrorKind::InvalidData.into()),
            false => Ok(bytes),
        }
    };
    read().map_err(|error: io::Error| {
        let (name, kind) = (Reader::name("WORKLOAD"), error.kind());
        format!("{name}: a regular file of at most {WORKLOAD_BYTES} bytes: the read gave {kind:?}")
    })
}
