use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{
    Opens, artifact, counted_among, counts, opened_in, own_among, owners_in, present_among,
    printed, record, shell_word,
};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::restart::{Start, started_again};
use crate::text::Text;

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
    let mut opens = Opens::own(&watched);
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

#[test]
fn an_inotify_open_of_a_directory_is_left_out_and_an_open_of_a_file_of_its_name_is_returned() {
    let mut records = inotify_event(1, libc::IN_OPEN | libc::IN_ISDIR, b"");
    records.extend(inotify_event(
        1,
        libc::IN_OPEN | libc::IN_ISDIR,
        b"entry\0\0\0",
    ));
    records.extend(inotify_event(1, libc::IN_ACCESS, b"file\0\0\0\0"));
    assert_eq!(opened_in(&records), Vec::<String>::new());
    records.extend(inotify_event(1, libc::IN_OPEN, b"entry\0\0\0"));
    records.extend(inotify_event(2, libc::IN_OPEN, b""));
    assert_eq!(opened_in(&records), ["entry", ""]);
}

fn inotify_event(watch: i32, mask: u32, name: &[u8]) -> Vec<u8> {
    let length = u32::try_from(name.len()).expect("a short name");
    let mut bytes = watch.to_ne_bytes().to_vec();
    for word in [mask, 0, length] {
        bytes.extend(word.to_ne_bytes());
    }
    bytes.extend(name);
    bytes
}

/// An overflow event carries the watch descriptor -1 and no name.
#[test]
fn a_read_that_holds_an_overflow_event_fails_the_case() {
    let mut records = inotify_event(1, libc::IN_OPEN, b"file\0\0\0\0");
    assert_eq!(opened_in(&records), ["file"]);
    records.extend(inotify_event(-1, libc::IN_Q_OVERFLOW, b""));
    let refused = std::panic::catch_unwind(|| opened_in(&records));
    let message = refused.expect_err("an overflowed queue is refused");
    assert_eq!(
        message.downcast_ref::<&str>().copied(),
        Some("the watch's queue overflowed and dropped events")
    );
}

const ROLE: &str = "KESTRIKE_OPENS_ROLE";
const STARTED: &str = "KESTRIKE_OPENS_STARTED";
const ROLE_CASE: &str = "role_of_the_opens_cases";
const ROLE_LIMIT: std::time::Duration = std::time::Duration::from_secs(300);

/// `Bench` is a scratch directory that holds the watched directory `watched` with the file `file`
/// of four bytes in it. The role writes its record beside `watched`, outside the watch.
struct Bench {
    scratch: Scratch,
    watched: PathBuf,
    file: PathBuf,
}

impl Bench {
    fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let watched = scratch.0.join("watched");
        let file = watched.join("file");
        fs::create_dir(&watched).expect("the watched directory is made");
        fs::write(&file, b"read").expect("the file is written");
        Self {
            scratch,
            watched,
            file,
        }
    }

    fn read(&self) {
        assert_eq!(fs::read(&self.file).expect("the file reads"), b"read");
    }

    /// `read_by_a_second_process` starts the test executable in the role and returns once the
    /// role has ended and its record shows a read of the file's four bytes.
    fn read_by_a_second_process(&self) {
        let record = self.scratch.0.join("read");
        let mut command =
            Command::new(std::env::current_exe().expect("the test executable is named"));
        command
            .args([
                "--exact",
                &format!("measurement_frame::test_support::tests::{ROLE_CASE}"),
                "--test-threads=1",
            ])
            .env(ROLE, &self.scratch.0)
            .stdin(Stdio::null());
        let start = Start::of(&mut command, STARTED);
        let output = crate::restart::bounded(command, ROLE_LIMIT);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        start.expect_taken();
        assert_eq!(
            fs::read_to_string(&record).expect("the role wrote its record"),
            "read"
        );
        fs::remove_file(&record).expect("the record is removed");
    }
}

#[test]
fn role_of_the_opens_cases() {
    if started_again(STARTED).is_none() {
        return;
    }
    let bench = PathBuf::from(std::env::var_os(ROLE).expect("the role is given a directory"));
    let read = fs::read(bench.join("watched/file")).expect("the watched file is read");
    let mut record = fs::File::create_new(bench.join("read")).expect("the role's record is new");
    io::Write::write_all(&mut record, &read).expect("the role records its read");
}

/// `every` counts the opens of every process, so its list holds `least` entries where the test
/// process and the role alone open the file, and one more for each open by another program of the
/// host.
fn counted_by_every_process(every: &mut Opens, least: usize) {
    let names = every.opened();
    assert!(
        names.len() >= least && names.iter().all(|name| name == "file"),
        "{names:?} holds the {least} opens of the test process and the role"
    );
}

#[test]
fn own_returns_this_process_s_one_open_where_of_counts_a_second_process_s_open_too() {
    let bench = Bench::new("opens-second");
    let (mut every, mut own) = (Opens::of(&bench.watched), Opens::own(&bench.watched));
    bench.read();
    bench.read_by_a_second_process();
    assert_eq!(own.opened(), ["file"]);
    counted_by_every_process(&mut every, 2);
    assert_eq!(own.opened(), Vec::<String>::new());
    bench.read_by_a_second_process();
    assert_eq!(
        own.opened(),
        Vec::<String>::new(),
        "an open by the second process alone is no open of this process"
    );
    counted_by_every_process(&mut every, 1);
}

#[test]
fn own_returns_this_process_s_two_opens_of_a_file_that_a_second_process_opens_once() {
    for ahead in 0..=2 {
        let bench = Bench::new("opens-twice");
        let (mut every, mut own) = (Opens::of(&bench.watched), Opens::own(&bench.watched));
        for slot in 0..3 {
            if slot == ahead {
                bench.read_by_a_second_process();
            } else {
                bench.read();
            }
        }
        assert_eq!(own.opened(), ["file", "file"], "{ahead} opens ahead");
        counted_by_every_process(&mut every, 3);
    }
}

/// The second process opens the file while this process holds `held` open and unread, so the
/// directory's two `IN_OPEN` events are adjacent but for the events of the file's own watch.
#[test]
fn own_keeps_adjacent_opens_of_a_file_apart() {
    let bench = Bench::new("opens-adjacent");
    let (mut every, mut own) = (Opens::of(&bench.watched), Opens::own(&bench.watched));
    let open = || fs::File::open(&bench.file).expect("the file opens");
    drop((open(), open()));
    assert_eq!(own.opened(), ["file", "file"]);
    counted_by_every_process(&mut every, 1);
    bench.read();
    let held = open();
    bench.read_by_a_second_process();
    drop(held);
    assert_eq!(own.opened(), ["file", "file"]);
    counted_by_every_process(&mut every, 2);
}

#[test]
fn own_keeps_the_writing_open_of_a_file_made_behind_the_watch_apart_from_a_later_open() {
    let scratch = Scratch::new("opens-late");
    let watched = scratch.0.join("watched");
    fs::create_dir(&watched).expect("the watched directory is made");
    let bench = Bench {
        file: watched.join("file"),
        watched,
        scratch,
    };
    let mut own = Opens::own(&bench.watched);
    fs::write(&bench.file, b"read").expect("the file is written behind the watch");
    bench.read_by_a_second_process();
    bench.read();
    assert_eq!(own.opened(), ["file", "file"]);
}

#[test]
fn both_watches_return_the_two_files_this_process_opens() {
    let bench = Bench::new("opens-two");
    let other = bench.watched.join("other");
    fs::write(&other, b"read").expect("the second file is written");
    let (mut every, mut own) = (Opens::of(&bench.watched), Opens::own(&bench.watched));
    bench.read();
    fs::read(&other).expect("the second file reads");
    let names = own.opened();
    assert_eq!(names, ["file", "other"]);
    let mut found = every.opened().into_iter();
    assert!(
        names.iter().all(|name| found.any(|entry| entry == *name)),
        "the watch of every process holds this process's two opens in their order"
    );
}

/// A second process alone opens the file: `present` returns no name, and the watch of every
/// process beside it holds that open. Two opens by this process around a further open by the
/// second process are one name.
#[test]
fn present_names_the_file_this_process_opened_and_none_that_a_second_process_alone_opened() {
    let bench = Bench::new("opens-present");
    let (mut every, mut own) = (Opens::of(&bench.watched), Opens::own(&bench.watched));
    bench.read_by_a_second_process();
    assert_eq!(own.present(), Vec::<String>::new());
    counted_by_every_process(&mut every, 1);
    bench.read();
    bench.read_by_a_second_process();
    bench.read();
    assert_eq!(own.present(), ["file"]);
    counted_by_every_process(&mut every, 3);
    assert_eq!(own.present(), Vec::<String>::new());
    bench.read();
    assert_eq!(
        own.opened(),
        ["file"],
        "a read of the names leaves no entry for a later read of the opens"
    );
}

/// This process opens `file` and `other` twice in turn and a second process then opens `file`,
/// the history on which the two lists fit two orders of this process's opens. `present` returns
/// both names.
#[test]
fn present_names_both_files_this_process_opened_in_turn_around_a_second_process_s_open() {
    let bench = Bench::new("opens-undecided");
    let other = bench.watched.join("other");
    fs::write(&other, b"read").expect("the second file is written");
    let mut own = Opens::own(&bench.watched);
    for _ in 0..2 {
        bench.read();
        fs::read(&other).expect("the second file reads");
    }
    bench.read_by_a_second_process();
    assert_eq!(own.present(), ["file", "other"]);
}

#[test]
fn present_fails_the_case_on_the_watch_of_every_process() {
    let bench = Bench::new("opens-unnamed");
    let refused = std::panic::catch_unwind(|| Opens::of(&bench.watched).present())
        .expect_err("the watch of every process tells no opener");
    assert_eq!(
        message(refused),
        "Opens::of names no opener, so present needs a watch that Opens::own made"
    );
}

fn message(panic: Box<dyn std::any::Any + Send>) -> String {
    match panic.downcast::<String>() {
        Ok(message) => *message,
        Err(panic) => (*panic
            .downcast::<&str>()
            .expect("a panic carries its message"))
        .to_owned(),
    }
}

/// The `every` watch confirms that the second process's open reached the watched directory, so
/// the empty `own.counted()` result tests opener filtering.
#[test]
fn counted_counts_this_process_s_opens_of_a_file_and_none_of_a_second_process_s() {
    let bench = Bench::new("opens-counted");
    let (mut every, mut own) = (Opens::of(&bench.watched), Opens::own(&bench.watched));
    bench.read_by_a_second_process();
    assert_eq!(own.counted(), counts(&[]));
    counted_by_every_process(&mut every, 1);
    bench.read();
    bench.read_by_a_second_process();
    bench.read();
    assert_eq!(own.counted(), counts(&[("file", 2)]));
    counted_by_every_process(&mut every, 3);
    assert_eq!(own.counted(), counts(&[]));
    bench.read();
    assert_eq!(
        own.opened(),
        ["file"],
        "a read of the counts leaves no entry for a later read of the opens"
    );
}

/// After the second process opens `file`, the two lists fit two orders of this process's opens.
/// The `own_among` table tests that these lists trigger a panic.
#[test]
fn counted_counts_both_files_this_process_opened_in_turn_around_a_second_process_s_open() {
    let bench = Bench::new("opens-counted-turns");
    let other = bench.watched.join("other");
    fs::write(&other, b"read").expect("the second file is written");
    let mut own = Opens::own(&bench.watched);
    for _ in 0..2 {
        bench.read();
        fs::read(&other).expect("the second file reads");
    }
    bench.read_by_a_second_process();
    assert_eq!(own.counted(), counts(&[("file", 2), ("other", 2)]));
}

#[test]
fn counted_fails_the_case_on_the_watch_of_every_process() {
    let bench = Bench::new("opens-uncounted");
    let refused = std::panic::catch_unwind(|| Opens::of(&bench.watched).counted())
        .expect_err("the watch of every process tells no opener");
    assert_eq!(
        message(refused),
        "Opens::of names no opener, so counted needs a watch that Opens::own made"
    );
}

/// A mark with `FAN_MARK_ONLYDIR` on a regular file fails with `ENOTDIR`; the inotify watch of the
/// same file stands.
#[test]
fn own_fails_the_case_with_the_call_and_its_error_where_the_mark_is_refused() {
    let bench = Bench::new("opens-refused");
    let refused = std::panic::catch_unwind(|| Opens::own(&bench.file).opened())
        .expect_err("a mark on a regular file is refused");
    assert_eq!(
        message(refused),
        format!(
            "fanotify_mark: {} ({})",
            io::Error::from_raw_os_error(libc::ENOTDIR),
            super::NEEDS
        )
    );
    let mut every = Opens::of(&bench.file);
    bench.read();
    assert_eq!(every.opened().first().map(String::as_str), Some(""));
}

/// `group_event` returns one event as a group with `FAN_REPORT_DFID_NAME` writes it: the metadata
/// of 24 bytes and, for `Some(name)`, one record of the directory's handle of eight bytes and the
/// name, padded with NUL bytes to a multiple of four.
fn group_event(mask: u64, pid: libc::pid_t, name: Option<&[u8]>) -> Vec<u8> {
    let mut record = Vec::new();
    if let Some(name) = name {
        let padded = (name.len() / 4 + 1) * 4;
        let size = u16::try_from(28 + padded).expect("a short name");
        record.extend([libc::FAN_EVENT_INFO_TYPE_DFID_NAME, 0]);
        record.extend(size.to_ne_bytes());
        record.extend([0; 8]);
        record.extend(8_u32.to_ne_bytes());
        record.extend(1_i32.to_ne_bytes());
        record.extend([7; 8]);
        record.extend(name);
        record.resize(usize::from(size), 0);
    }
    let length = u32::try_from(24 + record.len()).expect("a short event");
    let mut event = length.to_ne_bytes().to_vec();
    event.extend([libc::FANOTIFY_METADATA_VERSION, 0]);
    event.extend(24_u16.to_ne_bytes());
    event.extend(mask.to_ne_bytes());
    event.extend(libc::FAN_NOFD.to_ne_bytes());
    event.extend(pid.to_ne_bytes());
    event.extend(record);
    event
}

#[test]
fn an_open_s_event_is_this_process_s_by_its_process_id_and_an_overflow_fails_the_case() {
    let mut records = group_event(libc::FAN_OPEN, 41, Some(b"file"));
    records.extend(group_event(libc::FAN_OPEN, 0, Some(b"other")));
    records.extend(group_event(
        libc::FAN_OPEN | libc::FAN_ONDIR,
        41,
        Some(b"."),
    ));
    records.extend(group_event(libc::FAN_ACCESS, 41, Some(b"read")));
    let named = |file: bool, other: bool| [("file".to_owned(), file), ("other".to_owned(), other)];
    assert_eq!(owners_in(&records, 41), named(true, false));
    assert_eq!(owners_in(&records, 0), named(false, true));
    assert_eq!(owners_in(&records, 42), named(false, false));
    let unnamed = group_event(libc::FAN_OPEN, 41, None);
    let refused = std::panic::catch_unwind(|| owners_in(&unnamed, 41));
    assert_eq!(
        message(refused.expect_err("an open without a name is refused")),
        "an open's event names its file"
    );
    let mut empty = group_event(libc::FAN_ACCESS, 41, None);
    empty[..4].fill(0);
    empty[6..8].fill(0);
    let refused = std::panic::catch_unwind(|| owners_in(&empty, 41));
    assert_eq!(
        message(refused.expect_err("an event of no length is refused")),
        "an event of the group is at least as long as its metadata"
    );
    records.extend(group_event(libc::FAN_Q_OVERFLOW, 0, None));
    let refused = std::panic::catch_unwind(|| owners_in(&records, 41));
    assert_eq!(
        message(refused.expect_err("an overflowed queue is refused")),
        "the group's queue overflowed and dropped events"
    );
}

/// Each row holds the inotify names, the group's events and the names kept.
#[test]
fn own_among_keeps_this_process_s_entries_at_their_places() {
    type Row<'a> = (&'a [&'a str], &'a [(&'a str, bool)], &'a [&'a str]);
    let rows: &[Row<'_>] = &[
        (&["a", "a"], &[], &[]),
        (&["a", "a"], &[("a", true)], &["a", "a"]),
        (&["a"], &[("a", false)], &[]),
        (&["b"], &[("a", true)], &[]),
        (&["a", "b"], &[("a", false), ("b", true)], &["b"]),
        (&["a", "a"], &[("a", true), ("a", false)], &["a"]),
        (&["a", "a", "a"], &[("a", true), ("a", false)], &["a", "a"]),
        (&["a"], &[("a", true), ("a", false)], &["a"]),
        (
            &["a", "a"],
            &[("a", false), ("a", false), ("a", true)],
            &["a"],
        ),
        (
            &["a", "b", "a"],
            &[("a", false), ("b", true), ("a", true)],
            &["b", "a"],
        ),
        (
            &["a", "b", "a"],
            &[("a", true), ("b", true), ("a", false)],
            &["a", "b"],
        ),
        (
            &["a", "b", "a", "a"],
            &[("a", false), ("b", true), ("a", true), ("a", false)],
            &["b", "a"],
        ),
        (
            &["a", "a", "b", "a"],
            &[("a", false), ("a", true), ("b", true)],
            &["a", "b", "a"],
        ),
        (
            &["a", "a", "b", "b"],
            &[("a", true), ("b", true)],
            &["a", "a", "b", "b"],
        ),
        (
            &["a", "a", "b", "a", "b"],
            &[("a", true), ("a", false), ("b", true)],
            &["a", "b", "a", "b"],
        ),
        (
            &["a", "a", "b", "b", "a"],
            &[("a", true), ("b", true), ("a", false)],
            &["a", "a", "b", "b"],
        ),
        (
            &["a", "a", "b", "a"],
            &[("a", true), ("a", false), ("b", true), ("a", false)],
            &["a", "b"],
        ),
        (&["a"], &[("a", true), ("a", false), ("a", false)], &["a"]),
        (
            &["a", "a", "z"],
            &[("a", true), ("z", false), ("a", false)],
            &["a", "a"],
        ),
        (
            &["b", "a", "a", "b", "a"],
            &[("b", true), ("a", false), ("a", true), ("a", false)],
            &["b", "a", "b"],
        ),
        (
            &["a", "b", "a", "z", "b", "a"],
            &[("a", true), ("b", true), ("z", false), ("a", false)],
            &["a", "b", "a", "b"],
        ),
        (
            &["a", "a", "b", "a", "b", "c", "a"],
            &[
                ("a", true),
                ("a", false),
                ("b", false),
                ("b", true),
                ("c", true),
                ("a", false),
            ],
            &["a", "a", "b", "c"],
        ),
        (
            &["b", "a", "a", "b", "a"],
            &[("b", true), ("a", true), ("a", false), ("b", false)],
            &["b", "a", "a"],
        ),
        (
            &["a", "a", "b", "a", "b"],
            &[("a", true), ("a", false), ("b", true), ("b", false)],
            &["a", "b", "a"],
        ),
        (
            &["a", "b", "a"],
            &[("a", true), ("a", false), ("b", true), ("b", false)],
            &["a", "b", "a"],
        ),
        (
            &["a", "a", "b", "b", "a"],
            &[
                ("a", false),
                ("a", true),
                ("b", false),
                ("b", true),
                ("a", false),
            ],
            &["a", "b"],
        ),
        (
            &["a", "a", "a"],
            &[("a", false), ("a", true), ("a", true)],
            &["a", "a"],
        ),
    ];
    for (names, events, kept) in rows {
        let (owned, events) = lists(names, events);
        assert_eq!(own_among(owned, &events), *kept, "{names:?} {events:?}");
    }
    type Undecided<'a> = (&'a [&'a str], &'a [(&'a str, bool)]);
    let undecided: &[Undecided<'_>] = &[
        (
            &["a", "b", "a", "b", "a"],
            &[("a", true), ("b", true), ("a", false)],
        ),
        (
            &["a", "b", "a", "b", "a", "c", "a"],
            &[
                ("a", true),
                ("b", true),
                ("a", false),
                ("c", true),
                ("a", false),
            ],
        ),
    ];
    for (names, events) in undecided {
        let (names, events) = lists(names, events);
        let refused = std::panic::catch_unwind(|| own_among(names, &events));
        assert_eq!(
            message(refused.expect_err("an order that two histories share is refused")),
            "another process opened a between this process's opens of it and of another file, so \
             the order of this process's opens is undecided"
        );
    }
}

fn lists(names: &[&str], events: &[(&str, bool)]) -> (Vec<String>, Vec<(String, bool)>) {
    let names = names.iter().map(|name| (*name).to_owned()).collect();
    let events = events
        .iter()
        .map(|(name, own)| ((*name).to_owned(), *own))
        .collect();
    (names, events)
}

/// Each row holds its history, the inotify names, the group's events and the names kept. Another
/// process opens `n` once while this process opens `b`, and the two queues hold the two opens in
/// opposite orders. The other process's entry of `n` then lies outside the fixed places around
/// the `false` event, so `own_among` keeps both entries of `n`: one more than this process
/// opened.
#[test]
fn own_among_keeps_another_process_s_entry_that_lies_outside_the_fixed_places() {
    type Row<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, bool)], &'a [&'a str]);
    let rows: &[Row<'_>] = &[
        (
            "ahead of this process's first open of n: the inotify queue holds the other \
             process's open ahead of the open of b, the group behind it",
            &["a", "n", "b", "c", "n"],
            &[
                ("a", true),
                ("b", true),
                ("n", false),
                ("c", true),
                ("n", true),
            ],
            &["a", "n", "b", "c", "n"],
        ),
        (
            "ahead of this process's first open of n: the group holds the other process's open \
             ahead of the open of b, the inotify queue behind it",
            &["a", "b", "n", "c", "n"],
            &[
                ("a", true),
                ("n", false),
                ("b", true),
                ("c", true),
                ("n", true),
            ],
            &["a", "b", "n", "c", "n"],
        ),
        (
            "behind this process's first open of n: the inotify queue holds the other \
             process's open ahead of the open of b, the group behind it",
            &["n", "a", "n", "b", "c"],
            &[
                ("n", true),
                ("a", true),
                ("b", true),
                ("n", false),
                ("c", true),
            ],
            &["n", "a", "n", "b", "c"],
        ),
        (
            "behind this process's first open of n: the group holds the other process's open \
             ahead of the open of b, the inotify queue behind it",
            &["n", "a", "b", "n", "c"],
            &[
                ("n", true),
                ("a", true),
                ("n", false),
                ("b", true),
                ("c", true),
            ],
            &["n", "a", "b", "n", "c"],
        ),
    ];
    for (history, names, events, kept) in rows {
        let (names, events) = lists(names, events);
        assert_eq!(own_among(names, &events), *kept, "{history}");
    }
}

/// Each row holds the inotify names, the group's events, what `own_among` makes of the two (the
/// names kept, or `None` where it panics over the order) and what `present_among` returns for the
/// events. On the first two rows and on the fourth and fifth `own_among` panics, and on the third
/// it keeps an entry of another process.
#[test]
fn present_among_names_this_process_s_files_where_own_among_fails_over_the_order() {
    type Row<'a> = (
        &'a [&'a str],
        &'a [(&'a str, bool)],
        Option<&'a [&'a str]>,
        &'a [&'a str],
    );
    let rows: &[Row<'_>] = &[
        (
            &["c", "b", "a", "a", "b", "a", "c", "b"],
            &[
                ("c", true),
                ("b", true),
                ("a", true),
                ("a", false),
                ("b", false),
                ("c", false),
            ],
            None,
            &["a", "b", "c"],
        ),
        (
            &["a", "b", "a", "b", "a", "b"],
            &[("a", true), ("b", true), ("b", false), ("a", false)],
            None,
            &["a", "b"],
        ),
        (
            &["a", "a", "z"],
            &[("a", true), ("z", false), ("a", false)],
            Some(&["a", "a"]),
            &["a"],
        ),
        (
            &["a", "b", "a", "b", "a"],
            &[("a", true), ("b", true), ("a", false)],
            None,
            &["a", "b"],
        ),
        (
            &["a", "b", "a", "b", "a", "c", "a"],
            &[
                ("a", true),
                ("b", true),
                ("a", false),
                ("c", true),
                ("a", false),
            ],
            None,
            &["a", "b", "c"],
        ),
        (&["a"], &[("a", false)], Some(&[]), &[]),
        (&["b"], &[("a", true)], Some(&[]), &["a"]),
        (
            &["b", "a", "a"],
            &[("b", true), ("a", false), ("a", true), ("b", true)],
            Some(&["b", "a"]),
            &["a", "b"],
        ),
        (&[], &[], Some(&[]), &[]),
    ];
    for (names, events, kept, present) in rows {
        let (names, events) = lists(names, events);
        assert_eq!(present_among(&events), *present, "{names:?} {events:?}");
        let ordered = std::panic::catch_unwind(|| own_among(names.clone(), &events));
        match (ordered, kept) {
            (Ok(ordered), Some(kept)) => assert_eq!(ordered, *kept, "{names:?} {events:?}"),
            (Err(refused), None) => assert!(
                message(refused).ends_with("so the order of this process's opens is undecided"),
                "{names:?} {events:?}"
            ),
            (ordered, kept) => panic!("{names:?} {events:?}: {ordered:?}, not {kept:?}"),
        }
    }
}

/// Each row gives the history, inotify names, group events, expected `own_among` outcome and
/// this process's open count for each name. `None` denotes a panic because the lists leave the
/// open order undecided. In every row each open has its own entry and each open by another
/// process its own `false` event, so the entries number this process's opens and the `false`
/// events together.
#[test]
fn counted_among_counts_this_process_s_opens_in_every_order_of_the_two_lists() {
    type Row<'a> = (
        &'a str,
        &'a [&'a str],
        &'a [(&'a str, bool)],
        Option<&'a [&'a str]>,
        &'a [(&'a str, usize)],
    );
    const ONCE: [(&str, usize); 4] = [("a", 1), ("b", 1), ("c", 1), ("n", 1)];
    let rows: &[Row<'_>] = &[
        (
            "another process opens n ahead of this process's first open of it: the inotify \
             queue holds that open ahead of the open of b, the group behind it",
            &["a", "n", "b", "c", "n"],
            &[
                ("a", true),
                ("b", true),
                ("n", false),
                ("c", true),
                ("n", true),
            ],
            Some(&["a", "n", "b", "c", "n"]),
            &ONCE,
        ),
        (
            "another process opens n ahead of this process's first open of it: the group holds \
             that open ahead of the open of b, the inotify queue behind it",
            &["a", "b", "n", "c", "n"],
            &[
                ("a", true),
                ("n", false),
                ("b", true),
                ("c", true),
                ("n", true),
            ],
            Some(&["a", "b", "n", "c", "n"]),
            &ONCE,
        ),
        (
            "another process opens n behind this process's first open of it: the inotify \
             queue holds that open ahead of the open of b, the group behind it",
            &["n", "a", "n", "b", "c"],
            &[
                ("n", true),
                ("a", true),
                ("b", true),
                ("n", false),
                ("c", true),
            ],
            Some(&["n", "a", "n", "b", "c"]),
            &ONCE,
        ),
        (
            "another process opens n behind this process's first open of it: the group holds \
             that open ahead of the open of b, the inotify queue behind it",
            &["n", "a", "b", "n", "c"],
            &[
                ("n", true),
                ("a", true),
                ("n", false),
                ("b", true),
                ("c", true),
            ],
            Some(&["n", "a", "b", "n", "c"]),
            &ONCE,
        ),
        (
            "another process opens each of three names once behind this process's first opens",
            &["c", "b", "a", "a", "b", "a", "c", "b"],
            &[
                ("c", true),
                ("b", true),
                ("a", true),
                ("a", false),
                ("b", false),
                ("c", false),
            ],
            None,
            &[("a", 2), ("b", 2), ("c", 1)],
        ),
        (
            "another process opens b and then a while this process opens the two in turn",
            &["a", "b", "a", "b", "a", "b"],
            &[("a", true), ("b", true), ("b", false), ("a", false)],
            None,
            &[("a", 2), ("b", 2)],
        ),
        (
            "two opens by other processes stand in the two queues in opposite orders",
            &["a", "a", "z"],
            &[("a", true), ("z", false), ("a", false)],
            Some(&["a", "a"]),
            &[("a", 1)],
        ),
        (
            "this process alone opens a twice",
            &["a", "a"],
            &[("a", true)],
            Some(&["a", "a"]),
            &[("a", 2)],
        ),
        (
            "another process alone opens a",
            &["a"],
            &[("a", false)],
            Some(&[]),
            &[],
        ),
        (
            "another process opens z between this process's two opens of a",
            &["a", "z", "a"],
            &[("a", true), ("z", false)],
            Some(&["a", "a"]),
            &[("a", 2)],
        ),
        (
            "the group holds two events of this process for its two opens of a",
            &["a", "a", "a"],
            &[("a", false), ("a", true), ("a", true)],
            Some(&["a", "a"]),
            &[("a", 2)],
        ),
        (
            "two other processes each open a once beside this process's two opens of it",
            &["a", "a", "a", "a"],
            &[("a", true), ("a", false), ("a", false)],
            Some(&["a", "a"]),
            &[("a", 2)],
        ),
        ("no open", &[], &[], Some(&[]), &[]),
    ];
    for (history, names, events, kept, opened) in rows {
        let (mut names, mut events) = lists(names, events);
        let others = events.iter().filter(|(_, own)| !own).count();
        let own: usize = opened.iter().map(|(_, count)| count).sum();
        assert_eq!(names.len(), own + others, "{history}");
        assert_eq!(counted_among(&names, &events), counts(opened), "{history}");
        let ordered = std::panic::catch_unwind(|| own_among(names.clone(), &events));
        match (ordered, kept) {
            (Ok(ordered), Some(kept)) => assert_eq!(ordered, *kept, "{history}"),
            (Err(refused), None) => assert!(
                message(refused).ends_with("so the order of this process's opens is undecided"),
                "{history}"
            ),
            (ordered, kept) => panic!("{history}: {ordered:?}, not {kept:?}"),
        }
        names.reverse();
        events.reverse();
        assert_eq!(counted_among(&names, &events), counts(opened), "{history}");
    }
}

/// `counted_among` subtracts one entry per `false` event, so it attributes excess entries for
/// other processes' opens of `a` to this process. Each row gives this process's open count of
/// `a` ahead of the count returned.
#[test]
fn counted_among_is_above_this_process_s_opens_where_an_entry_of_another_process_has_no_event() {
    type Row<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, bool)], usize, usize);
    let rows: &[Row<'_>] = &[
        (
            "another process opens a twice between two reads of the group, which holds one \
             event for both opens",
            &["a", "a", "a"],
            &[("a", true), ("a", false)],
            1,
            2,
        ),
        (
            "another process opens a three times under one event",
            &["a", "a", "a", "a", "a"],
            &[("a", false), ("a", true)],
            2,
            4,
        ),
        (
            "a read of the watch holds the entry of another process's open of a, and another \
             read holds that open's event",
            &["a", "a"],
            &[("a", true)],
            1,
            2,
        ),
    ];
    for (history, names, events, opened, counted) in rows {
        let (names, events) = lists(names, events);
        assert_eq!(
            counted_among(&names, &events),
            counts(&[("a", *counted)]),
            "{history}"
        );
        assert!(counted > opened, "{history}");
    }
}

/// One unmatched `false` event makes the number of `a` entries minus the number of `false`
/// events one less than this process's open count. The `true` event establishes that this
/// process opened `a` at least once. Each row gives this process's open count of `a` ahead of
/// the count returned.
#[test]
fn counted_among_is_one_below_this_process_s_opens_or_one_where_an_event_has_no_entry() {
    type Row<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, bool)], usize, usize);
    let rows: &[Row<'_>] = &[
        (
            "a read of the watch holds the event of another process's open of a, and another \
             read holds that open's entry; this process opens a twice",
            &["a", "a"],
            &[("a", true), ("a", false)],
            2,
            1,
        ),
        (
            "the same split read, and this process opens a once",
            &["a"],
            &[("a", false), ("a", true)],
            1,
            1,
        ),
        (
            "the inotify queue holds one entry for an open by this process and an open by \
             another process; this process opens a three times",
            &["a", "a", "a"],
            &[("a", true), ("a", false)],
            3,
            2,
        ),
        (
            "the same merged entry, and this process opens a once",
            &["a"],
            &[("a", true), ("a", false)],
            1,
            1,
        ),
    ];
    for (history, names, events, opened, counted) in rows {
        let (names, events) = lists(names, events);
        let others = events.iter().filter(|(_, own)| !own).count();
        assert_eq!(names.len() + 1, opened + others, "{history}");
        assert_eq!(*counted, (opened - 1).max(1), "{history}");
        assert_eq!(
            counted_among(&names, &events),
            counts(&[("a", *counted)]),
            "{history}"
        );
    }
    let unentered = lists(&["b"], &[("a", true), ("a", false), ("a", false)]);
    assert_eq!(
        counted_among(&unentered.0, &unentered.1),
        counts(&[("a", 1)]),
        "a name with an event of this process and no entry counts one"
    );
}

/// The inotify queue holds a run of identical `IN_OPEN` events as one entry, so `names` holds
/// fewer entries of `a` than the opens of `a`. Each row gives this process's open count of `a`
/// ahead of the count returned.
#[test]
fn counted_among_counts_a_run_of_opens_that_the_queue_holds_as_one_entry_once() {
    type Row<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, bool)], usize, usize);
    let rows: &[Row<'_>] = &[
        (
            "this process opens a three times in a row",
            &["a"],
            &[("a", true)],
            3,
            1,
        ),
        (
            "this process opens a twice in a row and once more behind a read of it",
            &["a", "a"],
            &[("a", true)],
            3,
            2,
        ),
        (
            "another process opens a between this process's two opens of it, all in a row",
            &["a"],
            &[("a", true), ("a", false)],
            2,
            1,
        ),
    ];
    for (history, names, events, opened, counted) in rows {
        let (names, events) = lists(names, events);
        let others = events.iter().filter(|(_, own)| !own).count();
        assert!(names.len() < opened + others, "{history}");
        assert!(counted < opened, "{history}");
        assert_eq!(
            counted_among(&names, &events),
            counts(&[("a", *counted)]),
            "{history}"
        );
    }
}

#[test]
fn the_opens_role_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        ROLE_CASE,
        STARTED,
        &[ROLE],
        &|directory| {
            fs::create_dir(directory.join("watched")).expect("the watched directory is made");
            fs::write(directory.join("watched/file"), b"read").expect("the file is written");
        },
        "the watched file is read",
    );
    for (name, claims) in [
        (
            "own_returns_this_process_s_one_open_where_of_counts_a_second_process_s_open_too",
            2,
        ),
        (
            "own_returns_this_process_s_two_opens_of_a_file_that_a_second_process_opens_once",
            3,
        ),
        ("own_keeps_adjacent_opens_of_a_file_apart", 1),
        (
            "own_keeps_the_writing_open_of_a_file_made_behind_the_watch_apart_from_a_later_open",
            1,
        ),
        (
            "present_names_the_file_this_process_opened_and_none_that_a_second_process_alone_opened",
            2,
        ),
        (
            "present_names_both_files_this_process_opened_in_turn_around_a_second_process_s_open",
            1,
        ),
        (
            "counted_counts_this_process_s_opens_of_a_file_and_none_of_a_second_process_s",
            2,
        ),
        (
            "counted_counts_both_files_this_process_opened_in_turn_around_a_second_process_s_open",
            1,
        ),
    ] {
        crate::restart::runs_its_own_rows(module_path!(), name, STARTED, &[ROLE], claims);
    }
}

const AWKWARD: [&str; 6] = [
    "plain",
    "it's",
    "'",
    "a \"quoted\" \\n $HOME `id` word",
    "two\nlines",
    "split\u{2028}here\u{e9}",
];

fn shell_output(script: &str) -> Vec<u8> {
    let output = Command::new("/bin/sh")
        .args(["-c", script])
        .stdin(Stdio::null())
        .output()
        .expect("the shell starts");
    assert!(
        output.status.success(),
        "{script}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn a_shell_reads_a_word_and_prints_a_line_byte_for_byte() {
    for text in AWKWARD {
        let word = shell_word(text);
        assert_eq!(
            shell_output(&format!("printf '%s' {word}")),
            text.as_bytes(),
            "{text:?}"
        );
        assert_eq!(
            shell_output(&format!("set -- {word} last; printf '%s' \"$#\"")),
            b"2",
            "{text:?} is one word"
        );
        assert_eq!(
            shell_output(&printed(text)),
            format!("{text}\n").as_bytes(),
            "{text:?}"
        );
    }
    assert_eq!(shell_word("plain"), "'plain'");
    assert_eq!(shell_word(Path::new("/a/it's")), "'/a/it'\\''s'");
}

#[test]
fn a_record_is_one_line_of_ascii_that_decodes_to_its_three_members() {
    assert_eq!(
        artifact(Path::new("/build/lister")),
        r#"{"reason":"compiler-artifact","target":{"name":"source-anchors"},"executable":"/build/lister"}"#
    );
    for name in AWKWARD {
        let executable = Path::new("/build").join(name);
        let line = record("compiler-message", "other", &executable);
        assert!(line.is_ascii(), "{line:?}");
        assert_eq!(Text::from(line.as_str()).splitlines().len(), 1, "{line:?}");
        let Ok(Value::Object(message)) = json::parse(&line) else {
            panic!("{line:?} is one JSON object");
        };
        let keys: Vec<String> = message.iter().map(|(key, _)| key.to_string()).collect();
        assert_eq!(keys, ["reason", "target", "executable"]);
        assert_eq!(
            message.get("reason"),
            Some(&Value::String(Text::from("compiler-message")))
        );
        let Some(Value::Object(target)) = message.get("target") else {
            panic!("{line:?} names a target");
        };
        assert_eq!(
            target.get("name"),
            Some(&Value::String(Text::from("other")))
        );
        let Some(Value::String(named)) = message.get("executable") else {
            panic!("{line:?} names an executable");
        };
        assert_eq!(named.to_os().as_deref(), Some(executable.as_os_str()));
    }
}
