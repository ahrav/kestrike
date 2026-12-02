use std::fs;

use super::Opens;
use crate::paths::tests::Scratch;

/// `fs::read_dir` opens the directory it lists. Reusing `entry` for the control's file
/// distinguishes filtering by file type from filtering by name.
#[test]
fn an_open_of_a_directory_is_left_out_and_an_open_of_a_file_of_its_name_is_returned() {
    let scratch = Scratch::new("opens-directories");
    let watched = scratch.0.join("watched");
    let (file, entry, plain) = (
        watched.join("file"),
        watched.join("entry"),
        scratch.0.join("plain"),
    );
    fs::create_dir_all(&entry).expect("the directories are made");
    fs::write(&file, b"read").expect("the file is written");
    fs::write(&plain, b"read").expect("the control's file is written");
    let mut opens = Opens::of(&watched);
    fs::read(&file).expect("the file reads");
    drop(fs::read_dir(&watched).expect("the watched directory lists"));
    drop(fs::read_dir(&entry).expect("the directory inside it lists"));
    fs::read(&file).expect("the file reads again");
    assert_eq!(opens.opened(), ["file", "file"]);
    fs::remove_dir(&entry).expect("the directory inside is removed");
    fs::rename(&plain, &entry).expect("the control's file takes the directory's name");
    fs::read(&entry).expect("the control's file reads");
    assert_eq!(opens.opened(), ["entry"]);
}
