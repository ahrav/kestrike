//! The directories a row that runs Cargo trusts for its worktree and its build.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::ownership::{PathError, SHARED, TOOLCHAIN_FILES, traversed};
use crate::text::Text;

use super::shown;
use super::worktree::Reading;

#[cfg(test)]
#[path = "place_tests.rs"]
mod tests;

const OTHERS: u32 = 0o002;
const GROUP: u32 = 0o020;
const SEARCH: u32 = 0o010;
const STICKY: u32 = 0o1000;

/// Why [`Place::faults`] names a path. Each variant has its own clause in [`sentence`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Fault {
    /// A directory at [`Stand::Outside`] or [`Stand::Own`], or a non-symlink Cargo or rustup entry,
    /// that another user owns or can write.
    Foreign,
    /// A directory at [`Stand::Outside`] whose owner [`Reading::rootless`] holds for: root's, or
    /// another unmapped account's.
    Rootless,
    /// The checkout's top or a directory below it that another user, root included, owns.
    Owned,
    /// The checkout's top has the write bit for other users.
    Others,
    Barred,
    /// Below the checkout's top: the path has a [`SHARED`] bit that the top's mode lacks.
    Wider,
    /// Below the checkout's top: the directory's group differs from the top's.
    Grouped,
    /// An entry at or below the top has the group write bit and [`allowed`] is false for it.
    Unallowed,
    Linked,
    /// A directory below the top or a Cargo or rustup entry has the group write bit, and
    /// [`Reading::indistinct_group`] holds for the top's group id.
    Unmapped,
    /// A judged path's access control list contains an entry tagged `Tag::Allow` or `Tag::Other`.
    Listed,
    /// The read of a judged path's access control list failed.
    Unread,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Facts {
    pub(super) owner: u32,
    pub(super) group: u32,
    pub(super) mode: u32,
}

impl From<&fs::Metadata> for Facts {
    fn from(found: &fs::Metadata) -> Self {
        Self {
            owner: found.uid(),
            group: found.gid(),
            mode: found.mode(),
        }
    }
}

/// Where a judged directory stands relative to the checkout's resolved top, which selects its rule in
/// [`directory`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stand {
    Top,
    /// The worktree's parent, below the top. The tool makes it with mode 0700.
    Own,
    /// Any other directory below the top, `target` and the build directory among them.
    Below,
    /// A directory above the top, or one that a link leads to outside the checkout.
    Outside,
}

pub(super) fn directory(
    stand: Stand,
    found: Facts,
    top: Facts,
    user: u32,
    reading: Reading,
) -> Option<Fault> {
    match stand {
        Stand::Top if found.owner != user => Some(Fault::Owned),
        Stand::Top if found.mode & OTHERS != 0 => Some(Fault::Others),
        Stand::Top => (found.mode & GROUP != 0
            && (found.mode & SEARCH == 0 || found.mode & STICKY != 0))
            .then_some(Fault::Barred),
        Stand::Own => (found.owner != user || found.mode & SHARED != 0).then_some(Fault::Foreign),
        Stand::Below if found.owner != user => Some(Fault::Owned),
        Stand::Below if found.mode & SHARED & !top.mode != 0 => Some(Fault::Wider),
        Stand::Below if found.group != top.group => Some(Fault::Grouped),
        Stand::Below => (found.mode & GROUP != 0 && reading.indistinct_group(top.group))
            .then_some(Fault::Unmapped),
        Stand::Outside if reading.rootless(found.owner) => Some(Fault::Rootless),
        Stand::Outside => (reading.foreign(found.owner, user) || found.mode & SHARED != 0)
            .then_some(Fault::Foreign),
    }
}

pub(super) fn entry(link: Facts, target: Facts, user: u32) -> Option<Fault> {
    (link.owner != user || target.owner != user || target.mode & SHARED != 0)
        .then_some(Fault::Foreign)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Directory,
    File { links: u64 },
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Seen {
    pub(super) facts: Facts,
    pub(super) kind: Kind,
    pub(super) device: u64,
    pub(super) listed: Option<bool>,
}

impl Seen {
    fn read(path: &Path) -> Option<Self> {
        let found = fs::symlink_metadata(path).ok()?;
        let kind = if found.is_dir() {
            Kind::Directory
        } else if found.is_file() {
            Kind::File {
                links: found.nlink(),
            }
        } else {
            Kind::Other
        };
        Some(Self {
            facts: Facts::from(&found),
            kind,
            device: found.dev(),
            listed: listed(path),
        })
    }
}

/// `Ok(())` means `lgetxattr` found the attribute. `Err` carries the raw OS error number when
/// available.
#[cfg(any(target_os = "linux", test))]
pub(super) type Probe = Result<(), Option<i32>>;

/// `listed` reads whether `path` carries an extended access list, whose mask shows as the group's mode
/// bits, so owner, group and mode alone can name fewer writers than the list admits.
#[cfg(target_os = "linux")]
fn listed(path: &Path) -> Option<bool> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let probe = |name: &std::ffi::CStr| -> Probe {
        // SAFETY: `lgetxattr` reads two NUL-terminated strings that outlive the call, and with a null
        // buffer of size 0 it writes nothing and returns the attribute's size.
        let size =
            unsafe { libc::lgetxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if size >= 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error().raw_os_error())
        }
    };
    unlisted(probe(c"system.posix_acl_access"), probe(c"system.nfs4_acl"))
}

/// `Some(false)` means the probes found neither a POSIX access ACL nor an NFSv4 ACL: the POSIX
/// attribute fails with `ENODATA` and the NFSv4 attribute fails with `ENOTSUP`, `EOPNOTSUPP` or
/// `ENODATA`. POSIX `ENODATA` establishes absence only for `system.posix_acl_access`; the NFSv4 ACL
/// requires a separate probe.
#[cfg(any(target_os = "linux", test))]
pub(super) fn unlisted(posix: Probe, nfs4: Probe) -> Option<bool> {
    match (posix, nfs4) {
        (Ok(()), _) => Some(true),
        (Err(Some(libc::ENODATA)), Err(Some(code)))
            if code == libc::ENOTSUP || code == libc::EOPNOTSUPP || code == libc::ENODATA =>
        {
            Some(false)
        }
        _ => None,
    }
}

#[cfg(not(target_os = "linux"))]
fn listed(_path: &Path) -> Option<bool> {
    None
}

/// The tag of one entry of a macOS access control list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tag {
    /// `ACL_EXTENDED_ALLOW`.
    #[cfg_attr(
        not(any(target_os = "macos", test)),
        expect(dead_code, reason = "the macOS read and the cases construct it")
    )]
    Allow,
    /// `ACL_EXTENDED_DENY`.
    Deny,
    #[cfg_attr(
        not(any(target_os = "macos", test)),
        expect(dead_code, reason = "the macOS read and the cases construct it")
    )]
    Other,
}

/// `tags == None` indicates a failed ACL read. Deny entries only restrict access, so a list of
/// deny entries passes, as does a list with zero entries. An allow entry can grant access beyond
/// the permissions indicated by the owner, group, and mode. [`screened`] returns
/// `Some(Fault::Unread)` if the read fails and `Some(Fault::Listed)` if the list contains
/// `Tag::Allow` or `Tag::Other`.
pub(super) fn screened(tags: Option<&[Tag]>) -> Option<Fault> {
    match tags {
        None => Some(Fault::Unread),
        Some(tags) if tags.iter().all(|tag| *tag == Tag::Deny) => None,
        Some(_) => Some(Fault::Listed),
    }
}

/// `entry_tags` returns the tags of the `ACL_TYPE_EXTENDED` entries that `acl_get_link_np` reads
/// on `path` itself, followed by those that `acl_get_file` reads on the file `path` resolves to.
/// A call that returns null with `ENOENT` contributes zero tags: macOS gives that answer for a
/// file without a list and for a name that resolves to no file. `entry_tags` returns `None` when
/// `path` contains a NUL byte, `acl_get_link_np` or `acl_get_file` returns null with an error
/// other than `ENOENT`, or `acl_get_tag_type` fails.
#[cfg(target_os = "macos")]
fn entry_tags(path: &Path) -> Option<Vec<Tag>> {
    use std::os::unix::ffi::OsStrExt;
    type Object = *mut libc::c_void;
    type Get = unsafe extern "C" fn(*const libc::c_char, libc::c_int) -> Object;
    unsafe extern "C" {
        fn acl_get_link_np(path: *const libc::c_char, kind: libc::c_int) -> Object;
        fn acl_get_file(path: *const libc::c_char, kind: libc::c_int) -> Object;
        fn acl_get_entry(list: Object, id: libc::c_int, entry: *mut Object) -> libc::c_int;
        fn acl_get_tag_type(entry: Object, tag: *mut libc::c_int) -> libc::c_int;
        fn acl_free(object: Object) -> libc::c_int;
    }
    /// `ACL_TYPE_EXTENDED` of `<sys/acl.h>`.
    const EXTENDED: libc::c_int = 0x100;
    /// `ACL_FIRST_ENTRY` of `<sys/acl.h>`.
    const FIRST: libc::c_int = 0;
    /// `ACL_NEXT_ENTRY` of `<sys/acl.h>`.
    const NEXT: libc::c_int = -1;
    /// `ACL_EXTENDED_ALLOW` of `<sys/acl.h>`.
    const ALLOW: libc::c_int = 1;
    /// `ACL_EXTENDED_DENY` of `<sys/acl.h>`.
    const DENY: libc::c_int = 2;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut tags = Vec::new();
    for get in [acl_get_link_np as Get, acl_get_file as Get] {
        // SAFETY: `path` is a NUL-terminated string that outlives the call, which returns a list
        // it allocated or null.
        let list = unsafe { get(path.as_ptr(), EXTENDED) };
        if list.is_null() {
            if io::Error::last_os_error().raw_os_error() != Some(libc::ENOENT) {
                return None;
            }
            continue;
        }
        let mut id = FIRST;
        let mut read = true;
        loop {
            let mut entry: Object = std::ptr::null_mut();
            // SAFETY: `list` is the unfreed list that `get` returned, and `entry` is storage for
            // one entry pointer.
            if unsafe { acl_get_entry(list, id, &raw mut entry) } != 0 {
                break;
            }
            id = NEXT;
            let mut tag: libc::c_int = 0;
            // SAFETY: `entry` points into the unfreed `list`, and `tag` is storage for one tag.
            if unsafe { acl_get_tag_type(entry, &raw mut tag) } != 0 {
                read = false;
                break;
            }
            tags.push(match tag {
                ALLOW => Tag::Allow,
                DENY => Tag::Deny,
                _ => Tag::Other,
            });
        }
        // SAFETY: `list` is the list that `get` allocated, and this is its one free.
        unsafe { acl_free(list) };
        if !read {
            return None;
        }
    }
    Some(tags)
}

#[cfg(not(target_os = "macos"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the macOS form reads a list and can fail"
)]
fn entry_tags(_path: &Path) -> Option<Vec<Tag>> {
    Some(Vec::new())
}

pub(super) fn allowed(top: Seen, way: &[Seen], user: u32) -> bool {
    let open = top.facts.owner == user
        && top.kind == Kind::Directory
        && top.facts.mode & (GROUP | SEARCH) == GROUP | SEARCH
        && top.facts.mode & STICKY == 0
        && top.listed == Some(false);
    let Some((object, between)) = way.split_last() else {
        return false;
    };
    let plain = |seen: &Seen| {
        seen.facts.owner == user
            && seen.facts.mode & OTHERS == 0
            && seen.facts.group == top.facts.group
            && seen.device == top.device
            && seen.listed == Some(false)
    };
    open && between
        .iter()
        .all(|seen| plain(seen) && seen.kind == Kind::Directory)
        && plain(object)
        && matches!(object.kind, Kind::Directory | Kind::File { links: 1 })
}

fn absent(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR))
}

pub(super) struct Place {
    top: PathBuf,
    parent: PathBuf,
    build: PathBuf,
    tree: PathBuf,
    target: PathBuf,
    /// The read of a path's entry tags that [`Place::faults`] hands to [`screened`].
    tags: fn(&Path) -> Option<Vec<Tag>>,
}

impl Place {
    /// # Errors
    ///
    /// `read` returns a `PathError` identifying the first path whose resolution fails: `top`,
    /// `tree.parent().unwrap_or(tree)`, or `target`, in that order.
    pub(super) fn read(top: &Path, tree: &Path, target: &Path) -> Result<Self, PathError> {
        let resolved =
            |path: &Path| crate::paths::resolve(path).map_err(|error| PathError::new(path, error));
        Ok(Self {
            top: resolved(top)?,
            parent: resolved(tree.parent().unwrap_or(tree))?,
            build: resolved(target)?,
            tree: tree.to_path_buf(),
            target: target.to_path_buf(),
            tags: entry_tags,
        })
    }

    pub(super) fn top(&self) -> &Path {
        &self.top
    }

    pub(super) fn lineage(&self) -> impl Iterator<Item = &Path> {
        self.parent.ancestors()
    }

    pub(super) fn build(&self) -> &Path {
        &self.build
    }

    pub(super) fn nested(&self) -> bool {
        self.parent.starts_with(&self.build)
    }

    fn stand(&self, at: &Path) -> Stand {
        if at == self.top {
            Stand::Top
        } else if !at.starts_with(&self.top) {
            Stand::Outside
        } else if at == self.parent {
            Stand::Own
        } else {
            Stand::Below
        }
    }

    pub(super) fn faults(
        &self,
        user: u32,
        reading: Reading,
    ) -> Result<Vec<(PathBuf, Fault)>, PathError> {
        let top = fs::metadata(&self.top).map_err(|error| PathError::new(&self.top, error))?;
        let top = Facts::from(&top);
        let mut directories: Vec<PathBuf> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let routes = [traversed(&self.tree)?, traversed(&self.target)?];
        let named = routes.iter().flatten().map(PathBuf::as_path);
        for at in self.lineage().chain(self.build.ancestors()).chain(named) {
            if seen.insert(at) {
                directories.push(at.to_path_buf());
            }
        }
        let mut found = Vec::new();
        for at in directories {
            if let Some(fault) = self.judged(&at, top, user, reading)? {
                found.push((at, fault));
            }
        }
        for at in self.lineage() {
            for name in TOOLCHAIN_FILES {
                let entry = at.join(name);
                let link = match fs::symlink_metadata(&entry) {
                    Ok(link) => link,
                    Err(error) if absent(&error) => continue,
                    Err(error) => return Err(PathError::new(&entry, error)),
                };
                let facts = Facts::from(&link);
                let fault = if self.stand(at) != Stand::Outside && !link.is_symlink() {
                    if facts.owner != user || facts.mode & OTHERS != 0 {
                        Some(Fault::Foreign)
                    } else if facts.mode & GROUP == 0 {
                        None
                    } else if reading.indistinct_group(top.group) {
                        Some(Fault::Unmapped)
                    } else {
                        (!self.allows(&entry, user)).then_some(Fault::Unallowed)
                    }
                } else {
                    let fault = match fs::metadata(&entry) {
                        Err(_) => Some(Fault::Foreign),
                        Ok(target) => match self::entry(facts, (&target).into(), user) {
                            Some(fault) => Some(fault),
                            // An entry of the user's own that only a directory on its way
                            // fails goes unnamed where that directory is named already.
                            None => self
                                .reached(&entry, top, user, reading)?
                                .filter(|(at, fault)| {
                                    link.is_symlink()
                                        || *fault != Fault::Foreign
                                        || !found.iter().any(|(named, _)| named == at)
                                })
                                .map(|(_, fault)| fault),
                        },
                    };
                    match fault {
                        Some(fault @ (Fault::Listed | Fault::Unread)) => Some(fault),
                        Some(_) if link.is_symlink() => Some(Fault::Linked),
                        fault => fault,
                    }
                };
                if let Some(fault) = fault.or_else(|| self.list(&entry)) {
                    found.push((entry, fault));
                }
            }
        }
        Ok(found)
    }

    fn allows(&self, entry: &Path, user: u32) -> bool {
        let Some(top) = Seen::read(&self.top) else {
            return false;
        };
        let Ok(below) = entry.strip_prefix(&self.top) else {
            return false;
        };
        let mut at = self.top.clone();
        let mut way = Vec::new();
        for name in below.components() {
            at.push(name);
            match Seen::read(&at) {
                Some(seen) => way.push(seen),
                None => return false,
            }
        }
        allowed(top, &way, user)
    }

    fn list(&self, at: &Path) -> Option<Fault> {
        screened((self.tags)(at).as_deref())
    }

    fn judged(
        &self,
        at: &Path,
        top: Facts,
        user: u32,
        reading: Reading,
    ) -> Result<Option<Fault>, PathError> {
        match fs::metadata(at) {
            Ok(found) => Ok(
                directory(self.stand(at), (&found).into(), top, user, reading)
                    .or_else(|| self.list(at)),
            ),
            Err(error) if absent(&error) => Ok(None),
            Err(error) => Err(PathError::new(at, error)),
        }
    }

    /// The first directory on the way to `entry` that fails the rule of [`Stand::Outside`], with
    /// [`Fault::Foreign`], or whose list [`screened`] refuses, with that fault.
    fn reached(
        &self,
        entry: &Path,
        top: Facts,
        user: u32,
        reading: Reading,
    ) -> Result<Option<(PathBuf, Fault)>, PathError> {
        for at in traversed(entry)? {
            let fault = match fs::metadata(&at) {
                Ok(found) => directory(Stand::Outside, (&found).into(), top, user, reading)
                    .map(|_| Fault::Foreign)
                    .or_else(|| self.list(&at)),
                Err(error) if absent(&error) => None,
                Err(error) => return Err(PathError::new(&at, error)),
            };
            if let Some(fault) = fault {
                return Ok(Some((at, fault)));
            }
        }
        Ok(None)
    }
}

pub(super) fn sentence(top: &Path, faults: &[(PathBuf, Fault)]) -> Option<String> {
    let top = shown(top);
    let mut kinds: Vec<Fault> = Vec::new();
    for (_, fault) in faults {
        if !kinds.contains(fault) {
            kinds.push(*fault);
        }
    }
    kinds.sort_by_key(|kind| *kind as u8);
    let clauses: Vec<String> = kinds
        .into_iter()
        .map(|kind| {
            let named: Vec<Text> = faults
                .iter()
                .filter(|(_, fault)| *fault == kind)
                .map(|(path, _)| shown(path))
                .collect();
            clause(kind, &Text::join(", ", &named), &top)
        })
        .collect();
    (!clauses.is_empty()).then(|| clauses.join("; also, "))
}

fn clause(kind: Fault, paths: &Text, top: &Text) -> String {
    match kind {
        Fault::Foreign => format!(
            "another user owns or can write {paths}, and so can configure Cargo or rustup in the \
             tip's worktree or replace its build; clear the group and other write bits of each \
             named path that you own, or push from a checkout below directories that only you can \
             write"
        ),
        Fault::Rootless => format!(
            "the owner of {paths} reads as the kernel's overflow user id, as root and every other \
             account that this user namespace leaves unmapped do, so the row cannot tell root's \
             directory from one of another user, who could configure Cargo or rustup in the \
             tip's worktree or replace its build; push from a checkout below directories that \
             read as your own, or from a host or a user namespace in which the directories \
             above the checkout read as yours or as root's"
        ),
        Fault::Owned => format!(
            "another user, root included, owns {paths}, each the checkout's top {top} or a \
             directory below it; push from a checkout whose top and target directories are your \
             own"
        ),
        Fault::Others => format!(
            "every user can write the checkout's top {paths}; clear its write bit for other users"
        ),
        Fault::Barred => format!(
            "the checkout's top {paths} gives its group write access and is sticky or gives that \
             group no search access; clear the sticky bit and give the group search access, or \
             clear the group's write bit"
        ),
        Fault::Wider => format!(
            "its group or other users can write {paths}, and the checkout's top {top} gives them \
             no such access; clear the write bits that the top lacks from each named path"
        ),
        Fault::Grouped => format!(
            "another group than that of the checkout's top {top} holds {paths}; give each named \
             path the top's group"
        ),
        Fault::Unallowed => format!(
            "its group can write {paths}, and the row passes a group's write bit on a Cargo or \
             rustup entry only where the entry is your own file with one link or your own \
             directory, has the group of the checkout's top {top} and no access list, and is \
             reached from the top through no link and no mount point, under a top that gives that \
             group write and search access, is not sticky and has no access list; clear the group \
             write bit of each named path"
        ),
        Fault::Linked => format!(
            "the Cargo or rustup entry {paths} is a link that another user owns, that names no \
             file, or whose target or route another user owns or can write; put a file of your \
             own in its place, or clear the group and other write bits of its target and of each \
             directory on the way to it"
        ),
        Fault::Unmapped => format!(
            "its group can write {paths}, and the group id of the checkout's top {top} is the \
             kernel's overflow group id or that id cannot be read from \
             /proc/sys/kernel/overflowgid, so the id can stand for more than one group of the \
             host; clear the group write bit of each named path. Where that file can be read, \
             a checkout whose group id differs from the id in it passes too"
        ),
        Fault::Listed => format!(
            "an access control list on {paths}, or on a directory on the way to the target of a \
             link among them, holds an entry that is no deny entry, and such an entry can give \
             another user access beyond the owner, group and mode; remove each such entry with \
             chmod -a, or the whole list with chmod -N, or push from a checkout below \
             directories that carry no such entry"
        ),
        Fault::Unread => format!(
            "the access control list of {paths}, or of a directory on the way to the target of \
             a link among them, cannot be read, so the row cannot tell whether an entry of it \
             gives another user access beyond the owner, group and mode; push from a checkout \
             whose directories and whose Cargo and rustup entries let you read their lists"
        ),
    }
}
