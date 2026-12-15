//! The harness counts the processes in every cgroup under the run's delegated root and writes
//! `cgroup.kill` in groups selected by [`Root::restore`] and [`Root::attempts_left`].
//!
//! The harness opens each child group relative to its parent, rejects symlinks, and requires the
//! child group to lie on the root's mount. [`Root::restore`] counts and kills worker groups under
//! `sweep` whose name-inode pairs differ from `before` while it holds the lock `campaign sweep`
//! takes on that group. [`Root::attempts_left`] counts and kills the nonreserved direct children of
//! the root. [`Root::elsewhere`] reads the process counts for the remaining groups, so the three
//! counts cover each group under the root once.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read as _, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{DirEntryExt as _, MetadataExt as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::chaos_contract::locale;
use crate::json::{Text, Value};
use crate::paths::realpath;
use crate::python;
use crate::python_errors::unicode_decode_text;
use crate::text::text;

use super::files::{RunError, decoded, open_at, open_regular, os_words, quoted};
use super::sweep::Fault;

/// The two child groups `campaign` makes under a delegated root.
pub const RESERVED_GROUPS: [&str; 2] = ["controller", "sweep"];
/// The diagnostic for the `Ok(None)` result [`Root::restore`] returns when another command holds the
/// `sweep` lock.
pub const LOCK_HELD: &str =
    "another command holds the lock on the sweep group, so the harness left its groups alone";
const DIRECTORY: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
/// The most bytes of one `cgroup.procs` the harness reads for its count.
const PROCS_BYTES: u64 = 1 << 24;

struct Group {
    handle: Rc<File>,
    name: Text,
    parent: Rc<File>,
    inode: u64,
}

fn reserved(name: &Text) -> bool {
    RESERVED_GROUPS.iter().any(|group| *name == *group)
}

/// `on_mount` holds when the device of `directory` is the device of a `cgroup2` line of
/// `/proc/self/mountinfo`. A status or a table that cannot be read gives `Ok(false)`.
///
/// # Errors
///
/// `on_mount` returns the sentence of a harness failure for a mount table that is invalid UTF-8.
fn on_mount(directory: &File) -> Result<bool, Text> {
    let (Ok(status), Ok(mounts)) = (directory.metadata(), fs::read("/proc/self/mountinfo")) else {
        return Ok(false);
    };
    let device = format!(
        "{}:{}",
        libc::major(status.dev()),
        libc::minor(status.dev())
    );
    match std::str::from_utf8(&mounts) {
        Ok(table) => Ok(mounted(table, &device)),
        Err(_) => {
            let words = unicode_decode_text(&mounts).unwrap_or_default();
            Err(text!("the harness failed: UnicodeDecodeError: ", words))
        }
    }
}

/// `on_cgroup2` holds when the device of `directory` is the device of a `cgroup2` line of
/// `/proc/self/mountinfo`, and gives `false` for a mount table that is invalid UTF-8.
pub fn on_cgroup2(directory: &File) -> bool {
    on_mount(directory).unwrap_or(false)
}

/// `mounted` holds when a line of the mount table `mounts` names the device `device`, as
/// `<major>:<minor>`, in its third field and `cgroup2` as the file system type behind ` - `.
/// `mounted` splits lines and fields by the script interpreter's rules for text.
fn mounted(mounts: &str, device: &str) -> bool {
    Text::from(mounts).splitlines().iter().any(|line| {
        let line = line.to_str().unwrap_or_default();
        let (fields, tail) = line.split_once(" - ").unwrap_or((line, ""));
        let words = Text::from(fields).split();
        tail.split(' ').next() == Some("cgroup2")
            && words.get(2).is_some_and(|word| *word == device)
    })
}

/// `children` lists the child directories of `directory` with their inodes, in the directory's
/// order.
fn children(directory: &File) -> io::Result<Vec<(Text, u64)>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(format!("/proc/self/fd/{}", directory.as_raw_fd()))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            found.push((locale::decode(&entry.file_name()), entry.ino()));
        }
    }
    Ok(found)
}

fn unlisted(directory: &File, error: &io::Error) -> Text {
    os_words(error, Some(&directory.as_raw_fd().to_string()))
}

fn named(name: &Text) -> PathBuf {
    PathBuf::from(locale::encode(name).unwrap_or_default())
}

fn repr(name: &Text) -> String {
    python::repr_3_9(&Value::String(name.clone()))
}

/// The call level of the script's `groups_under` at which its test of a listed entry passes the
/// interpreter's limit of 1,000 call levels.
const WALK_CALLS: usize = 999;
/// The call levels at which the script's walks start: `elsewhere` at the run's end, `elsewhere`
/// at the root's admission, and `restore` and `attempts_left`.
const END_CALLER: usize = 5;
const ADMISSION_CALLER: usize = 6;
const SWEEP_CALLER: usize = 7;

/// The fault of a walk that reaches a group at [`WALK_CALLS`], in the interpreter's words.
fn deep() -> Fault {
    let words = "maximum recursion depth exceeded while calling a Python object";
    Fault::Shape("RecursionError", Text::from(words))
}

/// `groups_under` opens the group `name` under `parent` and every group under it, and appends them
/// to `found`, each descendant before its ancestor, a group's children in the directory's order.
/// The walk skips a group if opening it returns `NotFound`. It records other failures in `errors`
/// and goes on. `call` is the call level of the script's walk of this group, one more than its
/// parent's.
///
/// # Errors
///
/// [`deep`] for a group that opens on the root's mount at a `call` of [`WALK_CALLS`] or more and
/// lists an entry; the walk ends there.
fn groups_under(
    parent: &Rc<File>,
    name: &Text,
    device: u64,
    call: usize,
    found: &mut Vec<Group>,
    errors: &mut Vec<Text>,
) -> Result<(), Fault> {
    let handle = match open_at(Some(parent.as_fd()), &named(name), DIRECTORY) {
        Ok(handle) => handle,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            let cause = os_words(&error, Some(&repr(name)));
            errors.push(text!("cannot open the group ", name, ": ", cause));
            return Ok(());
        }
    };
    let status = match handle.metadata() {
        Ok(status) => status,
        Err(error) => {
            let cause = os_words(&error, None);
            errors.push(text!("cannot open the group ", name, ": ", cause));
            return Ok(());
        }
    };
    if status.dev() != device {
        let rule = " lies on another mount than the cgroup root";
        errors.push(text!("the group ", name, rule));
        return Ok(());
    }
    let handle = Rc::new(handle);
    let group = |handle: Rc<File>| Group {
        handle,
        name: name.clone(),
        parent: Rc::clone(parent),
        inode: status.ino(),
    };
    if call >= WALK_CALLS {
        let listing = fs::read_dir(format!("/proc/self/fd/{}", handle.as_raw_fd()));
        match listing.map(|mut entries| entries.next()) {
            Ok(Some(Ok(_))) => return Err(deep()),
            Ok(None) => {
                found.push(group(handle));
                return Ok(());
            }
            Ok(Some(Err(_))) | Err(_) => {}
        }
    }
    let below = children(&handle).unwrap_or_else(|error| {
        let cause = unlisted(&handle, &error);
        errors.push(text!("cannot list the group ", name, ": ", cause));
        Vec::new()
    });
    for (child, _) in &below {
        groups_under(
            &handle,
            child,
            device,
            call.saturating_add(1),
            found,
            errors,
        )?;
    }
    found.push(group(handle));
    Ok(())
}

/// `processes_in` counts the process ids in the first [`PROCS_BYTES`] bytes of the `cgroup.procs`
/// of `group`. A group counts as zero if `cgroup.procs` is missing and the group's name under its
/// parent is absent or names a different inode.
///
/// # Errors
///
/// `processes_in` returns an error for a `cgroup.procs` it cannot read and for a group that stands
/// under its parent without one.
fn processes_in(group: &Group) -> Result<u64, Fault> {
    let name = &group.name;
    let unread =
        |cause: Text| RunError::new(text!("cannot read the cgroup.procs of ", name, ": ", cause));
    let file = match open_regular(Some(group.handle.as_fd()), Path::new("cgroup.procs")) {
        Ok(file) => file,
        Err(Fault::Run(error)) => return Err(unread(error.words().clone()).into()),
        Err(fault) => return Err(fault),
    };
    let Some(file) = file else {
        let through = format!("/proc/self/fd/{}", group.parent.as_raw_fd());
        let standing = match fs::symlink_metadata(Path::new(&through).join(named(name))) {
            Ok(status) => status.ino() == group.inode,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => {
                let cause = os_words(&error, Some(&repr(name)));
                let head = text!("cannot look up the group ", name, ": ");
                return Err(RunError::new(text!(head, cause)).into());
            }
        };
        if standing {
            let rule = " stands and holds no cgroup.procs";
            return Err(RunError::new(text!("the group ", name, rule)).into());
        }
        return Ok(0);
    };
    let mut listed = Vec::new();
    let read = file.take(PROCS_BYTES).read_to_end(&mut listed);
    read.map_err(|error| unread(os_words(&error, None)))?;
    let spaced = |byte: &u8| matches!(byte, b' ' | b'\t'..=b'\r');
    let ids = listed.split(spaced).filter(|id| !id.is_empty()).count();
    Ok(u64::try_from(ids).unwrap_or(u64::MAX))
}

fn kill_group(group: &File) -> io::Result<()> {
    let flags = libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut file = open_at(Some(group.as_fd()), Path::new("cgroup.kill"), flags)?;
    if file.metadata()?.is_file() {
        file.write_all(b"1")?;
    }
    Ok(())
}

/// `walked` returns the groups it opened under `base` for `names`, each descendant before its
/// ancestor, with the traversal errors. `caller` is the call level of the script's function
/// that starts the walk.
///
/// # Errors
///
/// `walked` returns an error, ahead of any open of a group, for a `base` whose metadata it cannot
/// read, and the fault of [`groups_under`].
fn walked(
    base: &Rc<File>,
    names: &[Text],
    caller: usize,
) -> Result<(Vec<Group>, Vec<Text>), Fault> {
    let device = base.metadata()?.dev();
    let (mut groups, mut errors) = (Vec::new(), Vec::new());
    let first = caller.saturating_add(1);
    for name in names {
        groups_under(base, name, device, first, &mut groups, &mut errors)?;
    }
    Ok((groups, errors))
}

fn processes<'a>(groups: impl IntoIterator<Item = &'a Group>) -> Result<u64, Fault> {
    groups.into_iter().try_fold(0_u64, |left, group| {
        processes_in(group).map(|count| left.saturating_add(count))
    })
}

/// `made` opens the groups `names` under `base` and every group under them, adds their inodes to
/// `counted`, counts their processes and then calls `kill_group` on each collected group, each
/// descendant before its ancestor. `made` ignores errors from `kill_group` and continues to the next
/// group.
///
/// # Errors
///
/// `made` propagates a `walked` fault before updating `counted`, counting processes, or
/// calling `kill_group`. Otherwise, the first process-count error takes
/// precedence over the first group traversal error. `made` calls `kill_group` on every collected
/// group before returning a count or traversal error.
fn made(base: &Rc<File>, names: &[Text], counted: &mut BTreeSet<u64>) -> Result<u64, Fault> {
    let (groups, errors) = walked(base, names, SWEEP_CALLER)?;
    counted.extend(groups.iter().map(|group| group.inode));
    let left = processes(&groups);
    for group in &groups {
        let _ = kill_group(&group.handle);
    }
    match (left, errors.into_iter().next()) {
        (Ok(left), None) => Ok(left),
        (Ok(_), Some(error)) => Err(RunError::new(error).into()),
        (Err(error), _) => Err(error),
    }
}

/// `Root` retains a single open handle to the delegated cgroup root for one run.
pub struct Root {
    handle: Rc<File>,
    path: PathBuf,
}

impl Root {
    /// `open` resolves `named` once and opens it.
    ///
    /// # Errors
    ///
    /// `open` returns a refusal sentence for an empty name, a name that is a link, a directory that
    /// cannot be opened or lies outside a cgroup v2 mount, and each refusal of [`Root::admitted`].
    pub fn open(named: &OsStr) -> Result<Self, Text> {
        Self::open_on(named, on_mount)
    }

    /// `open_directory` applies [`Root::open`]'s directory checks to a substitute delegated root on
    /// any mount.
    ///
    /// # Errors
    ///
    /// `open_directory` rejects an empty name or a final symlink and propagates path resolution,
    /// directory-open, and [`Root::admitted`] errors.
    pub fn open_directory(named: &OsStr) -> Result<Self, Text> {
        Self::open_on(named, |_| Ok(true))
    }

    fn open_on(named: &OsStr, mounted: fn(&File) -> Result<bool, Text>) -> Result<Self, Text> {
        let bytes = named.as_bytes();
        let end = bytes.iter().rposition(|&byte| byte != b'/');
        let trimmed = end.map_or(OsStr::new("/"), |end| OsStr::from_bytes(&bytes[..=end]));
        let link = fs::symlink_metadata(trimmed).is_ok_and(|status| status.is_symlink());
        if named.is_empty() || link {
            let rule = "--cgroup-root or CAMPAIGN_CGROUP_ROOT names the delegated cgroup root, and \
                        no link to it";
            return Err(Text::from(rule));
        }
        let unopened = |path: &Path, error: &io::Error| {
            let cause = os_words(error, Some(&quoted(path)));
            text!("cannot open the cgroup root ", decoded(path), ": ", cause)
        };
        let path =
            realpath(Path::new(named)).map_err(|error| unopened(Path::new(named), &error))?;
        let handle = open_at(None, &path, DIRECTORY).map_err(|error| unopened(&path, &error))?;
        if !mounted(&handle)? {
            let rule = " is no directory of the cgroup v2 file system: --cgroup-root names a \
                        delegated cgroup";
            return Err(text!(decoded(&path), rule));
        }
        Self::admitted(handle, path)
    }

    /// `admitted` takes an opened root that holds `cgroup.procs`, whose only child groups are those
    /// of [`RESERVED_GROUPS`], and permits process entries only in worker groups an earlier sweep
    /// left under `sweep`.
    ///
    /// # Errors
    ///
    /// `admitted` returns a refusal sentence identifying the first rule violation or read failure it
    /// encounters.
    pub(super) fn admitted(handle: File, path: PathBuf) -> Result<Self, Text> {
        let root = Self {
            handle: Rc::new(handle),
            path,
        };
        let path = &decoded(&root.path);
        let unread = |cause: Text| text!("cannot read the cgroup root ", path, ": ", cause);
        let procs = open_regular(Some(root.handle.as_fd()), Path::new("cgroup.procs"));
        if procs.map_err(|fault| unread(fault.words()))?.is_none() {
            let rule = " holds no cgroup.procs: --cgroup-root names a delegated cgroup";
            return Err(text!(path, rule));
        }
        let groups =
            children(&root.handle).map_err(|error| unread(unlisted(&root.handle, &error)))?;
        let others = groups.iter().map(|(name, _)| name);
        if let Some(other) = others.filter(|name| !reserved(name)).min() {
            let rule = ", which no sweep of this harness made; a confirm of a later run refuses a \
                        group it has no record of";
            let head = text!("the cgroup root ", path, " holds the group ");
            return Err(text!(head, repr(other), rule));
        }
        let held = root.pens().and_then(|pens| {
            let left: BTreeSet<u64> = pens.into_values().collect();
            root.elsewhere_from(&left, ADMISSION_CALLER)
        });
        let held = held.map_err(|fault| match fault {
            Fault::Shape("RecursionError", _) => text!("the harness failed: ", fault.shown()),
            fault => {
                let head = "cannot read the groups under the cgroup root ";
                text!(head, path, ": ", fault.words())
            }
        })?;
        if held > 0 {
            let rule = " listed in the cgroup.procs files under it, outside the worker groups of an \
                        earlier sweep; a run takes a root of its own";
            let count = held.to_string();
            let head = text!("a group under the cgroup root ", path);
            return Err(text!(
                head,
                " holds a process before the run: ",
                count,
                rule
            ));
        }
        Ok(root)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn sweep(&self) -> io::Result<Option<Rc<File>>> {
        match open_at(Some(self.handle.as_fd()), Path::new("sweep"), DIRECTORY) {
            Ok(base) => Ok(Some(Rc::new(base))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn workers(base: &File) -> io::Result<Vec<(Text, u64)>> {
        let listed = children(base)?;
        Ok(listed
            .into_iter()
            .filter(|(name, _)| !reserved(name))
            .collect())
    }

    /// `pens` maps each worker group under `sweep` to its inode: every child group but those of
    /// [`RESERVED_GROUPS`].
    ///
    /// # Errors
    ///
    /// `pens` returns an empty map if `sweep` is missing. Any other failed open is a system fault
    /// that names `'sweep'`, and a failed listing one that names the descriptor's number.
    pub fn pens(&self) -> Result<BTreeMap<Text, u64>, Fault> {
        let opened = self.sweep();
        let Some(base) = opened.map_err(|error| Fault::Named(error, String::from("'sweep'")))?
        else {
            return Ok(BTreeMap::new());
        };
        let listed = Self::workers(&base);
        let listed = listed.map_err(|error| Fault::Named(error, base.as_raw_fd().to_string()))?;
        Ok(listed.into_iter().collect())
    }

    /// `restore` counts the processes in the worker groups under `sweep` whose name-inode pairs
    /// differ from `before`, and in their descendants, then calls `kill_group` on each opened group.
    /// It adds the inode of each group it opened to `counted`, even if it later returns an error.
    ///
    /// # Errors
    ///
    /// `restore` returns `Ok(Some(0))` if `sweep` is missing and `Ok(None)` if the lock would block.
    /// A failed open is `cannot open the sweep group: <error>`, a failed listing `cannot list the
    /// sweep group: <error>`, and a lock that fails for another cause a system fault. `restore`
    /// propagates process-counting errors. It calls `kill_group` on every group `walked` collected
    /// before it returns a count or traversal error. `restore` visits the selected direct children
    /// of `sweep` in code point order of their names.
    pub fn restore(
        &self,
        before: &BTreeMap<Text, u64>,
        counted: &mut BTreeSet<u64>,
    ) -> Result<Option<u64>, Fault> {
        let opened = self.sweep().map_err(|error| {
            let cause = os_words(&error, Some("'sweep'"));
            RunError::new(text!("cannot open the sweep group: ", cause))
        })?;
        let Some(base) = opened else {
            return Ok(Some(0));
        };
        match base.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(Fault::Os(error)),
        }
        let listed = Self::workers(&base).map_err(|error| {
            let cause = unlisted(&base, &error);
            RunError::new(text!("cannot list the sweep group: ", cause))
        })?;
        let mut owned: Vec<Text> = (listed.into_iter())
            .filter(|(name, inode)| before.get(name) != Some(inode))
            .map(|(name, _)| name)
            .collect();
        owned.sort();
        made(&base, &owned, counted).map(Some)
    }

    /// `attempts_left` selects every direct child of the root whose name falls outside
    /// [`RESERVED_GROUPS`], regardless of which command created the group, counts the processes in
    /// those groups and their descendants, then calls `kill_group` on each opened group. It adds the
    /// inode of each group it opened to `counted`.
    ///
    /// # Errors
    ///
    /// `attempts_left` returns an error if listing the root or counting processes fails. It calls
    /// `kill_group` on every group it opened before it returns a count or traversal error.
    pub fn attempts_left(&self, counted: &mut BTreeSet<u64>) -> Result<u64, Fault> {
        let names: Vec<Text> = (self.listed()?.into_iter())
            .filter(|name| !reserved(name))
            .collect();
        made(&self.handle, &names, counted)
    }

    fn listed(&self) -> Result<Vec<Text>, RunError> {
        let listed = children(&self.handle).map_err(|error| {
            let cause = unlisted(&self.handle, &error);
            RunError::new(text!("cannot list the cgroup root: ", cause))
        })?;
        let mut names: Vec<Text> = listed.into_iter().map(|(name, _)| name).collect();
        names.sort();
        Ok(names)
    }

    /// `elsewhere` counts the processes in every group under the root whose inode `counted` lacks,
    /// and leaves those processes untouched. Its walk stands at the call level of the script's
    /// count at a run's end.
    ///
    /// # Errors
    ///
    /// `elsewhere` returns an error for a root without `cgroup.procs`, a group it cannot open or
    /// list, a count it cannot make, and the fault `RecursionError` for groups nested past the
    /// script's walk.
    pub fn elsewhere(&self, counted: &BTreeSet<u64>) -> Result<u64, Fault> {
        self.elsewhere_from(counted, END_CALLER)
    }

    fn elsewhere_from(&self, counted: &BTreeSet<u64>, caller: usize) -> Result<u64, Fault> {
        if open_regular(Some(self.handle.as_fd()), Path::new("cgroup.procs"))?.is_none() {
            let rule = "the cgroup root holds no cgroup.procs at the run's end";
            return Err(RunError::new(rule).into());
        }
        let (groups, errors) = walked(&self.handle, &self.listed()?, caller)?;
        if let Some(error) = errors.into_iter().next() {
            return Err(RunError::new(error).into());
        }
        processes(
            groups
                .iter()
                .filter(|group| !counted.contains(&group.inode)),
        )
    }
}

#[cfg(test)]
#[path = "cgroup_tests.rs"]
mod tests;
