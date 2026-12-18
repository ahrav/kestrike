//! A mount shows one directory of a file system, its root, at its mount point. A directory's place in its file
//! system is that root joined with the directory's path below the mount point, and a bind mount keeps that
//! place at every mount point. On one mount, one directory's path is a prefix of the other's exactly when
//! their file-system places have the same prefix relationship.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::Host;
use super::held_directory::HeldDirectory;
use super::identity::{records, unescaped};

#[cfg(test)]
pub(super) struct StandInMounts {
    /// `table()` uses this text in place of the calling thread's mount table.
    pub(super) table: String,
    /// `Seen::of` uses the first `(mount, device)` pair keyed by the directory's `(dev, ino)`.
    pub(super) seen: Vec<((u64, u64), (u64, u64))>,
}

#[cfg(test)]
thread_local! {
    pub(super) static STAND_IN_MOUNTS: std::cell::RefCell<Option<StandInMounts>> =
        const { std::cell::RefCell::new(None) };
}

fn table() -> io::Result<String> {
    #[cfg(test)]
    if let Some(table) =
        STAND_IN_MOUNTS.with_borrow(|mounts| mounts.as_ref().map(|mounts| mounts.table.clone()))
    {
        return Ok(table);
    }
    Host::system().mount_table()
}

struct Seen<'d> {
    directory: &'d HeldDirectory,
    mount: u64,
    device: u64,
}

impl<'d> Seen<'d> {
    fn of(directory: &'d HeldDirectory) -> io::Result<Self> {
        let place = directory.place()?;
        let (mount, device) = (place.mount, place.dev);
        #[cfg(test)]
        let (mount, device) = STAND_IN_MOUNTS
            .with_borrow(|mounts| {
                let seen = mounts.as_ref()?.seen.iter();
                let mut seen = seen.filter(|(at, _)| *at == (place.dev, place.ino));
                seen.next().map(|(_, seen)| *seen)
            })
            .unwrap_or((mount, device));
        Ok(Self {
            directory,
            mount,
            device,
        })
    }

    fn named(&self) -> io::Result<PathBuf> {
        fs::read_link(self.directory.anchored())
    }

    /// # Errors
    ///
    /// `place` propagates errors from `fs::read_link`. It returns an error of kind `Other` when a record of
    /// `table` is malformed, when `table` omits or repeats the directory's mount ID, and when the directory's
    /// path lies outside its mount point.
    fn place(&self, table: &str) -> io::Result<PathBuf> {
        let malformed = || io::Error::other("the mount table is malformed");
        let mut shown = None;
        for record in records(table) {
            let record = record.ok_or_else(malformed)?;
            if record.id == self.mount && shown.replace(record).is_some() {
                return Err(malformed());
            }
        }
        let shown = shown.ok_or_else(|| io::Error::other("the mount table omits the mount"))?;
        let point = unescaped(shown.at).ok_or_else(malformed)?;
        let root = unescaped(shown.root).ok_or_else(malformed)?;
        let named = self.named()?;
        let below = named
            .strip_prefix(&point)
            .map_err(|_| io::Error::other("the directory lies outside its mount point"))?;
        Ok(root.join(below))
    }
}

/// `backed` returns whether `directory` stands on the file system of one of `roots` at or below that root's
/// place in it. It skips a root whose open returns `NotFound` and a root whose device differs from the
/// directory's. It reads the mount table for a root on the directory's device and on another mount.
///
/// # Errors
///
/// `backed` propagates errors from `table()`, from `HeldDirectory::open` (except `NotFound`), and from
/// [`Seen`] for `directory` and for each opened root.
pub(super) fn backed(directory: &HeldDirectory, roots: &[&Path]) -> io::Result<bool> {
    let own = Seen::of(directory)?;
    let mut read = None;
    for root in roots {
        let root = match HeldDirectory::open(root) {
            Ok(root) => root,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let root = Seen::of(&root)?;
        if root.device != own.device {
            continue;
        }
        let below = if root.mount == own.mount {
            own.named()?.starts_with(root.named()?)
        } else {
            let table = match &read {
                Some(table) => table,
                None => read.insert(table()?),
            };
            own.place(table)?.starts_with(root.place(table)?)
        };
        if below {
            return Ok(true);
        }
    }
    Ok(false)
}
