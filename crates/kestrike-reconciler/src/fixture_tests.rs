//! The fixture's own cases: which directory a [`Scratch`] takes, and what its drop leaves in place.
//!
//! The cases stand at the library's root and not below `fixture`, whose file the `service` target includes by
//! path: a module of that file would compile into both targets.

use std::fs::{self, File};
use std::io::Read;
use std::path::PathBuf;

use crate::fixture::Scratch;

/// The file each case writes into a directory the fixture must leave.
const MARKER: &str = "marker";

/// The counts the collision case covers. One test process takes fewer fixtures than this.
const COUNTS: u32 = 256;

/// The directories the collision case made, each with its marker. The drop removes each marker and then its
/// directory by name, so it removes what the case made and no entry another party put beside the marker.
struct Planted(Vec<PathBuf>);

impl Drop for Planted {
    fn drop(&mut self) {
        for entry in &self.0 {
            let _ = fs::remove_file(entry.join(MARKER));
            let _ = fs::remove_dir(entry);
        }
    }
}

/// A fixture takes a path no entry held and leaves the entries it passes over. The case makes a directory with
/// a marker at every path that the fixture's name, the process id and a count below [`COUNTS`] form, then takes
/// a fixture of that name: the fixture's directory is none of them and every marker stands. A fixture that
/// formed its path from those three and cleared the path ahead of the creation takes one of the directories and
/// removes its marker.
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
        let entry = std::env::temp_dir().join(format!(
            "kestrike-reconciler-{name}-{}-{count}",
            std::process::id()
        ));
        fs::create_dir(&entry).unwrap();
        planted.0.push(entry.clone());
        fs::write(entry.join(MARKER), b"").unwrap();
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

/// A drop leaves a directory that took the fixture's path. The case moves the acquired directory aside, makes
/// another directory with a marker at its path and drops the fixture: the marker stands. A drop that removes
/// the tree at the path, whichever directory stands there, removes the marker.
#[test]
fn a_drop_leaves_a_directory_that_replaced_the_acquired_one() {
    let aside = Scratch::new("replaced-aside");
    let scratch = Scratch::new("replaced");
    let path = scratch.path().to_owned();
    fs::rename(&path, aside.path().join("acquired")).unwrap();
    fs::create_dir(&path).unwrap();
    let marker = path.join(MARKER);
    fs::write(&marker, b"").unwrap();
    drop(scratch);
    let stands = marker.is_file();
    let _ = fs::remove_file(&marker);
    let _ = fs::remove_dir(&path);
    assert!(
        stands,
        "the drop removed {}, in a directory the fixture never acquired",
        marker.display()
    );
}
