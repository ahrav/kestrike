//! Under `CARGO_TARGET_TMPDIR`, each case creates a scratch directory of its own, and no case takes
//! that root where another account owns or can write a directory on the way to it.
//!
//! Cargo creates `CARGO_TARGET_TMPDIR` and its parent, the target directory in Cargo's default
//! layout. When the umask governs creation of both directories, a umask of 002 lets the group write
//! both, and the guards of the tools and of the cases then refuse a scratch directory reached through
//! them. [`scratch_root`] clears the group and other write bits of those two directories, each where
//! the process's effective user owns it and its sticky bit is clear. Every directory above them keeps
//! its mode.
//!
//! [`judgment`] is the judgment of a scratch root that the fixtures of this directory share: each
//! reaches the library's [`shared_directories`] through it. [`scratch_root`] judges the default
//! root once a process: ahead of the clearing each directory on the way to its holder, and behind
//! it the resolved lineage through [`judgment`] and each directory that the root's spelling leads
//! through, so every fixture under the default root stands under a judged lineage. The fixtures
//! that call [`judged`] pass it a root of their own, or the default root where they work under the
//! resolved path it returns; a fixture that returns its refusal as a value calls [`judgment`]. The
//! checked helper `crate::paths::tests::Scratch` checks its parent's lineage by a rule of its own.
//!
//! [`Held`] is a handle that a fixture keeps open on the directory it made. The fixture's drop
//! calls [`Held::removed`], which removes the tree only where the named entry is the held
//! directory.

#[cfg(target_os = "linux")]
use std::cell::RefCell;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[cfg(target_os = "linux")]
use kestrike_tools::ownership::{Opened, open_regular};
use kestrike_tools::ownership::{SHARED, shared_directories, traversed};

#[cfg(target_os = "linux")]
use crate::pre_push_checks::push;
use crate::pre_push_checks::push::{finished, fresh, probe, probe_to, spawn_with_input};
use crate::restart::{expect_child, started_again, unclaimed};

/// With these flags an open succeeds only where the last component itself is a directory.
const DIRECTORY: libc::c_int = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// The result of the process's one call of [`prepare`] on the scratch root.
static PREPARED: OnceLock<Result<(), String>> = OnceLock::new();

/// `scratch_root` returns the path `CARGO_TARGET_TMPDIR` names, as spelled. The first call of a
/// process passes it to [`prepare`] and caches the result. If [`prepare`] returns an error, a
/// refusal of the root's lineage among them, every call panics with that error, so no case takes a
/// root that [`judgment`] refuses.
pub fn scratch_root() -> &'static Path {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    if let Err(failure) = PREPARED.get_or_init(|| prepare(root)) {
        panic!("{failure}");
    }
    root
}

/// `prepared` holds once a call of [`scratch_root`] in this process has passed the root to
/// [`prepare`] and `PREPARED` has cached the result, including `Err`.
#[cfg(target_os = "linux")]
pub fn prepared() -> bool {
    PREPARED.get().is_some()
}

/// `prepare` is the preparation of the scratch root `root`. It refuses a relative root, whose
/// lineage would hang on the working directory. It then judges, through [`private_as_spelled`],
/// each directory on the way to the root's holder: the directories above the two that [`narrow`]
/// changes and, for a link on that way, the link's directory and those of its target. It returns
/// a refusal there ahead of any write: it makes no directory, and the modes of the root and of its
/// holder stay as they were. It then calls [`narrow`], passes `root` to [`judgment`], which reads
/// the whole resolved lineage with the two directories as [`narrow`] left them, and last judges
/// each directory on the way to the root itself: [`scratch_root`] returns the root as spelled, so
/// a case that takes it passes through each directory of that spelling.
///
/// # Errors
///
/// `prepare` returns its refusal of a relative root and the error of either
/// [`private_as_spelled`], of [`narrow`] and of [`judgment`].
fn prepare(root: &Path) -> Result<(), String> {
    if !root.is_absolute() {
        return Err(format!("the scratch root {} is relative", root.display()));
    }
    if let Some(holder) = root.parent() {
        private_as_spelled(holder)?;
    }
    narrow(root)?;
    judgment(root)?;
    private_as_spelled(root)
}

/// `private` refuses `member` with the text of [`judgment`]'s refusal where the library names a
/// shared directory of its lineage, and then where the owner of `member` itself is [`unmapped`],
/// which the library's clause on the owner does not read. The library reads the status of `member`
/// and of each directory above it, and the owner is read for this clause a second time. Both pass
/// over an absent member, so a directory that takes the name of `member` between the two is held
/// to this clause alone: the walk of [`judgment_between`] reads each member once more, by
/// [`read_once`].
///
/// # Errors
///
/// A member of the lineage is shared, [`overflow_id`] gives an error, `member` has an unmapped
/// owner, or a status cannot be read.
fn private(member: &Path) -> Result<(), String> {
    private_under(member, overflow_id())
}

/// `private_under` is [`private`] with `overflow` in the place of what [`overflow_id`] gives.
fn private_under(member: &Path, overflow: Result<Option<u32>, String>) -> Result<(), String> {
    let mut shared = shared_directories(member).map_err(|error| error.to_string())?;
    if shared.is_empty() {
        let overflow = overflow?;
        match fs::metadata(member) {
            Ok(status) if unmapped(status.uid(), overflow) => shared.push(member.into()),
            Err(error)
                if ![Some(libc::ENOENT), Some(libc::ENOTDIR)].contains(&error.raw_os_error()) =>
            {
                return Err(format!("{}: {error}", member.display()));
            }
            _ => return Ok(()),
        }
    }
    Err(refused(&shared))
}

/// `read_once` takes the owner and the mode of `member` from one call of `status`, the walk's
/// [`owner_and_mode`], and judges that one answer by the whole rule: it refuses an owner other
/// than `user` and root, an [`unmapped`] owner under the overflow id `overflow` and a [`SHARED`]
/// bit, sticky or not.
///
/// # Errors
///
/// `member` is refused, or its status cannot be read, as that of an absent member.
fn read_once(
    member: &Path,
    user: u32,
    overflow: Option<u32>,
    status: impl FnOnce(&Path) -> io::Result<(u32, u32)>,
) -> Result<(), String> {
    let (owner, mode) = status(member).map_err(|error| format!("{}: {error}", member.display()))?;
    if ![user, 0].contains(&owner) || unmapped(owner, overflow) || mode & SHARED != 0 {
        return Err(refused(&[member.into()]));
    }
    Ok(())
}

/// `owner_and_mode` gives the owner and the mode of `path`, both of one status.
fn owner_and_mode(path: &Path) -> io::Result<(u32, u32)> {
    fs::metadata(path).map(|status| (status.uid(), status.mode()))
}

/// `refused` is the text with which the judgment refuses the directories `shared`.
fn refused(shared: &[PathBuf]) -> String {
    format!("another user owns or can write {shared:?}; build under a target directory of your own")
}

/// `unmapped` holds for an owner that reads as the kernel's overflow id, `overflow`, and for none
/// on a host that has no such id. An account that the process's user namespace maps to no id reads
/// so, and so does the account whose own id that is. The read tells no two of them apart, so
/// `unmapped` holds for this user and for root as well where they read as that id.
fn unmapped(owner: u32, overflow: Option<u32>) -> bool {
    overflow == Some(owner)
}

#[cfg(target_os = "linux")]
thread_local! {
    /// The file at which [`overflow_id`] reads in this thread. The one case that sets another does
    /// so in threads of its own, where [`private`] and [`judgment`] then meet a file with no id.
    static OVERFLOW_FILE: RefCell<PathBuf> =
        RefCell::new(PathBuf::from("/proc/sys/kernel/overflowuid"));
}

/// `overflow_id` is the id as which the kernel shows an owner that this process's user namespace
/// maps to none, as [`overflow_id_at`] reads it at `/proc/sys/kernel/overflowuid`, the file that
/// [`OVERFLOW_FILE`] names.
///
/// # Errors
///
/// The error of [`overflow_id_at`].
#[cfg(target_os = "linux")]
fn overflow_id() -> Result<Option<u32>, String> {
    OVERFLOW_FILE.with_borrow(|file| overflow_id_at(file).map(Some))
}

/// `overflow_id_at` is the id that [`push::overflow_id`] reads of the file at `path`. The open
/// waits at no FIFO. The check of procfs reads the file system and not which file of it was
/// opened: a mount that puts another procfs file at the path has that file's text read as the id.
///
/// # Errors
///
/// The text, with which [`private`] refuses, names `path` and the cause: that it is absent where no
/// entry stands there, the system's error for another failed lookup and for a failed open or read,
/// and else that it is no regular file, stands on another file system than procfs or holds a text
/// that states no id.
#[cfg(target_os = "linux")]
fn overflow_id_at(path: &Path) -> Result<u32, String> {
    use std::io::Read;
    // The largest id is one below `u32::MAX`, ten digits and a line feed.
    const LONGEST: u64 = 11;
    let unread = |cause: &dyn std::fmt::Display| {
        format!(
            "the kernel's overflow id is not read at {}: {cause}; an owner that the user \
             namespace maps to no id could pass as this user or root, so run where /proc shows \
             that file",
            path.display()
        )
    };
    let file = match open_regular(path).map_err(|error| unread(error.error()))? {
        Opened::File(file) => file,
        // `open_regular` names no error for a path that it takes as absent, a loop among them.
        Opened::Absent => match fs::metadata(path) {
            Err(error) if error.raw_os_error() != Some(libc::ENOENT) => return Err(unread(&error)),
            _ => return Err(unread(&"it is absent")),
        },
        Opened::Other => return Err(unread(&"it is no regular file")),
    };
    let system = rustix::fs::fstatfs(&file).map_err(|error| unread(&error))?;
    if system.f_type != rustix::fs::PROC_SUPER_MAGIC {
        return Err(unread(&"it stands on another file system than procfs"));
    }
    let mut text = Vec::new();
    let read = file.take(LONGEST + 1).read_to_end(&mut text);
    read.map_err(|error| unread(&error))?;
    push::overflow_id(&text).ok_or_else(|| {
        let text = String::from_utf8_lossy(&text);
        unread(&format!("it opens with {text:?}, which states no id"))
    })
}

/// A host that is not Linux serves no such file and has no such id.
#[cfg(not(target_os = "linux"))]
fn overflow_id() -> Result<Option<u32>, String> {
    Ok(None)
}

/// `private_as_spelled` judges each directory in which resolving the absolute `path` as it is
/// spelled looks a name up, from `/` down, as the library's [`traversed`] lists them: the
/// directories of the spelling, a directory that holds a link on the way among them, and the
/// directories of each link's target. The directory that `path` names is among them only where
/// the spelling looks a name up in it, as one that ends in `..` does. [`judgment`] reads the
/// resolved path alone, which names no directory that only holds a link, and an account that can
/// write such a directory can put another link at the name.
///
/// # Errors
///
/// A link on the way cannot be read, or [`private`] refuses one of the directories.
fn private_as_spelled(path: &Path) -> Result<(), String> {
    let on_the_way = traversed(path).map_err(|error| error.to_string())?;
    on_the_way
        .iter()
        .try_for_each(|directory| private(directory))
}

/// `judgment` resolves `root`, with every link on its path followed, and judges the lineage of the
/// resolved path from `/` down: it reads a directory only behind every directory above it. It
/// judges each through the library's [`shared_directories`] and then by one read of the
/// directory's own status, which has to succeed. A directory that another account replaced while a
/// directory above it was still shared is therefore read in the state the replacement left. It
/// returns the resolved root where no member is shared and that path still resolves to itself
/// behind the walk. A caller that goes on under the root as spelled, and not under the returned
/// path, still passes through each directory that holds a link of the spelling, and this walk reads
/// such a directory only where the resolved path names it too.
///
/// A member is shared where an account other than this user and root owns it, where its owner
/// reads as the kernel's overflow id, or where its mode lets its group or other users write. The
/// owner of such a member, and a writer of one whose
/// sticky bit is clear, can rename a case's directory and put its own program at the path of a
/// stand-in or of a repository, which a child of the case then starts. In a sticky member of this
/// user or of root a writer renames its own entries alone; the library reads the write bits alone,
/// so the judgment refuses that member too.
///
/// The judgment has three limits:
///
/// - This user is the real user id, which [`shared_directories`] reads. The preparation of
///   [`scratch_root`] compares a directory's owner with the effective user id, the one the kernel
///   holds a mode change to. A process whose two ids differ can be refused a root that its
///   preparation narrowed.
/// - An owner id is read as this process sees it. A mount with mapped ids, or one that another host
///   serves, can report this user's id or root's over a directory of another account, and the id 0
///   is the root of the process's user namespace, which need not be the host's. The judgment rests
///   on that read. An owner with no mapping in that namespace reads as the kernel's overflow id,
///   and the judgment refuses each owner that reads so, also where this user or root does. A host
///   that is not Linux has no such id: there the judgment refuses nothing by it, and an unmapped
///   owner passes where this user or root reads as the same id.
/// - The mode bits are read, and no access control list. A POSIX access list on Linux shows its
///   mask in the group bits, which the judgment reads. A list kept in another model passes where
///   the mode bits pass: an allow entry on macOS, and a list that an NFSv4 server keeps.
///
/// A case of the `tools` test executable that takes the scratch root therefore runs only where
/// every directory from `/` to the resolved root, other than the root and the one that holds it,
/// belongs to the run's user or to root and is writable by neither its group nor others, sticky or
/// not. The root and its holder must read so behind the clearing of [`scratch_root`], and so must
/// each directory that the root's spelling leads through, which the preparation judges beside
/// this walk. On Linux the case also runs only where the kernel's overflow id reads: where
/// [`overflow_id`] gives an error, the judgment refuses every root.
///
/// # Errors
///
/// The text of a refusal opens with `another user owns or can write` and holds the `Debug` form
/// of a list for the first directory, from `/` down, that did not pass: the shared members the
/// library named for it, or that directory alone where its owner is [`unmapped`] or where the one
/// read behind the library's refuses it. It ends with the advice of a target directory of the
/// reader's own, which does not cure the refusal of a directory of this user or of root whose
/// owner reads as the overflow id: that takes a run in which the owner reads as another id, by a
/// user namespace that maps it, by another value of `kernel.overflowuid` where it is mapped, or,
/// where this user alone reads so, by another account. The other texts name the file that gives no
/// overflow id with the cause, a root that does not resolve, a member that is absent or whose
/// status cannot be read, and a resolved root that resolves to another path behind the walk.
pub fn judgment(root: &Path) -> Result<PathBuf, String> {
    judgment_between(root, &mut |_| {})
}

/// `judgment_between` is [`judgment`] with `between` called behind the judgment of each member,
/// ahead of the read of the member below it. Each member is a directory of a path that resolved, so
/// it has to stand at its turn: behind [`private`], which passes over an absent one, [`read_once`]
/// refuses it and judges the owner, the mode and the overflow id of a standing one on one status.
/// A directory that takes a member's name behind that read is not judged. An error of
/// [`overflow_id`] comes ahead of the walk and of the error of a root that does not resolve.
fn judgment_between(root: &Path, between: &mut dyn FnMut(&Path)) -> Result<PathBuf, String> {
    let resolve = |path: &Path| {
        fs::canonicalize(path)
            .map_err(|error| format!("the scratch root {}: {error}", path.display()))
    };
    let (user, overflow) = (rustix::process::getuid().as_raw(), overflow_id()?);
    let resolved = resolve(root)?;
    let members: Vec<&Path> = resolved.ancestors().collect();
    for member in members.into_iter().rev() {
        private(member)?;
        read_once(member, user, overflow, owner_and_mode)?;
        between(member);
    }
    let again = resolve(&resolved)?;
    if again != resolved {
        return Err(format!(
            "the scratch root {} resolves to {} behind its judgment",
            resolved.display(),
            again.display()
        ));
    }
    Ok(resolved)
}

/// `judged` returns the resolved root that [`judgment`] passed, for a fixture to make its first
/// directory under.
///
/// # Panics
///
/// `judged` panics with the text of the error that [`judgment`] returns.
pub fn judged(root: &Path) -> PathBuf {
    judgment(root).unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn user() -> u32 {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    unsafe { libc::geteuid() }
}

/// `narrowed` returns the replacement mode for a directory with owner `owner` and mode `mode` in a
/// process with effective user `user`: `(mode & 0o7777) & !SHARED` when `user` equals `owner`, a
/// [`SHARED`] bit is set and the sticky bit is clear. `None` keeps the directory's mode. A sticky
/// directory such as `/tmp` retains its write bits so other users can create entries. On a successful
/// mode change, the kernel clears the set-group-ID bit if the process lacks `CAP_FSETID` and the
/// directory's group matches neither its effective group nor a supplementary group.
fn narrowed(owner: u32, mode: u32, user: u32) -> Option<u32> {
    let mode = mode & 0o7777;
    (owner == user && mode & SHARED != 0 && mode & 0o1000 == 0).then_some(mode & !SHARED)
}

/// `narrow` creates `root` and its missing parents with mode 0755, which the umask masks. It opens
/// `root` with `O_NOFOLLOW` and its parent via `..` relative to that descriptor, since a second
/// lookup of `root` by name would follow a link placed there after the first. It sets on each
/// descriptor the mode [`narrowed`] gives for the process's effective user id, the id the kernel
/// compares with the owner at a mode change. Where another process renames `root` into another
/// directory between the two opens, `..` is that directory: `narrow` applies [`narrowed`] to it, and
/// the directory that `root`'s name stood in keeps its mode.
///
/// If opening `root` returns `ELOOP`, `ENOTDIR` or `EACCES`, `narrow` returns `Ok(())` before
/// changing any mode. If opening `..` returns one of them, `narrow` still applies [`narrowed`] to
/// `root`. A directory whose mode change returns `EPERM` or `EROFS` keeps its mode.
///
/// # Errors
///
/// `narrow` returns `Err` if directory creation or a metadata read fails, if an open fails with an
/// error other than `ELOOP`, `ENOTDIR` or `EACCES`, or if a mode change fails with an error other
/// than `EPERM` or `EROFS`. The text names the path, the step and the error.
fn narrow(root: &Path) -> Result<(), String> {
    narrow_between(root, || {})
}

/// `narrow_between` is [`narrow`] with `between` called once, after `root` opens and before the open
/// of `..` on that descriptor. If opening `root` fails, `narrow_between` returns before the call.
fn narrow_between(root: &Path, between: impl FnOnce()) -> Result<(), String> {
    let failed = |step: &str, error: io::Error| format!("{}: {step}: {error}", root.display());
    let kept = |error: &io::Error, codes: &[i32]| {
        let code = error.raw_os_error();
        code.is_some_and(|code| codes.contains(&code))
    };
    let unopened = [libc::ELOOP, libc::ENOTDIR, libc::EACCES];
    DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(root)
        .map_err(|error| failed("the scratch root is made", error))?;
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(DIRECTORY)
        .open(root);
    let directory = match opened {
        Ok(directory) => directory,
        Err(error) if kept(&error, &unopened) => return Ok(()),
        Err(error) => return Err(failed("the scratch root opens", error)),
    };
    between();
    let holder = match holder(&directory) {
        Ok(holder) => Some(holder),
        Err(error) if kept(&error, &unopened) => None,
        Err(error) => return Err(failed("the scratch root's holder opens", error)),
    };
    let both = [
        ("the scratch root", Some(&directory)),
        ("the scratch root's holder", holder.as_ref()),
    ];
    for (name, open) in both {
        let Some(open) = open else { continue };
        let status = open
            .metadata()
            .map_err(|error| failed(&format!("the status of {name} reads"), error))?;
        let Some(mode) = narrowed(status.uid(), status.mode(), user()) else {
            continue;
        };
        match open.set_permissions(Permissions::from_mode(mode)) {
            Err(error) if !kept(&error, &[libc::EPERM, libc::EROFS]) => {
                return Err(failed(&format!("the mode of {name} is set"), error));
            }
            _ => {}
        }
    }
    Ok(())
}

fn holder(directory: &File) -> io::Result<File> {
    // SAFETY: `directory` keeps the descriptor open, and `openat` accesses caller memory only to read
    // the NUL-terminated name. `DIRECTORY` selects the three-argument form of `openat`; `O_CREAT` and
    // `O_TMPFILE` are the flags with which `openat` reads a mode argument.
    let fd = unsafe { libc::openat(directory.as_raw_fd(), c"..".as_ptr(), DIRECTORY) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat` returned `fd` as a new open descriptor, which this value alone owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// A directory of mode 0700 that the case made under a random name in the scratch root; drop removes it.
pub(crate) struct Own(pub(crate) PathBuf);

impl Own {
    /// The stand-ins below this directory get write bits for their group and for other users, so `new`
    /// makes the case's directory under the scratch root as [`judged`] returns it.
    pub(crate) fn new() -> Self {
        Self(fresh(&judged(scratch_root()), "scratch-support-"))
    }

    /// `directory` makes `name` below the case's directory and sets its mode to `mode`, whatever the
    /// umask.
    pub(crate) fn directory(&self, name: &str, mode: u32) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir(&path).expect("the directory is made");
        fs::set_permissions(&path, Permissions::from_mode(mode)).expect("the mode is set");
        path
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the case's directory is removed");
        }
    }
}

fn mode(path: &Path) -> u32 {
    let status = fs::symlink_metadata(path).expect("the entry's status reads");
    status.mode() & 0o7777
}

/// The fixture's open handle keeps the directory's device-and-inode pair unique even after
/// removal.
pub(crate) struct Held(File);

impl Held {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(DIRECTORY | libc::O_NONBLOCK)
            .open(path)
            .map(Self)
    }

    /// `numbers` reads the device and inode numbers of the held directory through the handle.
    pub(crate) fn numbers(&self) -> io::Result<(u64, u64)> {
        let held = self.0.metadata()?;
        Ok((held.dev(), held.ino()))
    }

    /// `removed` checks that `at` names a directory matching [`Held::numbers`] before removing
    /// the tree. If another directory takes the name after the check, the removal deletes that
    /// directory.
    ///
    /// # Errors
    ///
    /// `removed` returns the error of a status read or of the removal. Any other entry at `at`
    /// stays, and the error is `another entry stands at the directory's name`.
    pub(crate) fn removed(&self, at: &Path) -> io::Result<()> {
        let named = fs::symlink_metadata(at)?;
        if !(named.is_dir() && (named.dev(), named.ino()) == self.numbers()?) {
            return Err(io::Error::other(
                "another entry stands at the directory's name",
            ));
        }
        fs::remove_dir_all(at)
    }
}

/// `refused_with_nothing_made` gives the empty directory `root` a modification time in the past
/// and runs `made`, which must panic with a formatted sentence, a `String` payload. It holds that
/// `root` then has no entry and keeps that time, which a directory made there and removed again
/// would move, and returns the sentence.
///
/// # Panics
///
/// `made` returns, or panics with no such sentence, or `root` holds an entry or another time
/// behind it.
#[track_caller]
pub(crate) fn refused_with_nothing_made<T>(
    root: &Path,
    made: impl FnOnce() -> T + std::panic::UnwindSafe,
) -> String {
    let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let opened = File::open(root).expect("the root opens");
    opened
        .set_modified(past)
        .expect("the root's modification time is set");
    let Err(payload) = std::panic::catch_unwind(made) else {
        panic!("nothing refused the root {}", root.display());
    };
    let said = payload.downcast_ref::<String>().cloned();
    let said = said.expect("the refusal is a sentence");
    let entries = fs::read_dir(root).expect("the root lists").count();
    assert_eq!(entries, 0, "the refused root holds an entry: {said}");
    let modified = fs::metadata(root).and_then(|status| status.modified());
    assert_eq!(
        modified.expect("the root's modification time reads"),
        past,
        "a directory was made under the refused root and removed: {said}"
    );
    said
}

#[test]
fn narrowed_changes_the_mode_of_a_shared_directory_for_its_owner_alone() {
    for (owner, mode, user, after) in [
        (7, 0o40775, 7, Some(0o755)),
        (7, 0o40777, 7, Some(0o755)),
        (7, 0o40770, 7, Some(0o750)),
        (7, 0o40757, 7, Some(0o755)),
        (7, 0o42775, 7, Some(0o2755)),
        (0, 0o40775, 0, Some(0o755)),
        (7, 0o40775, 8, None),
        (0, 0o40775, 7, None),
        (7, 0o40775, 0, None),
        (7, 0o41777, 7, None),
        (7, 0o41775, 7, None),
        (7, 0o40755, 7, None),
        (7, 0o40700, 7, None),
    ] {
        assert_eq!(
            narrowed(owner, mode, user),
            after,
            "owner {owner}, mode {mode:o}, user {user}"
        );
    }
}

/// The last steps of [`prepare`] refuse a root or a parent that the effective user owns with a group
/// or other write bit and a clear sticky bit, so `scratch_root` panics ahead of this assertion where
/// the narrowing was skipped; the assertion holds the two directories, as the root is spelled, to
/// the same rule.
#[test]
fn scratch_root_returns_a_root_and_a_parent_that_narrowed_leaves() {
    for path in [scratch_root().to_path_buf(), scratch_root().join("..")] {
        let status = fs::metadata(&path).expect("the directory's status reads");
        let left = narrowed(status.uid(), status.mode(), user());
        assert_eq!(left, None, "{}", path.display());
    }
}

#[test]
fn narrow_clears_the_shared_write_bits_of_the_root_and_of_its_holder_alone() {
    for (holder, root, after) in [
        (0o775, 0o775, (0o755, 0o755)),
        (0o777, 0o777, (0o755, 0o755)),
        (0o755, 0o770, (0o755, 0o750)),
        (0o1777, 0o775, (0o1777, 0o755)),
        (0o775, 0o1777, (0o755, 0o1777)),
        (0o755, 0o700, (0o755, 0o700)),
        (0o700, 0o755, (0o700, 0o755)),
    ] {
        let own = Own::new();
        let top = own.directory("top", 0o775);
        let above = own.directory("top/holder", holder);
        let at = own.directory("top/holder/root", root);
        narrow(&at).expect("the stand-in is narrowed");
        assert_eq!(
            (mode(&top), mode(&above), mode(&at)),
            (0o775, after.0, after.1),
            "a holder of {holder:o} and a root of {root:o}"
        );
    }
}

/// A directory without its owner's read bit fails an open for reading with `EACCES` in a process
/// that lacks both `CAP_DAC_READ_SEARCH` and `CAP_DAC_OVERRIDE`. For such a root `narrow` returns
/// before any mode change, and for such a holder it narrows the root alone. If `read_dir(unread)`
/// succeeds, the row prints a line, expects both opens to succeed and checks the modes `narrowed`
/// gives. Each row gives both directories mode 0700 before its assertion, so the drop can list them.
#[test]
fn narrow_keeps_the_modes_at_a_root_and_narrows_past_a_holder_that_refuse_an_open_for_reading() {
    for (holder, root, refused, opened) in [
        (0o775, 0o300, (0o775, 0o300), (0o755, 0o300)),
        (0o775, 0o320, (0o775, 0o320), (0o755, 0o300)),
        (0o300, 0o775, (0o300, 0o755), (0o300, 0o755)),
        (0o320, 0o775, (0o320, 0o755), (0o300, 0o755)),
    ] {
        let own = Own::new();
        let above = own.directory("holder", holder);
        let at = own.directory("holder/root", root);
        let unread = if root & 0o400 == 0 { &at } else { &above };
        let listed = fs::read_dir(unread).is_ok();
        let narrowing = narrow(&at);
        let after = (mode(&above), mode(&at));
        for path in [&above, &at] {
            fs::set_permissions(path, Permissions::from_mode(0o700)).expect("the mode is set");
        }
        if listed {
            println!("this process lists a directory of mode {holder:o} or {root:o}: both open");
        }
        assert_eq!(
            narrowing,
            Ok(()),
            "a holder of {holder:o} and a root of {root:o}"
        );
        assert_eq!(
            after,
            if listed { opened } else { refused },
            "a holder of {holder:o} and a root of {root:o}"
        );
    }
}

/// Narrowing the target directly clears its group write bit, confirming that the first call preserved
/// its mode because the root's name held a link.
#[test]
fn narrow_keeps_the_modes_where_the_root_is_a_link_and_fails_where_it_is_a_file() {
    let own = Own::new();
    let named = own.directory("named", 0o775);
    let holder = own.directory("holder", 0o775);
    let link = holder.join("root");
    symlink(&named, &link).expect("the link is made");
    narrow(&link).expect("the link is left");
    let status = fs::symlink_metadata(&link).expect("the link's status reads");
    assert!(status.is_symlink(), "the root is still a link");
    assert_eq!((mode(&named), mode(&holder)), (0o775, 0o775));
    narrow(&named).expect("the linked directory is narrowed");
    assert_eq!(mode(&named), 0o755);
    fs::write(holder.join("file"), "").expect("the file is written");
    let failure = narrow(&holder.join("file")).expect_err("a file at the root fails the create");
    assert!(
        failure.contains("file: the scratch root is made: "),
        "{failure}"
    );
    assert_eq!(mode(&holder), 0o775);
}

/// `changed` makes `holder/root`, `other` and `other/inner`, each of mode 0775, and calls
/// `narrow_between` on the root with `change` between its two opens. It returns the modes of
/// `holder`, `other`, `other/inner` and the root's directory, which `change` leaves at `at` below
/// the case's directory.
fn changed(change: impl FnOnce(&Path, &Path), at: &str) -> [u32; 4] {
    let own = Own::new();
    let holder = own.directory("holder", 0o775);
    let root = own.directory("holder/root", 0o775);
    let other = own.directory("other", 0o775);
    let inner = own.directory("other/inner", 0o775);
    narrow_between(&root, || change(&root, &other)).expect("the opened root is narrowed");
    [&holder, &other, &inner, &own.0.join(at)].map(|path| mode(path))
}

/// After the root opens, the callback renames it to `holder/kept` and puts a link to `other/inner`
/// at its name. `narrow` opens `..` on the root's descriptor, so it narrows `holder`. A lookup of
/// `..` through the root's name would narrow `other`, as the moved case below shows `changed` can
/// observe.
#[test]
fn narrow_opens_the_holder_on_the_root_s_descriptor_where_a_link_takes_the_root_s_name() {
    let linked = |root: &Path, other: &Path| {
        fs::rename(root, root.with_file_name("kept")).expect("the root is renamed");
        symlink(other.join("inner"), root).expect("the link is made");
    };
    assert_eq!(changed(linked, "holder/kept"), [0o755, 0o775, 0o775, 0o755]);
}

/// A root that moves into `other` after it opens has `other` as `..` of its descriptor. `narrow`
/// clears the group write bit on both `other` and the moved root, and `holder`, where the root's
/// name stood, keeps its mode.
#[test]
fn narrow_clears_the_write_bits_of_the_directory_a_root_moves_into_between_the_opens() {
    let moved = |root: &Path, other: &Path| {
        fs::rename(root, other.join("kept")).expect("the root is moved");
    };
    assert_eq!(changed(moved, "other/kept"), [0o775, 0o755, 0o775, 0o755]);
}

/// The text with which [`judgment`] refuses a lineage whose first shared member is `shared`.
fn refusal(shared: &Path) -> String {
    format!(
        "another user owns or can write {:?}; build under a target directory of your own",
        [shared]
    )
}

/// [`judgment`] reads a directory only behind every directory above it. At the judgment of `top`
/// the case moves `mid` away and puts a directory that the group can write at its name: the walk
/// then reads that directory and refuses the root by it, which holds only where `mid` is read
/// behind the judgment of `top`. The seam is handed the directories from `/` down to `top`, each
/// once and in that order, and none below the refused one. A lineage with two shared members is
/// refused by the upper one alone.
#[test]
fn the_judgment_reads_each_directory_ahead_of_the_member_below_it() {
    let own = Own::new();
    let top = own.directory("top", 0o755);
    let mid = own.directory("top/mid", 0o755);
    let leaf = own.directory("top/mid/leaf", 0o755);
    assert_eq!(judgment(&leaf).as_ref(), Ok(&leaf), "the lineage as made");
    let mut read = Vec::new();
    let walked = judgment_between(&leaf, &mut |member| {
        read.push(member.to_path_buf());
        if member == top {
            fs::rename(&mid, own.0.join("kept")).expect("the descendant is moved away");
            own.directory("top/mid", 0o775);
            own.directory("top/mid/leaf", 0o755);
        }
    });
    assert_eq!(walked, Err(refusal(&mid)));
    let mut down: Vec<PathBuf> = top.ancestors().map(Path::to_path_buf).collect();
    down.reverse();
    assert_eq!(read, down, "the members read ahead of the refused one");
    let upper = own.directory("upper", 0o775);
    let lower = own.directory("upper/lower", 0o775);
    assert_eq!(judgment(&lower), Err(refusal(&upper)));
}

/// The walk judges a link by its target, so its last step holds the root to the path it judged.
/// At the judgment of `top` the case puts a link to a private directory at the name of `mid`: each
/// member the walk then reads passes, the root resolves below the link's target, and [`judgment`]
/// refuses a root that no longer resolves to the path it judged.
#[test]
fn the_judgment_refuses_a_root_that_resolves_elsewhere_behind_the_walk() {
    let own = Own::new();
    let top = own.directory("top", 0o755);
    let mid = own.directory("top/mid", 0o755);
    let leaf = own.directory("top/mid/leaf", 0o755);
    let other = own.directory("other", 0o755);
    let elsewhere = own.directory("other/leaf", 0o755);
    let walked = judgment_between(&leaf, &mut |member| {
        if member == top {
            fs::rename(&mid, own.0.join("kept")).expect("the descendant is moved away");
            symlink(&other, &mid).expect("the link is made");
        }
    });
    let moved = format!(
        "the scratch root {} resolves to {} behind its judgment",
        leaf.display(),
        elsewhere.display()
    );
    assert_eq!(walked, Err(moved));
}

/// The walk judges the resolved path, so a root that is gone behind the walk is named by that
/// path. The case hands the judgment a link to the leaf and moves the leaf away behind the leaf's
/// own judgment: the refusal names the leaf and the error of a missing entry. The link's name
/// would send the reader to an entry that still stands.
#[test]
fn a_root_that_is_gone_behind_its_judgment_is_named_by_its_resolved_path() {
    let own = Own::new();
    let leaf = own.directory("leaf", 0o755);
    let link = own.0.join("link");
    symlink(&leaf, &link).expect("the link is made");
    let walked = judgment_between(&link, &mut |member| {
        if member == leaf {
            fs::rename(&leaf, own.0.join("kept")).expect("the root is moved away");
        }
    });
    let missing = io::Error::from_raw_os_error(libc::ENOENT);
    let gone = format!("the scratch root {}: {missing}", leaf.display());
    assert_eq!(walked, Err(gone));
}

/// Each member of a resolved root has to stand at its turn of the walk. The case moves the leaf
/// away behind the judgment of `mid` and, where the walk hands it the leaf, puts a leaf that the
/// group can write at the name ahead of the walk's last step: the walk refuses the leaf by its
/// name and the error of a missing entry. A walk that passes over an absent member returns that
/// open leaf.
#[test]
fn a_member_that_is_absent_at_its_turn_of_the_walk_is_refused_by_its_name() {
    let own = Own::new();
    own.directory("top", 0o755);
    let mid = own.directory("top/mid", 0o755);
    let leaf = own.directory("top/mid/leaf", 0o755);
    let walked = judgment_between(&leaf, &mut |member| {
        if member == mid {
            fs::rename(&leaf, own.0.join("kept")).expect("the leaf is moved away");
        } else if member == leaf {
            own.directory("top/mid/leaf", 0o775);
        }
    });
    let missing = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(walked, Err(format!("{}: {missing}", leaf.display())));
}

/// [`read_once`] asks for the status of its member one time and judges that answer by the whole
/// rule. Each row hands it an owner, a mode and an overflow id of its own, for the user 7 and a
/// member that stands nowhere, so a second look at the member by its name fails, and the answers
/// are counted. A private directory of this user or of root passes beside another overflow id and
/// on a host that has none. It is refused where its owner is another account or reads as the id,
/// and where its group or others can write it, sticky or not. An error in the status's place is
/// returned behind the member's name.
///
/// The walk's own [`owner_and_mode`] then stands in the status's place. It gives this user and the
/// whole mode of each directory that the case made with mode 0700, 0755, 0775 and 0757; of the last
/// three the first passes, and the two that the group or others can write are refused. A member that
/// stands nowhere is refused by the system's error.
#[test]
fn one_read_of_a_member_judges_its_owner_its_mode_and_the_overflow_id() {
    let own = Own::new();
    let made =
        owner_and_mode(&own.directory("status", 0o700)).expect("the directory's status reads");
    assert_eq!(made, (user(), 0o40700));
    let member = own.0.join("absent");
    let judged = |answer: io::Result<(u32, u32)>, overflow| {
        let mut asked = Vec::new();
        let judged = read_once(&member, 7, overflow, |path| {
            asked.push(path.to_path_buf());
            answer
        });
        assert_eq!(
            asked,
            [&*member],
            "the members asked for, overflow id {overflow:?}"
        );
        judged
    };
    for (owner, mode, overflow, passes) in [
        (7, 0o40755, Some(9), true),
        (0, 0o40755, Some(9), true),
        (7, 0o40755, None, true),
        (0, 0o40755, None, true),
        (8, 0o40755, None, false),
        (7, 0o40755, Some(7), false),
        (0, 0o40755, Some(0), false),
        (7, 0o40775, None, false),
        (7, 0o40757, None, false),
        (0, 0o41777, None, false),
    ] {
        assert_eq!(
            judged(Ok((owner, mode)), overflow),
            if passes {
                Ok(())
            } else {
                Err(refusal(&member))
            },
            "owner {owner}, mode {mode:o}, overflow id {overflow:?}"
        );
    }
    let denied = || io::Error::from_raw_os_error(libc::EACCES);
    let unread = format!("{}: {}", member.display(), denied());
    assert_eq!(judged(Err(denied()), None), Err(unread));
    for (mode, passes) in [(0o755, true), (0o775, false), (0o757, false)] {
        let real = own.directory(&format!("{mode:o}"), mode);
        let status = owner_and_mode(&real).expect("the directory's status reads");
        assert_eq!(status, (user(), 0o40000 | mode), "the mode {mode:o}");
        assert_eq!(
            read_once(&real, user(), None, owner_and_mode),
            if passes { Ok(()) } else { Err(refusal(&real)) },
            "a directory of mode {mode:o}"
        );
    }
    let missing = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        read_once(&member, 7, None, owner_and_mode),
        Err(format!("{}: {missing}", member.display()))
    );
}

/// [`owner_and_mode`] takes the owner and the mode from one read of a status. A descriptor's link
/// under `/proc/self/fd` names a directory of this user and `/proc` by turns, without a pause, and
/// the two differ in both: each answer for the link is the owner and the mode of one of them.
///
/// Beside each answer the case reads the owner and the mode by two reads of its own. It ends once
/// twenty of those pairs held the owner of one directory and the mode of the other, so an answer
/// made of two reads had as many turns to hold such a pair, and it fails where a minute does not
/// bring the twenty. Where this user owns `/proc`, as in a run by root, no owner tells the two
/// apart: the case prints a line and judges nothing.
#[cfg(target_os = "linux")]
#[test]
fn the_owner_and_the_mode_of_a_member_are_of_one_read_of_its_status() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    const TURNS: u32 = 20;
    let own = Own::new();
    let mine = own.directory("mine", 0o700);
    let [mine, proc] =
        [&*mine, Path::new("/proc")].map(|path| File::open(path).expect("the directory opens"));
    let stands = proc.metadata().expect("the status of /proc reads");
    if stands.uid() == user() {
        println!("skipped: this user owns /proc");
        return;
    }
    let whole = [(user(), 0o40700), (stands.uid(), stands.mode())];
    let mut held = std::os::fd::OwnedFd::from(mine.try_clone().expect("the directory is held"));
    let link = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let done = AtomicBool::new(false);
    let (torn, split) = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                for next in [&proc, &mine] {
                    rustix::io::dup3(next, &mut held, rustix::io::DupFlags::CLOEXEC)
                        .expect("the descriptor takes the next directory");
                }
            }
        });
        let (limit, mut torn, mut split) = (Instant::now() + Duration::from_secs(60), None, 0);
        while torn.is_none() && split < TURNS && Instant::now() < limit {
            let answer = owner_and_mode(&link).ok();
            torn = (!whole.map(Some).contains(&answer)).then_some(answer);
            let owner = fs::metadata(&link).map(|status| status.uid());
            let mode = fs::metadata(&link).map(|status| status.mode());
            let pair = owner.ok().zip(mode.ok());
            split += u32::from(pair.is_some_and(|pair| !whole.contains(&pair)));
        }
        done.store(true, Ordering::Relaxed);
        (torn, split)
    });
    assert_eq!(torn, None, "an answer that is neither of {whole:?}");
    assert_eq!(split, TURNS, "the case's own pairs of two reads");
}

/// A directory whose owner reads as the kernel's overflow id is refused, also where that id is
/// this user's or root's, which the library's clause trusts. Another overflow id refuses no
/// owner, and neither does a host that has no such id. The owner 7 stands for this user.
#[test]
fn an_owner_that_reads_as_the_overflow_id_is_unmapped_and_no_other_owner_is() {
    for (owner, overflow, refused) in [
        (7, Some(7), true),
        (0, Some(0), true),
        (7, Some(9), false),
        (0, Some(7), false),
        (7, None, false),
    ] {
        assert_eq!(
            unmapped(owner, overflow),
            refused,
            "owner {owner}, overflow id {overflow:?}"
        );
    }
}

/// The read gives the id that the host's file states, which the case parses by itself.
/// [`private_under`] passes a private directory beside another id and on a host that has none, and
/// refuses it by itself where its owner reads as the id.
///
/// [`private`] and [`judgment`] then run where [`OVERFLOW_FILE`] names a file that gives no id:
/// each refuses the same directory by that file's path and the cause, the walk judges no member,
/// and a root that is gone is refused by the file too. The file is one that is absent, one behind
/// a link that names itself, one below a regular file, a directory, a regular file off procfs
/// whose text states an id, a file of procfs with another text, and a FIFO with no writer. The
/// text of procfs is the name that the case gives the thread of the calls. An open that waits at
/// the FIFO would not return, so each row has a limit.
#[cfg(target_os = "linux")]
#[test]
fn the_overflow_id_is_the_host_s_and_a_file_off_procfs_and_a_fifo_state_none() {
    use std::io::Read;
    let own = Own::new();
    let host = open_regular(Path::new("/proc/sys/kernel/overflowuid"));
    let Ok(Opened::File(host)) = host else {
        panic!("the host's file opens as a regular one: {host:?}");
    };
    let mut stated = String::new();
    let read = host.take(64).read_to_string(&mut stated);
    read.expect("the host's file reads");
    let stated = stated
        .trim_end()
        .parse()
        .expect("the host's file states an id");
    assert_eq!(overflow_id(), Ok(Some(stated)), "the host's file");
    let status = fs::metadata(&own.0).expect("the directory's status reads");
    for (overflow, judged) in [
        (Some(status.uid() + 1), Ok(())),
        (None, Ok(())),
        (Some(status.uid()), Err(refusal(&own.0))),
    ] {
        assert_eq!(private_under(&own.0, Ok(overflow)), judged, "{overflow:?}");
    }
    let [absent, off, fifo] = ["absent", "overflowuid", "fifo"].map(|name| own.0.join(name));
    fs::write(&off, "65534\n").expect("the file is written");
    let made = Command::new("mkfifo").arg(&fifo).status();
    assert!(made.expect("mkfifo starts").success(), "mkfifo");
    let looped = own.0.join("looped");
    symlink(&looped, &looped).expect("the link is made");
    let [no_loop, no_directory] =
        [libc::ELOOP, libc::ENOTDIR].map(|code| io::Error::from_raw_os_error(code).to_string());
    let named = PathBuf::from("/proc/thread-self/comm");
    for (file, cause) in [
        (absent, "it is absent"),
        (looped, &no_loop),
        (off.join("below"), &no_directory),
        (own.0.clone(), "it is no regular file"),
        (off, "it stands on another file system than procfs"),
        (named, r#"it opens with "no id\n", which states no id"#),
        (fifo, "it is no regular file"),
    ] {
        let unread = format!(
            "the kernel's overflow id is not read at {}: {cause}; an owner that the user \
             namespace maps to no id could pass as this user or root, so run where /proc shows \
             that file",
            file.display()
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        let (root, gone) = (own.0.clone(), own.0.join("gone"));
        let calls = move || {
            OVERFLOW_FILE.set(file);
            let mut judged = Vec::new();
            let walked = judgment_between(&root, &mut |member| judged.push(member.to_path_buf()));
            let roots = [walked, judgment(&root), judgment(&gone)];
            drop(sender.send((private(&root), roots, judged)));
        };
        let thread = std::thread::Builder::new().name("no id".into());
        thread.spawn(calls).expect("the thread starts");
        let answers = receiver.recv_timeout(std::time::Duration::from_secs(20));
        let (directory, roots, judged) = answers.expect("the calls return inside their limit");
        assert_eq!(directory, Err(unread.clone()), "the directory");
        assert_eq!(roots, [(); 3].map(|()| Err(unread.clone())), "the roots");
        assert_eq!(judged, Vec::<PathBuf>::new(), "the members judged");
    }
}

/// [`prepare`] judges each directory on the way to the root's holder ahead of any write. Under a
/// directory that the group can write, a root and a holder of mode 0775 keep their modes behind
/// the refusal, which names that directory, whether the root is spelled through that directory
/// or through a link to its holder, and a root with one, two or three names yet to be made is
/// refused the same way with none of them made. The same holds where the resolved lineage is
/// private and the holder is reached through a link in a directory that the group can write: the
/// refusal names the link's directory. Once the owner alone can write the first directory, the
/// same calls narrow both and make each missing root. A relative root is refused ahead of any
/// write: its spelling here leads through a file, under which nothing can be made.
#[test]
fn the_preparation_refuses_a_shared_lineage_ahead_of_any_write() {
    let own = Own::new();
    let over = own.directory("over", 0o775);
    let holder = own.directory("over/holder", 0o775);
    let root = own.directory("over/holder/root", 0o775);
    symlink(&holder, own.0.join("link")).expect("the link is made");
    let linked = own.0.join("link/root");
    let unmade = ["holder/one", "first/two", "first/second/three"].map(|name| over.join(name));
    for spelling in [&root, &linked].into_iter().chain(&unmade) {
        assert_eq!(
            prepare(spelling),
            Err(refusal(&over)),
            "{}",
            spelling.display()
        );
    }
    assert_eq!(
        (mode(&holder), mode(&root)),
        (0o775, 0o775),
        "both modes stand as they were"
    );
    for absent in [holder.join("one"), over.join("first")] {
        assert!(
            fs::symlink_metadata(&absent).is_err(),
            "the refused preparation made {}",
            absent.display()
        );
    }
    let open = own.directory("open", 0o775);
    own.directory("shut", 0o755);
    let held = own.directory("shut/holder", 0o775);
    let inner = own.directory("shut/holder/root", 0o775);
    symlink(&held, open.join("holder")).expect("the link is made");
    for name in ["holder/root", "holder/unmade"] {
        assert_eq!(prepare(&open.join(name)), Err(refusal(&open)), "{name}");
    }
    assert_eq!(
        (mode(&held), mode(&inner)),
        (0o775, 0o775),
        "both modes behind the link stand as they were"
    );
    assert!(
        fs::symlink_metadata(held.join("unmade")).is_err(),
        "the refused preparation made a root behind the link"
    );
    fs::set_permissions(&over, Permissions::from_mode(0o755)).expect("the mode is set");
    assert_eq!(prepare(&linked), Ok(()));
    assert_eq!(
        (mode(&over), mode(&holder), mode(&root)),
        (0o755, 0o755, 0o755)
    );
    for spelling in &unmade {
        assert_eq!(prepare(spelling), Ok(()), "{}", spelling.display());
        assert!(spelling.is_dir(), "{} is made", spelling.display());
    }
    let relative = "Cargo.toml/tmp";
    assert_eq!(
        prepare(Path::new(relative)),
        Err(format!("the scratch root {relative} is relative"))
    );
}

/// A holder or a root that keeps a write bit behind the clearing is refused by the judgment of
/// the whole lineage: [`narrowed`] leaves a sticky directory its mode, and [`prepare`] names it
/// behind the clearing of the other one.
#[test]
fn the_preparation_refuses_a_holder_and_a_root_that_the_clearing_leaves_shared() {
    let own = Own::new();
    for (name, modes, by_root, after) in [
        ("sticky-holder", (0o1777, 0o775), false, (0o1777, 0o755)),
        ("sticky-root", (0o775, 0o1777), true, (0o755, 0o1777)),
    ] {
        let holder = own.directory(name, modes.0);
        let root = own.directory(&format!("{name}/root"), modes.1);
        let refused = if by_root { &root } else { &holder };
        assert_eq!(prepare(&root), Err(refusal(refused)), "{name}");
        assert_eq!((mode(&holder), mode(&root)), after, "{name}");
    }
}

/// [`scratch_root`] returns the root as spelled, and a spelling can lead through a link whose own
/// directory the resolved path never names. With such a link in a directory that the group can
/// write, [`judgment`] passes the resolved root and [`prepare`] refuses the spelled one by that
/// directory; once the owner alone can write it, the preparation passes. A second spelling leads
/// through two further links, the middle one in a directory that the group can write and that is
/// neither an ancestor of the spelling nor of the resolved root: the preparation refuses it by
/// that directory, which a judgment of the spelling's own ancestors would pass, and with the write
/// bit moved to the last link's directory it refuses by that one.
#[test]
fn the_preparation_refuses_a_spelling_that_leads_through_a_link_in_a_shared_directory() {
    let own = Own::new();
    let open = own.directory("open", 0o775);
    own.directory("private", 0o755);
    own.directory("private/holder", 0o755);
    let root = own.directory("private/holder/root", 0o755);
    let link = open.join("tmp");
    symlink(&root, &link).expect("the link is made");
    assert_eq!(judgment(&link).as_ref(), Ok(&root));
    assert_eq!(prepare(&link), Err(refusal(&open)));
    fs::set_permissions(&open, Permissions::from_mode(0o755)).expect("the mode is set");
    assert_eq!(prepare(&link), Ok(()));
    let hop = own.directory("hop", 0o775);
    let outer = own.directory("outer", 0o755);
    symlink(&link, hop.join("mid")).expect("the link is made");
    let chained = outer.join("tmp");
    symlink(hop.join("mid"), &chained).expect("the link is made");
    assert_eq!(judgment(&chained).as_ref(), Ok(&root));
    assert_eq!(prepare(&chained), Err(refusal(&hop)));
    for (directory, mode) in [(&hop, 0o755), (&open, 0o775)] {
        fs::set_permissions(directory, Permissions::from_mode(mode)).expect("the mode is set");
    }
    assert_eq!(prepare(&chained), Err(refusal(&open)));
}

/// [`refused_with_nothing_made`] fails a constructor that made a directory in its root and removed
/// it again ahead of its refusal: the root holds no entry, and its modification time moved.
#[test]
#[should_panic(expected = "a directory was made under the refused root and removed")]
fn a_directory_made_and_removed_ahead_of_the_refusal_is_not_taken_for_nothing_made() {
    let own = Own::new();
    let root = own.directory("root", 0o700);
    refused_with_nothing_made(&root, || {
        let made = root.join("made");
        fs::create_dir(&made).expect("the directory is made");
        fs::remove_dir(&made).expect("the directory is removed");
        panic!("refused behind {}", made.display());
    });
}

const MADE: &str = "KESTRIKE_TOOLS_SCRATCH_ROOT_MADE";

const UMASKS: &str =
    "narrow_makes_a_missing_root_and_its_parents_with_mode_0755_under_a_umask_of_002_and_of_022";

/// The umask case prints this prefix and a row's mask in octal once that row's assertions passed.
const ROW: &str = "the umask row passed: ";

/// Each row runs the case in a child process because changing the umask affects every thread in a
/// process. The child claims the token of the row's directory, which [`MADE`] names, and calls
/// `narrow` on a path below that directory. Its directory `probe`, made with mode 0777, shows the
/// child's umask.
#[test]
fn narrow_makes_a_missing_root_and_its_parents_with_mode_0755_under_a_umask_of_002_and_of_022() {
    if let Some(place) = started_again(MADE) {
        let probe = DirBuilder::new().mode(0o777).create(place.join("probe"));
        probe.expect("the probe is made");
        narrow(&place.join("first/second/root")).expect("the missing root is made");
        return;
    }
    let case = crate::case_id(module_path!(), UMASKS);
    for (mask, probe) in [(0o002, 0o775), (0o022, 0o755)] {
        let own = Own::new();
        #[cfg(target_os = "linux")]
        crate::pre_push_checks::row_place::clear_default_list(&own.0);
        expect_child(&own.0);
        let mut child =
            Command::new(std::env::current_exe().expect("the test executable is known"));
        child
            .args(["--exact", &case, "--test-threads", "1"])
            .env(MADE, &own.0);
        // SAFETY: the closure runs in the child before `execve` and calls `umask` alone, which is
        // async-signal-safe.
        unsafe {
            child.pre_exec(move || {
                libc::umask(mask);
                Ok(())
            })
        };
        let ran = finished(spawn_with_input(&mut child, ""));
        assert!(
            ran.code == Some(0) && ran.stdout.contains("1 passed") && !unclaimed(&own.0),
            "umask {mask:o}: {}{}",
            ran.stdout,
            ran.stderr
        );
        let made = ["probe", "first", "first/second", "first/second/root"];
        assert_eq!(
            made.map(|name| mode(&own.0.join(name)) & 0o777),
            [probe, 0o755, 0o755, 0o755],
            "umask {mask:o}"
        );
        println!("{ROW}{mask:o}");
    }
}

/// The directory [`MADE`] names holds no token here, so the started process runs the rows of the
/// umask case itself and its children take directories of their own. `passed` requires one passed
/// test and an empty directory; a process that took the child's part there would make `probe` and
/// `first` in it. Each row's line shows that the started process ran that row to its end.
#[cfg(target_os = "linux")]
#[test]
fn the_made_variable_over_a_directory_without_a_token_still_runs_the_umask_rows() {
    let ran = crate::restart::without_token(&crate::case_id(module_path!(), UMASKS), &[MADE]);
    let stdout = ran.passed();
    for mask in ["2", "22"] {
        let row = format!("{ROW}{mask}");
        assert!(
            stdout.lines().any(|line| line.ends_with(&row)),
            "{}",
            ran.shown
        );
    }
}

#[test]
fn the_guards_refuse_a_shared_root_until_narrow_clears_its_write_bits() {
    let own = Own::new();
    let root = own.directory("root", 0o775);
    let shared = shared_directories(&root).expect("the lineage reads");
    assert!(shared.contains(&root), "{shared:?}");
    let reached = format!(
        "is reached through {}, which is writable by its group or by other users and has no sticky bit",
        root.display()
    );
    let refused = probe(&root);
    assert_eq!(refused.code, Some(2), "{}", refused.stderr);
    assert!(refused.stderr.contains(&reached), "{}", refused.stderr);
    narrow(&root).expect("the stand-in is narrowed");
    let shared = shared_directories(&root).expect("the lineage reads");
    assert!(!shared.contains(&root), "{shared:?}");
    let passed = probe(&root);
    assert_eq!((passed.code, passed.stderr.as_str()), (Some(0), ""));
}

/// [`probe`] isolates the scratch-directory guard from the lookup of the Git executable. Naming
/// `origin` makes the tool attempt `git remote`, and the lookup fails before Git starts.
#[test]
fn the_probe_starts_no_git_command() {
    let own = Own::new();
    let root = own.directory("root", 0o755);
    let named = probe_to(&root, "origin");
    assert_eq!(named.code, Some(1), "{}", named.stderr);
    assert!(
        named.stderr.starts_with("pre-push-checks: git: "),
        "{}",
        named.stderr
    );
    let unnamed = probe(&root);
    assert_eq!(
        (unnamed.code, unnamed.stderr.as_str()),
        (Some(0), ""),
        "the probed tool started a Git command"
    );
}

/// A case file that read the variable itself could take the root ahead of the preparation and the
/// judgment that the first call of [`scratch_root`] makes.
#[test]
fn this_file_alone_names_the_variable_of_the_root_in_a_string() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    assert_eq!(
        readers(&tests, fs::DirEntry::file_type),
        Ok(vec![PathBuf::from("scratch_support.rs")]),
        "a case takes its scratch root from `scratch_support::scratch_root`"
    );
}

/// `readers` matches the quotation marks as part of the search, so a bare `CARGO_TARGET_TMPDIR`
/// identifier does not match.
const NAMED: &str = "\"CARGO_TARGET_TMPDIR\"";

/// `readers` returns, relative to `tests` and sorted, each regular `.rs` file below `tests` whose
/// text holds [`NAMED`]. It skips dot-prefixed entries and each entry `kind` reports as neither a
/// directory nor a regular file.
///
/// # Errors
///
/// The text names the directory whose listing failed, or the entry whose type or text failed to
/// read, followed by the error.
fn readers(
    tests: &Path,
    kind: impl Fn(&fs::DirEntry) -> io::Result<fs::FileType>,
) -> Result<Vec<PathBuf>, String> {
    let failed = |path: &Path, error: io::Error| format!("{}: {error}", path.display());
    let mut readers = Vec::new();
    let mut pending = vec![tests.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).map_err(|error| failed(&directory, error))? {
            let entry = entry.map_err(|error| failed(&directory, error))?;
            let path = entry.path();
            let below = path.strip_prefix(tests).expect("below tests/");
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let kind = kind(&entry).map_err(|error| failed(&path, error))?;
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|extension| extension == "rs")
            {
                let text = fs::read_to_string(&path).map_err(|error| failed(&path, error))?;
                if text.contains(NAMED) {
                    readers.push(below.to_owned());
                }
            }
        }
    }
    readers.sort_unstable();
    Ok(readers)
}

/// Each skipped entry holds the text of the three reported files, so a scan that lost a skip
/// reports that entry; the links lead to a reported file and to its directory. A directory named
/// `measure` directly under the tree, the name of a case directory under `tests/`, is scanned as
/// every other one. The texts are the fixture's own: a changed [`NAMED`] changes no file of the
/// tree. The tree's dot-prefixed name keeps a scan that starts above the case's directory out of
/// it. Each row with a changed type read has one entry at which the scan can fail, so its error
/// is the same in any listing order.
#[test]
fn the_scan_reports_regular_rs_files_alone_and_names_the_entry_whose_type_read_fails() {
    let own = Own::new();
    let tree = own.directory(".tree", 0o700);
    for directory in ["sub", "sub/inner", ".dot", "measure"] {
        own.directory(&format!(".tree/{directory}"), 0o700);
    }
    let source = "let root = std::env::var(\"CARGO_TARGET_TMPDIR\");";
    let skipped = [".dotted.rs", ".dot/in.rs", "named.txt"];
    let named = ["measure/in.rs", "sub/inner/in.rs", "sub/named.rs"];
    for file in named.iter().chain(&skipped) {
        fs::write(tree.join(file), source).expect("the file is written");
    }
    let unnamed = "CARGO_TARGET_TMPDIR \"XCARGO_TARGET_TMPDIR\" \"CARGO_TARGET_TMPDIR_X\"";
    fs::write(tree.join("plain.rs"), unnamed).expect("the file is written");
    symlink(tree.join("sub/named.rs"), tree.join("link.rs")).expect("the link is made");
    symlink(tree.join("sub"), tree.join("linked")).expect("the link is made");
    let reported = Ok(named.map(PathBuf::from).to_vec());
    assert_eq!(readers(&tree, fs::DirEntry::file_type), reported);
    let typed = |name: &'static str, kind: fn() -> io::Result<fs::FileType>| {
        move |entry: &fs::DirEntry| match entry.file_name().to_str() {
            Some(entry) if entry == name => kind(),
            _ => entry.file_type(),
        }
    };
    let failed = |name: &str, code: i32| {
        let error = io::Error::from_raw_os_error(code);
        Err(format!("{}: {error}", tree.join(name).display()))
    };
    fs::write(tree.join("device.rs"), source).expect("the file is written");
    let device = || fs::metadata("/dev/null").map(|status| status.file_type());
    assert_eq!(
        readers(&tree, typed("device.rs", device)),
        reported,
        "an entry whose type is neither a directory nor a regular file is skipped"
    );
    fs::remove_file(tree.join("device.rs")).expect("the file is removed");
    let unread = || Err(io::Error::from_raw_os_error(libc::EIO));
    assert_eq!(
        readers(&tree, typed("sub", unread)),
        failed("sub", libc::EIO)
    );
    let directory = || fs::metadata("/").map(|status| status.file_type());
    assert_eq!(
        readers(&tree, typed("plain.rs", directory)),
        failed("plain.rs", libc::ENOTDIR),
        "a failed listing names the directory it listed"
    );
    fs::write(tree.join("sub/bytes.rs"), [0xff]).expect("the file is written");
    let text = readers(&tree, fs::DirEntry::file_type).expect_err("the bytes are no UTF-8 text");
    let file = format!("{}: ", tree.join("sub/bytes.rs").display());
    assert!(text.starts_with(&file), "{text}");
}

/// The stand-in writes `ran` beside itself, so the same script works across case directories.
pub const MARK: &str = "echo ran > \"${0%/*}/ran\"";

/// SIGXFSZ's bit in a `SigIgn` mask of `/proc/<pid>/status`.
pub const FILE_SIZE: u64 = 1 << (libc::SIGXFSZ - 1);

/// `executable_on` panics when no entry of `path` holds a regular file named `program` that this
/// process may execute.
pub fn executable_on(program: &str, path: &std::ffi::OsStr) -> PathBuf {
    let found = std::env::split_paths(path)
        .map(|directory| directory.join(program))
        .find(|candidate| {
            fs::metadata(candidate).is_ok_and(|status| status.is_file()) && runnable(candidate)
        })
        .unwrap_or_else(|| panic!("an executable {program} stands on {path:?}"));
    std::path::absolute(&found).expect("the program's path is made absolute")
}

/// `runnable` holds for a path that this process may execute, judged by its effective user and
/// groups.
pub fn runnable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `faccessat` takes its other
    // three arguments by value.
    unsafe { libc::faccessat(libc::AT_FDCWD, name.as_ptr(), libc::X_OK, libc::AT_EACCESS) == 0 }
}

/// The stand-in runs `record` and then becomes the program whose path the environment variable
/// `delegate` holds. When `interpreter` is false, the script starts with `record`, so direct execution
/// fails with `ENOEXEC` if `record` starts with an ordinary shell command.
pub fn delegating(interpreter: bool, record: &str, delegate: &str) -> String {
    let line = if interpreter { "#!/bin/sh\n" } else { "" };
    format!("{line}{record}\nexec \"${delegate}\" \"$@\"\n")
}

/// A stand-in's line that appends `name` and the stand-in's own `SigIgn` mask to the file `ignored`
/// beside the stand-in. The mask is the shell's, which inherits each ignored signal across `exec`.
pub fn mask_record(name: &str) -> String {
    format!(
        "echo \"{name} $(awk '/^SigIgn:/ {{ print $2 }}' /proc/$$/status)\" >> \"${{0%/*}}/ignored\""
    )
}

pub fn ignored_masks(directory: &Path, name: &str) -> Vec<u64> {
    let log = directory.join("ignored");
    fs::read_to_string(&log)
        .unwrap_or_else(|error| panic!("{}: {error}", log.display()))
        .lines()
        .filter_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
        .map(|mask| u64::from_str_radix(mask, 16).expect("a SigIgn mask is hexadecimal"))
        .collect()
}

/// `ignoring_file_size` removes the record beside `wrapper`, starts `wrapper` under a shell that
/// ignores SIGXFSZ, and returns SIGXFSZ's bit of each mask that start recorded. A result of
/// [`FILE_SIZE`] alone shows that the wrapper's record detects an inherited ignored disposition.
pub fn ignoring_file_size(wrapper: &Path, delegate: &str, real: &Path) -> Vec<u64> {
    let directory = wrapper.parent().expect("the wrapper stands in a directory");
    fs::remove_file(directory.join("ignored")).expect("the record is removed");
    let name = wrapper
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .expect("the wrapper has a UTF-8 name");
    let ignoring = Command::new("/bin/sh")
        .args(["-c", "trap '' XFSZ; exec \"$0\" --version"])
        .arg(wrapper)
        .env(delegate, real)
        .output()
        .expect("the wrapper runs");
    assert!(ignoring.status.success(), "{ignoring:?}");
    ignored_masks(directory, name)
        .iter()
        .map(|mask| mask & FILE_SIZE)
        .collect()
}
