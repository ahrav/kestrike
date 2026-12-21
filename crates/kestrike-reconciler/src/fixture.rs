//! Test fixtures: a scratch directory per test holding the committed fixture configuration, directory file and
//! status key, with every `@DIR@` in them replaced by the scratch directory's path.
//!
//! A [`Scratch`] removes the directory its own call made and no other. `own_dir`, the main crate's allocator,
//! makes the directory with one exclusive `mkdir` under a name of the process id and 64 random bits, so the
//! fixture removes nothing ahead of the creation, and a name another entry holds is passed over with that entry
//! left in place. The fixture reads the directory's device and inode numbers right behind the creation, and its
//! drop removes the tree at the path only where the directory there has those numbers.
//!
//! The fixture holds no descriptor of the directory. A directory that takes the path and the inode number after
//! the acquired one was removed therefore reads as the acquired one.
//!
//! The file reads `crate::scratch`, so a target that includes it by path includes the main crate's
//! `scratch.rs` and `bind/local_fs.rs` at its root.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::scratch::own_dir;

pub(crate) const CONFIG: &str = include_str!("../tests/fixtures/config.json");
pub(crate) const DIRECTORY: &str = include_str!("../tests/fixtures/directory.json");
pub(crate) const STATUS_KEY: &str = include_str!("../tests/fixtures/status.key");

/// A directory of this value's own under the system temporary directory, mode 0700 before the umask. The drop
/// removes it with the tree below it where it still stands at its path, and removes nothing where another
/// entry or none stands there.
/// This `Scratch` stays apart from the tools crate's checked helper: that helper is test-build
/// code of the tools crate, and this crate has no dependency edge to it.
pub(crate) struct Scratch {
    path: PathBuf,
    /// The device and inode numbers of the directory `new` made, read right behind its creation.
    acquired: (u64, u64),
}

impl Scratch {
    /// Makes the directory `kestrike-reconciler-<name>-<pid>-<random>` under the system temporary directory.
    pub(crate) fn new(name: &str) -> Self {
        let prefix = format!("kestrike-reconciler-{name}");
        let path = own_dir(&std::env::temp_dir(), &prefix, 0o700);
        let made = fs::symlink_metadata(&path).unwrap();
        Self {
            path,
            acquired: (made.dev(), made.ino()),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `text` with `@DIR@` replaced at `name` under the scratch directory, mode 0600: into a staged file,
    /// renamed over `name`, so a reader sees the old or the new file whole.
    pub(crate) fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path.join(name);
        let staged = self.path.join(format!(".{name}.staged"));
        let text = text.replace("@DIR@", &self.path.to_string_lossy());
        let _ = fs::remove_file(&staged);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .unwrap();
        fs::rename(&staged, &path).unwrap();
        path
    }

    /// The fixture configuration after `edit` changes its JSON, with the fixture directory and status key beside
    /// it; returns the configuration's path.
    pub(crate) fn config(&self, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
        self.directory(|_| {});
        self.write("status.key", STATUS_KEY);
        let mut config: serde_json::Value = serde_json::from_str(CONFIG).unwrap();
        edit(&mut config);
        self.write("config.json", &config.to_string())
    }

    /// Writes the fixture directory after `edit` changes its JSON.
    pub(crate) fn directory(&self, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
        let mut directory: serde_json::Value = serde_json::from_str(DIRECTORY).unwrap();
        edit(&mut directory);
        self.write("directory.json", &directory.to_string())
    }
}

/// The drop reads the entry at the fixture's path again and acts by what it finds there:
///
/// - the directory `new` made, by its device and inode numbers: [`remove_tree`] removes it with the tree below
///   it, less any directory of another device number;
/// - another entry, a directory that replaced the acquired one among them, or no entry: the drop removes
///   nothing.
impl Drop for Scratch {
    fn drop(&mut self) {
        let acquired = fs::symlink_metadata(&self.path)
            .is_ok_and(|found| found.is_dir() && (found.dev(), found.ino()) == self.acquired);
        if acquired {
            remove_tree(&self.path, self.acquired.0);
        }
    }
}

/// Removes the entries below `directory` and then `directory` itself, and stays on the file system whose device
/// number is `device`:
///
/// - an entry that is no directory, a link among them, is unlinked, so the walk follows no link;
/// - a directory of device number `device` is removed the same way;
/// - a directory of another device number, the root of another mounted file system, is left with all below it,
///   and each directory above it then stays, since it is not empty.
///
/// A step that fails is passed over, and the walk goes on with the next entry. The walk names each entry by its
/// path, so it is for a tree no other party writes meanwhile: an entry replaced between its read and its
/// removal is removed in the replaced one's place.
pub(crate) fn remove_tree(directory: &Path, device: u64) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.metadata() {
            Ok(found) if !found.is_dir() => {
                let _ = fs::remove_file(&path);
            }
            Ok(found) if found.dev() == device => remove_tree(&path, device),
            _ => {}
        }
    }
    let _ = fs::remove_dir(directory);
}
