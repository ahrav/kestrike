//! Scratch directories for tests that share a base directory with other test
//! processes.
//!
//! Test processes in separate PID namespaces can run with one temporary
//! directory, one home directory and one `/dev/shm`, and two of them can hold
//! the same PID number. A path formed from the PID is then one path for both.
//! [`own_dir`] gives each caller a directory that its call alone created.
//!
//! Mode `0o700` restricts ordinary directory access to the owner. When only
//! root and the directory's owner can rename entries on the path to it, other
//! users cannot redirect the path by renaming an entry. [`checked`] accepts a
//! base when each directory from its canonical form up to `/` is owned by
//! root or the given owner with its group and other write bits clear, or is
//! sticky and owned by root, and is on a file system type that
//! `local_fs::local` accepts. Directly below a sticky directory that its
//! group or others can write, [`checked`] also requires the directory to
//! stand on that sticky directory's mount, by the mount IDs of the two
//! descriptors it holds: other accounts can make entries there, and a mount
//! shows the walk its own root in place of the entry it covers, which
//! another account can own. `statx`
//! reports a mount ID from Linux 5.8 on; where it reports none,
//! such a directory is refused. The rule judges the mounts the walk's
//! descriptors stand on when it reads them, and no mount made or moved
//! afterwards. [`temp_base`] returns the
//! canonical form of `std::env::temp_dir()` when [`checked`] accepts it, and
//! otherwise the home fallback, which [`select`] creates if missing and
//! checks before returning.
//!
//! `scratch` uses `crate::local_fs`, so a target that includes `scratch.rs` by
//! path must expose `local_fs` at its crate root.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use crate::local_fs;

/// Name draws [`own_dir`] makes before it gives up.
const OWN_DIR_DRAWS: u32 = 16;

/// The kernel follows at most this many links in one resolution.
const LINKS_FOLLOWED: u32 = 40;

/// The fallback base of [`temp_base`], relative to the home directory.
pub(crate) const HOME_BASE: &str = ".tmp/kestrike-scratch";

/// This file holds the UID the kernel reports for file owners unmapped in the
/// caller's user namespace.
pub(crate) const OVERFLOW_UID: &str = "/proc/sys/kernel/overflowuid";

pub(crate) type ReadType<'a> = &'a dyn Fn(BorrowedFd<'_>) -> io::Result<local_fs::Magic>;

/// Reads the ID of the mount that a held descriptor stands on.
pub(crate) type ReadMount<'a> = &'a dyn Fn(BorrowedFd<'_>) -> io::Result<u64>;

/// `mount_of` returns the mount ID that `statx` reports for `file` itself,
/// which may be an `O_PATH` descriptor.
///
/// # Errors
///
/// `mount_of` propagates the OS error from `statx` and the error of
/// [`mount_id`] for its answer.
pub(crate) fn mount_of(file: BorrowedFd<'_>) -> io::Result<u64> {
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: the path is an empty NUL-terminated string, which
    // `AT_EMPTY_PATH` reads as the descriptor itself. The borrow keeps `file`
    // open through the call, and `found` is writable for one `statx` record.
    let result = unsafe {
        libc::statx(
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH | libc::AT_STATX_DONT_SYNC,
            libc::STATX_MNT_ID,
            found.as_mut_ptr(),
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `statx` holds integers alone, so the zeroed record is
    // initialized whatever the call wrote.
    mount_id(&unsafe { found.assume_init() })
}

/// `mount_id` returns the mount ID of the `statx` answer `found`.
///
/// # Errors
///
/// `Unsupported` where the answer's mask reports no mount ID. A kernel whose
/// `statx` reports no mount ID leaves the field zero, so two such answers
/// would read as one mount.
pub(crate) fn mount_id(found: &libc::statx) -> io::Result<u64> {
    if found.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(ErrorKind::Unsupported.into());
    }
    Ok(found.stx_mnt_id)
}

/// Accepts `owner` where `overflow`, the text of [`OVERFLOW_UID`], holds one
/// user ID followed by a newline and that ID differs from `owner` and from
/// root. If the overflow UID equals `owner` or `0`, that reported UID can
/// represent either the matching owner or an unmapped owner.
///
/// # Errors
///
/// The error names `owner` and shows `overflow` when parsing fails or the
/// parsed UID equals `owner` or `0`.
pub(crate) fn distinct_owner(owner: u32, overflow: Option<&str>) -> Result<(), String> {
    let parsed = overflow
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u32>().ok());
    match parsed {
        Some(id) if id != owner && id != 0 => Ok(()),
        _ => Err(format!(
            "scratch owner {owner} is refused: {OVERFLOW_UID} reads {overflow:?}"
        )),
    }
}

/// Linux assigns no process ID above 2^22, which has seven decimal digits, so
/// the name for one `prefix` has the same length in every process, and a path
/// limit admits or refuses a scratch path whatever process made it.
pub(crate) fn named(prefix: &str, pid: u32, random: u64) -> String {
    format!("{prefix}-{pid:07}-{random:016x}")
}

/// Creates a directory of this caller's own under `base`, with `mode` before
/// the umask, and returns its path. The directory's name is `prefix`, the
/// process ID zero-padded to seven decimal digits and the random part in 16
/// hexadecimal digits, joined by `-`.
///
/// The directory is made with one exclusive `mkdir`, so its path belongs to
/// this call alone, whichever PID namespace another process sharing `base`
/// runs in. A name some other entry already holds is passed over and that
/// entry is left in place. The 64-bit random part comes from `/dev/urandom`,
/// fresh for each draw.
///
/// # Panics
///
/// When `/dev/urandom` cannot be read, when `mkdir` fails for a reason other
/// than a taken name, or when [`OWN_DIR_DRAWS`] draws all find their names
/// taken.
pub(crate) fn own_dir(base: &Path, prefix: &str, mode: u32) -> PathBuf {
    let mut urandom = File::open("/dev/urandom").expect("/dev/urandom opens");
    for _ in 0..OWN_DIR_DRAWS {
        let mut random = [0; 8];
        urandom.read_exact(&mut random).expect("/dev/urandom reads");
        let random = u64::from_ne_bytes(random);
        let path = base.join(named(prefix, std::process::id(), random));
        match DirBuilder::new().mode(mode).create(&path) {
            Ok(()) => return path,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => panic!("create {}: {error}", path.display()),
        }
    }
    panic!(
        "{OWN_DIR_DRAWS} names under {} were all taken",
        base.display()
    );
}

/// Returns the canonical form of `base` where each entry from `/` down to
/// that form stands on a file system type that `local_fs::local` accepts and
/// is either a directory that root or `owner` owns with its group and other
/// write bits clear or a sticky directory that root owns, and where each
/// entry directly below a sticky directory that its group or others can
/// write reads the same mount ID as that directory.
///
/// Canonicalization makes [`checked_on`] check the resolved `base` and its
/// ancestors. [`checked_on`] passes the same directory descriptor to
/// [`admitted`] and, on acceptance, to the next `level_below` call. On an
/// edge whose upper level [`Arm::Sticky`] admitted, once [`admitted`]
/// accepts the lower level, the mount reader reads those two descriptors,
/// and it runs on such an edge alone.
///
/// # Errors
///
/// [`checked`] returns the error path from [`checked_on`]: [`OVERFLOW_UID`]
/// for a refused `owner`, `base` on canonicalization failure, or the first
/// level that fails to open, fails [`admitted`] or ends an edge that
/// [`crossed`] refuses.
#[allow(
    dead_code,
    reason = "the integration targets that include this file by path reach `checked_on` through `select` alone"
)]
pub(crate) fn checked(base: &Path, owner: u32) -> Result<PathBuf, PathBuf> {
    checked_on(base, owner, &local_fs::type_of, &mount_of)
}

/// [`checked_on`] is [`checked`] with `read_type` as the type reader and
/// `read_mount` as the mount reader of the walk. It opens `/` with [`LEVEL`]
/// and passes each child name to `level_below` with the admitted parent's
/// descriptor.
pub(crate) fn checked_on(
    base: &Path,
    owner: u32,
    read_type: ReadType<'_>,
    read_mount: ReadMount<'_>,
) -> Result<PathBuf, PathBuf> {
    let overflow = overflow_text(Path::new(OVERFLOW_UID));
    distinct_owner(owner, overflow.as_deref()).map_err(|_| PathBuf::from(OVERFLOW_UID))?;
    walked(base, owner, read_type, read_mount)
}

/// The longest text of a valid overflow user ID: the ten digits of `u32::MAX` and a line feed.
const OVERFLOW_BYTES: u64 = 11;

/// `overflow_text` returns the text of `path` when it opens as a regular file of at most
/// [`OVERFLOW_BYTES`] bytes of UTF-8. `O_NONBLOCK` lets `overflow_text` open a FIFO without waiting for a
/// writer. The type check and the read use the one opened descriptor.
pub(crate) fn overflow_text(path: &Path) -> Option<String> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !opened.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    let read = opened
        .take(OVERFLOW_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    u64::try_from(read)
        .is_ok_and(|read| read <= OVERFLOW_BYTES)
        .then_some(text)
}

/// `walked` is the walk of `base` that [`checked_on`] and [`select_on`] take, with their two readers, for an
/// `owner` that [`distinct_owner`] has accepted.
fn walked(
    base: &Path,
    owner: u32,
    read_type: ReadType<'_>,
    read_mount: ReadMount<'_>,
) -> Result<PathBuf, PathBuf> {
    let canonical = fs::canonicalize(base).map_err(|_| base.to_owned())?;
    let mut level = PathBuf::new();
    let mut held: Option<(Arm, File)> = None;
    for component in canonical.components() {
        level.push(component);
        let opened = match (&held, component) {
            (None, Component::RootDir) => root_level(),
            (Some((_, parent)), Component::Normal(name)) => level_below(parent, name),
            _ => Err(ErrorKind::InvalidInput.into()),
        };
        let kept = opened
            .ok()
            .and_then(|file| admitted(&file, owner, read_type).map(|arm| (arm, file)))
            .filter(|(_, file)| !crossed(held.as_ref(), file, read_mount))
            .ok_or_else(|| level.clone())?;
        held = Some(kept);
    }
    Ok(canonical)
}

/// Whether the edge from `above` down to `level` is one the walk refuses for its mounts: [`Arm::Sticky`]
/// admitted `above`, and `read_mount` reads no ID for one of the two descriptors or reads two that differ.
///
/// Other accounts can make entries in such a directory. A mount over one of them shows the walk its own root
/// in the entry's place, and the covered entry, which another account can own, stays the name's holder
/// wherever the mount does not stand. Below a private directory only root and the owner make or rename
/// entries, so no other account can make or rename the name a mount covers there, whoever owns the covered
/// entry, and the walk reads no ID.
fn crossed(above: Option<&(Arm, File)>, level: &File, read_mount: ReadMount<'_>) -> bool {
    let Some((Arm::Sticky, above)) = above else {
        return false;
    };
    match (read_mount(above.as_fd()), read_mount(level.as_fd())) {
        (Ok(above), Ok(level)) => above != level,
        _ => true,
    }
}

/// A successful [`LEVEL`] open yields an `O_PATH` descriptor for the
/// directory named by the final component itself.
const LEVEL: libc::c_int = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;

fn level_below(parent: &File, name: &OsStr) -> io::Result<File> {
    let name = c_name(name)?;
    // SAFETY: `name` is NUL-terminated and outlives the call, the borrow of
    // `parent` keeps its descriptor open through it, and `openat` reads no
    // mode argument without `O_CREAT` or `O_TMPFILE`.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), LEVEL | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a nonnegative result is a descriptor this process now owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// The arm of [`admitted`]'s rule that admits a level.
enum Arm {
    /// Root or the owner holds the directory, and its group and other write
    /// bits are clear. [`made_on`] admits this arm alone, as
    /// `prepare_state_dir` does.
    Private,
    /// Root holds the directory, it is sticky, and its group or others can
    /// write it. [`walked`] admits this arm beside the private one.
    Sticky,
}

/// `admitted` returns the arm that admits `level`. It returns `None` where
/// `read_type` fails or reads a type that `local_fs::local` refuses, where
/// `level`'s metadata is unread or names no directory, and where neither arm
/// admits it.
fn admitted(level: &File, owner: u32, read_type: ReadType<'_>) -> Option<Arm> {
    if !read_type(level.as_fd()).is_ok_and(local_fs::local) {
        return None;
    }
    let meta = level.metadata().ok().filter(fs::Metadata::is_dir)?;
    if (meta.uid() == 0 || meta.uid() == owner) && meta.mode() & 0o022 == 0 {
        Some(Arm::Private)
    } else if meta.uid() == 0 && meta.mode() & 0o1000 != 0 {
        Some(Arm::Sticky)
    } else {
        None
    }
}

/// Returns the base for the scratch directories of a test whose effective
/// user ID is `owner`, as [`select`] chooses it from `std::env::temp_dir()`
/// and `$HOME`.
///
/// # Panics
///
/// `temp_base` panics with the error message from [`select`] if selection
/// fails, and behind it [`checked`]'s rule and the variable that names
/// another base: the message names the refused directory alone.
pub(crate) fn temp_base(owner: u32) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    select(&std::env::temp_dir(), home.as_deref(), owner).unwrap_or_else(|refusal| {
        panic!(
            "{refusal}: a base and each directory above it belong to root or to this user with no write \
             bit for the group or for others, or to root with the sticky bit, on a local file system; \
             run the tests with TMPDIR naming a directory that meets this"
        )
    })
}

/// After [`distinct_owner`] accepts `owner`, `select` returns the base from
/// [`checked_on`] if the check of `temp` succeeds. Otherwise, where `home`
/// is absolute, `select` calls [`made_on`] with `home.join(HOME_BASE)` and
/// returns its path on success.
///
/// # Errors
///
/// `select` propagates an owner refusal from [`distinct_owner`]. After
/// [`checked_on`] refuses `temp`, each error names the refused `temp` entry
/// and reports either that `HOME` names no absolute fallback or which
/// fallback entry [`made_on`] refuses.
pub(crate) fn select(temp: &Path, home: Option<&Path>, owner: u32) -> Result<PathBuf, String> {
    let overflow = overflow_text(Path::new(OVERFLOW_UID));
    select_on(
        temp,
        home,
        owner,
        overflow.as_deref(),
        &local_fs::type_of,
        &mount_of,
    )
}

/// `select_on` is [`select`] with `overflow` as the one reading of [`OVERFLOW_UID`] that the whole selection
/// judges `owner` by, `read_type` as the type reader of both walks and `read_mount` as the mount reader of
/// the walk of `temp`.
pub(crate) fn select_on(
    temp: &Path,
    home: Option<&Path>,
    owner: u32,
    overflow: Option<&str>,
    read_type: ReadType<'_>,
    read_mount: ReadMount<'_>,
) -> Result<PathBuf, String> {
    distinct_owner(owner, overflow)?;
    let refused = match walked(temp, owner, read_type, read_mount) {
        Ok(base) => return Ok(base),
        Err(entry) => entry,
    };
    let temp = format!(
        "scratch base {} refused at {}",
        temp.display(),
        refused.display()
    );
    let Some(home) = home.filter(|home| home.is_absolute()) else {
        return Err(format!("{temp}; HOME names no absolute fallback"));
    };
    let fallback = home.join(HOME_BASE);
    made_on(&fallback, owner, read_type).map_err(|entry| {
        format!(
            "{temp}; fallback {} refused at {}",
            fallback.display(),
            entry.display()
        )
    })
}

/// One step of the walk that [`made_on`] takes.
enum Step {
    Root,
    Up,
    Name(OsString),
}

/// Pushes the steps of `path` onto `pending`, its first step last.
fn push_steps(pending: &mut Vec<Step>, path: &Path) {
    pending.extend(
        path.components()
            .rev()
            .filter_map(|component| match component {
                Component::RootDir => Some(Step::Root),
                Component::ParentDir => Some(Step::Up),
                Component::Normal(name) => Some(Step::Name(name.to_owned())),
                Component::CurDir | Component::Prefix(_) => None,
            }),
    );
}

/// `made_on` walks the absolute `path` from `/` by descriptor, creating a
/// missing directory only when every remaining step is `Step::Name`, and
/// returns the path of the final held directory.
///
/// The walk opens each child with [`LEVEL`] relative to its parent's
/// descriptor and takes its next step only after [`admitted`] returns
/// [`Arm::Private`] for the child.
/// After creating a child, the walk opens it and applies the same check.
/// The walk admits a link through [`link_below`], walks its target in its
/// place, and a `..` step returns to the parent the walk held.
///
/// # Errors
///
/// `made_on` returns `Err(path.to_owned())` for a relative path, and
/// otherwise `Err` with the path of the level the walk refuses.
fn made_on(path: &Path, owner: u32, read_type: ReadType<'_>) -> Result<PathBuf, PathBuf> {
    if !path.is_absolute() {
        return Err(path.to_owned());
    }
    let top = PathBuf::from("/");
    let file = root_level()
        .ok()
        .filter(|file| matches!(admitted(file, owner, read_type), Some(Arm::Private)))
        .ok_or_else(|| top.clone())?;
    let root = (top, file);
    let mut held: Vec<(PathBuf, File)> = Vec::new();
    let mut pending = Vec::new();
    push_steps(&mut pending, path);
    let mut links = 0;
    while let Some(step) = pending.pop() {
        let name = match step {
            Step::Root => {
                held.clear();
                continue;
            }
            Step::Up => {
                held.pop();
                continue;
            }
            Step::Name(name) => name,
        };
        let (above, parent) = held.last().unwrap_or(&root);
        let level = above.join(&name);
        let opened = match level_below(parent, &name) {
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {
                if pending.iter().any(|step| !matches!(step, Step::Name(_))) {
                    return Err(level);
                }
                made_below(parent, &name).and_then(|()| level_below(parent, &name))
            }
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => {
                links += 1;
                let target = link_below(parent, &name, owner, read_type)
                    .ok()
                    .filter(|_| links <= LINKS_FOLLOWED)
                    .ok_or(level)?;
                push_steps(&mut pending, &target);
                continue;
            }
            opened => opened,
        };
        let file = opened
            .ok()
            .filter(|file| matches!(admitted(file, owner, read_type), Some(Arm::Private)))
            .ok_or_else(|| level.clone())?;
        held.push((level, file));
    }
    Ok(held.pop().unwrap_or(root).0)
}

fn root_level() -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(LEVEL).open("/")
}

fn c_name(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes()).map_err(|_| io::Error::from(ErrorKind::InvalidInput))
}

/// `Ok(())` means `mkdirat` created the directory or found an existing entry
/// of any type.
fn made_below(parent: &File, name: &OsStr) -> io::Result<()> {
    let name = c_name(name)?;
    // SAFETY: `name` is NUL-terminated and outlives the call, and the borrow
    // of `parent` keeps its descriptor open through it.
    if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } == 0 {
        return Ok(());
    }
    match io::Error::last_os_error() {
        error if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        error => Err(error),
    }
}

/// `link_below` holds the link itself with an `O_PATH | O_NOFOLLOW`
/// descriptor, admits it where that descriptor reads a symlink that root or
/// `owner` owns on a type `local_fs::local` accepts, and reads its target
/// through the same descriptor. It refuses a target that fills the whole
/// buffer, which `readlinkat` may have cut.
fn link_below(
    parent: &File,
    name: &OsStr,
    owner: u32,
    read_type: ReadType<'_>,
) -> io::Result<PathBuf> {
    let name = c_name(name)?;
    // SAFETY: `name` is NUL-terminated and outlives the call, the borrow of
    // `parent` keeps its descriptor open through it, and `openat` reads no
    // mode argument without `O_CREAT` or `O_TMPFILE`.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a nonnegative result is a descriptor this process now owns.
    let link = unsafe { File::from_raw_fd(fd) };
    let meta = link.metadata()?;
    let trusted = meta.file_type().is_symlink()
        && (meta.uid() == 0 || meta.uid() == owner)
        && read_type(link.as_fd()).is_ok_and(local_fs::local);
    if !trusted {
        return Err(ErrorKind::PermissionDenied.into());
    }
    let mut target = vec![0_u8; 4096];
    // SAFETY: the empty name is NUL-terminated and static, the borrow of
    // `link` keeps its descriptor open through the call, and `target` is
    // writable for its whole length.
    let read = unsafe {
        libc::readlinkat(
            link.as_raw_fd(),
            c"".as_ptr(),
            target.as_mut_ptr().cast(),
            target.len(),
        )
    };
    let read = usize::try_from(read).map_err(|_| io::Error::last_os_error())?;
    if read >= target.len() {
        return Err(ErrorKind::InvalidData.into());
    }
    target.truncate(read);
    Ok(PathBuf::from(OsString::from_vec(target)))
}
