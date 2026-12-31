//! `State` holds the state directory open from its admission.
//! `State` reaches every entry relative to the held directory descriptor.
//! Admission opens the state directory with `O_NOFOLLOW` on the final path component.
//! Admission requires a directory of mode 0700 owned by the effective user.
//! Admission locks the directory exclusively before checking that it is empty.
//! `Locked` holds the directory from that check until `Locked::probed` returns the `State`.
//! `Locked::probed` repeats the owner, mode and emptiness checks and returns an error before
//! creating the probe if one fails.
//! Admission then makes one probe file, moves it with the rename that each removal starts with,
//! and unlinks it: a directory whose file system refuses that rename is refused ahead of `fio-run`.
//! `State` creates each file with `O_EXCL` and `O_NOFOLLOW`.
//! A read opens the entry with `O_PATH` and `O_NOFOLLOW` and requires a regular file.
//! The command reopens the verified file through its descriptor, reads it, and syncs it.

use std::ffi::{CStr, CString};
use std::fmt;
use std::fs::{self, File, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::measure::sha256;

pub(super) const SAMPLES: &str = "cell-samples";
pub(super) const RECORD: &str = "cell-record";
pub(super) const JOB: &str = "cell-job";
pub(super) const RECEIPT: &str = "cell-receipt";
pub(super) const WORKLOAD: &str = "cell-workload";
pub(super) const TARGETS: &str = "cell-targets";

const PROBE: &str = "cell-probe";
const PROBED: &str = "cell-probe.moved";

const STATE_MODE: u32 = 0o700;
const COPY_MODE: u32 = 0o400;
const RECORD_MODE: u32 = 0o600;

/// Each raw call supplies six `Word` arguments because musl's `syscall` reads all six.
type Word = libc::c_long;
const NOREPLACE: Word = libc::RENAME_NOREPLACE as Word;

pub(super) struct State {
    path: PathBuf,
    held: File,
    /// The unlink of a file at its `.withdrawn` name, the last step of `retire`.
    unlink: Unlink,
}

/// `Locked` holds the state directory between its lock and its probe: the directory is open,
/// owned by the effective user at mode 0700 and locked exclusively. `Locked::of` checks for
/// emptiness before returning. The lock stands until the `Locked`, or the `State` that
/// `probed` returns, is dropped.
pub(super) struct Locked(State);

/// `Unretired` is the refusal of `retire`, stated by `error`. `aside` is the `.withdrawn` name
/// where the unlink failed behind the move: the file stands there unless that unlink took
/// effect. Every other refusal leaves `aside` empty.
struct Unretired {
    aside: Option<String>,
    error: io::Error,
}

impl fmt::Display for Unretired {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(text)
    }
}

pub(super) type Synced<'s> = &'s dyn Fn(&File) -> io::Result<()>;

type Rename<'r> = &'r dyn Fn(&File, &str, &str) -> io::Result<()>;

type Unlink = fn(&File, &str) -> io::Result<()>;

pub(super) type Go<'g> = &'g dyn Fn() -> io::Result<()>;

fn named(name: &str) -> io::Result<CString> {
    CString::new(name).map_err(|_| io::ErrorKind::InvalidInput.into())
}

fn procfs_name(held: &File) -> String {
    format!("/proc/self/fd/{}", held.as_raw_fd())
}

const READ_BYTES: usize = 1 << 16;

fn taken(mut source: impl Read, go: Go<'_>) -> io::Result<Vec<u8>> {
    let (mut bytes, mut chunk) = (Vec::new(), vec![0_u8; READ_BYTES]);
    loop {
        go()?;
        match source.read(&mut chunk) {
            Ok(0) => return Ok(bytes),
            Ok(count) => bytes.extend_from_slice(chunk.get(..count).unwrap_or_default()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

fn written(mut file: &File, bytes: &[u8], go: Go<'_>) -> io::Result<()> {
    let mut rest = bytes;
    while !rest.is_empty() {
        go()?;
        match file.write(rest) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => rest = rest.get(count..).unwrap_or_default(),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Callers must open `pinned` with `O_PATH` so `read_through` can verify the file type before
/// the open for reading.
fn read_through(
    pinned: &File,
    subject: &str,
    limit: u64,
    go: Go<'_>,
) -> Result<(File, Vec<u8>), String> {
    let unread = |error: io::Error| format!("{subject}: {error}");
    go().map_err(unread)?;
    let meta = pinned.metadata().map_err(unread)?;
    if !meta.is_file() {
        return Err(format!("{subject} is no regular file"));
    }
    let length = meta.len();
    if length > limit {
        return Err(format!("{subject} holds more than {limit} bytes"));
    }
    go().map_err(unread)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(procfs_name(pinned))
        .map_err(unread)?;
    go().map_err(unread)?;
    let read = file.metadata().map_err(unread)?;
    if !read.is_file() || (read.dev(), read.ino()) != (meta.dev(), meta.ino()) {
        return Err(format!(
            "{subject} opens as another file than the one checked"
        ));
    }
    let bytes = taken((&file).take(length.saturating_add(1)), go).map_err(unread)?;
    let read = bytes.len() as u64;
    match read.cmp(&length) {
        std::cmp::Ordering::Equal => Ok((file, bytes)),
        std::cmp::Ordering::Less => Err(format!(
            "{subject} yields {read} bytes where it reported {length}"
        )),
        std::cmp::Ordering::Greater => Err(format!(
            "{subject} yields more than the {length} bytes it reported"
        )),
    }
}

pub(super) fn file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let pinned = pinned(path).map_err(|error| error.to_string())?;
    read_through(&pinned, "the file", limit, &|| Ok(())).map(|(_, bytes)| bytes)
}

/// If the final path component is a symlink, the descriptor refers to the symlink itself.
pub(super) fn pinned(path: &Path) -> io::Result<File> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    opened_at(None, &name, libc::O_PATH, 0)
}

/// If `name` names a symlink, `identity` identifies the link itself.
fn identity(directory: &File, name: &str) -> io::Result<(u64, u64)> {
    let name = named(name)?;
    let mut status = std::mem::MaybeUninit::<libc::stat>::zeroed();
    let (at, flags) = (directory.as_raw_fd(), libc::AT_SYMLINK_NOFOLLOW);
    // SAFETY: `name` is a NUL-terminated string this function owns, and `status` is writable
    // storage for one `stat` that outlives the call.
    if unsafe { libc::fstatat(at, name.as_ptr(), status.as_mut_ptr(), flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstatat` returned 0, so it filled `status`.
    let status = unsafe { status.assume_init() };
    Ok((status.st_dev, status.st_ino))
}

fn own(directory: &File, name: &str, file: &File) -> io::Result<bool> {
    let made = file.metadata()?;
    Ok(identity(directory, name)? == (made.dev(), made.ino()))
}

fn opened(directory: &File, name: &str, flags: libc::c_int, mode: u32) -> io::Result<File> {
    opened_at(Some(directory), &named(name)?, flags, mode)
}

fn opened_at(
    directory: Option<&File>,
    name: &CStr,
    flags: libc::c_int,
    mode: u32,
) -> io::Result<File> {
    let at = directory.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd);
    let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    // SAFETY: `name` is a NUL-terminated string the caller keeps alive throughout the call, and
    // `openat` reads that string alone. `at` is `AT_FDCWD` or the descriptor of `directory`,
    // which the borrow keeps open throughout the call.
    let descriptor = unsafe { libc::openat(at, name.as_ptr(), flags, mode) };
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `descriptor` is the open descriptor `openat` returned, and the file alone owns it.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(descriptor) }))
}

fn removed(directory: &File, name: &str) -> io::Result<()> {
    let name = named(name)?;
    // SAFETY: `name` is a NUL-terminated string this function owns.
    match unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn linked(directory: &File, file: &File, to: &str) -> io::Result<()> {
    let (from, to) = (named(&procfs_name(file))?, named(to)?);
    let (at, follow) = (directory.as_raw_fd(), libc::AT_SYMLINK_FOLLOW);
    // SAFETY: `from` and `to` are NUL-terminated strings this function owns.
    match unsafe { libc::linkat(libc::AT_FDCWD, from.as_ptr(), at, to.as_ptr(), follow) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn renamed(directory: &File, from: &str, to: &str) -> io::Result<()> {
    let (from, to) = (named(from)?, named(to)?);
    let at = Word::from(directory.as_raw_fd());
    let (flags, unused): (Word, Word) = (NOREPLACE, 0);
    // SAFETY: `from` and `to` are NUL-terminated strings this function owns until the call
    // returns, passed as the pointers `renameat2` reads; the other words pass by value. The
    // kernel's `renameat2` reads the first five words.
    let moved = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            at,
            from.as_ptr() as Word,
            at,
            to.as_ptr() as Word,
            flags,
            unused,
        )
    };
    match moved {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

impl Locked {
    pub(super) fn of(path: &Path) -> Result<Locked, String> {
        let named = |error: io::Error| format!("the state directory {path:?}: {error}");
        let text = path.as_os_str().as_encoded_bytes();
        let last = text.rsplit(|byte| *byte == b'/').next().unwrap_or_default();
        if last.is_empty() || last == b"." || last == b".." {
            return Err(format!(
                "the state directory {path:?} ends in no name of its own: the command opens \
                 the path's last name with no link followed"
            ));
        }
        let held = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(named)?;
        let state = State {
            path: path.to_owned(),
            held,
            unlink: removed,
        };
        state.private()?;
        // SAFETY: `state` keeps the directory descriptor valid throughout `flock`.
        if unsafe { libc::flock(state.held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let error = io::Error::last_os_error();
            return Err(match error.kind() {
                io::ErrorKind::WouldBlock => format!(
                    "the state directory {path:?} is locked: another run holds it until it ends"
                ),
                _ => named(error),
            });
        }
        state.empty()?;
        state.stands()?;
        Ok(Locked(state))
    }

    pub(super) fn home(&self) -> String {
        self.0.home()
    }

    pub(super) fn probed(self, go: Go<'_>) -> Result<State, String> {
        self.probed_by(go, &renamed)
    }

    fn probed_by(self, go: Go<'_>, rename: Rename<'_>) -> Result<State, String> {
        let state = self.0;
        state.private()?;
        state.empty()?;
        state.stands()?;
        state.probed(go, rename)?;
        Ok(state)
    }
}

impl State {
    fn private(&self) -> Result<(), String> {
        let path = &self.path;
        let named = |error: io::Error| format!("the state directory {path:?}: {error}");
        let meta = self.held.metadata().map_err(named)?;
        // SAFETY: `geteuid` takes no argument and always succeeds.
        let user = unsafe { libc::geteuid() };
        match meta.uid() == user && meta.mode() & 0o7777 == STATE_MODE {
            true => Ok(()),
            false => Err(format!(
                "the state directory {path:?} is owned by user {} with mode {:o}: it must be a \
                 directory of user {user} with mode {STATE_MODE:o}",
                meta.uid(),
                meta.mode() & 0o7777
            )),
        }
    }

    fn empty(&self) -> Result<(), String> {
        let path = &self.path;
        let named = |error: io::Error| format!("the state directory {path:?}: {error}");
        let mut entries = fs::read_dir(procfs_name(&self.held)).map_err(named)?;
        match entries.next() {
            None => Ok(()),
            Some(entry) => Err(format!(
                "the state directory {path:?} holds {:?}: a raw measure starts in an empty \
                 state directory",
                entry.map_err(named)?.file_name()
            )),
        }
    }

    /// `probed` creates `PROBE`, moves it to `PROBED` with `rename` and unlinks the file under
    /// the name it then holds. `retire` starts each removal with the same rename, so a
    /// directory whose file system refuses it is refused here. A name that reads as another
    /// file than the probe stays as it is. The reading of a name and its unlink are two steps,
    /// as in `retire`.
    fn probed(&self, go: Go<'_>, rename: Rename<'_>) -> Result<(), String> {
        let path = &self.path;
        let unmade = |error: io::Error| {
            format!("the state directory {path:?} takes no probe file {PROBE}: {error}")
        };
        go().map_err(unmade)?;
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
        let file = opened(&self.held, PROBE, flags, RECORD_MODE).map_err(unmade)?;
        let unmoved = |error: io::Error| match error.kind() {
            io::ErrorKind::AlreadyExists => format!(
                "the state directory {path:?}: the rename of the probe finds {PROBED} taken: \
                 {error}"
            ),
            _ => format!(
                "the state directory {path:?} takes no rename that refuses a name which holds \
                 an entry (renameat2 with RENAME_NOREPLACE), and each removal of a file the \
                 command makes starts with one: {error}"
            ),
        };
        let moved = match go() {
            Ok(()) => rename(&self.held, PROBE, PROBED).map_err(unmoved),
            Err(error) => Err(format!("the state directory {path:?}: {error}")),
        };
        let cleared = [PROBE, PROBED].into_iter().try_for_each(|name| {
            let left = |error: io::Error| format!("the probe file {name} is not removed: {error}");
            match own(&self.held, name, &file) {
                Ok(true) => removed(&self.held, name).map_err(left),
                Ok(false) => Err(format!(
                    "{name} holds another file than the probe, and that entry stays as it is"
                )),
                Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(left(error)),
            }
        });
        match (moved, cleared) {
            (moved, Ok(())) => moved,
            (Ok(()), Err(left)) => Err(format!("the state directory {path:?}: {left}")),
            (Err(reason), Err(left)) => Err(format!("{reason}; {left}")),
        }
    }

    pub(super) fn stands(&self) -> Result<(), String> {
        let path = &self.path;
        let named = |error: io::Error| format!("the state directory {path:?}: {error}");
        let (at, held) = (
            fs::symlink_metadata(path).map_err(named)?,
            self.held.metadata().map_err(named)?,
        );
        match (at.dev(), at.ino()) == (held.dev(), held.ino()) {
            true => Ok(()),
            false => Err(format!(
                "the state directory {path:?} names another directory than the one admitted"
            )),
        }
    }

    pub(super) fn home(&self) -> String {
        procfs_name(&self.held)
    }

    fn create(&self, name: &str, mode: u32, go: Go<'_>) -> io::Result<File> {
        go()?;
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
        let file = opened(&self.held, name, flags, mode)?;
        let moded = go().and_then(|()| file.set_permissions(Permissions::from_mode(mode)));
        let Err(error) = moded else {
            return Ok(file);
        };
        Err(match self.retire(name, &file) {
            Ok(()) => error,
            Err(left) => io::Error::other(format!("{error}; {name} is not removed: {left}")),
        })
    }

    pub(super) fn read(&self, name: &str, limit: u64, go: Go<'_>) -> Result<Vec<u8>, String> {
        self.synced_read(name, limit, go, &File::sync_all)
    }

    fn synced_read(
        &self,
        name: &str,
        limit: u64,
        go: Go<'_>,
        synced: Synced<'_>,
    ) -> Result<Vec<u8>, String> {
        let unread = |error: io::Error| format!("{name}: {error}");
        go().map_err(unread)?;
        let pinned = opened(&self.held, name, libc::O_PATH, 0).map_err(unread)?;
        let (file, bytes) = read_through(&pinned, name, limit, go)?;
        let unsynced = |error: io::Error| format!("{name} is not synced: {error}");
        go().map_err(unsynced)?;
        synced(&file).map_err(unsynced)?;
        Ok(bytes)
    }

    pub(super) fn copy(&self, name: &str, bytes: &[u8], go: Go<'_>) -> Result<String, String> {
        let unmade = |error: io::Error| format!("{name}: {error}");
        let file = self.create(name, COPY_MODE, go).map_err(unmade)?;
        let written = written(&file, bytes, go)
            .and_then(|()| go())
            .and_then(|()| file.sync_all());
        let copied = written
            .map_err(unmade)
            .and_then(|()| self.read(name, bytes.len() as u64, go))
            .and_then(|read| {
                let own = go().and_then(|()| own(&self.held, name, &file));
                match own.map_err(unmade)? && read == bytes {
                    true => Ok(sha256::hex(&read)),
                    false => Err(format!("{name} holds other bytes than the ones admitted")),
                }
            });
        copied.map_err(|reason| match self.retire(name, &file) {
            Ok(()) => format!("{reason}; the copy is removed again"),
            Err(left) => format!("{reason}; the copy is not removed: {left}"),
        })
    }

    /// `retire` removes `name` where it holds `file`: it moves the name to `<name>.withdrawn`,
    /// reads the entry there and unlinks that name where the entry is `file`. The reading and
    /// the unlink are two steps, so the unlink removes an entry that another writer puts at
    /// `<name>.withdrawn` between them. Where the unlink fails, `file` stays at
    /// `<name>.withdrawn` and the refusal names that name. An entry that reads as another file
    /// ahead of the move stays at `name`. One that reads so at `<name>.withdrawn` goes back to
    /// `name` where the move back succeeds and stays at `<name>.withdrawn` where it fails.
    fn retire(&self, name: &str, file: &File) -> Result<(), Unretired> {
        let aside = format!("{name}.withdrawn");
        let unmoved = |error: io::Error| Unretired { aside: None, error };
        self.set_aside(name, &aside, file).map_err(unmoved)?;
        (self.unlink)(&self.held, &aside).map_err(|error| Unretired {
            error: io::Error::other(format!("{aside} is not unlinked: {error}")),
            aside: Some(aside),
        })
    }

    /// `set_aside` is the move of `retire`: it returns `Ok` once `aside` reads as `file`.
    fn set_aside(&self, name: &str, aside: &str, file: &File) -> io::Result<()> {
        if !own(&self.held, name, file)? {
            return Err(io::Error::other(format!(
                "{name} holds another file than the one written, and that entry stays as it is"
            )));
        }
        renamed(&self.held, name, aside)?;
        let taken = match own(&self.held, aside, file) {
            Ok(true) => return Ok(()),
            Ok(false) => "the name holds another file than the one written".to_owned(),
            Err(error) => error.to_string(),
        };
        Err(io::Error::other(match renamed(&self.held, aside, name) {
            Ok(()) => format!("{taken}; that entry stands at {name} again"),
            Err(error) => format!("{taken}; that entry now stands at {aside}: {error}"),
        }))
    }

    /// `vacant` holds where none of four names holds an entry: `name`, its staging name
    /// `<name>.tmp`, and `<name>.withdrawn` and `<name>.tmp.withdrawn`, where `retire` leaves
    /// the file of each whose unlink fails. A name whose status does not read is an error.
    pub(super) fn vacant(&self, name: &str) -> io::Result<bool> {
        let absent = |name: &str| match identity(&self.held, name) {
            Ok(_) => Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error),
        };
        let unused = |name: &str| -> io::Result<bool> {
            Ok(absent(name)? && absent(&format!("{name}.withdrawn"))?)
        };
        Ok(unused(name)? && unused(&format!("{name}.tmp"))?)
    }

    /// `published` installs `bytes` at `name` and syncs the directory with `synced`, behind the
    /// link and behind a withdrawal. A withdrawal whose unlink fails behind its move syncs that
    /// move: its refusal names `<name>.withdrawn` as the name that may stand, and `name` as well
    /// where that sync fails or `go` refuses it.
    ///
    /// After a withdrawal unlinks `name`, `published` calls `go` and, if `go` succeeds,
    /// `synced(held)`, whatever the removal of `<name>.tmp` returned. If removing `<name>.tmp`
    /// fails and either `go` or `synced` fails, `published` reports the removal error before
    /// the `go` or `synced` error.
    pub(super) fn published(
        &self,
        name: &str,
        bytes: &[u8],
        synced: Synced<'_>,
        go: Go<'_>,
    ) -> Result<(), String> {
        go().map_err(|error| format!("{name}: {error}"))?;
        self.stands()?;
        let staging = format!("{name}.tmp");
        let file = self
            .create(&staging, RECORD_MODE, go)
            .map_err(|error| format!("{staging}: {error}"))?;
        let held = &self.held;
        let unstaged = |error: io::Error| match self.retire(&staging, &file) {
            Ok(()) => format!("{name}: {error}"),
            Err(left) => format!("{name}: {error}; {staging} is not removed: {left}"),
        };
        let written = written(&file, bytes, go)
            .and_then(|()| go())
            .and_then(|()| file.sync_all())
            .and_then(|()| go())
            .and_then(|()| own(held, &staging, &file));
        match written {
            Ok(true) => {}
            Ok(false) => {
                return Err(format!(
                    "{name}: {staging} holds another file than the one written, and that \
                     entry stays as it is"
                ));
            }
            Err(error) => return Err(unstaged(error)),
        }
        go().map_err(unstaged)?;
        let foreign = || {
            format!("{name} holds another file than the one written, and that entry stays as it is")
        };
        let stated = |left: Unretired| left.error;
        let cleared = || match own(held, &staging, &file) {
            Ok(true) => self.retire(&staging, &file).map_err(stated),
            Ok(false) => Ok(()),
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
        let moved = linked(held, &file, name);
        // A link that reports an error can have installed the file, and that file is this
        // call's to remove: the reading behind such a link runs whatever `go` returns.
        let read = match &moved {
            Ok(()) => go().and_then(|()| own(held, name, &file)),
            Err(_) => own(held, name, &file),
        };
        let confirmed = match (moved, read) {
            (Ok(()), Ok(true)) => self
                .retire(&staging, &file)
                .map_err(stated)
                .and_then(|()| go())
                .and_then(|()| synced(held))
                .and_then(|()| go())
                .and_then(|()| self.stands().map_err(io::Error::other))
                .and_then(|()| go())
                .and_then(|()| own(held, name, &file)),
            (Ok(()), Ok(false)) => {
                return Err(match cleared() {
                    Ok(()) => foreign(),
                    Err(left) => format!("{}; {staging} is not removed: {left}", foreign()),
                });
            }
            (Ok(()), Err(error)) | (Err(error), Ok(true)) => Err(error),
            (Err(error), Ok(false)) => return Err(unstaged(error)),
            (Err(error), Err(absent)) if absent.kind() == io::ErrorKind::NotFound => {
                return Err(unstaged(error));
            }
            (Err(error), Err(unread)) => {
                return Err(format!(
                    "{}; the entry at {name} is not read: {unread}, so {name} may stand",
                    unstaged(error)
                ));
            }
        };
        let error = match confirmed {
            Ok(true) => return Ok(()),
            Ok(false) => return Err(foreign()),
            Err(error) => error,
        };
        let unsynced =
            |error: io::Error| io::Error::other(format!("its removal is not synced: {error}"));
        let retired = self.retire(name, &file);
        // The installed entry may stand at the `.withdrawn` name behind an unlink that fails.
        let aside = retired.as_ref().err().and_then(|left| left.aside.clone());
        let staged =
            cleared().map_err(|left| io::Error::other(format!("{staging} is not removed: {left}")));
        let both =
            |first: io::Error, second: io::Error| io::Error::other(format!("{first}; {second}"));
        let withdrawn = match (retired.map_err(stated), staged) {
            (Ok(()), staged) => {
                let synced = go().and_then(|()| synced(held)).map_err(unsynced);
                match (staged, synced) {
                    (Ok(()), synced) => synced,
                    (Err(staged), Ok(())) => {
                        return Err(format!(
                            "{name}: {error}; the installed entry is removed again; {staged}"
                        ));
                    }
                    (Err(first), Err(second)) => Err(both(first, second)),
                }
            }
            (Err(first), Ok(())) => Err(first),
            (Err(first), Err(second)) => Err(both(first, second)),
        };
        let left = match withdrawn {
            Ok(()) => {
                return Err(format!(
                    "{name}: {error}; the installed entry is removed again"
                ));
            }
            Err(left) => left,
        };
        // The sync behind a move whose unlink failed puts the move on the disk, so the entry
        // stands at `name` behind a crash only where that sync did not succeed.
        let stands = match aside {
            None => format!("{left}, so {name} may stand"),
            Some(aside) => match go().and_then(|()| synced(held)) {
                Ok(()) => format!("{left}, so {aside} may stand"),
                Err(cause) => format!(
                    "{left}; its move is not synced: {cause}, so {aside} may stand, and {name} \
                     where the move did not reach the disk"
                ),
            },
        };
        Err(format!(
            "{name}: {error}; the installed entry is not removed for certain: {stands}"
        ))
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
