//! `Scratch` is the checked scratch directory of the tools crate's test code, for the suites that
//! make theirs through it: a directory the test process made itself, with mode 0700, which it
//! tries to remove by name on drop. The drop ignores a failed removal, so a case that must show
//! its tree removed hands its value to [`Scratch::removed`], which returns the removal's error. A
//! value keeps the path its directory was made at until [`Scratch::disowned`] takes it, and a
//! value whose path was taken removes nothing. A case that acts on its directory by hand under a
//! live value, by a removal, a rename or a replacement, gives the path up ahead of its first act,
//! by one of two entries and not by both: through [`Scratch::released`], which consumes the
//! value, where it needs the value no more, or through [`Scratch::disowned`], which leaves the
//! value in place to read. Behind `disowned` the value goes to neither consuming entry, each of
//! which panics where the path was taken. A case whose own tree still stands at the made path
//! and is to go hands its value to [`Scratch::removed`]. A type of a suite that removes its
//! directory itself takes the path through `released` at the making.
//!
//! Ahead of a removal, on the drop and in [`Scratch::removed`], the helper reads the mount table
//! of the removing thread once, whole, and removes nothing where the table names a mount point at
//! the directory or below it: a recursive removal enters a mounted directory and unlinks what
//! stands behind it, a bound directory of another tree among it. The drop then leaves the tree in
//! place and says nothing, and `removed` returns an error that names the mount point. A table that
//! does not read, that holds no line, that ends inside a line, or that holds a line whose mount
//! point does not decode to an absolute path counts as a mount found. The refusal is every
//! value's whose directory encloses the mount point: a suite's value leaves its tree while a mount
//! stands below a row's directory inside it, whether the row's value still holds its path or gave
//! it up. On a host that is not Linux, which serves no such table and on which no case mounts, a
//! removal is the removal by name.
//!
//! What the look does not show: a mount made between the read and the removal, as another thread
//! of the process can make one, since the table is a snapshot; a table cut at the end of a line
//! with no error, which reads as a whole one; a stand-in at the table's name, as a file bound
//! over it, which is read as the table; and a mount over a directory above the scratch, which
//! puts another tree at the made path, since a value holds no identity of its directory.
//!
//! The entries `new` and `within` check the lineage of the parent they make the directory in. The
//! check is a reading of each member's reported owner id and mode bits, as this process sees
//! them, from the root down to the parent: it reads a directory only behind every directory above
//! it, and refuses at the first one its rule does not pass, before it reads anything below. The
//! rule refuses a member that another user owns, or that group or others can write by its mode
//! bits with no sticky bit. What the check shows holds while the owners it trusts rename no member
//! of the lineage, relax no mode and give no member to another owner. It reads nothing else of a
//! member: it reads no uid map, and it reads no access list, which can give another account the
//! right to add and delete entries in a directory whose owner and mode pass the rule. It trusts
//! three owner ids: this user's, the one [`root_id`] returns, and 0, which in a user namespace is
//! that namespace's root even where it does not denote the initial root. This user's id is the
//! real user id, and the checking entries refuse, ahead of any `mkdir`, a process whose effective
//! user id differs from it. `mkdir` makes the scratch for the thread's file system user id, which
//! the helper does not read: behind the making and the mode step it reads the made entry once,
//! with no link followed, and refuses one that is no directory of mode 0700 or whose owner is not
//! the real user id. Behind a refusal it tries once to remove the directory it made, by a removal
//! of an empty directory whose failure it ignores, and returns the refusal.
//! The id [`root_id`] returns comes from the kernel alone: it is the owner of the overflow file
//! under `/proc/sys/kernel`, read from a descriptor that is opened name by name beneath `/proc`,
//! with no link followed and no wait for a writer, and only where `/proc` is the root of a procfs
//! and the file is a regular file on it. In every other case it is 0, which adds no id: a link, a
//! FIFO or an ordinary file at one of those names gives none and holds no caller. In a user
//! namespace every unmapped account reads as the overflow id. Where that id is this user's, 0 or
//! the one [`root_id`] returns, as it is where the namespace leaves the initial root unmapped,
//! the check does not tell such an account from a trusted one.
//!
//! Two builds compile this text. The library's unit tests include it from `src/paths_tests.rs`,
//! which re-exports its names, and the `tools` test executable includes it from
//! `tests/paths/helper.rs`, a module that holds no case, and re-exports it in `tests/paths/mod.rs`,
//! so both builds name the type `crate::paths::tests::Scratch`. The text names no path of either
//! crate: each includer supplies `SHARED` of the library's `ownership` module by `super::`, and the
//! text reads the real user id itself. Of the entries that make a directory, the `tools`
//! executable has the two checking ones alone: the items this text marks `pub(super)`,
//! `Scratch::unchecked` among them, end at the module that includes it. The three entries that
//! give a made path up, `Scratch::removed`, which removes by it, `Scratch::released` and
//! `Scratch::disowned`, stand in both builds, and so does `private_dir`, which makes a directory
//! at a path its caller names, checks no lineage and builds no value.
//! The library's unit tests add `Scratch::made` and `Scratch::under` in `src/paths_tests.rs`, which
//! check no lineage and trust the parent their caller passes.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::SHARED;

/// `Scratch` is a directory the test process created itself, with mode 0700, and tries to remove on
/// drop: the drop ignores a failed removal. A name that already exists is left as it is and the
/// next name is tried.
///
/// Every value holds a directory that this process made by [`made_private`], with a read of the
/// made directory's owner behind the mode step, as [`Scratch::unchecked`] does: the second field
/// is private, so this text alone builds a value, and it keeps the path at which the directory
/// was made until [`Scratch::disowned`] takes it, called by a case or through one of the two
/// consuming entries. On drop a value removes by that path, whatever a holder writes into `.0`,
/// and a value whose path was taken removes nothing.
///
/// A removal, on the drop and through [`Scratch::removed`], is [`removed_under`] of the removing
/// thread's mount table: it unlinks nothing where the table names a mount point at the directory
/// or below it, or does not read or parse. The drop then leaves the tree in place, silently.
///
/// The rule for a holder: one that acts on its directory by hand under a live value gives the
/// path up ahead of its first act, through [`Scratch::released`], which consumes the value, or
/// through [`Scratch::disowned`], which leaves it in place to read. The two are alternatives: a
/// value given up through `disowned` goes to neither consuming entry afterward, since each
/// panics where the path was taken. A removal of a whole tree that still stands at the made path
/// goes through [`Scratch::removed`], which removes the tree and returns the removal's error; a
/// case that removes its intact directory itself, as an empty one, releases the path directly
/// ahead of that removal. A
/// directory that stands at a name given up through any of the three is not removed by this
/// value.
///
/// What the rule does not show: a value holds no descriptor of its directory, since cases count
/// the descriptors their process holds at or under a scratch, so a removal by the made path does
/// not tell the directory that was made from another one at that path. A case that removes or
/// renames its directory by hand under a live value leaves to the drop, and to `removed`,
/// whatever then stands at that path, unless it gave the path up first through
/// [`Scratch::disowned`], which leaves the value in place to read.
pub(crate) struct Scratch(pub(crate) PathBuf, Option<PathBuf>);

fn real_uid() -> u32 {
    let effective = rustix::process::geteuid().as_raw();
    one_user(rustix::process::getuid().as_raw(), effective)
}

/// `one_user` returns the id `real` where it is the id `effective` too.
///
/// # Panics
///
/// `one_user` panics, naming both ids, where they differ: the lineage is checked for the real
/// user id, and the suites run with one id. `mkdir` makes the scratch for the thread's file
/// system user id, which is neither argument and which the helper does not read: [`foreign`]
/// judges the owner of the directory that was made.
pub(super) fn one_user(real: u32, effective: u32) -> u32 {
    assert!(
        real == effective,
        "the real user id {real} and the effective user id {effective} differ, so the lineage \
         would be checked for one account and the scratch made for the other; run the tests with \
         the real and effective user ids equal"
    );
    real
}

/// `root_id` returns the id under which this process reads the initial user namespace's root:
/// [`kernel_owner`] of the kernel's overflow file beneath `/proc`, which that root owns, so 0
/// where the kernel serves no such file.
/// In a user namespace that maps this user alone, the directories of root read as the overflow id,
/// and directories owned by other unmapped accounts report the same ID. `exposed` trusts that owner
/// ID but still flags group- or other-writable members that lack the sticky bit.
pub(super) fn root_id() -> u32 {
    kernel_owner(Path::new("/proc"), &["sys", "kernel", "overflowuid"])
}

/// `kernel_owner` returns the owner of the file that `names` lead to beneath `root`, where the
/// kernel serves that file. Each of `names` is one plain name, with no `/` in it and neither `.`
/// nor `..`: the function hands each to the open as it stands, so a name of more components
/// would follow a link above its last. It opens `root` as a directory, following no link, and
/// requires it to
/// be the root of a procfs: [`on_procfs`] holds for the descriptor and its inode is 1. It opens
/// each name beneath the descriptor before it, following no link and never waiting for a writer,
/// and reads the owner from the last descriptor, only where that is a regular file for which
/// [`on_procfs`] holds. In every other case it returns 0, which adds no id to the ones
/// [`exposes`] trusts. So a link at the root's place or at a name, which could lead to another
/// account's object on a procfs, gives no id, and neither does a directory of a procfs below its
/// root, nor an ordinary file or a FIFO that an account placed at a name in a root directory it
/// can write; none of them holds the caller.
pub(super) fn kernel_owner(root: &Path, names: &[&str]) -> u32 {
    use rustix::fs::{Mode, OFlags, fstat, open, openat};
    let plain = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let plain = plain | OFlags::CLOEXEC;
    let Ok(mut held) = open(root, plain | OFlags::DIRECTORY, Mode::empty()) else {
        return 0;
    };
    if !(on_procfs(&held) && fstat(&held).is_ok_and(|status| status.st_ino == 1)) {
        return 0;
    }
    for name in names {
        let Ok(beneath) = openat(&held, *name, plain, Mode::empty()) else {
            return 0;
        };
        held = beneath;
    }
    let file = fs::File::from(held);
    match file.metadata() {
        Ok(status) if status.is_file() && on_procfs(&file) => status.uid(),
        _ => 0,
    }
}

/// `on_procfs` holds where the open `file` lies on a procfs: `fstatfs` on the descriptor reads the
/// procfs magic as the file system's type. It reads the opened descriptor and no path, so it
/// judges the directory beneath which [`kernel_owner`] then opens and the file whose owner it
/// then reads.
#[cfg(target_os = "linux")]
pub(super) fn on_procfs(file: impl std::os::fd::AsFd) -> bool {
    rustix::fs::fstatfs(file).is_ok_and(|system| system.f_type == rustix::fs::PROC_SUPER_MAGIC)
}

/// A host that is not Linux serves no procfs this text knows, so no file lies on one.
#[cfg(not(target_os = "linux"))]
pub(super) fn on_procfs(_: impl std::os::fd::AsFd) -> bool {
    false
}

/// `exposes` holds for a directory of `status` that an account other than `uid`, `root` and 0
/// owns, or that group or others can write with no sticky bit. In a sticky directory of a trusted
/// owner, group and others rename their own entries alone. The rule reads the ids as this process
/// sees them and reads no uid map: it trusts 0 as the user namespace's root, even where 0 does not
/// denote the initial root, and it does not tell an unmapped account from a trusted one where the
/// overflow id is one of the three. The entries pass [`root_id`] as `root`: the owner of a file
/// the kernel serves on a procfs, or 0.
pub(super) fn exposes(status: &fs::Metadata, uid: u32, root: u32) -> bool {
    let open = status.mode() & SHARED != 0 && status.mode() & 0o1000 == 0;
    ![uid, root, 0].contains(&status.uid()) || open
}

/// `exposed` returns the first member of `parent`'s lineage, from the root down to `parent`, that
/// [`exposes`] holds for with `uid` and `root`. It takes an absolute path, resolved, and builds
/// its members from the path's components, root first: it pushes one component at a time and
/// resolves nothing, so each lookup names the member it judges, and a trailing `/` or `/.` of the
/// spelling names no member of its own, through which a lookup would follow a last member that is
/// a link. It reads each member's own status, following no link and passing over no member: it
/// reads a member only behind every member above it, and it reads nothing below the member it
/// returns or panics at. What it returns is a reading of each member's reported owner id and mode
/// bits. It holds while the owners that [`exposes`] passes rename no member of the lineage,
/// relax no mode and give no member to another owner, and it reads no access list on a member;
/// the walk shows no more. A member above
/// `parent` that is absent or no directory stands in a resolved path only where the lineage
/// changed behind the resolution, and the account that changed it can put a directory of its own
/// there next.
///
/// # Panics
///
/// `exposed` panics, naming the member, at the first member from the root whose status does not
/// read or that is no directory, and, before any read, if `parent` is relative: built from its
/// components, a relative path names no member from the root, and an empty one names none at all.
pub(super) fn exposed(parent: &Path, uid: u32, root: u32) -> Option<PathBuf> {
    assert!(
        parent.is_absolute(),
        "the scratch parent {} is relative; the lineage is read from the root down",
        parent.display()
    );
    let mut parts = parent.components().peekable();
    let mut member = PathBuf::new();
    while let Some(part) = parts.next() {
        member.push(part);
        let status = fs::symlink_metadata(&member)
            .unwrap_or_else(|error| panic!("{}: {error}", member.display()));
        let cause = if parts.peek().is_none() {
            ""
        } else {
            ": the lineage changed behind its resolution"
        };
        assert!(
            status.is_dir(),
            "{} is no directory{cause}",
            member.display()
        );
        if exposes(&status, uid, root) {
            return Some(member);
        }
    }
    None
}

impl Scratch {
    /// `new` makes the directory in the canonical temporary directory. `label` is one fragment of
    /// the directory's name.
    ///
    /// # Panics
    ///
    /// `new` panics as [`Scratch::within`] does, the refusal of a process whose effective user id
    /// differs from its real one among its panics. Its refusals of an exposed lineage, of a path
    /// that holds `:` and of a path that is no UTF-8 text name the parent as the temporary
    /// directory and advise a change of `TMPDIR`; its other panics advise no change of `TMPDIR`.
    pub(crate) fn new(label: &str) -> Self {
        let parent = std::env::temp_dir();
        Self::checked(&parent, label, "the temporary directory", "set TMPDIR to")
    }

    /// `within` makes the directory in `parent`, with its links resolved. `label` is one fragment
    /// of the directory's name.
    ///
    /// # Panics
    ///
    /// `within` panics where [`exposed`] returns a member of the resolved parent's lineage: an
    /// account that renames the scratch directory's entry, or one above it, chooses what a case then
    /// writes and reads by name. `within` panics if the resolved path contains `:`, which splits a
    /// `PATH` entry, or is no UTF-8 text, which reads as another path where a case writes it into
    /// a `PATH` value or other text, if `parent` does not resolve, and where [`exposed`] panics.
    /// It panics, ahead
    /// of any `mkdir`, for a process whose effective user id differs from its real one, by the
    /// sentence of [`one_user`]. Behind those checks it panics as [`Scratch::unchecked`] does,
    /// which makes the directory, and with the text of an error that entry returns.
    pub(crate) fn within(parent: &Path, label: &str) -> Self {
        Self::checked(parent, label, "the scratch parent", "use")
    }

    /// `checked` is [`Scratch::within`] with the words by which its resolution failure and its
    /// three refusals name `parent`, and the words those refusals begin their advice with. Its
    /// other panics, of a process whose effective user id differs from its real one, of the
    /// lineage's read, of the label and of the making, take neither.
    fn checked(parent: &Path, label: &str, named: &str, advice: &str) -> Self {
        let parent = parent
            .canonicalize()
            .unwrap_or_else(|error| panic!("{named} {}: {error}", parent.display()));
        let uid = real_uid();
        if let Some(member) = exposed(&parent, uid, root_id()) {
            panic!(
                "{named} {} lies in {}, which another account owns or which group or others can \
                 write without the sticky bit; {advice} a private directory, one that you own and \
                 only you can write",
                parent.display(),
                member.display()
            );
        }
        if std::env::join_paths([&parent]).is_err() {
            panic!(
                "{named} {} holds ':', which splits a PATH value into two entries; {advice} a \
                 directory whose path holds no ':'",
                parent.display()
            );
        }
        if parent.to_str().is_none() {
            panic!(
                "{named} {parent:?} is no UTF-8 text, and cases write a scratch's path into a \
                 PATH value and other text, where it would read as another path; {advice} a \
                 directory whose path is UTF-8 text"
            );
        }
        Self::unchecked(&parent, label, uid).unwrap_or_else(|error| panic!("{error}"))
    }

    /// `unchecked` makes the directory in `parent` as [`private_dir`] does and checks nothing of
    /// `parent` but that its path is absolute. Behind the making and the mode step it reads the
    /// made directory's own status, following no link, and has [`foreign`] judge its owner against
    /// `uid`, which each entry passes as the real user id: the id for which the checking entries
    /// check a lineage. It passes over a taken name for the next. The checking entries call it
    /// behind their checks, and the library's unit tests give it to their callers as
    /// `Scratch::made` and `Scratch::under`.
    ///
    /// # Errors
    ///
    /// `unchecked` returns the error of a `mkdir`, a mode step or the one read of the made entry
    /// that fails for another reason than a taken name, and the refusals of [`narrow`] and of
    /// [`foreign`], which judge the status that one read returned, each made again from its
    /// kind and a text: the path, a colon and the error's text. Behind the making it tries once
    /// to remove the directory it made, by a removal of an empty directory whose failure it
    /// ignores. The error it returns holds no system error code.
    ///
    /// # Panics
    ///
    /// `unchecked` panics, before any `mkdir`, if `parent` is relative, since the drop and the
    /// entry `removed` remove by the spelling of the path the scratch was made at, and if `label`
    /// holds `/`: the directory would then lie below another one than `parent`.
    pub(super) fn unchecked(parent: &Path, label: &str, uid: u32) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        assert!(
            parent.is_absolute(),
            "the scratch parent {} is relative; pass an absolute path: the drop removes the \
             directory by the spelling it was made at",
            parent.display()
        );
        assert!(
            !label.contains('/'),
            "the scratch label {label:?} holds '/', so its directory would not lie in {} itself; \
             pass one fragment of a file's name",
            parent.display()
        );
        let owned = |status: &fs::Metadata| foreign(status.uid(), uid);
        loop {
            let at = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                "kestrike-tools-{label}-{}-{at}",
                std::process::id()
            ));
            match made_private(&path, owner_only, owned) {
                Ok(()) => return Ok(Self(path.clone(), Some(path))),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    let said = format!("{}: {error}", path.display());
                    return Err(io::Error::new(error.kind(), said));
                }
            }
        }
    }

    /// `removed` removes the directory's tree now, by the path it was made at, and returns the
    /// removal's error, which the drop ignores. It consumes the value, so no drop removes by that
    /// path behind it: a directory made at the name later stands. A case that removes its scratch
    /// ahead of its end, or that must show the tree removed whole, takes this entry in place of a
    /// removal by hand under a live value.
    ///
    /// # Errors
    ///
    /// `removed` returns the refusal of [`removed_under`], which names the mount point, where the
    /// removing thread's mount table names one at the made path or below it, and that entry's
    /// refusal of a table that does not read or parse: behind either the tree stands whole. It
    /// returns the error of the tree's removal otherwise, of the kind `NotFound` where no entry
    /// stands at the path.
    ///
    /// # Panics
    ///
    /// `removed` panics where [`Scratch::disowned`] took the path ahead of it.
    pub(crate) fn removed(self) -> io::Result<()> {
        removed_under(&self.released(), mounts())
    }

    /// `released` gives the directory up with no removal and returns the path it was made at. It
    /// consumes the value, so no drop removes by that path: whatever stands there stays. A case
    /// that renames or replaces its directory by hand, and needs the value no more, hands its
    /// value in here ahead of that act, and removes the tree itself or with the scratch it moves
    /// the tree into. A type of a suite that removes its directory itself takes the path here
    /// at the making, and its own drop is then the directory's one removal. A case that must
    /// show its intact directory empty hands its value in here directly ahead of its own
    /// removal of an empty directory, whose result it asserts. Behind this entry no value
    /// removes the directory, on an unwinding either.
    ///
    /// # Panics
    ///
    /// `released` panics where [`Scratch::disowned`] took the path ahead of it.
    pub(crate) fn released(mut self) -> PathBuf {
        let made = self.disowned();
        made.expect("a value keeps the path its directory was made at until an entry takes it")
    }

    /// `disowned` gives the directory up with no removal, as [`Scratch::released`] does, and
    /// leaves the value in place: its first field still reads, and its drop removes nothing. A
    /// case that takes its directory from its name by hand calls it ahead of its first such act,
    /// so that no end of the case between that act and the value's drop, a failed assertion
    /// among them, removes what then stands at the path. It returns the path the directory was
    /// made at, and `None` where an earlier call took it; behind it the two consuming entries
    /// have no path to take and panic.
    pub(crate) fn disowned(&mut self) -> Option<PathBuf> {
        self.1.take()
    }
}

impl Drop for Scratch {
    /// The drop removes by the made path through [`removed_under`] of the removing thread's
    /// mount table and ignores the result: a tree that the entry refuses stays whole.
    fn drop(&mut self) {
        if let Some(made) = self.1.take() {
            let _ = removed_under(&made, mounts());
        }
    }
}

/// The mount table of the thread that reads it, one line a mount of the thread's mount
/// namespace. A removal resolves its path in the namespace of the thread that runs it, so this
/// is the table that names the mount points the removal would cross.
const MOUNTS: &str = "/proc/thread-self/mountinfo";

/// `mounts` reads [`MOUNTS`] whole, once.
#[cfg(target_os = "linux")]
fn mounts() -> io::Result<Vec<u8>> {
    fs::read(MOUNTS)
}

/// A host that is not Linux serves no mount table this text knows, and no case mounts there.
/// Its table is one line, the root mount's, which names no mount point at a directory below the
/// root, so a removal there is the removal by name.
#[cfg(not(target_os = "linux"))]
fn mounts() -> io::Result<Vec<u8>> {
    Ok(b"1 0 0:0 / / rw - rootfs rootfs rw\n".to_vec())
}

/// `removed_under` removes the tree at `made`, the path a scratch was made at, where `table`, the
/// bytes of [`MOUNTS`] as [`mounts`] read them, names no mount point at that directory or below
/// it ([`mount_free`]). It judges the table against the resolved path of `made`, since the
/// table names each mount point with its links resolved and a scratch can stand below a link.
/// Every removal passes the look: where it refuses, it has unlinked nothing.
///
/// # Errors
///
/// `removed_under` returns the error of the path's resolution, of the kind `NotFound` where no
/// entry stands at `made`; the error in `table`, with the table's name ahead of it; the refusal
/// of [`mount_free`]; and otherwise the error of the tree's removal.
pub(super) fn removed_under(made: &Path, table: io::Result<Vec<u8>>) -> io::Result<()> {
    let root = made.canonicalize()?;
    let table = table.map_err(|error| {
        let said = format!(
            "{MOUNTS}: {error}; {} is not removed behind a mount table that does not read",
            root.display()
        );
        io::Error::new(error.kind(), said)
    })?;
    mount_free(&root, &table)?;
    fs::remove_dir_all(made)
}

/// `mount_free` passes `table`, a mount table in the form of [`MOUNTS`], where it holds a line,
/// ends in a line feed, parses whole and names no mount point at `root` or below it. A thread
/// always has its root mount, so a table of no line is no table read whole, and the kernel ends
/// each line with a line feed, so a table that ends otherwise was cut inside a line. A line
/// parses where its fifth field, the mount point, decodes ([`unescaped`]) to an absolute path.
/// A table cut at the end of a line reads as a whole one. The mount point is compared with
/// `root` by path components, each as its bytes, so a sibling whose name begins with the root's
/// name is no mount below the root, and the root itself as a mount point is one.
///
/// # Errors
///
/// `mount_free` returns an error of the kind `ResourceBusy` that names the first mount point it
/// finds at `root` or below it, and one of the kind `InvalidData` for a table of no line, for
/// one that does not end in a line feed and at the first line that does not parse.
fn mount_free(root: &Path, table: &[u8]) -> io::Result<()> {
    let unparsed = || {
        let said = format!(
            "{MOUNTS} holds no line, ends inside a line, or holds a line whose mount point does \
             not decode to an absolute path; {} is not removed behind such a table",
            root.display()
        );
        io::Error::new(io::ErrorKind::InvalidData, said)
    };
    let mut lines = table
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .peekable();
    if lines.peek().is_none() || !table.ends_with(b"\n") {
        return Err(unparsed());
    }
    for line in lines {
        let point = line
            .split(|byte| *byte == b' ')
            .nth(4)
            .and_then(unescaped)
            .filter(|point| point.is_absolute())
            .ok_or_else(unparsed)?;
        if point.starts_with(root) {
            let said = format!(
                "{} holds the mount point {}; nothing of it is removed",
                root.display(),
                point.display()
            );
            return Err(io::Error::new(io::ErrorKind::ResourceBusy, said));
        }
    }
    Ok(())
}

/// `unescaped` returns the path a field of the mount table names. The table writes a space, a
/// tab, a line feed and a backslash of a path as a backslash and the byte's three octal digits.
/// It returns `None` where a backslash stands ahead of anything but three octal digits of one
/// byte's value. The path holds the field's other bytes as they stand, so a name that is no
/// UTF-8 text compares as its bytes.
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

/// `private_dir` creates the directory `path` and then sets its mode to 0700 by `fchmodat` with
/// `AT_SYMLINK_NOFOLLOW`, so `fchmodat` rejects a symlink at `path`. The second step restores owner
/// bits that the umask cleared from the mode `mkdir` took. Behind it [`made_private`] reads the
/// entry and refuses one that is no directory of mode 0700.
pub(crate) fn private_dir(path: &Path) -> io::Result<()> {
    made_private(path, owner_only, |_| Ok(()))
}

/// `made_private` makes the directory `path` and has `restrict` set its mode. A mode step that
/// reports success proves no mode, so `made_private` then reads the entry's own status once, with
/// no link followed, has [`narrow`] refuse one that is no directory of mode 0700, and hands that
/// same status to `judged`, by which [`Scratch::unchecked`] judges the owner: the mode and the
/// owner are those of one read. If `restrict`, that read, `narrow` or `judged` fails,
/// `made_private` attempts cleanup with `fs::remove_dir`, which removes an empty directory only.
pub(super) fn made_private(
    path: &Path,
    restrict: impl FnOnce(&Path) -> io::Result<()>,
    judged: impl FnOnce(&fs::Metadata) -> io::Result<()>,
) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)?;
    restrict(path)
        .and_then(|()| fs::symlink_metadata(path))
        .and_then(|status| narrow(&status).and_then(|()| judged(&status)))
        .inspect_err(|_| {
            let _ = fs::remove_dir(path);
        })
}

/// `narrow` passes the status of a directory whose permission bits are exactly 0700, and is the
/// refusal of any other entry: a file system can take a mode step, report success and keep
/// another mode. The refusal names the mode that was read. It reads the reported mode bits
/// alone, and no access list.
fn narrow(status: &fs::Metadata) -> io::Result<()> {
    let mode = status.mode() & 0o7777;
    if status.is_dir() && mode == 0o700 {
        return Ok(());
    }
    let said = format!(
        "the entry that was made reads as mode {mode:o} behind its mode step, or as no \
         directory, and not as a directory of mode 700"
    );
    Err(io::Error::new(io::ErrorKind::PermissionDenied, said))
}

/// `foreign` passes a made directory whose own status names `uid` as its owner, and is the
/// refusal of one that belongs to any other id. `mkdir` makes for the thread's file system user
/// id, and a mount can map the caller to another account, so a directory that was just made can
/// belong to an account for which no lineage was checked. The refusal names both ids; the making
/// puts the path ahead of it and removes the directory.
pub(super) fn foreign(owner: u32, uid: u32) -> io::Result<()> {
    if owner == uid {
        return Ok(());
    }
    let said = format!(
        "the directory that was made belongs to the user id {owner} and not to this process's \
         real user id {uid}, the one a lineage is checked for"
    );
    Err(io::Error::new(io::ErrorKind::PermissionDenied, said))
}

fn owner_only(path: &Path) -> io::Result<()> {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    // SAFETY: `name` keeps the NUL-terminated pathname valid until `fchmodat` returns.
    let changed = unsafe {
        libc::fchmodat(
            libc::AT_FDCWD,
            name.as_ptr(),
            0o700,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if changed == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
