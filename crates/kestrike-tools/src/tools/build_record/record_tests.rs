//! The order of the record's write: what stands in the record's directory at each of its two
//! syncs, and what a failed sync of the directory leaves there. And the read of a whole record of
//! the seven programs, the fixture that the writer's case and the inspector's cases read.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use super::{owner_line, write};
use crate::host_stop::{Disk, Files};
use crate::paths::tests::{Scratch, names_in};

/// The entries of a directory, in the order of the names, each with the text it holds.
type Standing = Vec<(String, String)>;

/// What stands in `directory`.
fn standing(directory: &Path) -> Standing {
    let held = |name: String| {
        let text = fs::read_to_string(directory.join(&name)).expect("an entry reads as text");
        (name, text)
    };
    names_in(directory).into_iter().map(held).collect()
}

/// The system's file steps, with a note ahead of each sync of which sync it is and of what
/// stands in `directory` then. Where `failing` is set, the directory's sync is noted, syncs
/// nothing and returns `EIO`.
struct Noting {
    directory: PathBuf,
    failing: bool,
    noted: RefCell<Vec<(&'static str, Standing)>>,
}

impl Noting {
    fn note(&self, sync: &'static str) {
        let standing = standing(&self.directory);
        self.noted.borrow_mut().push((sync, standing));
    }
}

impl Files for Noting {
    fn fsync(&self, file: &File) -> io::Result<()> {
        self.note("the file's sync");
        Disk.fsync(file)
    }

    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        self.note("the directory's sync");
        match self.failing {
            true => Err(io::Error::from_raw_os_error(libc::EIO)),
            false => Disk.fsync_directory(directory),
        }
    }
}

/// `write` syncs the text under its first name ahead of the link, and the directory behind the
/// removal of that name. At the file's sync the directory holds `build-record.writing` alone,
/// with the whole text; at the directory's sync it holds `build-record` alone, with the whole
/// text; and a call whose sync of the directory fails returns that error and leaves the whole
/// record alone at its name. The expected notes are the order that the doc comment of `write`
/// states, and the digest is what `sha256sum` prints for the text. A writer without the file's
/// sync or without the directory's notes one sync, one that syncs the file behind the link
/// notes both names at that sync, and one that syncs it ahead of the write notes a first name
/// with no text.
#[test]
fn write_syncs_the_first_name_ahead_of_the_link_and_the_directory_behind_the_removal() {
    const TEXT: &str = "a record of one line\n";
    const DIGEST: &str = "03025f8d0cc61a31d08a767d5fb4a765aa999d4e57ce5253fa46975f71f39072";
    let alone = |name: &str| vec![(name.to_owned(), TEXT.to_owned())];
    for failing in [false, true] {
        let scratch = Scratch::new("build-record-syncs");
        let files = Noting {
            directory: scratch.0.clone(),
            failing,
            noted: RefCell::default(),
        };
        let written = write(&files, &scratch.0.join("build-record"), TEXT);
        let noted = [
            ("the file's sync", alone("build-record.writing")),
            ("the directory's sync", alone("build-record")),
        ];
        assert_eq!(files.noted.into_inner(), noted, "failing: {failing}");
        let returned = match failing {
            false => Ok(DIGEST.to_owned()),
            true => Err(Some(libc::EIO)),
        };
        assert_eq!(written.map_err(|error| error.raw_os_error()), returned);
        assert_eq!(standing(&scratch.0), alone("build-record"));
    }
}

#[test]
fn a_whole_record_of_the_seven_programs_gives_its_revision_and_its_owner() {
    let record = include_str!("../../../../kestrike/tests/support/build_record/record");
    let revision = "4203e75750356301cee51d23affda72c71fe6414";
    let owner = "3c11e1e66cd8a544d0bd38e4a7ff4735d11d7bfbca2b9ebb9f403b76198f49ca";
    assert_eq!(owner_line(record), Some((revision, owner)));
}
