use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::super::case::tests::{
    Bench, PASSED, Ran, locked, log, opened_twice, profile, publish, run,
};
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
/// records, the role's `end` events in the observer's log and every event of that log in its
/// order.
struct Ended {
    code: u8,
    out: String,
    section: Option<Object>,
    exit: Object,
    ends: Vec<Object>,
    events: Vec<Object>,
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
    finished(&bench, execution, Ok(0), exit, lock)
}

/// `finished` ends the role with `ended` and reads what the end left in the run directory and
/// in the observer's log, with `exit` as the exit event the role's case records. Where `lock`
/// holds the log's lock, a second thread frees it as [`ended`] states.
fn finished(
    bench: &Bench,
    execution: Execution<'_>,
    ended: Result<u8, Ending>,
    exit: Object,
    lock: Option<File>,
) -> Ended {
    let directory = execution.prepared.run.dir().expect("the run is open");
    let directory = directory.to_owned();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = thread::scope(|scope| {
        if let Some(lock) = lock {
            let (log, interrupt) = (log(bench), &bench.interrupt);
            scope.spawn(move || {
                until("the lane waits for the log's lock", || opened_twice(&log));
                interrupt.record(libc::SIGTERM);
                drop(lock);
            });
        }
        execution.finish(ended, &mut out, &mut err)
    });
    let code = code.expect("the lines are written");
    let receipt = fs::read_to_string(directory.join("receipt.json")).ok();
    let section = receipt.map(|text| match parsed(&text).get("hardware") {
        Some(Value::Object(section)) => section.clone(),
        other => panic!("the receipt holds its section, not {other:?}"),
    });
    let events = fs::read_to_string(log(bench)).expect("the observer's log reads");
    let events: Vec<Object> = events.lines().map(parsed).collect();
    let ended = |event: &&Object| event.get("kind") == Some(&Value::String(Text::from("end")));
    Ended {
        code,
        out: String::from_utf8(out).expect("UTF-8"),
        section,
        exit,
        ends: events.iter().filter(ended).cloned().collect(),
        events,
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

/// What a role left whose one case the lane ran and then ended: the code by which the case
/// halted the role ahead of that end, where it did, the case's entry as the receipt holds it,
/// the role's end, the path of the observer's log, and what the lane's unlock hook noted on that
/// log.
struct Behind {
    halt: Option<u8>,
    entry: Object,
    ended: Ended,
    log: PathBuf,
    seen: Seen,
}

impl Behind {
    /// The member `name` of the case's entry, a null where the entry holds none.
    fn stored(&self, name: &str) -> Value {
        self.entry.get(name).cloned().unwrap_or(Value::Null)
    }

    /// The events of the kind `kind` in the observer's log, in the log's order.
    fn logged(&self, kind: &str) -> Vec<Value> {
        let kind = Value::String(Text::from(kind));
        let of_kind = |event: &&Object| event.get("kind") == Some(&kind);
        let events = self.ended.events.iter().filter(of_kind);
        events.cloned().map(Value::Object).collect()
    }

    /// The kind of each event of the observer's log, in the log's order.
    fn kinds(&self) -> Vec<String> {
        let kind = |event: &Object| match event.get("kind") {
            Some(Value::String(kind)) => kind.to_string(),
            other => panic!("an event holds its kind, not {other:?}"),
        };
        self.ended.events.iter().map(kind).collect()
    }
}

/// `behind` runs the bench's one case under a lane whose observer unlocks its log through
/// `unlock`, and then ends the role as [`Execution::execute`] ends a role behind its cases:
/// by the halt's code where the case halted the role, and otherwise with the code 0 where no
/// failure stands and 1 where one does. `arrange` is given the bench ahead of the run.
fn behind(
    label: &str,
    declared: Object,
    unlock: fn(&File) -> io::Result<()>,
    arrange: impl FnOnce(&Bench),
) -> Behind {
    let bench = Bench::new(label, declared);
    arrange(&bench);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.observer = lane.observer.clone().unlocking(unlock);
    let ran: Ran = run(&mut execution, &bench);
    let code = match ran.halt {
        Some(code) => Err(Ending::Halt(code)),
        None => Ok(u8::from(ran.failure.is_some())),
    };
    let exit = match ran.get("end") {
        Value::Object(exit) => exit,
        _ => Object::new(),
    };
    let halt = ran.halt;
    let ended = finished(&bench, execution, code, exit, None);
    let cases = ended.section.as_ref().and_then(|held| held.get("cases"));
    let entry = match cases {
        Some(Value::Array(cases)) => match cases.as_slice() {
            [Value::Object(entry)] => entry.clone(),
            other => panic!("the receipt holds one case, not {other:?}"),
        },
        other => panic!("the receipt holds its cases, not {other:?}"),
    };
    Behind {
        halt,
        entry,
        ended,
        log: log(&bench),
        seen: seen(&log(&bench)),
    }
}

/// What the unlock hooks of [`behind`]'s cases noted on one log: how many unlocks
/// [`refused_behind`] turned down, and how many unlocks [`counted`] made through a descriptor
/// that was opened for append.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    refused: usize,
    appends: usize,
}

/// What the hooks noted, by the log's path as `/proc/self/fd` names it. A hook is a function
/// with no state of its own, and the record is the process's, so it holds a call on whichever
/// thread the lane unlocks; each case reads the entry of its own log, which no other case opens.
static SEEN: Mutex<BTreeMap<PathBuf, Seen>> = Mutex::new(BTreeMap::new());

/// Applies `note` to the record of the log open at `file`.
///
/// # Errors
///
/// The read of the descriptor's link, where it fails.
fn noted(file: &File, note: impl FnOnce(&mut Seen)) -> io::Result<()> {
    let log = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    note(seen.entry(log).or_default());
    Ok(())
}

/// What the hooks noted on `log`, and nothing where no hook was called on it.
fn seen(log: &Path) -> Seen {
    let Ok(log) = fs::canonicalize(log) else {
        return Seen::default();
    };
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    seen.get(&log).copied().unwrap_or_default()
}

/// An unlock that unlocks as [`File::unlock`] does, and that first notes a descriptor opened for
/// append, by the `flags` line of its `/proc/self/fdinfo` entry. The observer opens its log for
/// append for an append alone: a read of the log, the lane's snapshot among them, opens it for
/// reading, so a noted descriptor is one through which an append reached its lock.
fn counted(file: &File) -> io::Result<()> {
    let entry = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
    let flags = entry.lines().find_map(|line| line.strip_prefix("flags:"));
    let flags = flags.and_then(|flags| i32::from_str_radix(flags.trim(), 8).ok());
    if flags.expect("the entry holds the descriptor's flags in octal") & libc::O_APPEND != 0 {
        noted(file, |seen| seen.appends += 1)?;
    }
    file.unlock()
}

/// An unlock that fails with `ENOLCK` where the last line of the log open at `file` is an
/// event of the kind `kind`, as it is behind the append that wrote that event's line, and
/// that unlocks as [`File::unlock`] does otherwise. It notes each unlock it turns down, so a
/// case can tell a selector that matched one unlock from a selector that matched none, behind
/// which the same events stand in the log.
fn refused_behind(file: &File, kind: &str) -> io::Result<()> {
    let length = usize::try_from(file.metadata()?.len()).expect("the log's length fits");
    let mut text = vec![0; length];
    file.read_exact_at(&mut text, 0)?;
    let text = String::from_utf8(text).expect("the log is UTF-8");
    let kind = Value::String(Text::from(kind));
    let last = text.lines().last().map(parsed);
    if last.is_some_and(|event| event.get("kind") == Some(&kind)) {
        noted(file, |seen| seen.refused += 1)?;
        refused(file)
    } else {
        file.unlock()
    }
}

/// What the end of a role that the lane credits leaves: the exit status 0, one `end` event
/// of the status 0, and a receipt that reads credited with no failure.
fn whole() -> (u8, Vec<Value>, [Value; 2]) {
    (0, vec![status(0)], [Value::Bool(true), Value::Null])
}

/// A part of a line with no line feed behind it, as a write that failed within the line can
/// leave one at the log's end: the observer refuses an append behind it and writes nothing.
const TORN: &str = r#"{"kind":"torn"}"#;

/// What a role leaves whose case's append found a part of a line at the log's end: the case
/// halts the role with the status 2 ahead of the role's end, the role's first failure is the
/// observer's refusal of that append, and the role ends with the status 2, an uncredited
/// receipt and no `end` event, since the append of that event is refused too. For the exit
/// event's control alone, a lane that goes on behind the refused append halts nothing and
/// still ends the role with the status 2, by its `end` event's refusal, whose sentence
/// closes with the same words: there the halt and the whole sentence tell the two apart.
fn refused_whole(left: &Behind) {
    let refusal = format!(
        "the observer log {} ends in a line that no line feed ends",
        left.log.display()
    );
    let failure = Value::String(Text::from(refusal.as_str()));
    assert_eq!(
        (left.halt, left.ended.left()),
        (Some(2), (2, Vec::new(), [Value::Bool(false), failure])),
        "{}",
        left.ended.out
    );
}

/// The exit event of a case whose append wrote its whole line and then failed at its unlock
/// is an event the lane recorded. The entry's `end` is the log's one exit event in every
/// member, the lane reads the case's transcripts behind it, and the role ends credited: its
/// `end` event of the status 0 names that exit event, the receipt reads credited and the role
/// exits 0. A lane that takes the failed append for an event it could not record halts the
/// role with the status 2 beside the exit event in the log, and its entry holds no `end`; a
/// lane that appends the event again leaves two exit events.
/// The unlock hook turned down one unlock, so the exit event's append is the one that failed.
#[test]
fn an_exit_event_whose_append_failed_behind_its_whole_line_stands_in_the_entry_of_a_credited_role()
{
    let behind_exit = |file: &File| refused_behind(file, "exit");
    let left = behind("role-exit-unlock", profile("{}", "{}"), behind_exit, |_| ());
    assert_eq!(
        (left.logged("exit"), left.ended.left()),
        (vec![left.stored("end")], whole()),
        "{}",
        left.ended.out
    );
    assert_eq!(left.seen.refused, 1, "the unlocks the hook turned down");
    assert!(left.ended.names_its_exit(), "{:?}", left.ended.events);
    assert_eq!(left.kinds(), ["start", "exit", "end"]);
    let read = [
        "summary",
        "executed",
        "witness_counts",
        "missing_witnesses",
        "closed",
    ];
    for member in read {
        assert!(
            left.entry.get(member).is_some(),
            "{member}: {:?}",
            left.entry
        );
    }
}

/// An exit event whose append leaves no whole line is no event the lane recorded. The case
/// leaves a part of a line at the log's end, as a write that failed within a line can: the
/// append of the exit event writes nothing, the case halts the role with the status 2 by the
/// observer's refusal, and the entry holds `exit` and neither `end` nor `summary`, since no
/// transcript is read. A lane that takes every failed append of the exit event for a
/// recorded one stores an `end`, and one that leaves `end` out and goes on to the
/// transcripts halts nothing and stores a `summary`; each ends the role with the status 2
/// all the same, by the refusal of the role's `end` event.
#[test]
fn an_exit_event_whose_append_left_no_whole_line_halts_the_role_with_no_end_in_the_entry() {
    let plain = profile("{}", "{}");
    let torn = behind("role-exit-torn", plain, File::unlock, |bench| {
        let log = log(bench);
        let then = format!("printf '%s' '{TORN}' >> '{}'\nexit 0\n", log.display());
        bench.set("then", &then);
    });
    refused_whole(&torn);
    assert_eq!(torn.kinds(), ["start", "torn"]);
    assert_eq!(torn.stored("exit"), status(0));
    let names = ["end", "summary"].map(|name| torn.entry.get(name));
    assert_eq!(names, [None, None], "{:?}", torn.entry);
}

/// The `killed` event of a kill whose append wrote its whole line and then failed at its
/// unlock is an event the lane recorded. The entry's `killed` is the log's one `killed`
/// event in every member, with no `unrecorded`, the case exits -9, and the role ends
/// credited by its `end` event of the status 0. A lane that takes the failed append for a
/// kill it could not record stores the append's error as `unrecorded` and fails the role
/// beside the `killed` event in the log; a lane that appends the event again leaves two.
/// The unlock hook turned down one unlock, so the `killed` event's append is the one that failed.
#[test]
fn a_killed_event_whose_append_failed_behind_its_whole_line_stands_in_the_entry_of_a_credited_role()
{
    let killing = profile(
        r#"{"ready":"READY","kill":0}"#,
        r#"{"witnesses":["READY"]}"#,
    );
    let behind_kill = |file: &File| refused_behind(file, "killed");
    let left = behind("role-killed-unlock", killing, behind_kill, |bench| {
        bench.set("out", "READY\n");
        bench.set("then", &format!("read line < '{}/cue'\n", bench.root()));
    });
    assert_eq!(
        (left.logged("killed"), left.ended.left()),
        (vec![left.stored("killed")], whole()),
        "{}",
        left.ended.out
    );
    assert_eq!(left.seen.refused, 1, "the unlocks the hook turned down");
    assert!(left.ended.names_its_exit(), "{:?}", left.ended.events);
    assert_eq!(left.kinds(), ["start", "ready", "killed", "exit", "end"]);
    let sigkill = super::super::case::integer(-i64::from(libc::SIGKILL));
    assert_eq!(left.stored("exit"), sigkill);
}

/// An observation whose relayed event's append wrote its whole line and then failed at its
/// unlock is an observation the lane relayed. The entry's `observed` holds the log's one
/// `observed` event in every member, the entry holds no `stop`, and the role ends credited
/// by its `end` event of the status 0. A lane that takes the failed append for an
/// observation it could not record fails the role and leaves the entry without the event
/// that the log holds; a lane that appends the event again leaves two.
/// The unlock hook turned down one unlock, so the relayed event's append is the one that failed.
#[test]
fn an_observation_whose_append_failed_behind_its_whole_line_stands_in_the_entry_of_a_credited_role()
{
    let behind_observed = |file: &File| refused_behind(file, "observed");
    let plain = profile("{}", "{}");
    let left = behind("role-observed-unlock", plain, behind_observed, |bench| {
        bench.set("err", "observe: x y\n");
    });
    assert_eq!(
        (Value::Array(left.logged("observed")), left.ended.left()),
        (left.stored("observed"), whole()),
        "{}",
        left.ended.out
    );
    assert_eq!(left.seen.refused, 1, "the unlocks the hook turned down");
    assert!(left.ended.names_its_exit(), "{:?}", left.ended.events);
    assert_eq!(left.kinds(), ["start", "observed", "exit", "end"]);
    assert_eq!(left.entry.get("stop"), None, "{:?}", left.entry);
}

/// The start event of a case whose append wrote its whole line and then failed at its unlock
/// is an event the lane recorded. The entry's `start` is the log's one start event in every
/// member, the case starts and runs to its exit event, and the role ends credited by its
/// `end` event of the status 0. A lane that takes the failed append for an event it could
/// not record halts the role with the status 2 ahead of the case, beside a start event in
/// the log; a lane that appends the event again leaves two start events.
/// The unlock hook turned down one unlock, so the start event's append is the one that failed.
#[test]
fn a_start_event_whose_append_failed_behind_its_whole_line_stands_in_the_entry_of_a_credited_role()
{
    let behind_start = |file: &File| refused_behind(file, "start");
    let left = behind(
        "role-start-unlock",
        profile("{}", "{}"),
        behind_start,
        |_| (),
    );
    assert_eq!(
        (left.logged("start"), left.ended.left()),
        (vec![left.stored("start")], whole()),
        "{}",
        left.ended.out
    );
    assert_eq!(left.seen.refused, 1, "the unlocks the hook turned down");
    assert!(left.ended.names_its_exit(), "{:?}", left.ended.events);
    assert_eq!(left.kinds(), ["start", "exit", "end"]);
}

/// A start event whose append leaves no whole line is no event the lane recorded. A part of
/// a line stands at the log's end ahead of the case, as a write that failed within a line
/// can leave one: the append of the start event writes nothing, the entry holds no `start`
/// and no `exit`, and the role halts with the status 2 and no `end` event. A lane that takes
/// every failed append of the start event for a recorded one starts the case.
#[test]
fn a_start_event_whose_append_left_no_whole_line_halts_the_role_ahead_of_the_case() {
    let plain = profile("{}", "{}");
    let torn = behind("role-start-torn", plain, File::unlock, |bench| {
        fs::create_dir_all(&bench.place.observer).expect("the observer directory is made");
        fs::write(log(bench), TORN).expect("the log is written");
    });
    refused_whole(&torn);
    assert_eq!(torn.kinds(), ["torn"]);
    let names = ["start", "exit"].map(|name| torn.entry.get(name));
    assert_eq!(names, [None, None], "{:?}", torn.entry);
}

/// The readiness event of a case whose append wrote its whole line and then failed at its
/// unlock is an event the lane recorded. The entry's `ready` is the log's one `ready` event
/// of the role in every member, the entry holds no `stop`, and the role ends credited by
/// its `end` event of the status 0. A lane that takes the failed append for a readiness it
/// could not record stops the case and fails the role beside a `ready` event in the log,
/// which a role that waits for this one acknowledges; a lane that appends the event again
/// leaves two.
/// The unlock hook turned down one unlock, so the readiness event's append is the one that failed.
#[test]
fn a_ready_event_whose_append_failed_behind_its_whole_line_stands_in_the_entry_of_a_credited_role()
{
    let behind_ready = |file: &File| refused_behind(file, "ready");
    let readying = profile(r#"{"ready":"READY"}"#, "{}");
    let left = behind("role-ready-unlock", readying, behind_ready, |bench| {
        bench.set("out", &format!("READY\n{PASSED}"));
    });
    assert_eq!(
        (left.logged("ready"), left.ended.left()),
        (vec![left.stored("ready")], whole()),
        "{}",
        left.ended.out
    );
    assert_eq!(left.seen.refused, 1, "the unlocks the hook turned down");
    assert!(left.ended.names_its_exit(), "{:?}", left.ended.events);
    assert_eq!(left.kinds(), ["start", "ready", "exit", "end"]);
    assert_eq!(left.entry.get("stop"), None, "{:?}", left.entry);
}

/// The acknowledgement of a predecessor's readiness whose append wrote its whole line and
/// then failed at its unlock is an event the lane recorded. The entry's `ack` is the log's
/// one `ack` event in every member and acknowledges the predecessor's `ready` event, the
/// case starts behind it, and the role ends credited by its `end` event of the status 0. A
/// lane that takes the failed append for an error halts the role with the status 2 ahead of
/// the case, beside an `ack` event in the log; a lane that appends the event again leaves
/// two.
/// The unlock hook turned down one unlock, so the acknowledgement's append is the one that failed.
#[test]
fn an_acknowledgement_whose_append_failed_behind_its_whole_line_stands_in_the_entry_of_a_credited_role()
 {
    let behind_ack = |file: &File| refused_behind(file, "ack");
    let following = profile(r#"{"after":"first"}"#, "{}");
    let left = behind("role-ack-unlock", following, behind_ack, |bench| {
        publish(bench, "first", "ready");
    });
    assert_eq!(
        (left.logged("ack"), left.ended.left()),
        (vec![left.stored("ack")], whole()),
        "{}",
        left.ended.out
    );
    assert_eq!(left.seen.refused, 1, "the unlocks the hook turned down");
    assert!(left.ended.names_its_exit(), "{:?}", left.ended.events);
    assert_eq!(left.kinds(), ["ready", "ack", "start", "exit", "end"]);
    let ready = left.ended.events[0].get("ordinal");
    let Value::Object(ack) = left.stored("ack") else {
        panic!("the entry holds its acknowledgement: {:?}", left.entry)
    };
    assert_eq!(ack.get("acknowledges"), ready, "{ack:?}");
}

/// An acknowledgement whose append leaves no whole line is no event the lane recorded, and
/// no absence of the predecessor's readiness. The predecessor's `ready` event stands in the
/// log with its ordinal and no final line feed: the lane's snapshot finds it, and the
/// observer refuses the append of the `ack`, which would join that line. The case halts the
/// role with the status 2 by that refusal, ahead of its start: the entry holds no `ack` and
/// no `start`. A lane that turns the append's error into a wait that found no readiness
/// stores a null `ack` and fails the role by `started without the first role's readiness`,
/// with no halt. The lane's unlock hook notes one descriptor that was opened for append, the one
/// of the `ack` append, so the halt is that append's refusal: a lane whose snapshot turned the
/// `ready` line down by the same words would leave the same halt and the same log, through
/// descriptors opened for reading alone.
#[test]
fn an_acknowledgement_whose_append_left_no_whole_line_halts_the_role_ahead_of_the_case() {
    let following = profile(r#"{"after":"first"}"#, "{}");
    let torn = behind("role-ack-torn", following, counted, |bench| {
        publish(bench, "first", "ready");
        let log = log(bench);
        let text = fs::read_to_string(&log).expect("the log reads");
        fs::write(&log, text.trim_end_matches('\n')).expect("the log is written");
    });
    refused_whole(&torn);
    assert_eq!(torn.kinds(), ["ready"]);
    assert_eq!(torn.seen.appends, 1, "the descriptors opened for append");
    let names = ["ack", "start"].map(|name| torn.entry.get(name));
    assert_eq!(names, [None, None], "{:?}", torn.entry);
}
