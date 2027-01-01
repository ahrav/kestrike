//! Host paths: files and directories, such
//! as a build's executable, its shared libraries, its program interpreter,
//! its lockfile and a new archive's directory. [`open_host`] follows
//! symlinks, as the program interpreter and the dynamic loader do when
//! they open the same paths. [`canonical_host`] resolves host path symlinks too.

use std::ffi::{CStr, CString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::Unreadable;
use super::file::Opened;
use super::read::capped;
use crate::step::{self, Step};
use crate::sys;

pub(crate) fn absolute_host(path: &Path) -> io::Result<PathBuf> {
    step::call(Step::Open, || std::path::absolute(path))
}

pub(crate) struct HardwareCustody {
    path: PathBuf,
    directory: fs::File,
    identity: (u64, u64),
}

/// `status` qualifies when it identifies a directory owned by the effective
/// UID with all group and other permission bits cleared. Linux permits
/// `flock` on read-only file descriptors, so another UID that can traverse
/// the directory and open the lock file can contend for the controller's
/// host reservation lock.
fn custody_exclusive(status: &fs::Metadata) -> bool {
    status.is_dir() && status.uid() == sys::euid() && status.mode() & 0o077 == 0
}

fn custody_status(path: &Path) -> Result<fs::Metadata, super::Error> {
    super::given_ancestors(path)?;
    let status = step::call(Step::Stat, || path.symlink_metadata())?;
    if !custody_exclusive(&status) {
        return Err(super::Refusal::Ancestor(format!(
            "custody directory {} requires current-UID ownership and owner-only permissions",
            path.display()
        ))
        .into());
    }
    Ok(status)
}

/// A handle on a directory [`private_dir`] admitted.
#[derive(Debug)]
pub struct PrivateDir(HeldDir);

impl PrivateDir {
    /// Callers use the admitted directory handle to resolve entry names
    /// beneath it.
    pub fn dir(&self) -> &HeldDir {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn unchecked(dir: HeldDir) -> Self {
        Self(dir)
    }

    /// Takes the directory's exclusive `flock`, which this handle holds
    /// until it drops.
    ///
    /// # Errors
    ///
    /// [`super::Error::Busy`] while another open of the directory holds a
    /// lock on it; [`super::Error::Io`] for a failed lock call.
    pub fn lock(&self) -> Result<(), super::Error> {
        let locked = step::call(Step::Lock, || match self.0.0.try_lock() {
            Ok(()) => Ok(true),
            Err(fs::TryLockError::WouldBlock) => Ok(false),
            Err(fs::TryLockError::Error(error)) => Err(error),
        })?;
        if locked {
            Ok(())
        } else {
            Err(super::Error::Busy)
        }
    }
}

/// Creates the directory at host path `path` and each missing ancestor,
/// with mode 0700, and returns a handle on it. Before anything is
/// created, the path and each existing ancestor must be a directory that
/// the effective UID or root owns, that is free of group and other write
/// permission or sticky, and that is no symlink. The opened directory is
/// owned by the effective UID with every group and other permission bit
/// clear, so no other user can create, replace or lock an entry in it. It
/// lies on a filesystem a state directory accepts, a read-write xfs or
/// journaled ext4 mount, so a state directory can be opened under it.
///
/// # Errors
///
/// [`super::Error::Refused`] for a path, ancestor or directory that fails
/// those rules, a symlink at `path` included, or for a directory on
/// another filesystem, which the call has created when it was absent;
/// [`super::Error::Io`] for a failed status query, creation, open or read
/// of the mount tables, such as the `ELOOP` of a symlink that takes the
/// path's place after the ancestor check.
pub fn private_dir(path: &Path) -> Result<PrivateDir, super::Error> {
    super::given_ancestors(path)?;
    create_dirs(path)?;
    let HeldDir(directory) = HeldDir::open(path)?;
    super::mount::writable(&directory)?;
    let status = step::call(Step::Stat, || directory.metadata())?;
    if !custody_exclusive(&status) {
        return Err(super::Refusal::Ancestor(format!(
            "directory {} requires current-UID ownership and owner-only permissions",
            path.display()
        ))
        .into());
    }
    Ok(PrivateDir(HeldDir(directory)))
}

impl HardwareCustody {
    pub(crate) fn validate_path(path: &Path) -> Result<(), super::Error> {
        let bytes = path.as_os_str().as_encoded_bytes();
        if !path.is_absolute()
            || (bytes != b"/"
                && bytes
                    .split(|byte| *byte == b'/')
                    .skip(1)
                    .any(|part| part.is_empty() || part == b"." || part == b".."))
        {
            return Err(super::Refusal::Ancestor(format!(
                "custody path {} requires canonical absolute spelling",
                path.display()
            ))
            .into());
        }
        Ok(())
    }

    pub(crate) fn open(path: &Path) -> Result<Self, super::Error> {
        Self::validate_path(path)?;
        if let Some(parent) = path.parent() {
            match step::call(Step::Stat, || parent.symlink_metadata()) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    return Err(super::Refusal::Ancestor(format!(
                        "custody parent {} requires an existing directory",
                        parent.display()
                    ))
                    .into());
                }
                Ok(status) if !status.is_dir() => {
                    return Err(super::Refusal::Ancestor(format!(
                        "custody parent {} requires a directory",
                        parent.display()
                    ))
                    .into());
                }
                result => {
                    result?;
                }
            }
        }
        super::given_ancestors(path)?;
        match step::call(Step::Stat, || path.symlink_metadata()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match step::call(Step::Mkdir, || DirBuilder::new().mode(0o700).create(path)) {
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    result => {
                        result?;
                    }
                }
            }
            result => {
                result?;
            }
        }
        let before = custody_status(path)?;
        let directory = step::call(Step::Open, || {
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(path)
        })?;
        let status = step::call(Step::Stat, || directory.metadata())?;
        let identity = (status.dev(), status.ino());
        if !custody_exclusive(&status) {
            return Err(super::Refusal::Ancestor(format!(
                "custody directory {} permissions changed during open",
                path.display()
            ))
            .into());
        }
        if identity != (before.dev(), before.ino()) {
            return Err(super::Error::Io(io::Error::other(
                "custody directory changed during admission",
            )));
        }
        Ok(Self {
            path: path.to_owned(),
            directory,
            identity,
        })
    }

    fn current(&self) -> io::Result<()> {
        let status = custody_status(&self.path).map_err(|error| {
            io::Error::other(format!(
                "custody directory {}: {error}",
                self.path.display()
            ))
        })?;
        if self.identity != (status.dev(), status.ino()) {
            return Err(io::Error::other(
                "custody directory identity changed during controller run",
            ));
        }
        Ok(())
    }
}

pub(crate) fn hardware_markers(custody: &HardwareCustody) -> io::Result<bool> {
    custody.current()?;
    let listing = step::call(Step::Open, || {
        sys::open_beneath(
            &custody.directory,
            c".",
            libc::O_RDONLY | libc::O_DIRECTORY,
            0,
        )
    })?;
    let mut buffer = vec![0; 32 << 10];
    let mut count = 0;
    let mut marker = false;
    loop {
        let filled = step::call(Step::List, || sys::entries(&listing, &mut buffer))?;
        if filled == 0 {
            break;
        }
        for name in sys::names(&buffer[..filled]).filter(|&name| name != b"." && name != b"..") {
            if count == crate::scan_bound() {
                return Err(io::Error::other("custody directory exceeds scan bound"));
            }
            count += 1;
            marker |= name.ends_with(b".json");
        }
    }
    custody.current()?;
    Ok(marker)
}

/// Opens the regular file at host path `path`, following symlinks.
///
/// # Errors
///
/// [`Unreadable::NotRegular`] for another kind of file;
/// [`Unreadable::Symlink`] for an open that fails with `ELOOP` and
/// [`Unreadable::CrossMount`] for one that fails with `EXDEV`;
/// [`Unreadable::Io`] for any other failed open, `NotFound` included, and
/// for a failed status query of the opened file.
pub fn open_host(path: &Path) -> Result<Opened, Unreadable> {
    Opened::new(host_file(path)?)
}

/// `opened_host` opens `path` like [`open_host`]; it returns `None` when
/// the open returns `NotFound`.
///
/// # Errors
///
/// As [`open_host`], except that `opened_host` wraps a status query's
/// `NotFound` in an `io::Error` of kind `Other` and returns it as
/// [`Unreadable::Io`]. After a successful open only that query can report
/// the file missing, so `opened_host` treats the error as a host fault.
pub(crate) fn opened_host(path: &Path) -> Result<Option<Opened>, Unreadable> {
    opened(host_file(path))
}

/// [`HeldDir::create`] returns an `Output` that retains the job's output
/// file descriptor.
#[derive(Debug)]
pub struct Output(fs::File);

impl Output {
    pub fn duplicate(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    pub fn stream(&self) -> io::Result<std::process::Stdio> {
        self.0.try_clone().map(Into::into)
    }

    /// `written` measures the file held by `Output`, even if its name now
    /// refers to another file. It returns `None` when the held file's
    /// link count is 0.
    pub fn written(&self) -> io::Result<Option<u64>> {
        let status = step::call(Step::Stat, || self.0.metadata())?;
        Ok((status.nlink() > 0).then_some(status.len()))
    }

    /// # Errors
    ///
    /// `reopened` propagates errors from [`Opened::new`] and returns
    /// [`Unreadable::Io`] if opening the held file fails.
    pub fn reopened(&self) -> Result<Opened, Unreadable> {
        use std::os::fd::AsRawFd;
        let path = format!("/proc/self/fd/{}", self.0.as_raw_fd());
        Opened::new(step::call(Step::Open, || fs::File::open(&path))?)
    }
}

fn opened(file: io::Result<fs::File>) -> Result<Option<Opened>, Unreadable> {
    let file = match file {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    match Opened::new(file) {
        Err(Unreadable::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            Err(Unreadable::Io(io::Error::other(error)))
        }
        opened => opened.map(Some),
    }
}

fn host_file(path: &Path) -> io::Result<fs::File> {
    step::call(Step::Open, || {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
    })
}

/// The bytes of the regular file at host path `path` when it holds at most
/// `bound`; `None` when the open returns `NotFound`.
///
/// # Errors
///
/// As [`open_host`], except that a `NotFound` of the open returns
/// `Ok(None)` and a status query's `NotFound` returns [`Unreadable::Io`]
/// of kind `Other`; [`Unreadable::Io`] for a failed read of the bytes, and
/// [`Unreadable::Oversize`] past `bound`.
pub fn read_host(path: &Path, bound: u64) -> Result<Option<Vec<u8>>, Unreadable> {
    read_host_sized(path, bound, 0)
}

/// [`read_host`] with a buffer that starts with room for `size` bytes, for
/// a file whose status reports no size, such as a `/proc` file.
///
/// # Errors
///
/// As [`opened_host`], [`Unreadable::Io`] for a failed read of the bytes,
/// and [`Unreadable::Oversize`] past `bound`.
pub(super) fn read_host_sized(
    path: &Path,
    bound: u64,
    size: u64,
) -> Result<Option<Vec<u8>>, Unreadable> {
    let Some(opened) = opened_host(path)? else {
        return Ok(None);
    };
    let bytes = capped(&opened.file, bound, size)?.ok_or(Unreadable::Oversize)?;
    Ok(Some(bytes))
}

/// `path` as an absolute path whose parent is canonical, for an entry that
/// does not exist yet.
///
/// # Errors
///
/// `AlreadyExists` when an entry, a dangling symlink included, has the
/// path; `InvalidInput` for a path with no final name; any failed
/// resolution of the parent.
fn new_path(path: &Path) -> io::Result<PathBuf> {
    let absolute = step::call(Step::Open, || std::path::absolute(path))?;
    let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let resolved = step::call(Step::Open, || parent.canonicalize())?.join(name);
    match step::call(Step::Stat, || resolved.symlink_metadata()) {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(resolved),
        Err(error) => Err(error),
    }
}

/// `Vacant` identifies a name that was vacant when [`vacant_entry`]
/// looked it up in its parent directory. It holds the handle of that
/// parent, and [`Vacant::create_dir`] creates the directory relative to
/// the held parent.
#[derive(Debug)]
pub struct Vacant {
    parent: fs::File,
    name: CString,
    path: PathBuf,
}

impl Vacant {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// [`Vacant::create_dir`] creates the directory relative to the held
    /// parent.
    ///
    /// # Errors
    ///
    /// As [`make`].
    pub fn create_dir(&self) -> io::Result<NewDir> {
        let label = self.path.display().to_string();
        let (held, status) = make(&self.parent, &self.name, &label)?;
        Ok(NewDir {
            held,
            identity: (status.dev(), status.ino()),
        })
    }
}

/// [`vacant_entry`] opens the parent of `path` and returns a [`Vacant`]
/// for the final name in the opened parent.
///
/// # Errors
///
/// `vacant_entry` requires the final name to be vacant in the opened
/// parent.
pub fn vacant_entry(path: &Path) -> io::Result<Vacant> {
    let absolute = step::call(Step::Open, || std::path::absolute(path))?;
    let (Some(above), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let nul = |_| io::Error::from(io::ErrorKind::InvalidInput);
    let spelled = CString::new(above.as_os_str().as_encoded_bytes()).map_err(nul)?;
    let entry = CString::new(name.as_encoded_bytes()).map_err(nul)?;
    let parent = step::call(Step::Open, || sys::open_dir_nofollow(&spelled))?;
    let seen = step::call(Step::Stat, || {
        sys::open_beneath(&parent, &entry, libc::O_PATH | libc::O_NOFOLLOW, 0)
    });
    match seen {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {
            Err(io::ErrorKind::AlreadyExists.into())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vacant {
            parent,
            name: entry,
            path: lexical(above).join(name),
        }),
        Err(error) => Err(error),
    }
}

/// `evidence_parent` checks every proper ancestor of `path` using
/// [`super::ancestors`], then opens the parent directory, refusing a
/// symlink in the parent's final component.
///
/// # Errors
///
/// [`super::Error::Refused`] for an ancestor that fails the rule;
/// [`super::Error::Io`] for a failed status query of an ancestor, a path
/// with no parent, or a failed open.
pub(crate) fn evidence_parent(path: &Path) -> Result<std::fs::File, super::Error> {
    super::ancestors(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    step::call(Step::Open, || {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(parent)
    })
    .map_err(super::Error::Io)
}

/// `vacant_evidence` returns an absolute path with a canonical parent for
/// an evidence entry the caller creates, once the parent passes the mount
/// rules of [`super::mount::writable`] and the default ACL check, so the
/// new entry's permissions follow the caller's requested mode filtered by
/// the process umask.
///
/// # Errors
///
/// [`super::Error::Unreadable`] when an entry already has the path, the
/// path has no final name, or the parent does not resolve;
/// [`super::Error::Refused`] for an ancestor or
/// mount that fails, or a parent that carries a default ACL;
/// [`super::Error::Io`] for a failed open or query.
pub(crate) fn vacant_evidence(path: &Path) -> Result<PathBuf, super::Error> {
    let path = new_path(path).map_err(|error| super::Error::Unreadable(Unreadable::from(error)))?;
    let parent = evidence_parent(&path)?;
    super::mount::writable(&parent)?;
    if step::call(Step::Stat, || sys::has_default_acl(&parent))? {
        return Err(super::Refusal::DefaultAcl(path.display().to_string()).into());
    }
    Ok(path)
}

/// `open_evidence` opens `path` through [`crate::sys::open_beneath`] on
/// its parent, and returns the file with the parent's handle.
///
/// # Errors
///
/// As [`evidence_parent`]; [`super::Error::Io`] for a path with no file
/// name, a name holding a NUL byte, or a failed open;
/// [`super::Error::Unreadable`] for an entry that
/// is no regular file or whose status query failed.
pub(crate) fn open_evidence(path: &Path) -> Result<(Opened, std::fs::File), super::Error> {
    let parent = evidence_parent(path)?;
    let name = CString::new(
        path.file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?
            .as_encoded_bytes(),
    )
    .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let file = step::call(Step::Open, || {
        sys::open_beneath(
            &parent,
            &name,
            libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY,
            0,
        )
    })?;
    Opened::new(file)
        .map(|opened| (opened, parent))
        .map_err(super::Error::Unreadable)
}

/// A directory that [`create_dir`] made, held open from the checks of
/// [`made`] on. The handle keeps the directory's device and inode from
/// reuse, so the identity names this directory for as long as the value
/// lives, whatever entry holds its name.
#[derive(Debug)]
pub struct NewDir {
    held: fs::File,
    identity: (u64, u64),
}

impl NewDir {
    /// Device and inode of the held directory.
    pub fn identity(&self) -> (u64, u64) {
        self.identity
    }

    /// # Errors
    ///
    /// As [`make`].
    pub fn create_dir(&self, name: &super::Name) -> io::Result<NewDir> {
        let (held, status) = make(&self.held, name.as_c_str(), name.as_str())?;
        Ok(NewDir {
            held,
            identity: (status.dev(), status.ino()),
        })
    }

    /// Returns whether `path` names the held directory by device and
    /// inode. A symlink at the last name of `path` names itself.
    pub fn named_by(&self, path: &Path) -> io::Result<bool> {
        let spelled: PathBuf = path.components().collect();
        if spelled.file_name().is_none() {
            return Ok(false);
        }
        super::dir::names(&spelled, self.identity)
    }

    /// `remove` empties the directory through `self.held`, then
    /// removes `path` when it names the held directory.
    ///
    /// # Errors
    ///
    /// If `path` names a different entry, `remove` leaves that entry in
    /// place. The comparison and `rmdir` are separate calls. If an empty
    /// directory takes `path` between them, `rmdir` removes that
    /// directory.
    pub fn remove(&self, path: &Path) -> io::Result<()> {
        step::call(Step::Unlink, || {
            let flags = libc::O_RDONLY | libc::O_DIRECTORY;
            let listing = sys::open_beneath(&self.held, c".", flags, 0)?;
            let listed = emptied(&listing, TREE_DEPTH + 1)?;
            match held_parent(path)? {
                Some((parent, name)) => unnamed(&parent, &name, listing, listed),
                None => Ok(()),
            }
        })
    }

    /// `regular_files` counts regular files in the held directory even if
    /// another entry takes its name. It returns `None` when an entry is a
    /// directory, symlink, or special file.
    pub fn regular_files(&self) -> io::Result<Option<u64>> {
        step::call(Step::List, || {
            let flags = libc::O_RDONLY | libc::O_DIRECTORY;
            let listing = sys::open_beneath(&self.held, c".", flags, 0)?;
            let mut buffer = vec![0; LISTED];
            let mut files = 0_u64;
            loop {
                let filled = sys::entries(&listing, &mut buffer)?;
                if filled == 0 {
                    return Ok(Some(files));
                }
                for (name, kind) in sys::typed(&buffer[..filled]) {
                    if name == b"." || name == b".." {
                        continue;
                    }
                    let regular = match kind {
                        libc::DT_REG => true,
                        libc::DT_UNKNOWN => {
                            let name = CString::new(name).map_err(io::Error::other)?;
                            sys::regular(&listing, &name)?
                        }
                        _ => false,
                    };
                    if !regular {
                        return Ok(None);
                    }
                    files += 1;
                }
            }
        })
    }

    pub fn sync_filesystem(&self) -> io::Result<()> {
        step::call(Step::SyncFilesystem, || sys::sync_filesystem(&self.held))
    }
}

/// Creates the directory `path` with mode 0700 and returns it held open.
/// The call opens the path's parent once, with no symlink followed in any
/// component, and makes and opens the path's last name through that
/// handle, so the directory it opens is an entry of the directory it
/// made the name in. [`made`] checks the opened directory's owner, its
/// mode bits (0700 plus the parent's set-group-ID bit), its default ACL
/// and its emptiness; the handle's permission change then clears the
/// inherited set-group-ID bit. A caller that goes on by the path compares
/// the directory it reaches with [`NewDir::identity`].
///
/// # Errors
///
/// `InvalidInput` for a path that ends in a slash, whose last name is `.`
/// or `..`, or that holds a NUL byte; nothing is made.
/// `ELOOP` when a component of the parent's path is a symlink, and any
/// other failed open of the parent.
/// `AlreadyExists` when an entry has the path.
/// `InvalidData` when [`made`] rejects the opened directory, which the
/// call leaves unchanged.
/// A failed open, status query or permission change after creation leaves the new directory in place.
pub fn create_dir(path: &Path) -> io::Result<NewDir> {
    let bytes = path.as_os_str().as_encoded_bytes();
    let (parent, name) = match bytes.iter().rposition(|byte| *byte == b'/') {
        Some(0) => (&b"/"[..], &bytes[1..]),
        Some(at) => (&bytes[..at], &bytes[at + 1..]),
        None => (&b"."[..], bytes),
    };
    if name.is_empty() || name == b"." || name == b".." {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("directory path {} has no last name", path.display()),
        ));
    }
    let nul = |_| io::Error::from(io::ErrorKind::InvalidInput);
    let (parent, name) = (
        CString::new(parent).map_err(nul)?,
        CString::new(name).map_err(nul)?,
    );
    let parent = step::call(Step::Open, || sys::open_dir_nofollow(&parent))?;
    let (held, status) = make(&parent, &name, &path.display().to_string())?;
    Ok(NewDir {
        held,
        identity: (status.dev(), status.ino()),
    })
}

/// Creates the directory `name` in `parent` as [`make`] does and returns
/// the handle of the directory that passed [`make`]'s checks, as a
/// directory beneath `parent`'s state directory. A caller that needs the
/// directory it made uses this handle: a later open of `name` gives
/// whatever directory holds the name then.
///
/// # Errors
///
/// `AlreadyExists` when `parent` has an entry `name`, which the call
/// leaves unchanged. `InvalidData` when [`made`] refuses the opened
/// directory, which the call leaves unchanged.
pub(crate) fn create_dir_beneath(
    parent: &super::Dir,
    name: &super::Name,
) -> io::Result<super::Dir> {
    let (file, status) = make(&parent.file, name.as_c_str(), name.as_str())?;
    Ok(super::Dir {
        file,
        ino: status.ino(),
        state: parent.state,
    })
}

/// Makes the directory `name` in `parent` with mode 0700, opens it
/// beneath `parent` under the confined resolution, and returns the opened
/// directory with the status [`made`] read through it.
///
/// `mkdirat` reports creation status; the subsequent open resolves `name`
/// again and supplies the descriptor that [`made`] validates against
/// `parent`. [`made`] and `created` operate on the same opened directory.
/// [`made`] checks the parent's attributes as they stand at validation
/// time. [`made`] also accepts an empty directory of the effective user,
/// renamed onto `name` between the `mkdirat` and the open, whose mode
/// bits lie within 0700 and the parent's set-group-ID bit and which
/// carries a default ACL only when `parent` has one. `label` identifies
/// the directory in validation errors.
///
/// # Errors
///
/// `AlreadyExists` when `parent` has an entry `name`; `InvalidData` when
/// [`made`] refuses the opened directory; any failed creation, open,
/// status query, listing or permission change.
fn make(parent: &fs::File, name: &CStr, label: &str) -> io::Result<(fs::File, fs::Metadata)> {
    step::call(Step::Mkdir, || sys::mkdir(parent, name, 0o700))?;
    let file = step::call(Step::Open, || {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        sys::open_beneath(parent, name, flags, 0)
    })
    .map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("directory created; opening it failed: {error}"),
        )
    })?;
    let status = made(&file, label, parent)?;
    created(&file)?;
    Ok((file, status))
}

/// [`made`] admits `file` as a directory that a `mkdir` with mode 0700 by
/// this process in `parent` could have just made: the effective user owns
/// it, its mode bits lie within 0700 and the set-group-ID bit, and it is
/// empty. [`made`] checks the opened directory through `file` and its
/// inheritance constraints through `parent`: it admits the set-group-ID
/// bit only if `parent` has it, and a default ACL on `file` only if
/// `parent` has one. `label` identifies `file` in validation errors.
/// [`made`] returns the status it read through `file`.
///
/// # Errors
///
/// [`made`] returns `InvalidData` with `label` and the property that
/// failed validation. It adds operation context to status, attribute and
/// listing errors and preserves their `ErrorKind`.
fn made(file: &fs::File, label: &str, parent: &fs::File) -> io::Result<fs::Metadata> {
    let refused = |property: String| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("directory entry {label}: the opened directory {property}"),
        )
    };
    let failed = |reading: &str, error: io::Error| {
        io::Error::new(
            error.kind(),
            format!("directory created; reading {reading} failed: {error}"),
        )
    };
    let status =
        step::call(Step::Stat, || file.metadata()).map_err(|error| failed("its status", error))?;
    if status.uid() != sys::euid() {
        return Err(refused(format!("has owner {}", status.uid())));
    }
    let above = step::call(Step::Stat, || parent.metadata())
        .map_err(|error| failed("its parent's status", error))?;
    let admitted = 0o700 | (above.mode() & libc::S_ISGID);
    let acl = step::call(Step::Stat, || sys::has_default_acl(parent))
        .map_err(|error| failed("its parent's default ACL", error))?;
    let mode = status.mode() & 0o7777;
    if mode & !admitted != 0 {
        return Err(refused(format!("has mode {mode:04o}")));
    }
    if !acl
        && step::call(Step::Stat, || sys::has_default_acl(file))
            .map_err(|error| failed("its default ACL", error))?
    {
        return Err(refused("has a default ACL".into()));
    }
    let mut buffer = vec![0; 4 << 10];
    loop {
        let filled = step::call(Step::List, || sys::entries(file, &mut buffer))
            .map_err(|error| failed("its entries", error))?;
        if filled == 0 {
            return Ok(status);
        }
        if sys::names(&buffer[..filled]).any(|name| name != b"." && name != b"..") {
            return Err(refused("holds an entry".into()));
        }
    }
}

/// `created` clears the set-group-ID bit and removes any default ACL from
/// the directory held by `dir`.
fn created(dir: &fs::File) -> io::Result<()> {
    let mode = step::call(Step::Stat, || dir.metadata())
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("directory created; reading its mode failed: {error}"),
            )
        })?
        .permissions()
        .mode()
        & 0o777;
    step::call(Step::Chmod, || {
        dir.set_permissions(fs::Permissions::from_mode(mode))
    })
    .map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("directory created; setting its mode failed: {error}"),
        )
    })?;
    step::call(Step::Chmod, || sys::clear_default_acl(dir)).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("directory created; clearing its default ACL failed: {error}"),
        )
    })?;
    Ok(())
}

/// Creates directory `path` and each missing parent, each with mode 0700;
/// an existing directory stays as it is. The deepest existing component is
/// opened with no symlink followed in any component of its path. Each
/// missing component is then created by name in a handle on its parent,
/// the parent is made durable, and the new directory is entered under the
/// confined resolution, so a symlink anywhere in `path`, present before
/// the call or placed after the existence scan, is refused rather than
/// followed.
///
/// # Errors
///
/// `ELOOP` when a component of `path` is a symlink, `ENOTDIR` when an
/// existing or planted component is another non-directory, `InvalidInput`
/// when a missing component has no file name or a component holds a NUL
/// byte; any failed status query, creation, open or `fsync`.
pub fn create_dirs(path: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    let mut base = Path::new(".");
    for ancestor in path.ancestors().filter(|path| !path.as_os_str().is_empty()) {
        match step::call(Step::Stat, || ancestor.symlink_metadata()) {
            Ok(_) => {
                base = ancestor;
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing.push(ancestor),
            Err(error) => return Err(error),
        }
    }
    let base = CString::new(base.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut dir = step::call(Step::Open, || sys::open_dir_nofollow(&base))?;
    for created in missing.into_iter().rev() {
        let name = created
            .file_name()
            .and_then(|name| CString::new(name.as_encoded_bytes()).ok())
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        match step::call(Step::Mkdir, || sys::mkdir(&dir, &name, 0o700)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        step::call(Step::Sync, || dir.sync_all())?;
        dir = step::call(Step::Open, || {
            sys::open_beneath(&dir, &name, libc::O_RDONLY | libc::O_DIRECTORY, 0)
        })?;
    }
    Ok(())
}

/// Resolves an existing host path to its absolute canonical path for a worker
/// launched in another directory. Resolution follows symlinks.
///
/// # Errors
///
/// A missing path component, a symlink loop, or a failed host path lookup.
pub fn canonical_host(path: &Path) -> io::Result<PathBuf> {
    step::call(Step::Open, || path.canonicalize())
}

/// Collapses the `.` and `..` components of `path` in memory; a `..` at the
/// root stays at the root.
pub fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}
fn cgroup_path_error(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

pub(crate) fn launch_paths(gate: &Path, directory: &Path) -> io::Result<()> {
    if !gate.is_absolute() || !directory.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "launch paths must be absolute",
        ));
    }
    let executable = step::call(Step::Stat, || fs::metadata(gate))?;
    let working = step::call(Step::Stat, || fs::metadata(directory))?;
    if !executable.is_file() || !working.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "launch paths require an executable file and directory",
        ));
    }
    step::call(Step::Stat, || sys::searchable(gate))?;
    step::call(Step::Stat, || sys::searchable(directory))?;
    Ok(())
}

pub(crate) fn cgroup_directory(path: &Path) -> io::Result<std::fs::File> {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(cgroup_path_error(
            "cgroup path must be absolute and traversal-safe",
        ));
    }
    let name = CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| cgroup_path_error("cgroup path contains NUL"))?;
    let directory = step::call(Step::Open, || sys::open_dir_nofollow(&name))?;
    if !step::call(Step::Stat, || sys::cgroup_v2(&directory))? {
        return Err(cgroup_path_error("path is not a cgroup"));
    }
    Ok(directory)
}

pub(crate) fn cgroup_present(path: &Path) -> io::Result<bool> {
    match cgroup_directory(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Replaces the file at host path `path` with `bytes`: creates a sibling
/// `<name>.tmp`, writes and syncs it, renames it over `path` and syncs the
/// directory that holds them, so the replacement outlasts a power loss
/// once the call returns. An entry
/// already at the sibling's name, which an interrupted replacement leaves,
/// is removed first, and the sibling is created exclusively, so the bytes
/// go to a file this call made and through no symlink.
///
/// # Errors
///
/// `InvalidInput` for a path with no file name; `AlreadyExists` when an
/// entry takes the sibling's name between its removal and its creation;
/// any failed removal, write, `fsync` or rename.
pub fn replace_host(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut staged = name.to_owned();
    staged.push(".tmp");
    let staged = path.with_file_name(staged);
    match fs::remove_file(&staged) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?;
    file.write_all(bytes)?;
    step::call(Step::Sync, || file.sync_all())?;
    step::call(Step::Rename, || fs::rename(&staged, path))?;
    sync_parent(path)
}

/// Syncs the directory that holds host path `path`, which makes an entry
/// created or renamed there outlast a power loss. Success shows that the
/// file system had not shut down when the sync answered: XFS can answer a
/// directory's `fsync` with 0 after a shutdown, but it then fails the status
/// query of the same descriptor that `sync_parent` makes behind the sync.
pub fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let open = || {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(parent)
    };
    let parent = step::call(Step::Open, open)?;
    step::call(Step::Sync, || parent.sync_all())?;
    step::call(Step::Stat, || parent.metadata()).map(drop)
}

/// Removes the file at host path `path` when one is there.
///
/// # Errors
///
/// Any failed removal of a file that is there.
pub fn remove_host(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Removes the directory tree at host path `path` and unlinks each symlink
/// in the tree. A missing `path` counts as removed, as does an entry that
/// another process removes during the walk.
///
/// # Errors
///
/// `ENOTDIR` when `path` names a file that is neither a directory nor a
/// symlink; the file stays.
/// `EXDEV` when `path` or a directory of the tree is a mount point; the
/// entries behind the mount stay.
/// An error of kind `Other` when the tree descends more than
/// [`TREE_DEPTH`] directory levels below `path`.
/// Entries removed before a failure stay removed.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    step::call(Step::Unlink, || match held_parent(path)? {
        Some((parent, name)) => removed(&parent, &name),
        None => Ok(()),
    })
}

/// The most directory levels [`remove_tree`] descends below its path.
const TREE_DEPTH: usize = 256;

fn removed(parent: &fs::File, name: &CStr) -> io::Result<()> {
    let absent = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    let top = match sys::open_beneath(parent, name, libc::O_PATH | libc::O_NOFOLLOW, 0) {
        Err(error) if absent(&error) => return Ok(()),
        top => top?,
    };
    let status = top.metadata()?;
    let kind = status.file_type();
    if kind.is_symlink() {
        // `top` holds the link's inode, so an equal identity at the name
        // is this link.
        return match sys::present(parent, name) {
            Ok(None) => Ok(()),
            Ok(Some(named)) if named == (status.dev(), status.ino()) => {
                gone(sys::unlink(parent, name))
            }
            Ok(Some(_)) => Err(io::Error::other(
                "another entry took the name of the symlink at the removal's path",
            )),
            Err(error) => Err(error),
        };
    }
    if !kind.is_dir() {
        return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
    }
    let dir = opened_known(parent, name, (status.dev(), status.ino()))?;
    drop(top);
    match dir {
        Some(dir) => {
            let listed = emptied(&dir, TREE_DEPTH + 1)?;
            unnamed(parent, name, dir, listed)
        }
        None => Ok(()),
    }
}

/// `opened_known` opens the directory `name` of `parent` for a removal's
/// walk, or returns `None` when `parent` has no entry `name`.
///
/// # Errors
///
/// `opened_known` returns an error of kind `Other` when the directory
/// it opens at `name` has another identity than `known`.
fn opened_known(parent: &fs::File, name: &CStr, known: (u64, u64)) -> io::Result<Option<fs::File>> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let dir = match sys::open_beneath(parent, name, flags, 0) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        dir => dir?,
    };
    let opened = dir.metadata()?;
    if (opened.dev(), opened.ino()) != known {
        return Err(io::Error::other(
            "another directory took the name of the directory the removal read",
        ));
    }
    Ok(Some(dir))
}

/// `held_parent` returns an open parent directory and the final
/// component of `path`; `None` when the parent's path names no entry.
fn held_parent(path: &Path) -> io::Result<Option<(fs::File, CString)>> {
    let above = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let name = path
        .file_name()
        .and_then(|name| CString::new(name.as_encoded_bytes()).ok())
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let above = CString::new(above.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // An `O_PATH` open returns at once for a FIFO and needs search
    // permission alone; `O_DIRECTORY` fails a parent of another type.
    let held = sys::open_nofollow(&above, libc::O_PATH | libc::O_DIRECTORY);
    match held {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        parent => Ok(Some((parent?, name))),
    }
}

fn gone(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Each removal level buffers up to `LISTED` bytes of directory records.
const LISTED: usize = 8 << 10;

fn remove_dir(parent: &fs::File, name: &CStr, depth: usize) -> io::Result<()> {
    if depth == 0 {
        return Err(io::Error::other(format!(
            "the tree is deeper than the {TREE_DEPTH} levels a removal descends"
        )));
    }
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let dir = match sys::open_beneath(parent, name, flags, 0) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        dir => dir?,
    };
    let listed = emptied(&dir, depth)?;
    unnamed(parent, name, dir, listed)
}

/// Removes every entry of the open directory `dir` and returns whether
/// its listing reached the end. `getdents64` returns `ENOENT` for a
/// directory removed while held, which ends the listing early.
fn emptied(dir: &fs::File, depth: usize) -> io::Result<bool> {
    let mut buffer = vec![0; LISTED];
    loop {
        let filled = match sys::entries(dir, &mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            filled => filled?,
        };
        if filled == 0 {
            return Ok(true);
        }
        for entry in sys::names(&buffer[..filled]).filter(|&name| name != b"." && name != b"..") {
            let entry = CString::new(entry).map_err(io::Error::other)?;
            match sys::unlink(dir, &entry) {
                Err(error) if error.raw_os_error() == Some(libc::EISDIR) => {
                    remove_dir(dir, &entry, depth - 1)?;
                }
                result => gone(result)?,
            }
        }
    }
}

/// `unnamed` removes `name` from `parent` when `name` identifies the
/// open directory `dir` and `listed` says that `dir` is empty.
///
/// # Errors
///
/// `unnamed` propagates errors from [`named`] and returns [`unlisted`]
/// when `listed` is false and `name` still identifies `dir`.
fn unnamed(parent: &fs::File, name: &CStr, dir: fs::File, listed: bool) -> io::Result<()> {
    let drained = dir.metadata()?;
    // The lookup of the name takes the descriptor number `dir` gives up.
    drop(dir);
    if !named(parent, name, (drained.dev(), drained.ino()))? {
        return Ok(());
    }
    if !listed {
        return Err(unlisted());
    }
    gone(sys::rmdir(parent, name))
}

/// `named` returns whether `name` in `parent` identifies the entry whose
/// device and inode are `emptied`. It returns `false` for a vacant
/// `name`.
///
/// # Errors
///
/// `named` returns an error of kind `Other` when `name` identifies
/// another entry.
fn named(parent: &fs::File, name: &CStr, emptied: (u64, u64)) -> io::Result<bool> {
    match sys::present(parent, name)? {
        None => Ok(false),
        Some(found) if found == emptied => Ok(true),
        Some(_) => Err(io::Error::other(
            "another entry took the name of a directory the removal emptied",
        )),
    }
}

fn unlisted() -> io::Error {
    io::Error::other("a directory's listing ended with ENOENT while the directory keeps its name")
}

/// [`HeldDir::moved`] and [`HeldDir::exchanged`] resolve entry names
/// relative to the open directory.
#[derive(Debug)]
pub struct HeldDir(fs::File);

/// `SubDir` holds the directory found by [`HeldDir::directory`] open with
/// `O_PATH`. The handle keeps the directory's inode from reuse, so an
/// equal identity at a later read of a name gives this directory.
#[derive(Debug)]
pub struct SubDir {
    held: fs::File,
    identity: (u64, u64),
}

#[derive(Debug)]
pub enum Found {
    Vacant,
    /// The entry is a directory, which the `SubDir` holds open.
    Directory(SubDir),
    Other,
}

impl SubDir {
    pub fn identity(&self) -> (u64, u64) {
        self.identity
    }
}

fn staged(name: &super::Name) -> io::Result<CString> {
    CString::new(format!(".{}.tmp", name.as_str())).map_err(io::Error::other)
}

/// `spelled` preserves the bytes of a single entry name, including
/// non-UTF-8 bytes.
fn spelled(name: &std::ffi::OsStr) -> io::Result<CString> {
    let bytes = name.as_encoded_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    CString::new(bytes).map_err(|_| io::ErrorKind::InvalidInput.into())
}

impl HeldDir {
    /// # Errors
    ///
    /// If the last name of `path` is a symlink or another nondirectory,
    /// `open` returns the operating system's error.
    pub fn open(path: &Path) -> io::Result<Self> {
        let spelled = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        step::call(Step::Open, || sys::open_dir_nofollow(&spelled)).map(Self)
    }

    /// Moves entry `from` to the vacant name `to`.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` when `to` names an entry; both entries stay.
    pub fn moved(&self, from: &super::Name, to: &super::Name) -> io::Result<()> {
        let (from, to) = (from.as_c_str(), to.as_c_str());
        step::call(Step::Rename, || {
            sys::rename(&self.0, from, &self.0, to, true)
        })
    }

    /// Moves entry `from` to the vacant name `to` of the held directory
    /// `into`. Each name resolves relative to its own directory's handle.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` when `to` names an entry of `into`; both entries
    /// stay. `moved_to` propagates the errors of [`spelled`] for either
    /// name.
    pub fn moved_to(
        &self,
        from: &std::ffi::OsStr,
        into: &Self,
        to: &std::ffi::OsStr,
    ) -> io::Result<()> {
        let (from, to) = (spelled(from)?, spelled(to)?);
        step::call(Step::Rename, || {
            sys::rename(&self.0, &from, &into.0, &to, true)
        })
    }

    /// Entries `first` and `second` swap places atomically within the
    /// held directory.
    ///
    /// # Errors
    ///
    /// If either entry is missing, `exchanged` returns `NotFound` and
    /// leaves both names unchanged.
    pub fn exchanged(&self, first: &super::Name, second: &super::Name) -> io::Result<()> {
        let (first, second) = (first.as_c_str(), second.as_c_str());
        step::call(Step::Rename, || sys::exchange(&self.0, first, second))
    }

    pub fn read(&self, name: &super::Name, bound: u64) -> Result<Option<Vec<u8>>, Unreadable> {
        let Some(opened) = self.entry(name.as_c_str())? else {
            return Ok(None);
        };
        let bytes = capped(&opened.file, bound, 0)?.ok_or(Unreadable::Oversize)?;
        if bytes.len() as u64 != opened.len() {
            let reason = format!("{} changed its length behind its open", name.as_str());
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason).into());
        }
        Ok(Some(bytes))
    }

    pub fn replace(&self, name: &super::Name, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let staged = staged(name)?;
        gone(sys::unlink(&self.0, &staged))?;
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
        let mut file = sys::open_beneath(&self.0, &staged, flags, 0o600)?;
        file.write_all(bytes)?;
        step::call(Step::Sync, || file.sync_all())?;
        let name = name.as_c_str();
        step::call(Step::Rename, || {
            sys::rename(&self.0, &staged, &self.0, name, false)
        })?;
        let written = file.metadata()?;
        let published = step::call(Step::Check, || sys::identity(&self.0, name))?;
        if published != (written.dev(), written.ino()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "another file took the staged name ahead of its rename",
            ));
        }
        self.sync()
    }

    pub fn remove(&self, name: &super::Name) -> io::Result<()> {
        self.unlinked(name.as_c_str())
    }

    fn unlinked(&self, name: &CStr) -> io::Result<()> {
        step::call(Step::Unlink, || gone(sys::unlink(&self.0, name)))
    }

    /// A vacant `name` counts as removed.
    ///
    /// # Errors
    ///
    /// `unlink` returns `EISDIR` for a directory and propagates errors
    /// from [`spelled`].
    pub fn unlink(&self, name: &std::ffi::OsStr) -> io::Result<()> {
        self.unlinked(&spelled(name)?)
    }

    /// `rmdir` counts a vacant `name` as removed.
    ///
    /// # Errors
    ///
    /// `rmdir` returns `ENOTEMPTY` for a directory that holds an entry
    /// and `ENOTDIR` for an entry of another type, and propagates errors
    /// from [`spelled`].
    pub fn rmdir(&self, name: &std::ffi::OsStr) -> io::Result<()> {
        let name = spelled(name)?;
        step::call(Step::Unlink, || gone(sys::rmdir(&self.0, &name)))
    }

    /// `subdirectory` returns `None` when the held directory has no
    /// entry `name`.
    ///
    /// # Errors
    ///
    /// `subdirectory` returns `ENOTDIR` for a symlink or other
    /// non-directory and propagates errors from [`spelled`].
    pub fn subdirectory(&self, name: &std::ffi::OsStr) -> io::Result<Option<Self>> {
        let name = spelled(name)?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        match step::call(Step::Open, || sys::open_beneath(&self.0, &name, flags, 0)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            dir => dir.map(|dir| Some(Self(dir))),
        }
    }

    /// `regular` returns `true` for a regular file and `false` when the
    /// open of `name` finds no entry.
    pub fn regular(&self, name: &std::ffi::OsStr) -> io::Result<bool> {
        let name = spelled(name)?;
        let flags = libc::O_PATH | libc::O_NOFOLLOW;
        let entry = match step::call(Step::Open, || sys::open_beneath(&self.0, &name, flags, 0)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            entry => entry?,
        };
        let status = step::call(Step::Stat, || entry.metadata())?;
        match status.mode() & libc::S_IFMT {
            libc::S_IFREG => Ok(true),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    /// `opened` returns `None` when the open of `name` returns `NotFound`.
    pub fn opened(&self, name: &std::ffi::OsStr) -> Result<Option<Opened>, Unreadable> {
        self.entry(&spelled(name)?)
    }

    fn entry(&self, name: &CStr) -> Result<Option<Opened>, Unreadable> {
        let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_NOFOLLOW;
        let open = || sys::open_beneath(&self.0, name, flags, 0);
        opened(step::call(Step::Open, open))
    }

    pub fn names(&self) -> io::Result<Vec<std::ffi::OsString>> {
        self.names_within(usize::MAX)
    }

    /// # Errors
    ///
    /// `names_within` returns an error when the directory holds more than
    /// `bound` entries.
    pub fn names_within(&self, bound: usize) -> io::Result<Vec<std::ffi::OsString>> {
        use std::os::unix::ffi::OsStringExt;
        let names = match super::read::entries_in(&self.0, bound) {
            Ok(names) => names,
            Err(super::Error::Io(error)) => return Err(error),
            Err(error) => return Err(io::Error::other(error)),
        };
        Ok(names
            .into_iter()
            .map(std::ffi::OsString::from_vec)
            .collect())
    }

    /// `holds` compares the device and inode [`sys::present`] reads for
    /// the entry `name` with those of the directory `dir`, and returns
    /// `false` when [`sys::present`] returns `None`.
    pub fn holds(&self, name: &std::ffi::OsStr, dir: &Self) -> io::Result<bool> {
        let name = spelled(name)?;
        step::call(Step::Check, || {
            let held = dir.0.metadata()?;
            let named = sys::present(&self.0, &name)?;
            Ok(named == Some((held.dev(), held.ino())))
        })
    }

    pub fn identity(&self) -> io::Result<(u64, u64)> {
        let status = step::call(Step::Stat, || self.0.metadata())?;
        Ok((status.dev(), status.ino()))
    }

    pub fn make_dir(&self, name: &super::Name) -> io::Result<Self> {
        let (made, _) = make(&self.0, name.as_c_str(), name.as_str())?;
        self.sync()?;
        Ok(Self(made))
    }

    /// The handle of the returned [`NewDir`] keeps the new directory's
    /// device and inode from reuse, so its identity names the directory
    /// this call made for as long as the value lives.
    ///
    /// # Errors
    ///
    /// If [`HeldDir::identity`] fails after [`HeldDir::make_dir`] succeeds,
    /// `new_dir` leaves the new directory in place.
    pub fn new_dir(&self, name: &super::Name) -> io::Result<NewDir> {
        let made = self.make_dir(name)?;
        let identity = made.identity()?;
        Ok(NewDir {
            held: made.0,
            identity,
        })
    }

    pub fn remove_tree(&self, name: &super::Name) -> io::Result<()> {
        step::call(Step::Unlink, || removed(&self.0, name.as_c_str()))
    }

    /// `list` opens `name` beneath the held directory for
    /// [`ListFile::trim`] and [`ListFile::append`]. `list` creates the
    /// list when `name` is vacant.
    ///
    /// # Errors
    ///
    /// As [`list_host`].
    pub fn list(&self, name: &super::Name) -> io::Result<ListFile<'_>> {
        ListFile::beneath(self, name, true)
    }

    pub fn listed(&self, name: &super::Name) -> io::Result<Option<ListFile<'_>>> {
        match ListFile::beneath(self, name, false) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            opened => opened.map(Some),
        }
    }

    pub fn clear_staged(&self, name: &super::Name) -> io::Result<()> {
        let staged = staged(name)?;
        step::call(Step::Unlink, || gone(sys::unlink(&self.0, &staged)))
    }

    pub fn sync(&self) -> io::Result<()> {
        step::call(Step::Sync, || self.0.sync_all())
    }

    /// `sync_filesystem` flushes pending changes on the filesystem
    /// containing the held directory.
    pub fn sync_filesystem(&self) -> io::Result<()> {
        step::call(Step::SyncFilesystem, || sys::sync_filesystem(&self.0))
    }

    /// `create` makes the file `name` for reading and writing, with
    /// mode 0600.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` when `name` holds an entry, a symlink included.
    pub fn create(&self, name: &super::Name) -> io::Result<Output> {
        let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
        step::call(Step::Open, || {
            sys::open_beneath(&self.0, name.as_c_str(), flags, 0o600)
        })
        .map(Output)
    }

    /// `command` starts its child in the held directory.
    pub(crate) fn spawn_leader(
        &self,
        command: sys::Passed,
    ) -> Result<std::process::Child, sys::Unstarted> {
        sys::spawn_leader_held(command, self.0.try_clone()?)
    }

    /// `directory` resolves `name` beneath the held directory and opens
    /// the entry with `O_PATH`. It returns `None` when the held directory
    /// has no entry `name`.
    ///
    /// # Errors
    ///
    /// `directory` returns `InvalidData` when `name` resolves to a
    /// non-directory entry.
    pub fn directory(&self, name: &super::Name) -> io::Result<Option<SubDir>> {
        match self.found(name)? {
            Found::Vacant => Ok(None),
            Found::Directory(dir) => Ok(Some(dir)),
            Found::Other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is no directory", name.as_str()),
            )),
        }
    }

    /// `found` classifies a symlink at `name` as `Found::Other`, even when
    /// its target is a directory.
    pub fn found(&self, name: &super::Name) -> io::Result<Found> {
        let found = step::call(Step::Check, || {
            let flags = libc::O_PATH | libc::O_NOFOLLOW;
            let held = match sys::open_beneath(&self.0, name.as_c_str(), flags, 0) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                held => held?,
            };
            let status = held.metadata()?;
            Ok(Some((held, status)))
        })?;
        let Some((held, status)) = found else {
            return Ok(Found::Vacant);
        };
        if status.mode() & libc::S_IFMT == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a status query returned success and no file type",
            ));
        }
        if !status.is_dir() {
            return Ok(Found::Other);
        }
        let identity = (status.dev(), status.ino());
        Ok(Found::Directory(SubDir { held, identity }))
    }

    pub fn readable(&self, dir: &SubDir) -> io::Result<()> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY;
        step::call(Step::Open, || sys::open_beneath(&dir.held, c".", flags, 0)).map(drop)
    }

    pub fn create_dir(&self, name: &super::Name) -> io::Result<()> {
        step::call(Step::Mkdir, || sys::mkdir(&self.0, name.as_c_str(), 0o700))?;
        self.sync()
    }

    pub fn remove_dir(&self, name: &super::Name, dir: &SubDir) -> io::Result<()> {
        step::call(Step::Unlink, || {
            let Some(listing) = opened_known(&self.0, name.as_c_str(), dir.identity)? else {
                return Ok(());
            };
            let listed = emptied(&listing, TREE_DEPTH + 1)?;
            unnamed(&self.0, name.as_c_str(), listing, listed)
        })
    }

    /// `empty_dir` removes the entries of `dir`, opened at `name`, through
    /// [`emptied`], and returns `true` as soon as that walk reaches the end
    /// of the listing.
    /// It returns `false` when `name` is vacant at its open. It reads `name`
    /// again only when the listing of `dir` ends with `ENOENT`, and returns
    /// `false` when `name` is vacant then.
    ///
    /// # Errors
    ///
    /// When `name` identifies another directory, `empty_dir` leaves that
    /// directory and its entries in place and returns an error of kind
    /// `Other`. It returns [`unlisted`] when the listing of `dir` ends
    /// with `ENOENT` and `name` still identifies `dir`.
    pub fn empty_dir(&self, name: &super::Name, dir: &SubDir) -> io::Result<bool> {
        step::call(Step::Unlink, || {
            let Some(listing) = opened_known(&self.0, name.as_c_str(), dir.identity)? else {
                return Ok(false);
            };
            let listed = emptied(&listing, TREE_DEPTH + 1)?;
            drop(listing);
            if listed {
                return Ok(true);
            }
            match named(&self.0, name.as_c_str(), dir.identity)? {
                true => Err(unlisted()),
                false => Ok(false),
            }
        })
    }

    /// When `name` identifies `dir`, `remove_empty` removes `name` with
    /// `rmdir`, which succeeds for an empty directory alone.
    ///
    /// # Errors
    ///
    /// `remove_empty` returns `ENOTEMPTY` when `dir` holds an entry and
    /// an error of kind `Other` when `name` identifies another entry.
    /// Both errors leave `name` and the entries behind it in place.
    pub fn remove_empty(&self, name: &super::Name, dir: &SubDir) -> io::Result<()> {
        step::call(Step::Unlink, || {
            match named(&self.0, name.as_c_str(), dir.identity)? {
                true => gone(sys::rmdir(&self.0, name.as_c_str())),
                false => Ok(()),
            }
        })
    }
}

/// Whether host path `path` names an entry, a dangling symlink included.
/// Only `NotFound` counts as absence; another failed query is an error.
pub fn present_host(path: &Path) -> io::Result<bool> {
    match step::call(Step::Stat, || path.symlink_metadata()) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        status => status.map(|_| true),
    }
}

/// Whether host path `path` names a directory. An absent entry, a symlink
/// and an entry of another kind give `false`; a failed query other than
/// `NotFound` is an error.
pub fn directory_host(path: &Path) -> io::Result<bool> {
    match step::call(Step::Stat, || path.symlink_metadata()) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        status => status.map(|status| status.is_dir()),
    }
}

/// `regular_files` counts the immediate entries in `dir`. A directory,
/// symlink or special file among them causes `regular_files` to return
/// `InvalidData`.
pub fn regular_files(dir: &Path) -> io::Result<u64> {
    let file = |entry: io::Result<fs::DirEntry>| match entry?.file_type()?.is_file() {
        true => Ok(1),
        false => Err(io::ErrorKind::InvalidData.into()),
    };
    step::call(Step::List, || fs::read_dir(dir)?.map(file).sum())
}

pub fn subdirectories(dir: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    step::call(Step::List, || {
        let mut names = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                names.push(entry.file_name());
            }
        }
        Ok(names)
    })
}

/// Creates a file for writing at host path `path`, requesting mode 0600,
/// and refuses an existing entry at `path`, a symlink included.
pub fn create_host(path: &Path) -> io::Result<fs::File> {
    step::call(Step::Open, || {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
    })
}

/// A list of records, one per line, at a host path, opened once for its
/// trim and its appends. The open refuses a symlink in the path's final
/// component, and `O_NONBLOCK` lets it check a FIFO without waiting for a
/// peer. It accepts a regular file alone, and [`ListFile::trim`] and
/// [`ListFile::append`] act on the checked descriptor.
/// The open also requires a link count of 1 and takes the file's
/// exclusive `flock`, which the handle keeps: a second open of the list
/// fails with `ResourceBusy` while the first handle holds the lock.
#[derive(Debug)]
pub struct ListFile<'a> {
    file: fs::File,
    path: PathBuf,
    /// The held directory whose entry `path` names, for a list opened
    /// beneath one.
    dir: Option<&'a HeldDir>,
}

/// Opens the list at host path `path` for [`ListFile::trim`] and
/// [`ListFile::append`], creating it with mode 0600.
///
/// # Errors
///
/// `ELOOP` for a symlink at `path`; `InvalidData` when the opened file is a
/// FIFO, a device or a directory; any other failed open or status query.
/// `InvalidData` for a file whose link count differs from 1, and
/// `ResourceBusy` while another open of the list holds its `flock`.
pub fn list_host(path: &Path) -> io::Result<ListFile<'static>> {
    ListFile::open(path, true, Duration::ZERO)
}

/// [`trim_host`] and [`append_host`] return `ResourceBusy` when a lock
/// attempt still finds the list's `flock` busy after `LIST_WAIT` has
/// elapsed.
pub const LIST_WAIT: Duration = Duration::from_secs(5);

const LOCK_POLL: Duration = Duration::from_millis(10);

pub(super) fn locked(
    wait: Duration,
    mut lock: impl FnMut() -> Result<(), fs::TryLockError>,
) -> io::Result<bool> {
    let started = Instant::now();
    loop {
        match lock() {
            Ok(()) => return Ok(true),
            Err(fs::TryLockError::Error(error)) => return Err(error),
            Err(fs::TryLockError::WouldBlock) if started.elapsed() >= wait => return Ok(false),
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(LOCK_POLL),
        }
    }
}

pub(super) fn last_newline(file: &fs::File, length: u64, bound: u64) -> io::Result<Option<u64>> {
    use std::os::unix::fs::FileExt;
    let floor = length.saturating_sub(bound.saturating_add(1));
    let mut scanned = length;
    let mut bytes = [0; 1 << 16];
    while scanned > floor {
        let start = scanned.saturating_sub(bytes.len() as u64).max(floor);
        let read = &mut bytes[..(scanned - start) as usize];
        file.read_exact_at(read, start)?;
        if let Some(at) = read.iter().rposition(|&byte| byte == b'\n') {
            return Ok(Some(start + at as u64));
        }
        scanned = start;
    }
    Ok(None)
}

pub(super) fn gives(path: &Path, file: &fs::File) -> io::Result<bool> {
    let opened = file.metadata()?;
    let named = step::call(Step::Check, || match path.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        status => status.map(|status| Some((status.dev(), status.ino()))),
    })?;
    Ok(named == Some((opened.dev(), opened.ino())))
}

pub(super) fn renamed(path: &Path) -> io::Error {
    let path = path.display();
    let reason = format!("{path} gives another entry than the list this handle opened");
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// Applies [`ListFile::trim`] to the list at `path`, and returns `Ok` for
/// an open that reports `NotFound`.
///
/// # Errors
///
/// `ELOOP` for a symlink at `path`; `InvalidData` when the opened file is a
/// FIFO, a device or a directory; any other failed open, status query,
/// read, truncation or sync.
/// A status query of the opened list that reports `NotFound` returns an
/// error of kind `Other`, and the other errors of [`list_host`] apply.
pub fn trim_host(path: &Path, bound: u64) -> io::Result<()> {
    match ListFile::open(path, false, LIST_WAIT) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        opened => opened?.trim(bound),
    }
}

/// Applies [`ListFile::append`] to the list at `path`, which the call
/// creates with mode 0600 where it is absent.
///
/// # Errors
///
/// `append_host` propagates the errors of [`list_host`] and of
/// [`ListFile::append`].
pub fn append_host(path: &Path, bytes: &[u8]) -> io::Result<()> {
    ListFile::open(path, true, LIST_WAIT)?.append(bytes)
}

impl<'a> ListFile<'a> {
    fn open(path: &Path, create: bool, wait: Duration) -> io::Result<Self> {
        let file = step::call(Step::Open, || {
            OpenOptions::new()
                .read(true)
                .append(true)
                .create(create)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
                .mode(0o600)
                .open(path)
        })?;
        Self::admitted(file, path.to_owned(), None, wait)
    }

    fn beneath(dir: &'a HeldDir, name: &super::Name, create: bool) -> io::Result<Self> {
        let (created, mode) = if create {
            (libc::O_CREAT, 0o600)
        } else {
            (0, 0)
        };
        let flags = libc::O_RDWR
            | libc::O_APPEND
            | created
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | libc::O_NOCTTY;
        let file = step::call(Step::Open, || {
            sys::open_beneath(&dir.0, name.as_c_str(), flags, mode)
        })?;
        Self::admitted(
            file,
            PathBuf::from(name.as_str()),
            Some(dir),
            Duration::ZERO,
        )
    }

    fn admitted(
        file: fs::File,
        path: PathBuf,
        dir: Option<&'a HeldDir>,
        wait: Duration,
    ) -> io::Result<Self> {
        let status = match step::call(Step::Stat, || file.metadata()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(io::Error::other(error));
            }
            status => status?,
        };
        let refused = |reason: String| Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        if !status.is_file() {
            return refused(format!("{} opens as no regular file", path.display()));
        }
        let links = std::os::unix::fs::MetadataExt::nlink(&status);
        if links != 1 {
            return refused(format!("{} has {links} links", path.display()));
        }
        if !locked(wait, || file.try_lock())? {
            let reason = format!("{} is open as a list elsewhere", path.display());
            return Err(io::Error::new(io::ErrorKind::ResourceBusy, reason));
        }
        let list = Self { file, path, dir };
        if !wait.is_zero() {
            list.standing().map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => io::Error::other(error),
                _ => error,
            })?;
        }
        Ok(list)
    }

    /// The directory sync makes the list's directory entry durable after
    /// an append to an empty file.
    fn named(&self) -> io::Result<()> {
        match self.dir {
            Some(dir) => dir.sync(),
            None => sync_parent(&self.path),
        }
    }

    fn standing(&self) -> io::Result<()> {
        let named = match self.dir {
            None => gives(&self.path, &self.file)?,
            Some(dir) => {
                let name = CString::new(self.path.as_os_str().as_encoded_bytes())
                    .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
                let opened = self.file.metadata()?;
                let named = step::call(Step::Check, || sys::present(&dir.0, &name))?;
                named == Some((opened.dev(), opened.ino()))
            }
        };
        match named {
            true => Ok(()),
            false => Err(renamed(&self.path)),
        }
    }

    /// If an interrupted append leaves a trailing partial record, `trim`
    /// removes it and syncs the new length, so the next append starts a
    /// line of its own.
    ///
    /// # Errors
    ///
    /// Any failed status query, read, truncation or sync.
    /// `trim` returns `InvalidData` when the trailing partial record holds
    /// more than `bound` bytes; the list keeps every byte.
    pub fn trim(&mut self, bound: u64) -> io::Result<()> {
        let file = &self.file;
        let length = step::call(Step::Stat, || file.metadata())?.len();
        let end = match last_newline(file, length, bound)? {
            Some(at) => at + 1,
            None if length <= bound => 0,
            None => {
                let path = self.path.display();
                let reason = format!("the last record of {path} passes {bound} bytes");
                return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
            }
        };
        if end == length {
            return Ok(());
        }
        file.set_len(end)?;
        step::call(Step::Sync, || file.sync_all())
    }

    pub fn read(&self, bound: u64) -> Result<Vec<u8>, Unreadable> {
        use std::os::unix::fs::FileExt;
        let file = &self.file;
        let length = step::call(Step::Stat, || file.metadata())?.len();
        if length > bound {
            return Err(Unreadable::Oversize);
        }
        let mut bytes = vec![0; usize::try_from(length).map_err(io::Error::other)?];
        step::call(Step::Read, || file.read_exact_at(&mut bytes, 0))?;
        if file.read_at(&mut [0], length)? != 0 {
            let path = self.path.display();
            let reason = format!("{path} grew during its read");
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason).into());
        }
        Ok(bytes)
    }

    pub fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.append_within(bytes, u64::MAX)
    }

    pub fn sync(&self) -> io::Result<()> {
        step::call(Step::Sync, || self.file.sync_all())?;
        self.named()?;
        self.standing()
    }

    /// # Errors
    ///
    /// `append_within` propagates the same I/O errors as
    /// [`ListFile::append`]. It returns `InvalidData`, with the list
    /// unchanged, if the list and `bytes` together hold more than `bound`
    /// bytes.
    pub fn append_within(&mut self, bytes: &[u8], bound: u64) -> io::Result<()> {
        use std::os::unix::fs::FileExt;
        let file = &self.file;
        let length = step::call(Step::Stat, || file.metadata())?.len();
        if length.saturating_add(bytes.len() as u64) > bound {
            let path = self.path.display();
            let reason = format!("{path} would pass {bound} bytes");
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        if length > 0 {
            let mut last = [0];
            file.read_exact_at(&mut last, length - 1)?;
            if last != *b"\n" {
                let path = self.path.display();
                let reason = format!("{path} ends in a partial record, which a trim cuts");
                return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
            }
        }
        let appended = super::publish::write_all(file, bytes)
            .and_then(|()| step::call(Step::Sync, || file.sync_all()))
            .and_then(|()| if length == 0 { self.named() } else { Ok(()) })
            .and_then(|()| self.standing());
        let Err(error) = appended else {
            return Ok(());
        };
        let undone = file
            .set_len(length)
            .and_then(|()| step::call(Step::Sync, || file.sync_all()));
        match undone {
            Ok(()) => Err(error),
            Err(kept) => Err(io::Error::new(
                error.kind(),
                format!("{error}; the partial append may stay, since undoing it failed: {kept}"),
            )),
        }
    }

    #[cfg(test)]
    pub(crate) fn duplicate(&self) -> io::Result<fs::File> {
        self.file.try_clone()
    }
}

impl Drop for ListFile<'_> {
    // `unlock` releases the `flock` for every copy of the descriptor, so
    // another `list_host` call can acquire the lock while a forked child
    // still holds its descriptor.
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
