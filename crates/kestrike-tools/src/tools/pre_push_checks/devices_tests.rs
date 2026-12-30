//! The reading of devices below a directory, and a tree whose reading fails, for the cases of
//! the callers of [`strayed`](super::strayed).

use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::crossed;

/// `unread` makes below `tree` a chain of directories that is longer than the longest path the
/// system takes, and returns its first directory. The status of the chain's last ones cannot be
/// read by their paths, while a removal, which goes from one directory to the next, reaches
/// them. Each directory is made by the descriptor of the one that holds it.
pub(crate) fn unread(tree: &Path) -> PathBuf {
    let name = "d".repeat(250);
    let mut at = File::open(tree).expect("the tree opens");
    for _ in 0..=libc::PATH_MAX / 250 {
        let holder = Path::new("/proc/self/fd").join(at.as_raw_fd().to_string());
        let next = holder.join(&name);
        fs::create_dir(&next).expect("a directory of the chain is made");
        at = File::open(&next).expect("it opens");
    }
    tree.join(name)
}

/// The reading ahead of a removal goes below the tree's directory: a file system mounted there
/// is found though the directory itself stands on the stated device. `/dev` and `/sys` hold such
/// mounts on a Linux host, `/dev/pts` one level down and `/sys/fs/cgroup` two, and are read and
/// not removed. The entry that the reading names stands below the directory on another device.
/// The case refuses a reading of the directory's own device alone, and one of its first level
/// alone.
#[test]
fn the_reading_ahead_of_a_removal_finds_a_file_system_mounted_below_the_directory() {
    let device = |path: &Path| fs::symlink_metadata(path).expect("an entry's status").dev();
    for (directory, mount) in [("/dev", "pts"), ("/sys", "fs/cgroup")] {
        let directory = Path::new(directory);
        let (own, mount) = (device(directory), directory.join(mount));
        assert_ne!(device(&mount), own, "{} is a mount", mount.display());
        let found = crossed(directory, own).map_err(|unread| unread.to_string());
        let found = found.expect("the reading ends").expect("it finds a mount");
        assert!(found.starts_with(directory), "{}", found.display());
        assert_ne!(device(&found), own, "{}", found.display());
    }
}
