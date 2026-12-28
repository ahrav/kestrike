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
        Unread::Failed(why) | Unread::Unmade(why) => Some(why),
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

/// RECORDS: a start whose read of the end record fails for another cause than the entry's absence cannot tell whether that record names a held release. It is refused under its locks and ahead of its sweep and its removal, with the read's error, and the `end` record, the `ready` record and their staged files stand byte for byte. The read here fails once, behind the open of a whole end record whose release held, and the start behind it reads that record and is refused by its held stage. A symbolic link under the name `end` fails the read the same way and stands.
///
/// The case rejects a start that goes on to its removal behind a failed read, a refusal that stands behind the sweep, and a link under `end` that a start still removes.
#[test]
fn a_start_whose_read_of_the_end_record_fails_is_refused_and_removes_nothing() {
    let _live = Live::enter();
    let [(_, ready), (_, end)] = published_records();
    let held = String::from_utf8(end).unwrap();
    let held = held
        .replacen("\nheld=none\n", "\nheld=PortStop\n", 1)
        .replacen("\nok=true\n", "\nok=false\n", 1);
    assert!(
        held.contains("\nheld=PortStop\n") && held.ends_with("\nok=false\n"),
        "the premise, a whole end record whose release held: {held}"
    );
    let planted = |link: bool| {
        let client = Client::new("serve", false);
        mappings(false)
            .write(&client.bound.join("mappings"))
            .unwrap();
        let (ready_at, end_at) = (client.state.join("ready"), client.state.join("end"));
        // A `Client` plants an earlier start's records, which these replace, each at a mode a reader takes under any umask.
        for (record, bytes) in [(&ready_at, &ready[..]), (&end_at, held.as_bytes())] {
            std::fs::remove_file(record).unwrap();
            std::fs::write(record, bytes).unwrap();
            std::fs::set_permissions(record, Permissions::from_mode(0o600)).unwrap();
        }
        if link {
            std::fs::remove_file(&end_at).unwrap();
            std::os::unix::fs::symlink("ready", &end_at).unwrap();
        }
        // A whole staged end record and an empty staged ready record: an admitted start's sweep removes both.
        staged_record(&client.state.join("end.tmp"), held.as_bytes());
        staged_record(&client.state.join("ready.tmp"), b"");
        client
    };
    let start = |client: &Client| {
        super::super::hosted::admitted_on(
            &Host::system(),
            &client.start,
            Duration::ZERO,
            &mut Vec::new(),
        )
        .map(drop)
    };
    let tail = ": this start removes nothing, and a start begins here only once that record reads or is gone";

    let client = planted(false);
    let stood = kept_texts(&client.state);
    // The first read behind the open of the end record fails, and each later one is the file's own.
    let mut reads = 0;
    STAND_IN_READ.set(Some(Box::new(move |asked, opened| {
        let ours = asked == "read" && opened.to_string() == "end";
        reads += usize::from(ours);
        (ours && reads == 1).then_some(libc::EIO)
    })));
    let failed = start(&client);
    let behind = kept_texts(&client.state);
    let read = start(&client);
    STAND_IN_READ.set(None);
    let left = kept_texts(&client.state);
    let unread = std::io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(
        failed,
        Err(format!(
            "the state directory: the end record could not be read: {unread}{tail}"
        )),
        "the start whose read failed"
    );
    assert_eq!(
        behind, stood,
        "the failed read: the records and their staged files stand"
    );
    assert_eq!(
        read,
        Err(format!(
            "the state directory: its end record names run={RUN}, whose release held at PortStop: that stop is \
             unresolved, and a start begins here only once that record is gone"
        )),
        "the start behind it reads the record that stood"
    );
    assert_eq!(
        left, stood,
        "the read record: the records and their staged files stand"
    );

    let client = planted(true);
    let stood = kept_texts(&client.state);
    let linked = start(&client).expect_err("a start over a link under the name end is refused");
    let left = kept_texts(&client.state);
    let link = std::fs::read_link(client.state.join("end"));
    let head = "the state directory: the end record could not be read: ";
    assert!(
        linked.starts_with(head) && linked.ends_with(tail),
        "{linked}"
    );
    assert_eq!(
        left, stood,
        "the link: the ready record and the staged files stand"
    );
    assert_eq!(
        link.ok().as_deref(),
        Some(Path::new("ready")),
        "the link stands"
    );
}
