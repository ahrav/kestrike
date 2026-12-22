//! Test fixtures: a scratch directory per test holding the committed fixture configuration, directory file and
//! status key, with every `@DIR@` in them replaced by the scratch directory's path.
//!
//! A [`Scratch`] removes the entries of the directory it holds open and those of no other: `own_dir`, the
//! main crate's allocator, makes the directory under a name no entry holds and returns its path, the fixture
//! opens the directory at that path behind the allocator's return and holds it open, and the drop acts only
//! where the directory at the path is the held one and the process's mount table names no mount point at it
//! or below it. It removes the held directory's entries through the handle, and then the directory at the
//! path by a removal that takes an empty directory alone. While the fixture lives, the held directory keeps
//! its inode, so no other directory has its device and inode numbers.
//!
//! The allocator returns a path and no handle, so the held directory is the one the open finds at that path.
//! An empty directory that a party of the owning account puts at the name between the creation and the open
//! is held as the fixture's own: the fixture assumes that the owning account puts no other directory at the
//! name in that window.
//!
//! The mount table is read once, behind the root's match, and behind the read the drop matches the root
//! again: the directory at the path is still the held one, and the held directory's own name, read through
//! the handle, is the canonical path the table is judged against. The table is a snapshot, and a mount or a
//! move made behind the read is not excluded. A tree that is moved aside and put back ahead of the second
//! match is not seen, so a mount point it holds can stand in the table under the other name. The removal of
//! the acquired directory is not atomic. Its last step names the path: it removes an empty directory that
//! took the path behind the drop's read, and it cannot empty one that holds an entry. Where the mount table,
//! the root's canonical path or the handle's name cannot be read, the drop removes nothing; where the
//! handle's entries cannot be read, it removes none of them, and the directory at the path only where it is
//! empty.
//!
//! [`STARTS`] is the test process's one guard between its child starts and its holds of a state directory's
//! lock: a child is forked through [`started`] alone, while no case holds [`without_starts`].
//!
//! The file reads `crate::scratch`, so a target that includes it by path includes the main crate's
//! `scratch.rs` and `bind/local_fs.rs` at its root.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{PoisonError, RwLock, RwLockReadGuard, TryLockError};

use crate::scratch::own_dir;

pub(crate) const CONFIG: &str = include_str!("../tests/fixtures/config.json");
pub(crate) const DIRECTORY: &str = include_str!("../tests/fixtures/directory.json");
pub(crate) const STATUS_KEY: &str = include_str!("../tests/fixtures/status.key");

/// The mount table of this process, which the drop reads.
const MOUNTS: &str = "/proc/self/mountinfo";

/// The guard between the child starts of this test process and its holds of a state directory's lock. A child
/// holds a copy of each descriptor of its parent from its fork, and of one opened close-on-exec, as a state
/// directory is, until its exec. A state directory's lock lasts until the last descriptor of its open file
/// closes. So a child forked while a case holds such a lock keeps the lock taken until its exec, and the
/// case's next take of that directory within that time is refused as busy.
///
/// A case that starts a child starts it through [`started`], which holds the excluding side for the fork and
/// the exec alone. A case that takes one state directory's lock more than once holds the sharing side,
/// [`without_starts`], from before its first take until behind its last, so no child is forked between two
/// of its takes. A case that takes a lock once, or that expects the refusal of a lock it holds, needs neither
/// side. A thread that holds the sharing side calls [`started`] on no path: the call would wait for that
/// thread's own release.
///
/// Either side takes the guard from a poisoned lock as from a whole one. The lock holds no value that a panic
/// could leave half-changed, so a case that failed under a side fails no case behind it.
static STARTS: RwLock<()> = RwLock::new(());

/// The sharing side of [`STARTS`]. While the returned value lives, [`started`] forks no child in this
/// process, and other holders of this side run beside it.
#[allow(
    dead_code,
    reason = "the `service` target takes this file by path and takes no state directory's lock in its own process"
)]
pub(crate) fn without_starts() -> RwLockReadGuard<'static, ()> {
    STARTS.read().unwrap_or_else(PoisonError::into_inner)
}

/// Starts `command` under the excluding side of [`STARTS`] and returns its child with the side released.
/// `Command::spawn` returns once the child has called `exec` or has failed ahead of it, so the side covers
/// the fork and the exec, and the caller waits for the child without it.
///
/// # Errors
///
/// The error of `Command::spawn`.
#[allow(
    dead_code,
    reason = "the `service` target takes this file by path and takes no state directory's lock in its own process"
)]
pub(crate) fn started(command: &mut Command) -> io::Result<Child> {
    started_noting(command, || ())
}

/// [`started`], calling `waiting` once where the start finds a side of [`STARTS`] taken, ahead of its wait for
/// the excluding side.
pub(crate) fn started_noting(command: &mut Command, waiting: impl FnOnce()) -> io::Result<Child> {
    let excluding = match STARTS.try_write() {
        Ok(excluding) => excluding,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => {
            waiting();
            STARTS.write().unwrap_or_else(PoisonError::into_inner)
        }
    };
    let child = command.spawn();
    drop(excluding);
    child
}

/// A directory of this value's own under the system temporary directory, mode 0700, which the drop removes
/// where [`Scratch::cleanup`] finds it at its path and free of mount points.
/// This `Scratch` stays apart from the tools crate's checked helper: that helper is test-build
/// code of the tools crate, and this crate has no dependency edge to it.
pub(crate) struct Scratch {
    path: PathBuf,
    /// The directory opened at `path` right behind the allocator's return ([`held`]).
    held: File,
}

/// Opens the directory at `path`, the path `own_dir` returned a moment before, and returns it held open, with
/// mode 0700 set through the handle: a umask that masked the owner's write or search bit at the creation is
/// undone. The allocator returns no handle, so the open names the path: an empty directory that a party of
/// the owning account puts at `path` between the creation and the open is held as the fixture's own.
///
/// The open holds the directory at `path` against the opened one, by its device and inode numbers, ahead of
/// the listing and again behind the mode, as its last act. It returns only where the directory at `path` is
/// the one it holds, read behind its last change: [`Scratch::write`] names its files by the path, so a
/// directory that took `path` between the two checks is refused, an empty one too. A replacement that
/// arrives behind the second check is not seen.
///
/// Where the first check or the listing refuses, the open has changed neither the mode nor an entry. It
/// reads the directory's entries through the handle ([`through`]) and sets the mode behind that reading, so
/// a directory that holds an entry keeps its mode, and the directory read is the one opened, whatever `path`
/// names by then. Where the last check refuses, the directory the open holds has the mode it set, and what
/// stands at `path` is unchanged.
///
/// # Panics
///
/// Where the open fails, as it does for a directory whose owner's read bit the umask masked; where the entry at
/// `path` is no directory of the opened one's device and inode numbers at either check, as a link put there
/// between the creation and the open is at the first, and a directory that took `path` behind the first is
/// at the second; where the opened directory's entries cannot be read through `/proc`; and where
/// the directory holds an entry. In each, what stands at `path` stays as it is, since the panic comes ahead
/// of any fixture that would remove it: under a umask that masks the owner's read bit, and where `/proc`
/// cannot be read, the directory the allocator made stays at its name.
pub(crate) fn held(path: &Path) -> File {
    let shown = path.display();
    let held = File::open(path).unwrap_or_else(|error| panic!("open {shown}: {error}"));
    let assert_at_path = || {
        let (at_path, opened) = (
            fs::symlink_metadata(path).unwrap(),
            held.metadata().unwrap(),
        );
        assert!(
            at_path.is_dir() && (at_path.dev(), at_path.ino()) == (opened.dev(), opened.ino()),
            "{shown} is no directory of the opened one's device and inode numbers"
        );
    };
    assert_at_path();
    assert!(
        fs::read_dir(through(&held)).unwrap().next().is_none(),
        "{shown} holds an entry"
    );
    held.set_permissions(fs::Permissions::from_mode(0o700))
        .unwrap();
    assert_at_path();
    held
}

/// Whether `name` is exactly one ordinary path component: not empty, not `.` or `..`, and with no separator.
fn one_component(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(part)), None) if part == OsStr::new(name)
    )
}

/// The link the process's descriptor table holds for the open directory `held`. It names that directory
/// whatever a path names by then: its entries are reached below the link, and a read of the link gives the
/// directory's own name.
fn through(held: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()))
}

impl Scratch {
    /// Makes the directory `kestrike-reconciler-<name>-<pid>-<random>` under the system temporary directory and
    /// holds it open. `name` is one ordinary path component, and any other panics ahead of the allocation.
    pub(crate) fn new(name: &str) -> Self {
        assert!(
            one_component(name),
            "the label {name:?} is not one path component"
        );
        let prefix = format!("kestrike-reconciler-{name}");
        let path = own_dir(&std::env::temp_dir(), &prefix, 0o700);
        let held = held(&path);
        Self { path, held }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `text` with `@DIR@` replaced at `name` under the scratch directory, mode 0600: into a staged file,
    /// renamed over `name`, so a reader sees the old or the new file whole. `name` is one ordinary path
    /// component, so both files stand in the scratch directory, and any other panics ahead of a path being
    /// built.
    pub(crate) fn write(&self, name: &str, text: &str) -> PathBuf {
        assert!(
            one_component(name),
            "the name {name:?} is not one path component"
        );
        let path = self.path.join(name);
        let staged = self.path.join(format!(".{name}.staged"));
        let text = text.replace("@DIR@", &self.path.to_string_lossy());
        let _ = fs::remove_file(&staged);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .unwrap();
        fs::rename(&staged, &path).unwrap();
        path
    }

    /// The fixture configuration after `edit` changes its JSON, with the fixture directory and status key beside
    /// it; returns the configuration's path.
    pub(crate) fn config(&self, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
        self.directory(|_| {});
        self.write("status.key", STATUS_KEY);
        let mut config: serde_json::Value = serde_json::from_str(CONFIG).unwrap();
        edit(&mut config);
        self.write("config.json", &config.to_string())
    }

    /// Writes the fixture directory after `edit` changes its JSON.
    pub(crate) fn directory(&self, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
        let mut directory: serde_json::Value = serde_json::from_str(DIRECTORY).unwrap();
        edit(&mut directory);
        self.write("directory.json", &directory.to_string())
    }
}

/// The path a field of the mount table names. The table writes a space, a tab, a line feed and a backslash of
/// a path as a backslash and the byte's three octal digits. Returns `None` where a backslash stands ahead of
/// anything but three octal digits of one byte's value.
fn unescaped(field: &[u8]) -> Option<PathBuf> {
    let mut path = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&byte, behind)) = rest.split_first() {
        if byte != b'\\' {
            path.push(byte);
            rest = behind;
            continue;
        }
        let (digits, behind) = behind.split_at_checked(3)?;
        let value = digits.iter().try_fold(0_u32, |value, &digit| {
            matches!(digit, b'0'..=b'7').then(|| value * 8 + u32::from(digit - b'0'))
        })?;
        path.push(u8::try_from(value).ok()?);
        rest = behind;
    }
    Some(PathBuf::from(OsString::from_vec(path)))
}

/// Whether `table`, a mount table in the form of `/proc/self/mountinfo`, holds a line, parses whole and names
/// no mount point at `root` or below it. A process always has its root mount, so a table of no line is no
/// table read whole. A line parses where its fifth field, the mount point, decodes ([`unescaped`]) to an
/// absolute path. The mount point is compared with `root` by path components, so a sibling whose name starts
/// with the root's name is no mount below the root. No device number is read, so a bind mount of the root's
/// own device counts as any other mount.
fn mount_free(root: &Path, table: &[u8]) -> bool {
    let mut lines = table
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .peekable();
    lines.peek().is_some()
        && lines.all(|line| {
            line.split(|byte| *byte == b' ')
                .nth(4)
                .and_then(unescaped)
                .is_some_and(|point| point.is_absolute() && !point.starts_with(root))
        })
}

/// The drop is [`Scratch::cleanup`] over the process's mount table. It promises no atomic removal of the
/// acquired directory: the table is a snapshot, the entries go one by one through the handle, and the last
/// step names the path.
impl Drop for Scratch {
    fn drop(&mut self) {
        self.cleanup(Path::new(MOUNTS));
    }
}

impl Scratch {
    /// Removes the fixture's directory where it is the held one and holds no mount point by the mount table in
    /// the file `mounts`. It reads the entry at the fixture's path again and acts by what it finds:
    ///
    /// - the held directory, by its device and inode numbers, with no mount point at its canonical path or
    ///   below it ([`mount_free`]): [`Scratch::clear`] removes its entries through the handle and then the
    ///   directory itself;
    /// - another entry, a directory that replaced the held one among them, no entry, or a path or a handle
    ///   that cannot be read: nothing is removed;
    /// - a mount point at the root or below it, a table that cannot be read, holds no line or does not parse,
    ///   or a root whose canonical path cannot be had: nothing is removed.
    ///
    /// The table is read once, behind the root's match and ahead of the first removal, and it is judged
    /// against the root's canonical path as read ahead of it. Behind the read the root is matched again: the
    /// entry at the path is still the held directory, and the held directory's own name, read through the
    /// handle, is that canonical path. A tree that stands moved at the second match fails it, and nothing is
    /// removed. Nor is anything where the handle's name cannot be read. The table is a snapshot: a mount or a
    /// move made behind the read is not excluded. A tree that is moved aside and put back ahead of the second
    /// match is not seen, so a mount point it holds can stand in the table under the other name.
    pub(crate) fn cleanup(&self, mounts: &Path) {
        if !self.stands() {
            return;
        }
        let (Ok(root), Ok(table)) = (fs::canonicalize(&self.path), fs::read(mounts)) else {
            return;
        };
        let named = fs::read_link(through(&self.held)).is_ok_and(|name| name == root);
        if self.stands() && named && mount_free(&root, &table) {
            self.clear();
        }
    }

    /// Whether the entry at the fixture's path is the held directory, by its device and inode numbers.
    /// Another entry, no entry, and a path or a handle that cannot be read are each no match.
    fn stands(&self) -> bool {
        match (fs::symlink_metadata(&self.path), self.held.metadata()) {
            (Ok(found), Ok(held)) => {
                found.is_dir() && (found.dev(), found.ino()) == (held.dev(), held.ino())
            }
            _ => false,
        }
    }

    /// Removes the held directory's entries and then the directory at the fixture's path where it is empty.
    /// It makes no check of its own: [`Scratch::cleanup`] calls it behind the root's two matches and the read
    /// of the mount table.
    ///
    /// Each entry is named through the handle, as `/proc/self/fd/<descriptor>/<entry>`, and removed with the
    /// standard library's removal, which removes a link as a link. So the entries removed are the held
    /// directory's, whatever the fixture's path names by then: a directory that took the path behind the
    /// drop's read keeps its entries, and the last step, a removal of the path by name, takes it only where it
    /// is empty. Where the entries cannot be read through `/proc`, none is removed, and no tree is removed by
    /// name in their place. A removal that fails is ignored, and what it did not remove stays.
    pub(crate) fn clear(&self) {
        for entry in fs::read_dir(through(&self.held))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            let _ = match entry.file_type() {
                Ok(kind) if kind.is_dir() => fs::remove_dir_all(&path),
                _ => fs::remove_file(&path),
            };
        }
        let _ = fs::remove_dir(&self.path);
    }
}
