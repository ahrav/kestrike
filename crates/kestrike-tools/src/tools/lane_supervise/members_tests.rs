use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{grouped, member, pass};
use crate::paths::tests::Scratch;
use crate::red_green::evidence::tests::mkfifo;

/// Each entry pairs a PID with its `getpgid` result: `Ok` holds the process group ID; `Err` holds
/// the raw OS error number.
type Groups<'a> = &'a [(u32, Result<u32, i32>)];

/// `scripted` panics for a PID that `groups` omits, so a case with empty `groups` fails if its
/// pass calls for a group.
fn scripted(groups: Groups<'_>) -> impl Fn(u32) -> io::Result<u32> + '_ {
    move |pid| {
        let group = groups.iter().find(|(id, _)| *id == pid);
        let (_, group) = group.unwrap_or_else(|| panic!("the case scripts no group for {pid}"));
        group.map_err(io::Error::from_raw_os_error)
    }
}

fn planted() -> Scratch {
    let root = Scratch::new("lane-supervise");
    record_status(&root.0, "NStgid:\t4\n");
    root
}

fn record_status(root: &Path, line: &str) {
    let directory = root.join("self");
    let _ = fs::DirBuilder::new().mode(0o700).create(&directory);
    fs::write(directory.join("status"), format!("Name:\tcase\n{line}"))
        .expect("the status is written");
}

fn record(root: &Path, entry: &str, stat: &str) {
    let directory = root.join(entry);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("the entry is made");
    fs::write(directory.join("stat"), stat).expect("the record is written");
}

/// `stat` returns a record of the 52 fields that the kernel writes, with a line feed behind
/// the last.
fn stat(pid: u32, name: &str, state: char, group: u32, threads: u32) -> String {
    let head = format!(
        "{pid} ({name}) {state} 1 {group} {group} 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 {threads} 0 100"
    );
    format!("{head}{}\n", " 0".repeat(30))
}

/// `cut` returns `record` up to the end of its first `until`, as a read that ends there gives
/// it.
fn cut(record: &str, until: &str) -> String {
    let at = record.find(until).expect("the record holds the text");
    record[..at + until.len()].to_owned()
}

/// The record that is cut inside its thread count holds `Z` with 12 threads, a member that
/// runs, and its cut text holds `Z` with 1 thread.
#[test]
fn a_record_is_a_member_where_it_names_the_group_and_runs() {
    let rows = [
        (stat(8, "sleep", 'S', 7, 1), 7, Some(true)),
        (stat(8, "sleep", 'R', 7, 1), 7, Some(true)),
        (stat(8, "sleep", 'S', 9, 1), 7, Some(false)),
        (stat(8, "sleep", 'Z', 7, 1), 7, Some(false)),
        (stat(8, "sleep", 'Z', 7, 3), 7, Some(true)),
        (stat(8, "a) S 1 7 7 (b", 'S', 9, 1), 7, Some(false)),
        (stat(8, "a\nb c", 'T', 7, 1), 7, Some(true)),
        (
            stat(8, "gone", 'Z', 7, 1).replace(" 1 7 7 0 -1 4194304 ", " 0 -1 -1 0 -1 0 "),
            7,
            Some(false),
        ),
        ("8 (cut) S 1 7".to_owned(), 7, None),
        (stat(8, "wide", 'S', 7, 1).replace(" S ", " SS "), 7, None),
        ("8 sleep S 1 7 7".to_owned(), 7, None),
        (String::new(), 7, None),
        (cut(&stat(8, "cut", 'Z', 7, 12), " 20 0 1"), 7, None),
        (cut(&stat(8, "cut", 'S', 7, 1), " 20 0 1 0 100"), 7, None),
        (stat(8, "unended", 'S', 7, 1).trim_end().to_owned(), 7, None),
        (
            stat(8, "long", 'S', 7, 1).replacen('\n', " 0\n", 1),
            7,
            Some(true),
        ),
        (
            stat(8, "long", 'Z', 7, 1).replacen('\n', " 0\n", 1),
            7,
            Some(false),
        ),
        (
            cut(&stat(8, "least", 'Z', 7, 12), " 20 0 12") + "\n",
            7,
            Some(true),
        ),
        (
            cut(&stat(8, "less", 'S', 7, 1), " 0 0 20 0") + "\n",
            7,
            None,
        ),
        (
            stat(8, "empty", 'S', 7, 1).replacen(" 100 ", " 100  ", 1),
            7,
            None,
        ),
        (
            stat(8, "gap", 'Z', 7, 3).replacen(" 20 0 ", " 20  0 ", 1),
            7,
            None,
        ),
    ];
    for (record, group, read) in rows {
        assert_eq!(member(record.as_bytes(), group), read, "{record:?}");
    }
}

type Planted<'a> = &'a [(&'a str, String)];

#[test]
fn a_pass_finds_a_running_member_other_than_the_leader() {
    let rows: [(Planted<'_>, Groups<'_>, bool); 5] = [
        (&[("7", stat(7, "leader", 'Z', 7, 1))], &[], false),
        (
            &[
                ("7", stat(7, "leader", 'S', 7, 1)),
                ("9", stat(9, "other", 'S', 9, 1)),
            ],
            &[(9, Ok(9))],
            false,
        ),
        (
            &[
                ("7", stat(7, "leader", 'Z', 7, 1)),
                ("8", stat(8, "left", 'S', 7, 1)),
            ],
            &[(8, Ok(7))],
            true,
        ),
        (
            &[
                ("7", stat(7, "leader", 'Z', 7, 1)),
                ("8", stat(8, "dead", 'Z', 7, 1)),
            ],
            &[(8, Ok(7))],
            false,
        ),
        (
            &[
                ("thread-self", stat(8, "named", 'S', 7, 1)),
                ("08x", stat(8, "named", 'S', 7, 1)),
            ],
            &[],
            false,
        ),
    ];
    for (records, groups, found) in rows {
        let root = planted();
        for (entry, text) in records {
            record(&root.0, entry, text);
        }
        let read = pass(&root.0, 4, 7, &scripted(groups));
        assert_eq!(read.ok(), Some(found), "{records:?}");
    }
}

#[test]
fn a_pass_fails_at_a_record_it_cannot_judge() {
    let root = planted();
    record(&root.0, "8", "8 (cut) S 1");
    let error =
        pass(&root.0, 4, 7, &scripted(&[(8, Ok(7))])).expect_err("a cut record is no answer");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("/8/stat"), "{error}");
}

/// `bounded` returns the answer of `read`, which a worker thread runs, with each error as its
/// kind, its raw OS code and its text. It panics where `read` runs for 10 seconds.
fn bounded(
    read: impl FnOnce() -> io::Result<bool> + Send + 'static,
) -> Result<bool, (io::ErrorKind, Option<i32>, String)> {
    let (sent, taken) = mpsc::channel();
    thread::spawn(move || {
        let shown = |error: io::Error| (error.kind(), error.raw_os_error(), error.to_string());
        let _ = sent.send(read().map_err(shown));
    });
    taken
        .recv_timeout(Duration::from_secs(10))
        .expect("the pass returns inside 10 seconds")
}

/// The worker thread's filter answers `getdents64` with `EIO`, so the pass reads the status of
/// its root and fails at the listing.
#[test]
fn a_pass_fails_where_the_listing_of_its_root_fails() {
    let root = planted();
    record(&root.0, "8", &stat(8, "left", 'S', 7, 1));
    let listed = |path: std::path::PathBuf| move || pass(&path, 4, 7, &|_| Ok(7));
    assert_eq!(
        bounded(listed(root.0.clone())),
        Ok(true),
        "premise: the pass where the listing answers"
    );
    let path = root.0.clone();
    let read = bounded(move || {
        crate::process_support::call_answered(libc::SYS_getdents64, libc::EIO);
        listed(path)()
    });
    let code = read.map_err(|(_, code, _)| code);
    assert_eq!(code, Err(Some(libc::EIO)), "the listing's error");
}

/// A blocking open of a FIFO waits for a writer, and this FIFO has none.
#[test]
fn a_fifo_at_a_member_s_record_fails_a_pass_inside_its_bound() {
    let root = planted();
    let entry = root.0.join("9");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&entry)
        .expect("the entry is made");
    mkfifo(&entry.join("stat"));
    let path = root.0.clone();
    let read = bounded(move || pass(&path, 4, 7, &|_| Ok(7)));
    let (kind, _, text) = read.expect_err("a FIFO is no record");
    assert_eq!(kind, io::ErrorKind::InvalidData, "{text}");
    assert!(
        text.contains("/9/stat: the record is no regular file"),
        "{text}"
    );
}

/// The returned closure scripts successive `getpgid` results for `pid`. It panics at a call for
/// another PID or past the last result.
fn in_turn<'a>(
    pid: u32,
    answers: &'a [Result<u32, i32>],
    calls: &'a Cell<usize>,
) -> impl Fn(u32) -> io::Result<u32> + 'a {
    move |id| {
        assert_eq!(id, pid, "the case scripts no group for {id}");
        let at = calls.replace(calls.get() + 1);
        let answer = answers.get(at);
        let answer = answer.unwrap_or_else(|| panic!("the case scripts no call {at} for {pid}"));
        answer.map_err(io::Error::from_raw_os_error)
    }
}

/// The read of `<root>/<entry>/stat` fails with `ENOENT`.
fn unrecorded(entry: &str) -> Scratch {
    let root = planted();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(root.0.join(entry))
        .expect("the entry is made");
    root
}

#[test]
fn a_missing_record_counts_as_an_exit_where_the_second_group_call_names_no_member() {
    for second in [Err(libc::ESRCH), Ok(9)] {
        let root = unrecorded("9");
        let calls = Cell::new(0);
        let read = pass(&root.0, 4, 7, &in_turn(9, &[Ok(7), second], &calls));
        assert_eq!(
            read.map_err(|error| error.to_string()),
            Ok(false),
            "{second:?}"
        );
        assert_eq!(calls.get(), 2, "{second:?}: the group calls");
    }
}

/// Both entries hold the record of a running member. The group stand-in removes the record of
/// the entry that the pass visits first and clears that ID at its second call, so the pass must
/// go on to the other entry, whose record stays.
#[test]
fn a_missing_record_that_the_second_group_call_clears_leaves_the_pass_to_the_next_entry() {
    for second in [Err(libc::ESRCH), Ok(9)] {
        let root = planted();
        for pid in [8, 9] {
            record(&root.0, &pid.to_string(), &stat(pid, "left", 'S', 7, 1));
        }
        let (first, calls) = (Cell::new(None), Cell::new(0));
        let group = |pid: u32| {
            calls.set(calls.get() + 1);
            match first.get() {
                None => {
                    first.set(Some(pid));
                    fs::remove_file(root.0.join(pid.to_string()).join("stat"))
                        .expect("the record is removed");
                    Ok(7)
                }
                Some(gone) if gone == pid => second.map_err(io::Error::from_raw_os_error),
                Some(_) => Ok(7),
            }
        };
        let read = pass(&root.0, 4, 7, &group);
        assert_eq!(
            read.map_err(|error| error.to_string()),
            Ok(true),
            "{second:?}"
        );
        assert_eq!(calls.get(), 3, "{second:?}: the group calls");
    }
}

#[test]
fn a_missing_record_fails_a_pass_where_the_second_group_call_does_not_clear_the_id() {
    let root = unrecorded("9");
    let calls = Cell::new(0);
    let error = pass(&root.0, 4, 7, &in_turn(9, &[Ok(7), Ok(7)], &calls))
        .expect_err("a missing record of an ID the kernel names in the group is no exit");
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    let text = error.to_string();
    assert!(text.contains("/9/stat"), "{text}");
    assert!(text.contains("names 9 in the group of 7"), "{text}");
    assert_eq!(calls.get(), 2, "the group calls");

    let root = unrecorded("9");
    let calls = Cell::new(0);
    let error = pass(
        &root.0,
        4,
        7,
        &in_turn(9, &[Ok(7), Err(libc::EPERM)], &calls),
    )
    .expect_err("a refused second group call is no answer");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
    assert!(
        error.to_string().contains("the process group of 9"),
        "{error}"
    );
    assert_eq!(calls.get(), 2, "the group calls");
}

#[test]
fn a_pass_reads_no_record_of_a_proc_that_shows_another_pid_namespace() {
    let rows = [
        ("NStgid:\t4\n", true),
        ("NStgid:\t4\t4\n", false),
        ("NStgid:\t9\t4\n", false),
        ("NStgid:\t5\n", false),
        ("Tgid:\t4\n", false),
    ];
    for (line, answers) in rows {
        let root = planted();
        record(&root.0, "8", &stat(8, "left", 'S', 7, 1));
        record_status(&root.0, line);
        let asked = Cell::new(false);
        let group = |_: u32| {
            asked.set(true);
            Ok(7)
        };
        assert_eq!(
            pass(&root.0, 4, 7, &group).ok(),
            answers.then_some(true),
            "{line:?}"
        );
        assert_eq!(asked.get(), answers, "{line:?}: the group call");
    }
    let root = planted();
    fs::remove_file(root.0.join("self/status")).expect("the status is removed");
    assert!(
        pass(&root.0, 4, 7, &scripted(&[])).is_err(),
        "a root without a status is no answer"
    );
}

fn unreadable(root: &Path, entry: &str) {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(root.join(entry).join("stat"))
        .expect("a directory stands at the record's name");
}

#[test]
fn a_record_that_cannot_be_read_fails_a_pass_only_where_the_kernel_names_the_group() {
    let root = planted();
    unreadable(&root.0, "9");
    let read = pass(&root.0, 4, 7, &scripted(&[(9, Ok(9))]));
    assert_eq!(read.map_err(|error| error.to_string()), Ok(false));

    record(&root.0, "8", &stat(8, "left", 'S', 7, 1));
    let read = pass(&root.0, 4, 7, &scripted(&[(8, Ok(7)), (9, Ok(9))]));
    assert_eq!(read.map_err(|error| error.to_string()), Ok(true));

    let root = planted();
    unreadable(&root.0, "9");
    let error = pass(&root.0, 4, 7, &scripted(&[(9, Ok(7))]))
        .expect_err("a member's record that cannot be read is no answer");
    assert!(error.to_string().contains("/9/stat"), "{error}");
}

#[test]
fn the_kernel_s_answer_for_an_id_decides_whether_its_record_is_read() {
    let rows: [(Groups<'_>, String, Option<bool>); 4] = [
        (
            &[(8, Err(libc::ESRCH))],
            stat(8, "left", 'S', 7, 1),
            Some(false),
        ),
        (&[(8, Ok(9))], stat(8, "left", 'S', 7, 1), Some(false)),
        (&[(8, Ok(7))], stat(8, "moved", 'S', 9, 1), Some(false)),
        (&[(8, Err(libc::EPERM))], stat(8, "other", 'S', 9, 1), None),
    ];
    for (groups, text, found) in rows {
        let root = planted();
        record(&root.0, "8", &text);
        let read = pass(&root.0, 4, 7, &scripted(groups));
        if found.is_none() {
            let error = read
                .as_ref()
                .expect_err("a refused group call is no answer");
            assert!(
                error.to_string().contains("the process group of 8"),
                "{error}"
            );
        }
        assert_eq!(read.ok(), found, "{groups:?}");
    }
}

#[test]
fn the_group_call_answers_for_a_process_and_refuses_an_id_that_names_none() {
    let own = std::process::id();
    // SAFETY: `getpgrp` takes no argument and touches no memory of the caller.
    let group = unsafe { libc::getpgrp() };
    assert_eq!(grouped(own).ok(), u32::try_from(group).ok());
    let code = |pid: u32| grouped(pid).map_err(|error| error.raw_os_error());
    assert_eq!(code(0), Err(Some(libc::EINVAL)));
    assert_eq!(code(u32::MAX), Err(Some(libc::EINVAL)));
    assert_eq!(code(i32::MAX.unsigned_abs()), Err(Some(libc::ESRCH)));
}
