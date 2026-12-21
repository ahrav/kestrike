//! Test fixtures: a scratch directory per test holding the committed fixture configuration, directory file and
//! status key, with every `@DIR@` in them replaced by the scratch directory's path.
//!
//! A [`Scratch`] removes the directory its own call made and no other: `own_dir`, the main crate's allocator,
//! makes it under a name no entry holds, the fixture holds it open from its creation, and the drop removes the
//! tree at the path only where the directory there is the held one. While the fixture lives, the held
//! directory keeps its inode, so no other directory has its device and inode numbers.
//!
//! The file reads `crate::scratch`, so a target that includes it by path includes the main crate's
//! `scratch.rs` and `bind/local_fs.rs` at its root.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use crate::scratch::own_dir;

pub(crate) const CONFIG: &str = include_str!("../tests/fixtures/config.json");
pub(crate) const DIRECTORY: &str = include_str!("../tests/fixtures/directory.json");
pub(crate) const STATUS_KEY: &str = include_str!("../tests/fixtures/status.key");

/// A directory of this value's own under the system temporary directory, mode 0700, which the drop removes.
/// This `Scratch` stays apart from the tools crate's checked helper: that helper is test-build
/// code of the tools crate, and this crate has no dependency edge to it.
pub(crate) struct Scratch {
    path: PathBuf,
    /// The directory `new` made, open since right behind its creation ([`held`]).
    held: File,
}

/// Opens the directory at `path`, which `own_dir` made a moment before, and returns it held open, with mode
/// 0700 set through the handle: a umask that masked the owner's write or search bit at the creation is undone.
///
/// # Panics
///
/// Where the open fails, as it does for a directory whose owner's read bit the umask masked; where the entry at
/// `path` is no directory of the opened one's device and inode numbers, as a link put there between the
/// creation and the open is; and where the directory holds an entry.
pub(crate) fn held(path: &Path) -> File {
    let shown = path.display();
    let held = File::open(path).unwrap_or_else(|error| panic!("open {shown}: {error}"));
    let (at_path, opened) = (
        fs::symlink_metadata(path).unwrap(),
        held.metadata().unwrap(),
    );
    assert!(
        at_path.is_dir() && (at_path.dev(), at_path.ino()) == (opened.dev(), opened.ino()),
        "{shown} is no directory of the opened one's device and inode numbers"
    );
    held.set_permissions(fs::Permissions::from_mode(0o700))
        .unwrap();
    assert!(
        fs::read_dir(path).unwrap().next().is_none(),
        "{shown} holds an entry"
    );
    held
}

/// Whether `name` is exactly one ordinary path component: not empty, not `.` or `..`, and with no separator.
fn one_component(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(part)), None) if part == OsStr::new(name)
    )
}

impl Scratch {
    /// Makes the directory `kestrike-reconciler-<name>-<pid>-<random>` under the system temporary directory and
    /// holds it open. `name` is one ordinary path component, and any other panics ahead of the allocation.
    pub(crate) fn new(name: &str) -> Self {
        assert!(
            one_component(name),
            "the label {name:?} is not one path component"
        );
        let prefix = format!("kestrike-reconciler-{name}");
        let path = own_dir(&std::env::temp_dir(), &prefix, 0o700);
        let held = held(&path);
        Self { path, held }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `text` with `@DIR@` replaced at `name` under the scratch directory, mode 0600: into a staged file,
    /// renamed over `name`, so a reader sees the old or the new file whole. `name` is one ordinary path
    /// component, so both files stand in the scratch directory, and any other panics ahead of a path being
    /// built.
    pub(crate) fn write(&self, name: &str, text: &str) -> PathBuf {
        assert!(
            one_component(name),
            "the name {name:?} is not one path component"
        );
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
/// - the held directory, by its device and inode numbers: the standard library's removal removes it with the
///   tree below it, and removes a link below it as a link;
/// - another entry, a directory that replaced the held one among them, no entry, or a path or a handle that
///   cannot be read: the drop removes nothing.
///
/// The removal names the path once more, so a directory that takes the path behind the drop's read is removed
/// in the held one's place. The removal enters a file system mounted inside the tree and removes its entries.
/// A removal that fails is ignored, and what it did not remove stays.
impl Drop for Scratch {
    fn drop(&mut self) {
        let stands = match (fs::symlink_metadata(&self.path), self.held.metadata()) {
            (Ok(found), Ok(held)) => {
                found.is_dir() && (found.dev(), found.ino()) == (held.dev(), held.ino())
            }
            _ => false,
        };
        if stands {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
