//! The fixture's own cases: which directory a [`Scratch`] takes, and what its drop removes and leaves in place.
//!
//! The cases stand at the library's root, so they compile into the library's test target alone: the `service`
//! target includes `fixture`'s file by path, and with it every module that file declares.

use std::fs::{self, DirBuilder, File};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::PathBuf;

use crate::fixture::Scratch;

/// The file each case writes into a directory the fixture must leave.
const MARKER: &str = "marker";

/// The counts the collision case covers. A fixture that names its directory by a count of the process's
/// fixtures from zero takes a planted path while the process takes at most this many fixtures.
const COUNTS: u32 = 256;

/// The directories a case made at paths of its choosing, each with its marker. The drop removes by name the
/// marker at each path and then the directory where it is empty, and no other entry.
struct Planted(Vec<PathBuf>);

impl Planted {
    /// Makes the directory `path`, mode 0700, and its marker, each by an exclusive create: a taken name fails
    /// the case and changes nothing.
    fn plant(&mut self, path: PathBuf) {
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        let marker = path.join(MARKER);
        self.0.push(path);
        File::create_new(marker).unwrap();
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        for entry in &self.0 {
            let _ = fs::remove_file(entry.join(MARKER));
            let _ = fs::remove_dir(entry);
        }
    }
}

/// A fixture takes none of the paths its name, the process id and a count form, and leaves an entry that stands
/// at one. The case makes a directory with a marker at every such path for the counts below [`COUNTS`], then
/// takes a fixture of that name: the fixture's directory is none of them and every marker stands. A fixture
/// that formed its path from those three and cleared the path ahead of the creation takes one of the
/// directories and removes its marker. The case shows the property for the entries at those paths; a name the
/// allocator itself draws and finds taken is the allocator's to pass over.
///
/// The name ends in 64 random bits, so two processes of one process id that share the temporary directory make
/// their directories at different paths.
#[test]
fn a_fixture_takes_no_path_an_entry_holds_and_leaves_each_such_entry() {
    let mut random = [0; 8];
    File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut random)
        .unwrap();
    let name = format!("taken-{:016x}", u64::from_ne_bytes(random));
    let mut planted = Planted(Vec::new());
    for count in 0..COUNTS {
        planted.plant(std::env::temp_dir().join(format!(
            "kestrike-reconciler-{name}-{}-{count}",
            std::process::id()
        )));
    }
    let scratch = Scratch::new(&name);
    let taken: Vec<&PathBuf> = planted
        .0
        .iter()
        .filter(|entry| entry.as_path() == scratch.path())
        .collect();
    let unmarked: Vec<&PathBuf> = planted
        .0
        .iter()
        .filter(|entry| !entry.join(MARKER).is_file())
        .collect();
    assert_eq!(
        (taken, unmarked),
        (Vec::new(), Vec::new()),
        "left: the planted directories that are the fixture's own, and those whose marker is gone"
    );
}

/// Two fixtures of one name that live at once are two directories: a file in the first stands through the
/// creation and the drop of the second. A fixture whose path two calls of one name share in one process fails
/// the case, whether it clears the path ahead of the creation, stops at the taken name, or removes the shared
/// directory at the second's drop.
#[test]
fn two_live_fixtures_of_one_name_are_two_directories() {
    let first = Scratch::new("twice");
    let file = first.path().join(MARKER);
    fs::write(&file, b"").unwrap();
    let second = Scratch::new("twice");
    let apart = second.path() != first.path();
    let through_creation = file.is_file();
    drop(second);
    assert_eq!(
        (apart, through_creation, file.is_file()),
        (true, true, true),
        "left: whether the two paths differ, and whether the first's file stands behind the second's creation \
         and behind its drop"
    );
}

/// A drop leaves a directory that took the fixture's path, and leaves the acquired directory where it was
/// moved. The case writes a marker into the acquired directory, moves it aside, makes another directory with
/// a marker at its path and drops the fixture: both markers stand. A drop that removes the tree at the path,
/// whichever directory stands there, removes the replacement's marker. The acquired directory stays alive
/// aside until the fixture has dropped, so the replacement cannot take its inode number.
#[test]
fn a_drop_leaves_a_directory_that_replaced_the_acquired_one() {
    let aside = Scratch::new("replaced-aside");
    let scratch = Scratch::new("replaced");
    let path = scratch.path().to_owned();
    fs::write(path.join(MARKER), b"").unwrap();
    let moved = aside.path().join("acquired");
    fs::rename(&path, &moved).unwrap();
    let mut replacement = Planted(Vec::new());
    replacement.plant(path.clone());
    let marker = path.join(MARKER);
    drop(scratch);
    assert_eq!(
        (marker.is_file(), moved.join(MARKER).is_file()),
        (true, true),
        "left: whether the marker stands in the directory at {}, which the fixture never acquired, and \
         whether the one in the acquired directory moved aside does",
        path.display()
    );
}

/// A drop leaves a link that took the fixture's path, also where the link names the acquired directory. The
/// case moves the acquired directory aside, puts a link to it at its path and drops the fixture: the link
/// stands as a link, and the directory it names stands. A drop that reads the path through the link finds the
/// acquired directory's two numbers and removes the link.
#[test]
fn a_drop_leaves_a_link_at_its_path_to_the_acquired_directory() {
    let aside = Scratch::new("linked-aside");
    let scratch = Scratch::new("linked");
    let path = scratch.path().to_owned();
    let moved = fs::canonicalize(aside.path()).unwrap().join("acquired");
    fs::rename(&path, &moved).unwrap();
    symlink(&moved, &path).unwrap();
    drop(scratch);
    let linked = fs::symlink_metadata(&path).is_ok_and(|found| found.is_symlink());
    let _ = fs::remove_file(&path);
    assert_eq!(
        (linked, moved.is_dir()),
        (true, true),
        "left: whether the link stands at {} as a link, and whether the directory it names stands",
        path.display()
    );
}

/// A drop removes the acquired directory with the files, directories and links below it, and removes a link as
/// a link: the directory outside the fixture that the link names keeps its marker. A drop that removes nothing
/// leaves the fixture's directory, and a removal that follows the link removes the outside marker. The link
/// names the outside directory by its absolute path, and the case reads the marker through the link ahead of
/// the drop.
#[test]
fn a_drop_removes_the_acquired_tree_and_follows_no_link_out_of_it() {
    let outside = Scratch::new("dropped-outside");
    let marker = outside.path().join(MARKER);
    fs::write(&marker, b"").unwrap();
    let scratch = Scratch::new("dropped");
    let path = scratch.path().to_owned();
    fs::create_dir_all(path.join("nested/below")).unwrap();
    fs::write(path.join("nested/below/file"), b"").unwrap();
    let link = path.join("nested/link");
    symlink(fs::canonicalize(outside.path()).unwrap(), &link).unwrap();
    assert!(link.join(MARKER).is_file(), "the link reaches the marker");
    drop(scratch);
    assert_eq!(
        (
            fs::symlink_metadata(&path)
                .map(drop)
                .map_err(|error| error.kind()),
            marker.is_file()
        ),
        (Err(ErrorKind::NotFound), true),
        "left: what a read of {} gives behind the drop, and whether the marker outside it stands",
        path.display()
    );
}
