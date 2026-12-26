use std::io;

use super::super::hosted::{Record, Unread, file_fault};
use super::*;
use crate::bind::{MappingsError, Misplaced, STAND_IN_READ};

fn unverified(name: &str) -> (io::Error, String) {
    let reached =
        "the reopen through /proc/thread-self/fd reached another file than the pinned entry";
    let cause = Misplaced::Unread(name.into(), io::Error::other(reached));
    let said =
        format!("the mount of the file {name} or of its directory could not be read: {reached}");
    (io::Error::new(io::ErrorKind::InvalidData, cause), said)
}

fn why(unread: Unread) -> Option<String> {
    match unread {
        Unread::Absent => None,
        Unread::Unmade(why) => Some(why),
    }
}

#[test]
fn a_reopen_that_cannot_be_verified_is_named_as_its_cause() {
    let (error, said) = unverified("end");
    let record = why(Record::unread("end", &error, None));
    assert_eq!(
        record,
        Some(format!("the end record could not be read: {said}"))
    );
    let plain = io::Error::from(io::ErrorKind::InvalidData);
    let record = why(Record::unread("end", &plain, None));
    assert_eq!(record.as_deref(), Some("the end record is no regular file"));

    let (error, said) = unverified("mappings");
    let file = file_fault(&MappingsError::Io(error));
    assert_eq!(file, format!("the file cannot be read: {said}"));
    let file = file_fault(&MappingsError::Io(plain));
    assert_eq!(
        file,
        "the file is no regular file, is longer than a mappings file may be, was read short of its first length, or holds bytes that are no UTF-8"
    );
}

#[test]
fn a_read_that_fails_behind_the_open_is_no_absent_record() {
    let state = scratch("unread");
    let (directory, rule) = (held(&state), trusted());
    let absent = check(Ok((&directory, rule)), &mut || free(10));
    std::fs::write(state.join("end"), "format=1\n").unwrap();
    let mut failed = Vec::new();
    for (operation, passed) in [("fstat", 0), ("fstat", 1), ("read", 0)] {
        let mut asks = 0;
        STAND_IN_READ.set(Some(Box::new(move |asked, opened| {
            let ours = asked == operation && opened.to_string() == "end";
            asks += usize::from(ours);
            (ours && asks > passed).then_some(libc::ENOENT)
        })));
        let read = check(Ok((&directory, rule)), &mut || free(10));
        STAND_IN_READ.set(None);
        failed.push(read.1);
    }
    let _ = std::fs::remove_dir_all(&state);
    let result = "RESULT {\"ok\": false, \"open\": null, \"reason_code\": \"check:record\", \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}\n";
    let none = "check:record: no end record and no ready record stand";
    assert_eq!(absent, (result.to_owned(), Some(none.to_owned())));
    let behind = |operation: &str| {
        Some(format!(
            "check:record: the end record could not be read: {operation} of end behind its open: No such file or directory (os error 2)"
        ))
    };
    assert_eq!(failed, [behind("fstat"), behind("fstat"), behind("read")]);
}
