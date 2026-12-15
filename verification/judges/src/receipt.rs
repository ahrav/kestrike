use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Judged, refuse};

pub struct Target {
    dir: File,
    name: CString,
    shelf: CString,
    receipt: PathBuf,
    evidence: PathBuf,
    reserved: RefCell<Option<File>>,
    tried: std::cell::Cell<bool>,
}

impl Target {
    /// While `reserved` holds the descriptor, the returned path identifies the same directory
    /// across renames.
    pub fn evidence(&self) -> PathBuf {
        match self.reserved.borrow().as_ref() {
            Some(held) => PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd())),
            None => self.evidence.clone(),
        }
    }
}

/// `entry` returns the device and inode of `name` in `dir`. If `name` is a symlink, the pair
/// identifies the link itself.
fn entry(dir: &File, name: &CStr) -> io::Result<(u64, u64)> {
    // SAFETY: `stat` admits an all-zero bit pattern.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    let flags = libc::AT_SYMLINK_NOFOLLOW;
    // SAFETY: `name` is NUL-terminated and `stat` is a live, writable `stat`.
    if unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut stat, flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((stat.st_dev, stat.st_ino))
}

fn private(dir: &File) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: `geteuid` takes no operands and cannot fail.
    let own = unsafe { libc::geteuid() };
    dir.metadata()
        .is_ok_and(|meta| meta.is_dir() && meta.uid() == own && meta.mode() & 0o777 == 0o700)
}

fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

/// `file` must end with a filename in a directory that resolves outside the canonical `root`.
/// `target` opens that directory and rejects any existing entry at `file`, including a
/// dangling symlink.
pub fn target(root: &Path, file: &Path) -> Judged<Target> {
    let written = file.as_os_str().as_bytes();
    let last = written
        .rsplit(|&byte| byte == b'/')
        .next()
        .unwrap_or_default();
    let name = file
        .file_name()
        .filter(|name| name.as_bytes() == last)
        .ok_or_else(|| refuse(format!("the receipt {} names no file", file.display())))?;
    let parent = match file.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let resolve = |path: &Path, what: &str| {
        path.canonicalize()
            .map_err(|error| refuse(format!("{what} {}: {error}", path.display())))
    };
    let root = resolve(root, "the root")?;
    let parent = resolve(parent, "the receipt's directory")?;
    if parent.starts_with(&root) {
        return Err(refuse(format!(
            "the receipt {} lies in the root",
            file.display()
        )));
    }
    let mut options = File::options();
    let dir = options
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(&parent)
        .map_err(|error| {
            refuse(format!(
                "the receipt's directory {}: {error}",
                parent.display()
            ))
        })?;
    let receipt = parent.join(name);
    let mut evidence = receipt.clone().into_os_string();
    evidence.push(".evidence");
    let evidence = PathBuf::from(evidence);
    let named = |path: &Path| {
        let leaf = path.file_name().unwrap_or_default().as_bytes();
        CString::new(leaf).map_err(|_| refuse(format!("{} holds a NUL byte", path.display())))
    };
    let (name, shelf) = (named(&receipt)?, named(&evidence)?);
    match entry(&dir, &name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Ok(_) => return Err(refuse(format!("{} exists", receipt.display()))),
        Err(error) => return Err(refuse(format!("{}: {error}", receipt.display()))),
    }
    Ok(Target {
        dir,
        name,
        shelf,
        receipt,
        evidence,
        reserved: RefCell::new(None),
        tried: std::cell::Cell::new(false),
    })
}

/// `reserve` requests mode 0700 for `FILE.evidence/` beside the receipt and retains the open
/// directory in `target.reserved`.
pub fn reserve(target: &Target) -> Judged<()> {
    let shown = target.evidence.display();
    let fail = |error: io::Error| refuse(format!("{shown}: {error}"));
    let dir = target.dir.as_raw_fd();
    // SAFETY: `target.shelf` supplies a NUL-terminated name that outlives the `mkdirat` call.
    if unsafe { libc::mkdirat(dir, target.shelf.as_ptr(), 0o700) } != 0 {
        return Err(fail(io::Error::last_os_error()));
    }
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `target.shelf` supplies a NUL-terminated name that outlives the `openat` call.
    let fd = unsafe { libc::openat(dir, target.shelf.as_ptr(), flags) };
    if fd < 0 {
        return Err(fail(io::Error::last_os_error()));
    }
    // SAFETY: `openat` returned a new descriptor, and this `File` is its only owner.
    let held = unsafe { File::from_raw_fd(fd) };
    let made = held.metadata().and_then(|meta| {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: Any process may call `geteuid` unconditionally.
        let own = meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0;
        let empty = std::fs::read_dir(format!("/proc/self/fd/{fd}"))?
            .next()
            .is_none();
        Ok(own && empty)
    });
    if !made.map_err(fail)? {
        return Err(refuse(format!(
            "{shown} is not the empty private directory the judge made"
        )));
    }
    target.reserved.replace(Some(held));
    Ok(())
}

fn text(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("a JSON value serializes");
    text.push('\n');
    text
}

pub fn record(dir: &Path, value: &Value) -> Judged<()> {
    let text = text(value);
    let values = counted(value);
    if text.len() as u64 > crate::ledger::DOCUMENT_LIMIT || values > crate::ledger::VALUE_LIMIT {
        return Err(refuse(format!(
            "the record of {} bytes and {values} values passes what a replay reads ({} bytes, {} \
             values)",
            text.len(),
            crate::ledger::DOCUMENT_LIMIT,
            crate::ledger::VALUE_LIMIT
        )));
    }
    room(text.len(), "record")?;
    crate::phase::write(&dir.join("record.json"), &text)
}

fn fits(len: usize, soft: libc::rlim_t) -> bool {
    soft == libc::RLIM_INFINITY || len as u64 <= soft
}

fn room(len: usize, what: &str) -> Judged<()> {
    // SAFETY: an all-zero `rlimit` is a valid value for `getrlimit` to fill.
    let mut limit: libc::rlimit = unsafe { std::mem::zeroed() };
    // SAFETY: `limit` is a live, writable `rlimit`.
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) } != 0 {
        let error = io::Error::last_os_error();
        return Err(refuse(format!(
            "reading the judge's file-size limit: {error}"
        )));
    }
    if !fits(len, limit.rlim_cur) {
        return Err(refuse(format!(
            "the judge's file-size limit of {} bytes is below the {len} bytes of the {what}",
            limit.rlim_cur
        )));
    }
    Ok(())
}

fn counted(value: &Value) -> usize {
    1 + match value {
        Value::Array(items) => items.iter().map(counted).sum(),
        Value::Object(map) => map.values().map(counted).sum(),
        _ => 0,
    }
}

/// Links the open, unnamed file `staged` as `name` of `dir`. `linkat` fails if an entry already
/// exists at that name.
fn link(staged: &File, dir: &File, name: &CStr) -> io::Result<()> {
    let from = CString::new(format!("/proc/self/fd/{}", staged.as_raw_fd()))?;
    let follow = libc::AT_SYMLINK_FOLLOW;
    let (from_dir, to_dir) = (libc::AT_FDCWD, dir.as_raw_fd());
    // SAFETY: both names are NUL-terminated and outlive the call.
    if unsafe { libc::linkat(from_dir, from.as_ptr(), to_dir, name.as_ptr(), follow) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

type Sync = fn(&File) -> io::Result<()>;

#[derive(Clone, Copy)]
struct Syncs {
    evidence: Sync,
    dir: Sync,
}

const SYNCS: Syncs = Syncs {
    evidence: File::sync_all,
    dir: File::sync_all,
};

pub fn publish(target: &Target, value: &Value) -> Judged<()> {
    published(target, value, SYNCS)
}

fn published(target: &Target, value: &Value, syncs: Syncs) -> Judged<()> {
    let path = &target.receipt;
    if target.tried.replace(true) {
        return Err(refuse(format!(
            "the receipt {}: its target took a publish already",
            path.display()
        )));
    }
    let fail = |step: &'static str| {
        move |error: io::Error| refuse(format!("the receipt {}: {step}: {error}", path.display()))
    };
    if let Some(evidence) = target.reserved.borrow().as_ref() {
        let held = identity(evidence).map_err(fail("the evidence directory"))?;
        let standing = entry(&target.dir, &target.shelf).map_err(fail("the evidence directory"))?;
        if held != standing {
            return Err(refuse(format!(
                "the receipt {}: the evidence directory {} is another than the judge made",
                path.display(),
                target.evidence.display()
            )));
        }
        (syncs.evidence)(evidence)
            .and_then(|()| (syncs.dir)(&target.dir))
            .map_err(fail("the evidence directory"))?;
    }
    let body = text(value);
    room(body.len(), "receipt")?;
    let flags = libc::O_TMPFILE | libc::O_WRONLY | libc::O_CLOEXEC;
    let here = c".";
    // SAFETY: `here` is a NUL-terminated name that outlives the `openat` call.
    let fd = unsafe { libc::openat(target.dir.as_raw_fd(), here.as_ptr(), flags, 0o644) };
    if fd < 0 {
        return Err(fail("an unnamed file")(io::Error::last_os_error()));
    }
    // SAFETY: `openat` returned a new descriptor, and this `File` is its only owner.
    let mut staged = unsafe { File::from_raw_fd(fd) };
    staged
        .write_all(body.as_bytes())
        .and_then(|()| staged.sync_all())
        .map_err(fail("writing"))?;
    let ours = identity(&staged).map_err(fail("reading the staged receipt's identity"))?;
    link(&staged, &target.dir, &target.name).map_err(fail("linking"))?;
    let Err(error) = (syncs.dir)(&target.dir) else {
        return Ok(());
    };
    let kept = rolled_back(target, Some(ours), &syncs);
    Err(refuse(format!(
        "the receipt {}: its directory did not sync after the link ({error}), and {kept}",
        path.display()
    )))
}

/// `rolled_back` renames the entry at the receipt's name with `RENAME_NOREPLACE` into a fresh
/// mode-0700 directory beside it before it reads the entry's identity. It removes the entry
/// there only on a device and inode match with `ours`. Otherwise, `rolled_back` attempts to
/// restore the entry with `RENAME_NOREPLACE`; if restoration fails, the entry stays in the
/// rollback directory.
fn rolled_back(target: &Target, ours: Option<(u64, u64)>, syncs: &Syncs) -> String {
    let dir = target.dir.as_raw_fd();
    let name = target.name.to_string_lossy();
    let Ok(hold) = CString::new(format!(".{name}.rollback.{}", std::process::id())) else {
        return "it stands".to_owned();
    };
    // SAFETY: `hold` is a NUL-terminated name that outlives the `mkdirat` call.
    if unsafe { libc::mkdirat(dir, hold.as_ptr(), 0o700) } != 0 {
        let error = io::Error::last_os_error();
        return format!(
            "it stands, since the judge could not make {}: {error}",
            hold.to_string_lossy()
        );
    }
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `hold` is a NUL-terminated name that outlives the `openat` call.
    let fd = unsafe { libc::openat(dir, hold.as_ptr(), flags) };
    let kept = format!(
        "it stands, beside the judge's directory {}",
        hold.to_string_lossy()
    );
    if fd < 0 {
        let error = io::Error::last_os_error();
        return format!("{kept}, which the judge could not open: {error}");
    }
    // SAFETY: `openat` returned a new descriptor, and this `File` is its only owner.
    let held = unsafe { File::from_raw_fd(fd) };
    let Ok(held_id) = identity(&held) else {
        return kept;
    };
    if !private(&held) || entry(&target.dir, &hold).ok() != Some(held_id) {
        return kept;
    }
    let removed = |kept: String| {
        if entry(&target.dir, &hold).ok() == Some(held_id) {
            // SAFETY: `hold` is a NUL-terminated name that outlives the `unlinkat` call.
            unsafe { libc::unlinkat(dir, hold.as_ptr(), libc::AT_REMOVEDIR) };
        }
        kept
    };
    let moved = c"receipt";
    // SAFETY: both names are NUL-terminated and outlive the `renameat2` call.
    let taken = unsafe {
        libc::renameat2(
            dir,
            target.name.as_ptr(),
            held.as_raw_fd(),
            moved.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if taken != 0 {
        let error = io::Error::last_os_error();
        return removed(match error.kind() {
            io::ErrorKind::NotFound => "another process removed it".to_owned(),
            _ => format!("it stands, since the judge could not move it: {error}"),
        });
    }
    if entry(&held, moved)
        .ok()
        .is_some_and(|standing| Some(standing) == ours)
    {
        // SAFETY: `moved` is a NUL-terminated name that outlives the `unlinkat` call.
        if unsafe { libc::unlinkat(held.as_raw_fd(), moved.as_ptr(), 0) } != 0 {
            let error = io::Error::last_os_error();
            return format!(
                "the judge holds it in {}, where its removal failed: {error}",
                hold.to_string_lossy()
            );
        }
        let kept = match (syncs.dir)(&target.dir) {
            Ok(()) => "the judge removed it again",
            Err(_) => "the judge removed it again, and that removal did not sync",
        };
        return removed(kept.to_owned());
    }
    // SAFETY: both names are NUL-terminated and outlive the `renameat2` call.
    let back = unsafe {
        libc::renameat2(
            held.as_raw_fd(),
            moved.as_ptr(),
            dir,
            target.name.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    match back {
        0 => removed("another file stood at its name, which the judge put back".to_owned()),
        _ => format!(
            "another file stood at its name, which the judge holds in {}",
            hold.to_string_lossy()
        ),
    }
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
