//! A mount shows one directory of a file system, its root, at its mount point. A directory's place in its file
//! system is that root joined with the directory's path below the mount point, and a bind mount keeps that
//! place at every mount point. On one mount, one directory's path is a prefix of the other's exactly when
//! their file-system places have the same prefix relationship.
//!
//! Mount-table records with the same device identify the same file system.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::Host;
use super::held_directory::HeldDirectory;
use super::identity::{Mount, beneath_root, records, unescaped};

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

fn malformed() -> io::Error {
    io::Error::other("the mount table is malformed")
}

fn device(record: &Mount<'_>) -> io::Result<(u32, u32)> {
    let numbers = record.device.split_once(':');
    let numbers =
        numbers.and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)));
    numbers.ok_or_else(malformed)
}

/// # Errors
///
/// `root` returns an error of kind `Other` when the record's root has a malformed escape or when
/// `beneath_root` rejects the decoded root.
fn root<'t>(record: &Mount<'t>) -> io::Result<Cow<'t, Path>> {
    let root = unescaped(record.root);
    let root = root.filter(|root| beneath_root(root).is_some());
    root.ok_or_else(malformed)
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

    /// `located` returns the device of the directory's mount record and the directory's place: that record's
    /// root joined with the directory's path below the record's mount point.
    ///
    /// # Errors
    ///
    /// `located` propagates errors from `self.named()`, [`device`], and [`root`]. It also returns `Other` for a
    /// malformed mount-point escape. It returns an error of kind `Other` when `table` omits or repeats the
    /// directory's mount ID and when the directory's path lies outside its mount point.
    fn located(&self, table: &[Mount<'_>]) -> io::Result<((u32, u32), PathBuf)> {
        let mut shown = table.iter().filter(|record| record.id == self.mount);
        let shown = match (shown.next(), shown.next()) {
            (Some(shown), None) => shown,
            (None, _) => return Err(io::Error::other("the mount table omits the mount")),
            (Some(_), Some(_)) => {
                return Err(io::Error::other("the mount table repeats the mount"));
            }
        };
        let point = unescaped(shown.at).ok_or_else(malformed)?;
        let named = self.named()?;
        let below = named
            .strip_prefix(&point)
            .map_err(|_| io::Error::other("the directory lies outside its mount point"))?;
        Ok((device(shown)?, root(shown)?.join(below)))
    }
}

/// `backed` tests whether an opened root of `roots` exposes `directory`, through the root's own mount or
/// through a mount at or below the root's path.
///
/// For a root and a directory on the same device, `backed` tests containment by path when their mount IDs
/// match and by filesystem location when they differ. For each record of the mount table whose mount point
/// lies at or below the root's path, it compares the record's device with the device of the directory's own
/// record. When the devices match, `backed` returns `true` if the directory's filesystem location starts with
/// the record's root.
///
/// `backed` skips roots that return `NotFound`. After processing all root opens, `backed` reads the mount
/// table if at least one root opened.
///
/// # Errors
///
/// `backed` propagates errors from `table()`, from `HeldDirectory::open` (except `NotFound`), from [`device`]
/// and [`root`], and from [`Seen`] for `directory` and for each opened root. `backed` returns `Other` if
/// `records` fails to parse the table or `unescaped` fails to decode a mount point during the scan.
pub(super) fn backed(directory: &HeldDirectory, roots: &[&Path]) -> io::Result<bool> {
    let own = Seen::of(directory)?;
    let mut opened = Vec::with_capacity(roots.len());
    for root in roots {
        match HeldDirectory::open(root) {
            Ok(root) => opened.push(root),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if opened.is_empty() {
        return Ok(false);
    }
    let table = table()?;
    let table: Option<Vec<Mount<'_>>> = records(&table).collect();
    let table = table.ok_or_else(malformed)?;
    let located = OnceCell::new();
    let own_located = || match located.get() {
        Some(located) => Ok(located),
        None => own.located(&table).map(|read| located.get_or_init(|| read)),
    };
    for root in &opened {
        let root = Seen::of(root)?;
        let named = root.named()?;
        let within = if root.device != own.device {
            false
        } else if root.mount == own.mount {
            own.named()?.starts_with(&named)
        } else {
            own_located()?.1.starts_with(root.located(&table)?.1)
        };
        if within {
            return Ok(true);
        }
        for record in &table {
            let point = unescaped(record.at).ok_or_else(malformed)?;
            if !point.starts_with(&named) {
                continue;
            }
            let (on, place) = own_located()?;
            if device(record)? == *on && place.starts_with(self::root(record)?) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
