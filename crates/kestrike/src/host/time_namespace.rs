//! [`check`] verifies that the calling process reads the host's initial time namespace. Four roles call it first
//! at their start: the supervisor's core ([`Core::new`](super::supervise::Core::new)), the host agent
//! ([`Agent::new`](super::agent::Agent::new)), the owner ([`begin`](super::incarnation::begin) and
//! [`bring_up`](super::serve::bring_up)) and the standby ([`stand_by`](super::recover::stand_by)).
//! A lab build's nomination, which stamps a witness's expiry with its own reading of that clock for the
//! standby's wait, calls it ahead of its first record as well (`nominate::session`).
//!
//! Invariants:
//!
//! - ONE-TIME-NAMESPACE: the four roles read one `CLOCK_BOOTTIME`, so a clock reading keeps its meaning in
//!   another role's process.
//! - CHECK-FIRST: each role calls [`check`] ahead of every clock reading, publication, store request and device
//!   command. The two cores return a refusal as [`Refused`]. The owner's and the standby's phases end
//!   [`Rerun::TimeNamespace`](super::exit::Rerun::TimeNamespace) with the refusal as their cause.
//! - OWN-READING: each call of [`check`] reads `thread-self/ns`, the calling thread's directory, so a child process
//!   and a re-executed role each take a fresh reading.
//! - LISTED-SINGLE: after a `time` lookup returns `NotFound`, [`check`] reads the directory's listing to its end
//!   and passes only a listing with `mnt` and without `time` and `time_for_children`. A thread that cannot open
//!   its directory for reading is [`Refused::Unverified`].
//! - MOUNT-VIEW: [`check`] resolves `thread-self/ns` in the calling thread's mount view and requires a `proc` file
//!   system there. For [`check`] to judge the calling thread, `thread-self/ns` must resolve to that thread's
//!   namespace directory: a mount that shows another task's `ns` directory at that path is a `proc` directory,
//!   and [`check`] judges that task's namespace.

use std::fmt;
use std::io;
use std::path::Path;

/// The inode of the initial time namespace's `ns/time` file.
pub const PROC_TIME_INIT_INO: u64 = 0xEFFF_FFFA;

/// `Identity` is one reading of a `thread-self/ns` directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Identity {
    /// The inode of the namespace file that the `time` entry names.
    Inode(u64),
    Single,
}

#[derive(Debug, Clone, Copy)]
pub struct Source<'p>(Kind<'p>);

#[derive(Debug, Clone, Copy)]
enum Kind<'p> {
    Proc(&'p Path),
    #[cfg(test)]
    Tree(&'p Path),
    #[cfg(any(test, kani))]
    Given(Result<Identity, io::ErrorKind>),
}

impl Source<'static> {
    pub fn host() -> Self {
        Self(Kind::Proc(Path::new("/proc")))
    }

    #[cfg(any(test, kani))]
    pub(crate) const INITIAL: Self = Self::reading(PROC_TIME_INIT_INO);

    #[cfg(test)]
    pub(crate) const SINGLE: Self = Self(Kind::Given(Ok(Identity::Single)));

    #[cfg(any(test, kani))]
    pub(crate) const fn reading(inode: u64) -> Self {
        Self(Kind::Given(Ok(Identity::Inode(inode))))
    }

    #[cfg(test)]
    pub(crate) const fn unreadable(kind: io::ErrorKind) -> Self {
        Self(Kind::Given(Err(kind)))
    }
}

#[cfg(test)]
impl<'p> Source<'p> {
    pub(crate) fn at(proc: &'p Path) -> Self {
        Self(Kind::Proc(proc))
    }

    pub(crate) fn tree(root: &'p Path) -> Self {
        Self(Kind::Tree(root))
    }
}

/// `Refused` records why [`check`] refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The `time` entry names the namespace file of `inode`, which differs from [`PROC_TIME_INIT_INO`].
    Other { inode: u64 },
    /// The read failed with an error of `kind`, so the process's time namespace is unknown.
    Unverified { kind: io::ErrorKind },
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Other { inode } => write!(
                f,
                "time_namespace::Refused::Other inode={inode} initial={PROC_TIME_INIT_INO} rule=ONE-TIME-NAMESPACE"
            ),
            Self::Unverified { kind } => write!(
                f,
                "time_namespace::Refused::Unverified kind={kind:?} path=/proc/thread-self/ns rule=ONE-TIME-NAMESPACE"
            ),
        }
    }
}

pub fn check(source: &Source<'_>) -> Result<(), Refused> {
    let read = match source.0 {
        #[cfg(not(kani))]
        Kind::Proc(root) => identity(root, true).map_err(|error| error.kind()),
        #[cfg(kani)]
        Kind::Proc(_) => Err(io::ErrorKind::Unsupported),
        #[cfg(test)]
        Kind::Tree(root) => identity(root, false).map_err(|error| error.kind()),
        #[cfg(any(test, kani))]
        Kind::Given(given) => given,
    };
    match read {
        Ok(Identity::Inode(PROC_TIME_INIT_INO) | Identity::Single) => Ok(()),
        Ok(Identity::Inode(inode)) => Err(Refused::Other { inode }),
        Err(kind) => Err(Refused::Unverified { kind }),
    }
}

#[cfg(not(kani))]
fn identity(root: &Path, procfs: bool) -> io::Result<Identity> {
    use std::io::ErrorKind;
    let ns = crate::bind::HeldDirectory::open(&root.join("thread-self/ns"))?;
    if procfs && ns.file_system_type()? != libc::PROC_SUPER_MAGIC {
        return Err(ErrorKind::Unsupported.into());
    }
    match entry(&ns, "time") {
        Ok(inode) => return Ok(Identity::Inode(inode)),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    // A `time` lookup can return `NotFound` even when the directory lists `time`.
    let listed = ns.names()?;
    let lists = |name: &str| listed.iter().any(|entry| entry == name);
    if lists("time") || lists("time_for_children") {
        return Err(ErrorKind::InvalidData.into());
    }
    match lists("mnt") {
        true => Ok(Identity::Single),
        false => Err(ErrorKind::NotFound.into()),
    }
}

#[cfg(test)]
thread_local! {
    /// While set, the calling thread's lookup of `time` answers `ENOENT`.
    static UNFOUND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(not(kani))]
fn entry(ns: &crate::bind::HeldDirectory, name: &str) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    #[cfg(test)]
    if UNFOUND.get() {
        return Err(io::Error::from_raw_os_error(libc::ENOENT));
    }
    Ok(ns.target_metadata(std::ffi::OsStr::new(name))?.ino())
}

#[cfg(test)]
#[path = "time_namespace_tests.rs"]
mod tests;
