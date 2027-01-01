//! The paths that a run takes files and programs from as root, each held to the accounts that can change what it leads to: fio's program, the tools and the state directory.
//!
//! - HELD-ALONE: at the check, root and the command's user alone can put another entry at a level of the path, as the kernel states each level's owner, mode and mount. The path is its own resolved form, so no link and no `..` leads elsewhere. The check says nothing of a mount or an entry that one of the two changes behind it, and nothing of the layers below an overlay.

use std::io::{Error, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::super::cell::measure::regular;
use super::cell_form;
use super::fio::MOUNTS;

/// The file system types whose owners and modes are the kernel's own, by the names of a mount list. They are the types of the crate's `local_fs`, which the start commit's tree does not hold. A daemon or a server states the owners of another type.
const KERNEL_OWNED: [&str; 9] = [
    "tmpfs", "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "overlay",
];

/// Whether the row of the mount `id` in `list`, the text of a mount list, names a type of [`KERNEL_OWNED`] and no ID mapping, under which a mount shows another account's entry as root's. A mount with no row is not one.
fn kernel_owned(list: &str, id: &str) -> bool {
    let stated = |row: &str| {
        let (ahead, behind) = row.split_once(" - ")?;
        let options = ahead.split(' ').nth(5)?;
        let mapped = options.split(',').any(|option| option == "idmapped");
        Some(!mapped && KERNEL_OWNED.contains(&behind.split(' ').next()?))
    };
    let mut rows = list.lines();
    let row = rows.find(|row| row.split(' ').next() == Some(id));
    row.and_then(stated) == Some(true)
}

/// The owner, the mode and the mount's ID of an entry.
pub(super) type Level = (u32, u32, String);

/// The entry at `at` as a level of a path, by one descriptor that opens nothing for data and follows no link at the name.
fn level(at: &Path) -> std::io::Result<Level> {
    let mut options = std::fs::OpenOptions::new();
    let options = options
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW);
    let pin = options.open(at)?;
    let meta = pin.metadata()?;
    let stated = std::fs::read_to_string(format!("/proc/thread-self/fdinfo/{}", pin.as_raw_fd()))?;
    let mount = stated.lines().find_map(|line| line.strip_prefix("mnt_id:"));
    let mount = mount.ok_or(ErrorKind::InvalidData)?.trim().to_owned();
    Ok((meta.uid(), meta.mode(), mount))
}

/// Refuses `path`, the value of the variable `short`, where it does not keep [HELD-ALONE](self).
pub(super) fn held_alone(short: &str, path: &Path) -> Result<(), String> {
    held_alone_by(short, path, regular(Path::new(MOUNTS)))
}

/// [`held_alone`] over the read `list` of a mount list. Each level, the path's last entry among them, is one that [`cell_form::supplied`] takes, on a mount that [`kernel_owned`] takes. A directory with the sticky bit that others can write passes as well while the level below stands on its mount: no other account can then replace that level, whose owner is one of the two.
pub(super) fn held_alone_by(
    short: &str,
    path: &Path,
    list: std::io::Result<Vec<u8>>,
) -> Result<(), String> {
    let refused = |rule: &str| cell_form::refused(short, &path.display().to_string(), rule);
    let unread = |error: Error| {
        let kind = error.kind();
        refused(&format!(
            "a path whose levels and mounts the command reads: the read gave {kind:?}"
        ))
    };
    let list = String::from_utf8_lossy(&list.map_err(unread)?).into_owned();
    let levels: std::io::Result<Vec<_>> = path.ancestors().map(level).collect();
    let levels = levels.map_err(unread)?;
    let resolved = std::fs::canonicalize(path).map_err(unread)?;
    // SAFETY: `geteuid` has no precondition.
    let caller = unsafe { libc::geteuid() };
    match resolved.as_os_str() == path.as_os_str() && alone(&levels, caller, &list) {
        true => Ok(()),
        false => Err(refused(ALONE)),
    }
}

/// Whether each of `levels`, from the path's last entry up to the root, keeps the rule of [`held_alone_by`] for the user `caller` under the mount list `list`.
pub(super) fn alone(levels: &[Level], caller: u32, list: &str) -> bool {
    let kept = |at: usize| {
        let (owner, mode, mount) = &levels[at];
        let sticky = at > 0 && mode & 0o1000 != 0 && *mount == levels[at - 1].2;
        let mode = if sticky { 0 } else { *mode };
        cell_form::supplied(*owner, mode, caller) && kernel_owned(list, mount)
    };
    (0..levels.len()).all(kept)
}

/// The rule that a path breaks where it is not taken.
const ALONE: &str = "a path in its resolved form on which root and the command's user alone can put another entry or change what it names, each level on a local file system under no ID mapping";
