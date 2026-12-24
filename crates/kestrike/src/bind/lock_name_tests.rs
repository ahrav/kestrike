use std::fs::{self, File};
use std::io;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use super::fixture::temp_base;
use super::lock::path_still_names;

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(&temp_base(), &format!("lock-name-{name}"), 0o700)
}

#[test]
fn a_path_names_its_file_until_the_entry_is_removed_moved_aside_replaced_or_a_link() {
    let dir = scratch("helper");
    let (path, aside) = (dir.join("lock"), dir.join("aside"));
    let answers = |change: &dyn Fn()| {
        fs::write(&path, "").unwrap();
        let held = File::open(&path).unwrap();
        let ahead = path_still_names(&held, &path).unwrap();
        change();
        let behind = path_still_names(&held, &path).unwrap();
        for left in [&path, &aside] {
            let _ = fs::remove_file(left);
        }
        (ahead, behind)
    };
    let seen = [
        answers(&|| {}),
        answers(&|| fs::remove_file(&path).unwrap()),
        answers(&|| fs::rename(&path, &aside).unwrap()),
        answers(&|| {
            fs::write(&aside, "").unwrap();
            fs::rename(&aside, &path).unwrap();
        }),
        answers(&|| {
            fs::rename(&path, &aside).unwrap();
            symlink(&aside, &path).unwrap();
        }),
        answers(&|| {
            fs::rename(&path, &aside).unwrap();
            fs::rename(&aside, &path).unwrap();
        }),
    ];
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        seen,
        [
            (true, true),
            (true, false),
            (true, false),
            (true, false),
            (true, false),
            (true, true)
        ],
        "(ahead, behind) of: no change, a removal, a move aside, a replacement, a link to the moved file, a \
         move aside and back"
    );
}

#[test]
fn a_lookup_error_other_than_an_absent_entry_is_the_error_of_the_answer() {
    let dir = scratch("helper-error");
    let file = dir.join("lock");
    fs::write(&file, "").unwrap();
    let held = File::open(&file).unwrap();
    let below = path_still_names(&held, &file.join("below")).map_err(|error| error.kind());
    let absent = path_still_names(&held, &dir.join("absent")).map_err(|error| error.kind());
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (below, absent),
        (Err(io::ErrorKind::NotADirectory), Ok(false)),
        "(a path below a regular file, a path that names no entry)"
    );
}
