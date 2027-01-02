//! `move_kept` moves each entry at a staging name of a state directory to a `.legacy` name in the same
//! directory for `kestrike-bind --move-kept`.
//!
//! [`staging_names`] lists staging names for the owner lock's records, a hosted client's `ready` and `end`,
//! and an owner's `host.key` and `assignment` in the state directory, plus the keyed records, the label record
//! and the watermark in `soak-store`.
//!
//! - HELD-FROM-READ-TO-SYNC: a run acquires the state directory's owner lock before its first listing and
//!   holds it through its last directory sync, with the store directory's lock beside it where `soak-store`
//!   is a directory. While the run holds either exclusive lock, another process attempting to acquire that
//!   lock receives a refusal. The run refuses to proceed if another process holds either required lock.
//! - ONE-CHANGE: a run's one change to a directory entry is a `renameat2` with `RENAME_NOREPLACE` inside the
//!   entry's own directory, from the staging name to a `.legacy` name that linked nothing. The lock file is
//!   the one file a run opens for writing. Each other open is a pin with `O_PATH | O_NOFOLLOW`, a read-only
//!   open of a pinned regular file, or a read-only open of a directory.
//! - PINNED: a run takes one `O_PATH | O_NOFOLLOW` pin per entry and reads the file type, UID, link count,
//!   size, device and inode through that descriptor. It renames the entry only while the staging name links
//!   the pinned file. After the rename, the run verifies that the `.legacy` name refers to the pinned file
//!   and that the staging name is absent.
//! - REFUSED-WHOLE: the run pins and checks every listed entry in both directories before the first rename.
//!   If the run returns [`Unmoved::Refused`], every listed entry retains its staging name.
//! - SYNCED: a run returns `Ok` only after syncing every directory it listed, including directories with zero
//!   listed entries. Those syncs make an earlier run's unsynced renames durable by the time the next run
//!   returns `Ok`.
//! - FOLLOWED-LINK: a symbolic link stays under its staging name where a soak's receipt check reads the
//!   link's target under the `.legacy` name as well: at each name of `soak-store`, and in the state directory
//!   at each name [`digested`] accepts. The run ends `Unmoved::Refused` and names the link.

use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{self, Read as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::os::unix::ffi::{OsStrExt, OsStringExt as _};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::binder::{BindError, StateDirFault, StateDirRefusal, Trusted, escaped_path};
use super::canonical_number;
use super::held_directory::{HeldDirectory, Misplaced, reopened};
use super::lock::{OwnerLock, owner_record};
use super::mappings::{Mappings, staged_record, staging_name, staging_names};
use super::record_step::{RecordStep, step};
use super::{ASSIGNMENT_NAME, HOST_KEY_NAME};
use crate::native::hosted::state_record;
use crate::soak::store::{DirectoryLock, shard_record, store_record};
use crate::soak::{STORE_DIR, digested};
use crate::storage::store::FileLog;

pub const ESCALATE: &str = "escalate with this output to the owner of the host's bindings";

/// The run hashes regular files up to this size in bytes.
const DIGEST_BYTES: u64 = 16 << 20;

/// A run tries `<name>.legacy`, then `<name>.2.legacy` through `<name>.99.legacy`.
const LEGACY_NAMES: u32 = 99;

const LEGACY: &str = ".legacy";

const LINK_STEPS: u32 = 40;

struct Entry {
    kind: &'static str,
    user: u32,
    names: u64,
    bytes: u64,
    device: u64,
    inode: u64,
    digest: Sha,
}

enum Sha {
    Unasked,
    Read(String),
    Unread(String),
}

impl std::fmt::Display for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            kind,
            user,
            names,
            bytes,
            device,
            inode,
            digest,
        } = self;
        write!(
            f,
            "{kind}, user {user}, names {names}, bytes {bytes}, device {device}, inode {inode}"
        )?;
        match digest {
            Sha::Unasked => Ok(()),
            Sha::Read(hex) => write!(f, ", sha256 {hex}"),
            Sha::Unread(why) => write!(f, ", sha256 unread ({why})"),
        }
    }
}

impl Entry {
    fn read(name: &OsStr, pin: &File, meta: &Metadata) -> Self {
        let kind = meta.file_type();
        let kind = match () {
            () if kind.is_file() => "regular file",
            () if kind.is_dir() => "directory",
            () if kind.is_symlink() => "symbolic link",
            () if kind.is_fifo() => "FIFO",
            () if kind.is_socket() => "socket",
            () if kind.is_block_device() => "block device",
            () => "character device",
        };
        Self {
            kind,
            user: meta.uid(),
            names: meta.nlink(),
            bytes: meta.len(),
            device: meta.dev(),
            inode: meta.ino(),
            digest: Sha::of(name, pin, meta),
        }
    }
}

impl Sha {
    fn of(name: &OsStr, pin: &File, meta: &Metadata) -> Self {
        if !meta.is_file() {
            return Self::Unasked;
        }
        let bytes = meta.len();
        if bytes > DIGEST_BYTES {
            return Self::Unread(format!("{bytes} bytes pass the bound of {DIGEST_BYTES}"));
        }
        let read = reopened(name, pin, false).and_then(|file| {
            let mut digest = Sha256::new();
            let mut taken = file.take(DIGEST_BYTES + 1);
            let count = io::copy(&mut taken, &mut Hashed(&mut digest))?;
            Ok((super::wc::hex(digest.finalize()), count))
        });
        match read {
            Ok((hex, count)) if count == bytes => Self::Read(hex),
            Ok((_, count)) => Self::Unread(format!("{count} bytes read of a file of {bytes}")),
            Err(error) => Self::Unread(error.to_string()),
        }
    }
}

struct Hashed<'d>(&'d mut Sha256);

impl io::Write for Hashed<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Moved {
    directory: PathBuf,
    name: OsString,
    to: OsString,
    read: Entry,
}

impl std::fmt::Display for Moved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            directory,
            name,
            to,
            read,
        } = self;
        write!(
            f,
            "moved the staging entry {name:?} to {to:?} in {}: {read}",
            quoted(directory)
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unmoved {
    /// The run stopped before the first rename. Each string contains one line: a refusal code, a skipped
    /// entry and its cause, or the next action.
    Refused(Vec<String>),
    /// The run stopped after this many renames. The string contains the line of the step that stopped it.
    Stopped(usize, String),
}

struct Listed<'d> {
    directory: &'d HeldDirectory,
    shown: PathBuf,
    records: &'d dyn Fn(&[u8]) -> bool,
    followed: &'d dyn Fn(&[u8]) -> bool,
    swept: &'d Swept,
}

type Swept = dyn Fn(&HeldDirectory, &OsStr, &File, &Metadata) -> Result<bool, String>;

const WATERMARK: &str = "watermark";
const EMPTY_STORE: &str = "the store holds neither a watermark nor a shard record, so the store's next open would start a new watermark";

fn log_sweeps(
    store: &HeldDirectory,
    name: &OsStr,
    pin: &File,
    meta: &Metadata,
) -> Result<bool, String> {
    let staged = [WATERMARK.as_bytes(), super::STAGING_SUFFIX.as_bytes()].concat();
    let spelled = name.as_bytes() == staged;
    if !name.as_bytes().eq_ignore_ascii_case(&staged) || !meta.is_file() || meta.len() == 0 {
        return Ok(false);
    }
    let unread = |error: io::Error| format!("its judgment failed: {error}");
    let absent = |name: &str| match store.link_metadata(OsStr::new(name)) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(unread(error)),
    };
    // A stage that the store's sweep keeps without reading its marks. It moves only beside a live name, since it can
    // hold the store's last marks.
    let unproved = |why: String| match absent(WATERMARK)? && absent(&shard_record())? {
        true => Err(format!("{why}, so its marks go unread, and {EMPTY_STORE}")),
        false => Ok(false),
    };
    if !spelled {
        return unproved("no build stages a watermark under that spelling".to_string());
    }
    if meta.nlink() != 1 {
        return unproved(format!("it has {} names", meta.nlink()));
    }
    let owner = store.metadata().map_err(unread)?.uid();
    if owner != meta.uid() {
        return unproved(format!(
            "it is user {}'s in a store of user {owner}",
            meta.uid()
        ));
    }
    let caller = std::fs::metadata("/proc/self").map_err(unread)?.uid();
    if caller != owner {
        return Err(format!(
            "a staged watermark of user {owner}, which the store's sweep judges as that user; run the command as user {owner}"
        ));
    }
    // The log reads a stage at the mode of its writer alone, so the marks of a stage at another mode are unknown.
    if meta.mode() & 0o7777 != 0o600 {
        return unproved(format!("it stands at mode {:04o}", meta.mode() & 0o7777));
    }
    let judged = reopened(name, pin, false)
        .and_then(|file| FileLog::staged_bytes(&file, |_| true))
        .and_then(|bytes| {
            FileLog::in_dir(store.as_fd(), WATERMARK)?.judged(store.as_fd(), bytes, false)
        });
    match judged {
        Ok(Some(_)) => Ok(true),
        Ok(None) => unproved("its bytes are no table that this build stages".to_string()),
        Err(error) if Misplaced::of(&error).is_some() => Err(unread(error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match absent(&shard_record())? {
            true => Err(format!("it holds marks, and {EMPTY_STORE}")),
            false => Ok(false),
        },
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            unproved(format!("it was not read: {error}"))
        }
        Err(error) => Err(unread(error)),
    }
}

struct Pinned<'d> {
    directory: &'d HeldDirectory,
    shown: &'d Path,
    name: OsString,
    pin: File,
    read: Entry,
}

enum Renamed {
    Moved(OsString),
    Left(String),
    Unconfirmed(String),
}

fn quoted(directory: &Path) -> String {
    format!("\"{}\"", escaped_path(directory))
}

fn left(name: &OsStr, shown: &Path, cause: impl std::fmt::Display) -> String {
    format!(
        "left the staging entry {name:?} in {}: {cause}; {ESCALATE}",
        quoted(shown)
    )
}

fn state_name(record: &[u8]) -> bool {
    owner_record(record)
        || state_record(record)
        || record == HOST_KEY_NAME.as_bytes()
        || record == ASSIGNMENT_NAME.as_bytes()
}

fn admitted(state_dir: &Path) -> Result<(), String> {
    let unread = |error: io::Error| format!("the state directory {}: {error}", quoted(state_dir));
    let owner = std::fs::metadata(state_dir).map_err(unread)?.uid();
    let trusted = Trusted::read(owner).map_err(unread)?;
    trusted.canonical(state_dir).map(drop).map_err(|refused| {
        let fault = StateDirFault::Untrusted(refused.fault);
        StateDirRefusal::new(refused.path, fault).to_string()
    })
}

fn unlocked(state_dir: &Path, error: io::Error) -> Vec<String> {
    let kind = error.kind();
    let code = match kind {
        io::ErrorKind::WouldBlock => BindError::Lock(kind.into()).to_string(),
        _ => BindError::Lock(error).to_string(),
    };
    let act = match kind {
        io::ErrorKind::WouldBlock => format!(
            "a bind, a release, a client, a soak or an owner holds the lock of {}; run the command again once that process has ended",
            quoted(state_dir)
        ),
        io::ErrorKind::NotFound => format!(
            "the lock of {} was not taken; give --state-dir the directory that a kept line names, and where this is that directory, {ESCALATE}",
            quoted(state_dir)
        ),
        _ => format!(
            "the lock of {} was not taken; {ESCALATE}",
            quoted(state_dir)
        ),
    };
    vec![code, act]
}

fn held_admitted(state_dir: &Path, lock: &OwnerLock) -> Result<(), String> {
    let unread = |error: io::Error| format!("the state directory {}: {error}", quoted(state_dir));
    let held = lock.directory();
    let trusted = Trusted::read(held.metadata().map_err(unread)?.uid()).map_err(unread)?;
    let canonical = trusted.canonical(state_dir).map_err(|refused| {
        let fault = StateDirFault::Untrusted(refused.fault);
        StateDirRefusal::new(refused.path, fault).to_string()
    })?;
    match std::fs::metadata(&canonical).and_then(|named| held.is(&named)) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            "the state directory {} names another directory than the one its lock holds; {ESCALATE}",
            quoted(state_dir)
        )),
        Err(error) => Err(unread(error)),
    }
}

fn store_placed(state: &HeldDirectory, store: &HeldDirectory) -> io::Result<Option<&'static str>> {
    let (above, own) = (state.metadata()?, store.metadata()?);
    if state.place()?.mount != store.place()?.mount {
        return Ok(Some("it stands on another mount than the state directory"));
    }
    if own.nlink() == 0 {
        return Ok(Some("it was removed"));
    }
    if own.uid() != above.uid() {
        return Ok(Some("another user owns it than the state directory's"));
    }
    if own.mode() & 0o077 != 0 {
        return Ok(Some("its mode gives its group or other users a permission"));
    }
    Ok(None)
}

fn store_of(state: &HeldDirectory) -> io::Result<Option<HeldDirectory>> {
    match state.subdirectory(OsStr::new(STORE_DIR)) {
        Ok(store) => Ok(Some(store)),
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

impl<'d> Listed<'d> {
    fn pinned(&'d self, causes: &mut Vec<String>, awaited: &mut Vec<String>) -> Vec<Pinned<'d>> {
        let Self {
            directory,
            shown,
            records,
            followed,
            swept,
        } = self;
        let mut names = match staging_names(directory, records) {
            Ok(names) => names,
            Err(error) => {
                causes.push(format!(
                    "the listing of {} failed: {error}; {ESCALATE}",
                    quoted(shown)
                ));
                return Vec::new();
            }
        };
        names.sort();
        let mut pinned = Vec::new();
        for name in names {
            let pin = match directory.placed(&name) {
                Ok(pin) => pin,
                Err(error) => {
                    causes.push(left(&name, shown, format_args!("its open failed: {error}")));
                    continue;
                }
            };
            let meta = match pin.metadata() {
                Ok(meta) => meta,
                Err(error) => {
                    causes.push(left(&name, shown, format_args!("its read failed: {error}")));
                    continue;
                }
            };
            if meta.file_type().is_symlink() && followed(name.as_bytes()) {
                let link = "a symbolic link at a name where a soak's receipt check follows a link, under a .legacy name as well";
                causes.push(left(&name, shown, link));
                continue;
            }
            match swept(directory, &name, &pin, &meta) {
                Ok(false) => {}
                Ok(true) => {
                    awaited.push(format!(
                        "left the staging entry {name:?} in {} for the store's next open, whose sweep writes the log beside it back and removes the entry",
                        quoted(shown)
                    ));
                    continue;
                }
                Err(cause) => {
                    causes.push(left(&name, shown, cause));
                    continue;
                }
            }
            let read = Entry::read(&name, &pin, &meta);
            pinned.push(Pinned {
                directory,
                shown,
                name,
                pin,
                read,
            });
        }
        pinned
    }
}

impl Listed<'_> {
    fn led(&self, planned: &[Pinned<'_>], causes: &mut Vec<String>) {
        let Self {
            directory, shown, ..
        } = self;
        let mut names = match directory.names() {
            Ok(names) => names,
            Err(error) => {
                causes.push(format!(
                    "the listing of {} failed: {error}; {ESCALATE}",
                    quoted(shown)
                ));
                return;
            }
        };
        names.sort();
        for name in names {
            match led_to(directory, &name, planned) {
                Ok(None) => {}
                Ok(Some(entry)) => causes.push(format!(
                    "the symbolic link {name:?} in {} leads to the staging entry {:?} in {}, and a move of that entry leaves the link with no target; {ESCALATE}",
                    quoted(shown),
                    entry.name,
                    quoted(entry.shown)
                )),
                Err(error) => causes.push(format!(
                    "the read of the entry {name:?} in {} ahead of the first rename failed: {error}; {ESCALATE}",
                    quoted(shown)
                )),
            }
        }
    }
}

fn led_to<'p, 'd>(
    directory: &HeldDirectory,
    link: &OsStr,
    planned: &'p [Pinned<'d>],
) -> io::Result<Option<&'p Pinned<'d>>> {
    if !directory.link_metadata(link)?.file_type().is_symlink() {
        return Ok(None);
    }
    let nowhere = [libc::ENOENT, libc::ENOTDIR, libc::ELOOP];
    match directory.target_metadata(link) {
        Ok(_) => {}
        Err(error)
            if error
                .raw_os_error()
                .is_some_and(|code| nowhere.contains(&code)) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    }
    let mut at = HeldDirectory::duplicate(directory.as_fd())?;
    let mut rest = vec![link.to_owned()];
    let (mut links, mut first) = (0, true);
    while let Some(part) = rest.pop() {
        match part.as_bytes() {
            b"/" => {
                at = HeldDirectory::open(Path::new("/"))?;
                continue;
            }
            b"." => continue,
            b".." => {
                at = at.parent()?;
                continue;
            }
            _ => {}
        }
        let pin = at.entry(&part, libc::O_PATH | libc::O_NOFOLLOW, 0)?;
        let meta = pin.metadata()?;
        if !std::mem::take(&mut first) {
            let above = at.metadata()?;
            for entry in planned {
                let same = (entry.read.device, entry.read.inode) == (meta.dev(), meta.ino());
                if same && entry.directory.is(&above)? {
                    return Ok(Some(entry));
                }
            }
        }
        if meta.file_type().is_symlink() {
            links += 1;
            if links > LINK_STEPS {
                return Err(io::Error::from_raw_os_error(libc::ELOOP));
            }
            let target = link_text(&pin)?;
            let parts = target.components().rev();
            rest.extend(parts.map(|part| part.as_os_str().to_owned()));
        } else if meta.is_dir() {
            at = HeldDirectory::duplicate(pin.as_fd())?;
        } else if !rest.is_empty() {
            return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
        }
    }
    Ok(None)
}

fn link_text(pin: &File) -> io::Result<PathBuf> {
    let mut text = vec![0_u8; libc::PATH_MAX as usize];
    // SAFETY: the empty name is NUL-terminated and static, the borrow of `pin` keeps its descriptor open through
    // the call, and `text` is writable for its whole length.
    let read = unsafe {
        libc::readlinkat(
            pin.as_raw_fd(),
            c"".as_ptr(),
            text.as_mut_ptr().cast(),
            text.len(),
        )
    };
    let read = usize::try_from(read).map_err(|_| io::Error::last_os_error())?;
    if read >= text.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    text.truncate(read);
    Ok(PathBuf::from(OsString::from_vec(text)))
}

fn legacy(name: &OsStr, index: u32) -> OsString {
    let mut to = name.to_owned();
    match index {
        1 => to.push(LEGACY),
        _ => to.push(format!(".{index}{LEGACY}")),
    }
    to
}

/// `kept_stage` returns the staging name from which [`legacy`] builds `name` with an index in
/// `1..=LEGACY_NAMES`. It matches the `.legacy` suffix in any ASCII case.
pub(crate) fn kept_stage(name: &[u8]) -> Option<&[u8]> {
    let (stem, suffix) = name.split_at_checked(name.len().checked_sub(LEGACY.len())?)?;
    if !suffix.eq_ignore_ascii_case(LEGACY.as_bytes()) {
        return None;
    }
    let numbered = stem.iter().rposition(|byte| *byte == b'.').and_then(|dot| {
        let index: u32 = canonical_number(&stem[dot + 1..])?;
        (2..=LEGACY_NAMES).contains(&index).then_some(&stem[..dot])
    });
    [numbered, Some(stem)]
        .into_iter()
        .flatten()
        .find(|stage| staged_record(stage).is_some())
}

/// `kept_record` returns true for each name `move_kept` gives a staging entry of a state directory. The soak's
/// receipt admission reserves these names.
pub(crate) fn kept_record(name: &[u8]) -> bool {
    kept_stage(name).is_some_and(|stage| staging_name(stage, &state_name))
}

impl Pinned<'_> {
    fn renamed(&self) -> Renamed {
        let Self {
            directory,
            shown,
            name,
            pin,
            ..
        } = self;
        match step(RecordStep::Probe, || directory.links(name, pin)) {
            Ok(true) => {}
            Ok(false) => {
                let changed = "its name links another file than the one pinned";
                return Renamed::Left(left(name, shown, changed));
            }
            Err(error) => {
                let unread = format_args!("its read ahead of the rename failed: {error}");
                return Renamed::Left(left(name, shown, unread));
            }
        }
        let mut moved = None;
        for index in 1..=LEGACY_NAMES {
            let to = legacy(name, index);
            match step(RecordStep::Rename, || directory.rename_noreplace(name, &to)) {
                Ok(()) => {
                    moved = Some(to);
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    let failed = format_args!("its rename to {to:?} failed: {error}");
                    return Renamed::Left(left(name, shown, failed));
                }
            }
        }
        let Some(to) = moved else {
            let (first, last) = (legacy(name, 1), legacy(name, LEGACY_NAMES));
            let taken = format_args!("each name from {first:?} to {last:?} links an entry");
            return Renamed::Left(left(name, shown, taken));
        };
        let placed = step(RecordStep::Probe, || directory.links(&to, pin));
        let vacated = step(RecordStep::Probe, || directory.link_metadata(name));
        let unconfirmed = |what: std::fmt::Arguments<'_>| {
            Renamed::Unconfirmed(format!(
                "renamed the staging entry {name:?} to {to:?} in {}, and the read behind the rename did not confirm it: {what}; {ESCALATE}",
                quoted(shown)
            ))
        };
        match (placed, vacated) {
            (Ok(true), Err(absent)) if absent.kind() == io::ErrorKind::NotFound => {
                Renamed::Moved(to)
            }
            (Ok(false), _) => unconfirmed(format_args!(
                "the new name links another file than the one pinned"
            )),
            (Err(error), _) => unconfirmed(format_args!("the new name's read failed: {error}")),
            (Ok(true), Ok(_)) => unconfirmed(format_args!("the staging name links an entry again")),
            (Ok(true), Err(error)) => {
                unconfirmed(format_args!("the staging name's read failed: {error}"))
            }
        }
    }
}

/// `move_kept` calls `told` after each confirmed rename. On success, it has moved every listed entry in
/// `state_dir` and its `soak-store` aside, synced both directories, and returned the number of entries moved.
///
/// # Errors
///
/// [`Unmoved::Refused`] for a state directory that fails the bind's path rule or cannot be read, for a lock
/// that another process holds or that cannot be taken, for a listing, a pin or a metadata read that fails,
/// for a symbolic link under FOLLOWED-LINK, and for a first rename that fails or whose staging name links
/// another file than its pin. [`Unmoved::Stopped`] for the same rename failures after a successful rename,
/// for a rename whose following check fails, and for a directory sync that fails.
pub fn move_kept(state_dir: &Path, told: &mut dyn FnMut(String)) -> Result<usize, Unmoved> {
    admitted(state_dir).map_err(|cause| Unmoved::Refused(vec![cause]))?;
    let lock = OwnerLock::acquire_unswept(state_dir)
        .map_err(|error| Unmoved::Refused(unlocked(state_dir, error)))?;
    held_admitted(state_dir, &lock).map_err(|cause| Unmoved::Refused(vec![cause]))?;
    let state = lock.directory();
    let store_shown = state_dir.join(STORE_DIR);
    let unread = |error: io::Error| {
        Unmoved::Refused(vec![format!(
            "the store directory {}: {error}; {ESCALATE}",
            quoted(&store_shown)
        )])
    };
    let store = store_of(state).map_err(unread)?;
    if let Some(store) = &store
        && let Some(misplaced) = store_placed(state, store).map_err(unread)?
    {
        return Err(Unmoved::Refused(vec![format!(
            "the store directory {}: {misplaced}; {ESCALATE}",
            quoted(&store_shown)
        )]));
    }
    let _store_lock = match &store {
        Some(store) => Some(
            DirectoryLock::held(store)
                .map_err(|error| Unmoved::Refused(unlocked(&store_shown, error)))?,
        ),
        None => None,
    };
    let mut listed = vec![Listed {
        directory: state,
        shown: state_dir.to_owned(),
        records: &state_name,
        followed: &digested,
        swept: &|_, _, _, _| Ok(false),
    }];
    if let Some(store) = &store {
        listed.push(Listed {
            directory: store,
            shown: store_shown.clone(),
            records: &store_record,
            followed: &|_| true,
            swept: &log_sweeps,
        });
    }
    let (mut causes, mut awaited) = (Vec::new(), Vec::new());
    let pinned: Vec<Pinned<'_>> = (listed.iter())
        .flat_map(|listed| listed.pinned(&mut causes, &mut awaited))
        .collect();
    if causes.is_empty() && !pinned.is_empty() {
        for listed in &listed {
            listed.led(&pinned, &mut causes);
        }
    }
    if !causes.is_empty() {
        return Err(Unmoved::Refused(causes));
    }
    awaited.into_iter().for_each(&mut *told);
    let mut moved = 0;
    for entry in pinned {
        let to = match entry.renamed() {
            Renamed::Moved(to) => to,
            Renamed::Left(cause) if moved == 0 => return Err(Unmoved::Refused(vec![cause])),
            Renamed::Left(cause) => return Err(Unmoved::Stopped(moved, cause)),
            Renamed::Unconfirmed(cause) => return Err(Unmoved::Stopped(moved + 1, cause)),
        };
        moved += 1;
        let moved = Moved {
            directory: entry.shown.to_owned(),
            name: entry.name,
            to,
            read: entry.read,
        };
        told(moved.to_string());
    }
    for Listed {
        directory, shown, ..
    } in &listed
    {
        Mappings::sync_in(directory).map_err(|error| {
            let unsynced = format!(
                "the sync of {} failed: {error}; {ESCALATE}: a later run that ends at 0 shows nothing of the renames this sync covered",
                quoted(shown)
            );
            Unmoved::Stopped(moved, unsynced)
        })?;
    }
    Ok(moved)
}
