//! [`check`] verifies that the calling process reads the host's initial time namespace. Four roles call it first
//! at their start: the supervisor's core ([`Core::new`](super::supervise::Core::new)), the host agent
//! ([`Agent::new`](super::agent::Agent::new)), the owner ([`begin`](super::incarnation::begin) and
//! [`bring_up`](super::serve::bring_up)) and the standby ([`stand_by`](super::recover::stand_by)).
//!
//! Invariants:
//!
//! - ONE-TIME-NAMESPACE: the four roles read one `CLOCK_BOOTTIME`, so a clock reading keeps its meaning in
//!   another role's process. Three clock-derived values pass between roles. Receivers compare two with their own
//!   clock: the nomination's `until_us` and the withhold's peer read time. The third is the incarnation number:
//!   the supervisor takes it from its clock ([`Incarnation::next`](super::link::Incarnation::next)) and the
//!   agent compares it with the greatest number it kept for the volume (`Agent::receive`).
//! - CHECK-FIRST: each role calls [`check`] ahead of every clock reading, publication, store request and device
//!   command. The two cores return a refusal as [`Refused`]. The owner's and the standby's phases end
//!   [`Rerun::TimeNamespace`](super::exit::Rerun::TimeNamespace) with the refusal as their cause.
//! - OWN-READING: each call of [`check`] reads `self/ns` of the calling process, so a child process and a
//!   re-executed role each take a fresh reading.

use std::fmt;
use std::io;
use std::path::Path;

/// The inode of the initial time namespace's `ns/time` file.
pub const PROC_TIME_INIT_INO: u64 = 0xEFFF_FFFA;

/// `Identity` is one reading of the `self/ns` directory under a `proc` root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Identity {
    /// The inode of the namespace file that the `time` entry names.
    Inode(u64),
    /// The directory lists `uts` and no `time` entry, so the kernel keeps one time namespace.
    Single,
}

/// `Source` names the `proc` root whose `self/ns` directory [`check`] reads.
#[derive(Debug, Clone, Copy)]
pub struct Source<'p>(Kind<'p>);

#[derive(Debug, Clone, Copy)]
enum Kind<'p> {
    Root(&'p Path),
    /// [`check`] takes this scripted result in place of a read of `self/ns`.
    #[cfg(any(test, kani))]
    Given(Result<Identity, io::ErrorKind>),
}

impl Source<'static> {
    /// `host` names `/proc`, whose `self` entry identifies the calling process.
    pub fn host() -> Self {
        Self(Kind::Root(Path::new("/proc")))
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

impl<'p> Source<'p> {
    /// The measurement cell uses its caller's `proc` root; host roles use [`Source::host`].
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn at(proc: &'p Path) -> Self {
        Self(Kind::Root(proc))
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
                "time_namespace::Refused::Unverified kind={kind:?} rule=ONE-TIME-NAMESPACE"
            ),
        }
    }
}

pub fn check(source: &Source<'_>) -> Result<(), Refused> {
    let read = match source.0 {
        Kind::Root(proc) => identity(proc).map_err(|error| error.kind()),
        #[cfg(any(test, kani))]
        Kind::Given(given) => given,
    };
    match read {
        Ok(Identity::Inode(PROC_TIME_INIT_INO) | Identity::Single) => Ok(()),
        Ok(Identity::Inode(inode)) => Err(Refused::Other { inode }),
        Err(kind) => Err(Refused::Unverified { kind }),
    }
}

fn identity(proc: &Path) -> io::Result<Identity> {
    use std::io::ErrorKind;
    use std::os::unix::fs::MetadataExt;
    let ns = proc.join("self/ns");
    let time = ns.join("time");
    match std::fs::metadata(&time) {
        Ok(meta) => return Ok(Identity::Inode(meta.ino())),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    match std::fs::symlink_metadata(&time) {
        Ok(_) => return Err(ErrorKind::InvalidData.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    std::fs::symlink_metadata(ns.join("uts")).map(|_| Identity::Single)
}

#[cfg(test)]
#[path = "time_namespace_tests.rs"]
mod tests;
