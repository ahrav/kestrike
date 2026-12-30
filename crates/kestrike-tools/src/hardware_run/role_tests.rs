use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::super::case::tests::{Bench, locked, log, opened_twice, profile, run};
use super::super::controller::Left;
use super::super::kill::tests::{fifo, parsed, until};
use super::{Ending, Execution, relative};
use crate::hardware_host::Observer;
use crate::json::{Object, Value};
use crate::text::Text;

#[test]
fn relative_walks_up_from_the_start_and_down_to_the_path() {
    for (path, start, expected) in [
        ("/a/b/art", "/a/b", "art"),
        ("/a/b", "/a/b", "."),
        ("/a/art", "/a/b/c", "../../art"),
        ("/x/y", "/a/b", "../../x/y"),
        ("/", "/a", ".."),
    ] {
        let found = relative(Path::new(path), Path::new(start));
        assert_eq!(found, Path::new(expected), "{path} from {start}");
    }
}

struct Finished {
    code: u8,
    out: String,
    err: String,
    credited: Value,
}

fn credited(err: &str) -> Value {
    let Some(path) = err.lines().find_map(|line| line.strip_prefix("receipt: ")) else {
        return Value::Null;
    };
    let text = fs::read_to_string(path).expect("the receipt");
    let receipt = parsed(&text);
    match receipt.get("hardware") {
        Some(Value::Object(section)) => section.get("credited").cloned().unwrap_or(Value::Null),
        other => panic!("the receipt holds its section, not {other:?}"),
    }
}

fn finish(
    label: &str,
    ended: Result<u8, Ending>,
    arrange: impl FnOnce(&Bench, &mut Execution<'_>),
) -> Finished {
    let bench = Bench::new(label, profile("{}", "{}"));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    arrange(&bench, &mut execution);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution
        .finish(ended, &mut out, &mut err)
        .expect("the lines are written");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    let err = text(err);
    Finished {
        code,
        out: text(out),
        credited: credited(&err),
        err,
    }
}

#[test]
fn a_role_that_ends_clean_is_credited_on_its_platform_row() {
    let ended = finish("role-credited", Ok(0), |_, _| ());
    assert_eq!(ended.code, 0, "{}{}", ended.out, ended.err);
    assert_eq!(ended.out, "host-pair/owner: credited on platform row row\n");
    assert_eq!(ended.credited, Value::Bool(true));
}

#[test]
fn a_recorded_signal_ends_a_clean_role_uncredited_with_exit_5() {
    let ended = finish("role-interrupted", Ok(0), |bench, _| {
        bench.interrupt.record(libc::SIGTERM);
    });
    assert_eq!(ended.code, 5, "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "host-pair/owner: not credited: interrupted by signal 15\n"
    );
    assert_eq!(ended.credited, Value::Bool(false));
}

/// The verdict line is one line whatever the failure's text holds: the writer escapes each control
/// character and each of U+2028 and U+2029, a carriage return and a line feed as `\r\n`, and
/// writes every other code point as it stands, the no-break space U+00A0 among them. A role that
/// writes the line as it stands writes more than one line here. One that replaces a line feed alone
/// leaves the carriage return and U+2028, at each of which a reader of lines ends a line, and one
/// that writes the line through `text::escaped` writes U+00A0 as `\xa0`.
#[test]
fn a_failure_that_holds_a_line_feed_leaves_the_verdict_on_one_line() {
    let ended = finish("role-one-line", Ok(1), |_, execution| {
        execution.fail(Text::from("a\r\nb\u{2028}c\u{a0}d"));
    });
    assert_eq!(ended.code, 1, "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "host-pair/owner: not credited: a\\r\\nb\\u2028c\u{a0}d\n"
    );
}

#[test]
fn a_held_group_ends_the_role_with_exit_4_and_its_custody_line() {
    let ended = finish("role-held", Ok(0), |_, execution| {
        let lane = execution.lane.as_mut().expect("the bench makes the lane");
        lane.left(Left {
            custody: Text::from("unknown for the controller's group 7"),
            failure: None,
        });
    });
    assert_eq!(ended.code, 4, "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "host-pair/owner: credited on platform row row\ncustody unknown for the controller's group \
         7; contain it before releasing its memory\n"
    );
}

/// A custody line is one line whatever its text holds. The text and the failure are the ones a
/// controller's failed marker write leaves, which name the custody directory as it stands, and the
/// directory's name holds a carriage return and a line feed, U+2028 and the no-break space U+00A0.
/// A role that writes the custody line as it stands writes more than one line here. One that
/// replaces a line feed alone leaves the carriage return and U+2028, at each of which a reader of
/// lines ends a line, and one that writes the line through `text::escaped` writes U+00A0 as `\xa0`.
#[test]
fn a_custody_text_that_holds_a_line_feed_leaves_the_custody_line_whole() {
    let ended = finish("role-custody-one-line", Ok(1), |_, execution| {
        let lane = execution.lane.as_mut().expect("the bench makes the lane");
        lane.left(Left {
            custody: Text::from(
                "unknown: no answer; the host is left for an operator; its marker could not be \
                 written under /cus\r\nto\u{2028}dy\u{a0}x (the boot identity cannot be read), so \
                 take this host offline",
            ),
            failure: Some(Text::from(
                "the::case's controller marker could not be written under \
                 /cus\r\nto\u{2028}dy\u{a0}x: the boot identity cannot be read",
            )),
        });
    });
    assert_eq!(ended.code, 4, "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "host-pair/owner: not credited: the::case's controller marker could not be written under \
         /cus\\r\\nto\\u2028dy\u{a0}x: the boot identity cannot be read\ncustody unknown: no \
         answer; the host is left for an operator; its marker could not be written under \
         /cus\\r\\nto\\u2028dy\u{a0}x (the boot identity cannot be read), so take this host \
         offline; contain it before releasing its memory\n"
    );
}

#[test]
fn a_fatal_end_writes_its_message_and_no_receipt() {
    let fatal = Err(Ending::Fatal("the step failed".to_owned()));
    let ended = finish("role-fatal", fatal, |_, _| ());
    assert_eq!(ended.code, 1);
    assert_eq!(
        (ended.out.as_str(), ended.err.as_str()),
        ("", "hardware-lane: the step failed\n")
    );
}

/// What a role left whose one case ran and passed and which the lane then finished as a role
/// that ended clean: the exit status, the lines on standard output, the `hardware` section of
/// the receipt in the run directory, where a regular file holds one, the exit event the case
/// records and the role's `end` events in the observer's log.
struct Ended {
    code: u8,
    out: String,
    section: Option<Object>,
    exit: Object,
    ends: Vec<Object>,
}

impl Ended {
    /// What the role's end left in three places, to hold to each other: the exit status, the
    /// status of each `end` event in the log, and the receipt's `credited` and `first_failure`,
    /// each null where no receipt stands.
    fn left(&self) -> (u8, Vec<Value>, [Value; 2]) {
        let held = |name: &str| {
            let section = self.section.as_ref();
            section.and_then(|section| section.get(name)).cloned()
        };
        let statuses = self.ends.iter().map(|end| end.get("status").cloned());
        (
            self.code,
            statuses
                .map(|status| status.unwrap_or(Value::Null))
                .collect(),
            ["credited", "first_failure"].map(|name| held(name).unwrap_or(Value::Null)),
        )
    }

    /// Whether the role's one `end` event names the exit event the case records: its `last_exit`
    /// is that event's `ordinal`, an integer.
    fn names_its_exit(&self) -> bool {
        let ordinal = self.exit.get("ordinal");
        let linked = |end: &Object| {
            end.get("last_exit") == ordinal && matches!(ordinal, Some(Value::Integer(_)))
        };
        matches!(self.ends.as_slice(), [end] if linked(end))
    }
}

/// `ended` runs the bench's one case to its passing end and then finishes the role with the
/// code 0. Ahead of the finish `arrange` is given the bench, the execution and the run
/// directory. Where it returns the log's lock, by [`locked`], a second thread waits until the
/// lane's own descriptor of the log stands beside the lock's, as it does once the lane waits
/// for the lock, records SIGTERM in the lane's interrupt and only then frees the lock.
fn ended(
    label: &str,
    arrange: impl FnOnce(&Bench, &mut Execution<'_>, &Path) -> Option<File>,
) -> Ended {
    let bench = Bench::new(label, profile("{}", "{}"));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = run(&mut execution, &bench);
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let Value::Object(exit) = ran.get("end") else {
        panic!("the case records its exit event: {:?}", ran.entry)
    };
    let directory = execution.prepared.run.dir().expect("the run is open");
    let directory = directory.to_owned();
    let lock = arrange(&bench, &mut execution, &directory);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = thread::scope(|scope| {
        if let Some(lock) = lock {
            let (log, interrupt) = (log(&bench), &bench.interrupt);
            scope.spawn(move || {
                until("the lane waits for the log's lock", || opened_twice(&log));
                interrupt.record(libc::SIGTERM);
                drop(lock);
            });
        }
        execution.finish(Ok(0), &mut out, &mut err)
    });
    let code = code.expect("the lines are written");
    let receipt = fs::read_to_string(directory.join("receipt.json")).ok();
    let section = receipt.map(|text| match parsed(&text).get("hardware") {
        Some(Value::Object(section)) => section.clone(),
        other => panic!("the receipt holds its section, not {other:?}"),
    });
    let events = fs::read_to_string(log(&bench)).expect("the observer's log reads");
    let events = events.lines().map(parsed);
    let ended = |event: &Object| event.get("kind") == Some(&Value::String(Text::from("end")));
    Ended {
        code,
        out: String::from_utf8(out).expect("UTF-8"),
        section,
        exit,
        ends: events.filter(ended).collect(),
    }
}

/// The status `status` as an `end` event holds it.
fn status(status: u64) -> Value {
    Value::Integer(status.into())
}

/// A signal that the lane records behind its check at the role's end does not change the
/// role's code. The case holds the log's lock while the lane finishes, so the lane's append
/// of the `end` event writes no line, and records SIGTERM once the lane's own descriptor of the log
/// stands open. The role ends credited: the
/// `end` event holds the status 0 and names the case's exit event, the receipt reads credited
/// with no failure, and the role exits 0. A lane that checks the signal again behind its append
/// ends the role uncredited with the status 5 behind an `end` event of the status 0, which
/// nothing in the log then tells from a credited role's.
#[test]
fn a_signal_recorded_while_the_end_event_waits_on_the_log_s_lock_leaves_the_role_credited() {
    let ended = ended("role-end-signal", |bench, _, _| Some(locked(bench)));
    let credited = [Value::Bool(true), Value::Null];
    assert_eq!(
        ended.left(),
        (0, vec![status(0)], credited),
        "{}",
        ended.out
    );
    assert!(ended.names_its_exit(), "{:?} {:?}", ended.ends, ended.exit);
    assert_eq!(ended.out, "host-pair/owner: credited on platform row row\n");
}

/// An unlock that fails with `ENOLCK`, as [`File::unlock`] reports its error.
fn refused(_: &File) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOLCK))
}

/// An append of the `end` event that wrote its whole line and then failed at its unlock leaves
/// the role as its line says: the `end` event of the status 0 stands in the log and names the
/// case's exit event, the receipt reads credited and the role exits 0. A lane that takes every
/// failed append for an end it could not record ends that role uncredited with the status 2
/// behind its `end` event of the status 0. The control arm fails the append ahead of its
/// write, under an observer directory below a regular file: the log holds no `end` event, the
/// receipt reads uncredited by the failure of the append, and the role exits 2.
#[test]
fn an_append_that_failed_behind_its_whole_line_leaves_the_role_credited_by_its_end_event() {
    let ended = ended("role-end-unlock", |_, execution, _| {
        let observer = execution.prepared.observer.clone();
        execution.prepared.observer = observer.unlocking(refused);
        None
    });
    let credited = [Value::Bool(true), Value::Null];
    assert_eq!(
        ended.left(),
        (0, vec![status(0)], credited),
        "{}",
        ended.out
    );
    assert!(ended.names_its_exit(), "{:?} {:?}", ended.ends, ended.exit);
    let unwritten = self::ended("role-end-unwritten", |bench, execution, _| {
        let file = bench.at("file");
        fs::write(&file, "").expect("the file is written");
        execution.prepared.observer = Observer::new(
            file.join("observer").as_os_str(),
            OsStr::new("e1"),
            Text::from("host-pair"),
            Text::from("owner"),
            Duration::from_secs(5),
        );
        None
    });
    let (code, ends, [credited, failure]) = unwritten.left();
    assert_eq!((code, ends, credited), (2, Vec::new(), Value::Bool(false)));
    let Value::String(failure) = failure else {
        panic!("the receipt holds the role's failure, not {failure:?}")
    };
    let failure = failure.to_string();
    let opening = "the role could not record its end: the observer log's directory cannot be made";
    assert!(failure.starts_with(opening), "{failure}");
    assert_eq!(
        unwritten.out,
        format!("host-pair/owner: not credited: {failure}\n")
    );
}

/// A last write of the receipt that fails ends the role with the status 2 in its `end` event:
/// the lane writes the receipt ahead of the event, so the event holds the code the failed write
/// left. A directory stands at the receipt's name, so the write fails; the `end` event holds
/// the status 2 and names the case's exit event, the lane says that the receipt could not be
/// written, and the role exits 2. A lane that appends the event ahead of that write leaves an
/// `end` event of the status 0 behind a role it then ends with the status 2.
#[test]
fn a_last_write_of_the_receipt_that_fails_leaves_an_end_event_of_the_status_2() {
    let ended = ended("role-end-unsaved", |_, _, run| {
        fs::create_dir(run.join("receipt.json")).expect("the directory is made");
        None
    });
    let none = [Value::Null, Value::Null];
    assert_eq!(ended.left(), (2, vec![status(2)], none), "{}", ended.out);
    assert!(ended.names_its_exit(), "{:?} {:?}", ended.ends, ended.exit);
    let opening = "rejected input: receipt.json could not be written (";
    assert!(ended.out.starts_with(opening), "{}", ended.out);
    assert_eq!(ended.out.lines().count(), 1, "{}", ended.out);
}

/// An end that the lane could not record leaves no credited receipt where the receipt's second
/// write fails as well. The observer's directory is the save's staging name in the run
/// directory, which the first write leaves absent and the append then makes, and the log's name
/// is longer than a file's name may be: the append fails at its open with no line, and the
/// second write fails at the directory that stands at its staging name. The role exits 2, the
/// lane says that the receipt could not be written, and no receipt stands in the run directory.
/// A lane that leaves the first write's receipt there leaves one that reads credited behind a
/// role it ended with the code 2, which a judgment of the receipt alone credits.
#[test]
fn an_end_that_is_not_recorded_leaves_no_credited_receipt_where_its_second_write_fails() {
    let ended = ended("role-end-unsaved-twice", |_, execution, run| {
        execution.prepared.observer = Observer::new(
            run.join("receipt.json.new").as_os_str(),
            OsStr::new(&"e".repeat(300)),
            Text::from("host-pair"),
            Text::from("owner"),
            Duration::from_secs(5),
        );
        None
    });
    let none = [Value::Null, Value::Null];
    assert_eq!(ended.left(), (2, Vec::new(), none), "{}", ended.out);
    let opening = "rejected input: receipt.json could not be written (";
    assert!(ended.out.starts_with(opening), "{}", ended.out);
    assert_eq!(ended.out.lines().count(), 1, "{}", ended.out);
}

/// The save of a receipt opens nothing that stands at the receipt's name: it writes a new
/// regular file under the run directory it holds and gives that file the name by a rename.
/// With a link at `receipt.json` that names a file outside the run directory, the save leaves
/// that file's bytes as they were, the name then holds a regular file with the receipt, and no
/// `receipt.json.new` stands. With a FIFO at the name and no reader, the save returns and the
/// name holds the receipt: a second thread opens the FIFO only where the save still runs after
/// ten seconds, and the case fails where it had to. With a directory at `receipt.json.new` the
/// save fails and the receipt saved before it stands whole, and with a file left there the
/// save replaces it. A save that writes through what stands at the name writes the receipt
/// into the linked file and waits on the FIFO, and one that truncates the name in place leaves
/// no whole receipt behind a failed write.
#[test]
fn a_save_writes_a_new_file_and_renames_it_over_what_stands_at_the_receipt_s_name() {
    let bench = Bench::new("role-save", profile("{}", "{}"));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let run = execution.prepared.run.dir().expect("the run is open");
    let (receipt, new) = (run.join("receipt.json"), run.join("receipt.json.new"));
    let held = |receipt: &Path| {
        let regular = fs::symlink_metadata(receipt).is_ok_and(|entry| entry.is_file());
        assert!(regular, "a regular file stands at the receipt's name");
        let text = fs::read_to_string(receipt).expect("the receipt reads");
        match parsed(&text).get("hardware") {
            Some(Value::Object(section)) => section.get("first_failure").cloned(),
            other => panic!("the receipt holds its section, not {other:?}"),
        }
    };
    let outside = bench.at("outside");
    fs::write(&outside, "kept\n").expect("the file is written");
    symlink(&outside, &receipt).expect("the link is made");
    execution.save().expect("the save returns");
    let kept = fs::read_to_string(&outside).expect("the linked file reads");
    assert_eq!(kept, "kept\n", "the file a link at the name names");
    assert_eq!(held(&receipt), Some(Value::Null));
    assert!(fs::symlink_metadata(&new).is_err(), "no new file is left");
    fs::remove_file(&receipt).expect("the receipt is removed");
    fifo(&receipt);
    let saved = AtomicBool::new(false);
    let opened = thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let begun = Instant::now();
            while begun.elapsed() < Duration::from_secs(10) {
                if saved.load(Ordering::SeqCst) {
                    return false;
                }
                thread::sleep(Duration::from_millis(5));
            }
            let mut fifo = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&receipt)
                .expect("the FIFO opens");
            while !saved.load(Ordering::SeqCst) {
                let _ = fifo.read(&mut [0; 4096]);
                thread::sleep(Duration::from_millis(5));
            }
            true
        });
        let returned = execution.save();
        saved.store(true, Ordering::SeqCst);
        returned.expect("the save returns");
        reader.join().expect("the reader's thread ends")
    });
    assert!(!opened, "the save waited on the FIFO at the receipt's name");
    assert_eq!(held(&receipt), Some(Value::Null));
    let earlier = fs::read(&receipt).expect("the receipt reads");
    fs::create_dir(&new).expect("the directory is made");
    execution.fail(Text::from("a later failure"));
    let failed = execution.save();
    assert!(
        failed.is_err(),
        "a directory stands where the new file goes"
    );
    let stands = fs::read(&receipt).expect("the receipt reads");
    assert_eq!(stands, earlier, "the receipt saved before the failed save");
    fs::remove_dir(&new).expect("the directory is removed");
    fs::write(&new, "left by an earlier save").expect("the file is written");
    execution.save().expect("the save returns");
    let later = Value::String(Text::from("a later failure"));
    assert_eq!(held(&receipt), Some(later));
    assert!(fs::symlink_metadata(&new).is_err(), "no new file is left");
}
