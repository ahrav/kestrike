use std::fs;

use super::{Opens, opened_in};
use crate::paths::tests::Scratch;

/// `fs::read_dir` opens the directory it lists. Reusing `entry` for the control's file
/// distinguishes filtering by file type from filtering by name: the directory's open is still
/// queued when a file takes its name. The control opens that file and reads no byte of it, so the
/// queue holds its `IN_OPEN` and no `IN_ACCESS`.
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
    fs::remove_dir(&entry).expect("the directory inside is removed");
    fs::rename(&plain, &entry).expect("the control's file takes the directory's name");
    assert_eq!(opens.opened(), ["file", "file"]);
    let control = fs::File::open(&entry).expect("the control's file opens");
    assert_eq!(opens.opened(), ["entry"]);
    drop(control);
}

/// An overflow event carries the watch descriptor -1 and no name.
#[test]
fn a_read_that_holds_an_overflow_event_fails_the_case() {
    let event = |watch: i32, mask: u32, name: &[u8]| {
        let length = u32::try_from(name.len()).expect("a short name");
        let mut bytes = watch.to_ne_bytes().to_vec();
        for word in [mask, 0, length] {
            bytes.extend(word.to_ne_bytes());
        }
        bytes.extend(name);
        bytes
    };
    let mut records = event(1, libc::IN_OPEN, b"file\0\0\0\0");
    assert_eq!(opened_in(&records), ["file"]);
    records.extend(event(-1, libc::IN_Q_OVERFLOW, b""));
    let refused = std::panic::catch_unwind(|| opened_in(&records));
    let message = refused.expect_err("an overflowed queue is refused");
    assert_eq!(
        message.downcast_ref::<&str>().copied(),
        Some("the watch's queue overflowed and dropped events")
    );
}
