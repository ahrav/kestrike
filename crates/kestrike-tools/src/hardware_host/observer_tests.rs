//! Each case writes its own log in a scratch directory and takes its lock alone. A case that expects an
//! attempt to pass beside a holder of its own reads a clock under which a refusal waits for the next
//! attempt. A case that expects an observer to have left its lock free gives the next observer a zero
//! limit, under which the first refused attempt ends as held with no sleep, so a lock left behind fails
//! the case. A case whose probe would block if a lock attempt blocked runs the probe under [`within`].

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, TryLockError};
use std::io::{self, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{EventError, Held, LOG_BYTES, Observer, ObserverError, settled};
use crate::hardware_host::probe::{DIRECTORY, Reaped, alone, childless, chosen, finished, sigchld};
use crate::hardware_host::within::{fifo, within};
use crate::hardware_host::{Clocks, System, reserve_host};
use crate::host_stop::{Delivered, Interrupted, Record, Signal};
use crate::json::{self, Integer, Object, Text, Value};
use crate::paths::tests::Scratch;

/// Clocks that give scripted monotonic readings in order, then `beyond` at each later read when it is
/// set, one nanosecond more each time unless `still` holds, record each reading, count the sleeps, and
/// run `on_sleep` at each sleep.
struct Scripted {
    readings: RefCell<VecDeque<u64>>,
    beyond: RefCell<Option<u64>>,
    still: std::cell::Cell<bool>,
    seen: RefCell<Vec<u64>>,
    sleeps: usize,
    on_sleep: Box<dyn FnMut(usize)>,
    on_reading: RefCell<Box<dyn FnMut(usize)>>,
    /// `monotonic_ns` keeps returning an error while `fail_at` equals `Some(seen.len())`: failed reads
    /// leave `seen` unchanged.
    fail_at: Option<usize>,
}

impl Scripted {
    /// Clocks that read `reading` at every read. Under a limit above zero no reading reaches the
    /// deadline, so an attempt that another holder refuses sleeps and is made again; under a zero limit
    /// the first refused attempt ends as held.
    fn constant(reading: u64) -> Self {
        let clocks = Self::new(&[]);
        *clocks.beyond.borrow_mut() = Some(reading);
        clocks.still.set(true);
        clocks
    }

    fn new(readings: &[u64]) -> Self {
        Self {
            readings: RefCell::new(readings.iter().copied().collect()),
            beyond: RefCell::new(None),
            still: std::cell::Cell::new(false),
            seen: RefCell::new(Vec::new()),
            sleeps: 0,
            on_sleep: Box::new(|_| {}),
            on_reading: RefCell::new(Box::new(|_| {})),
            fail_at: None,
        }
    }
}

impl Clocks for Scripted {
    fn monotonic_ns(&self) -> io::Result<u64> {
        if self.fail_at == Some(self.seen.borrow().len()) {
            return Err(io::Error::other("scripted clock failure"));
        }
        (self.on_reading.borrow_mut())(self.seen.borrow().len());
        let scripted = self.readings.borrow_mut().pop_front();
        let reading = scripted.unwrap_or_else(|| {
            let mut beyond = self.beyond.borrow_mut();
            let next = beyond.expect("the script holds a reading for every read");
            if !self.still.get() {
                *beyond = Some(next + 1);
            }
            next
        });
        self.seen.borrow_mut().push(reading);
        Ok(reading)
    }

    fn wall(&self) -> f64 {
        1_700_000_000.25
    }

    /// Each sleep between attempts lasts 50 ms.
    fn sleep(&mut self, _: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        assert_eq!(length, Duration::from_millis(50));
        assert!(self.sleeps < 10_000, "the wait ends within 10,000 sleeps");
        std::thread::sleep(Duration::from_millis(1));
        self.sleeps += 1;
        (self.on_sleep)(self.sleeps);
        Ok(())
    }
}

const READING: u64 = 123_456_789_012_345;
const LIMIT: Duration = Duration::from_secs(5);

fn observer(directory: &OsStr, episode: &str) -> Observer {
    limited(directory, episode, LIMIT)
}

fn limited(directory: &OsStr, episode: &str, limit: Duration) -> Observer {
    Observer::new(
        directory,
        OsStr::new(episode),
        Text::from("prof"),
        Text::from("fis"),
        limit,
    )
}

/// The kernel's node name, read from its file less the final line feed.
fn node() -> Text {
    let mut name = fs::read("/proc/sys/kernel/hostname").expect("the node name reads");
    if name.last() == Some(&b'\n') {
        name.pop();
    }
    Text::from_os(OsStr::from_bytes(&name))
}

fn experiment() -> Object {
    let mut fields = Object::new();
    fields.insert("experiment", Value::String(Text::from("EXP1")));
    fields.insert(
        "note",
        json::parse(r#"[1, 2.5, null, "\u00e9"]"#).expect("JSON"),
    );
    fields
}

/// An append writes one line of the event with its keys sorted, `, ` and `: ` between items, and the
/// readings it takes under the lock, two per append (one before the first attempt and one under the
/// lock: the first append's unlock leaves a copy of its descriptor in another case's fork no lock to
/// refuse the second append with), and returns that event; a field of the caller takes the place of
/// the member of the same key. A directory spelled with `//./` names the log by its pure path.
#[test]
fn an_append_writes_one_sorted_line_for_fixed_readings() {
    let scratch = Scratch::new("observer-append");
    let directory = scratch.0.join("deep/er");
    let mut slashed = directory.as_os_str().to_owned();
    slashed.push("//./");
    let log = directory.join("ep1.jsonl");
    assert_eq!(
        observer(&slashed, "ep1").path().map(Path::as_os_str),
        Some(log.as_os_str())
    );
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let event = observer(&slashed, "ep1")
        .append(&mut clocks, &mut record, "fault-start", experiment())
        .expect("the append succeeds")
        .expect("a log stands");
    let mut fields = Object::new();
    fields.insert("ordinal", Value::Integer(Integer::from(99u64)));
    observer(directory.as_os_str(), "ep1")
        .append(&mut clocks, &mut record, "fault-end", fields)
        .expect("the second append succeeds");
    let host = json::text(&Value::String(node()));
    let first = format!(
        "{{\"episode\": \"ep1\", \"experiment\": \"EXP1\", \"host\": {host}, \"kind\": \"fault-start\", \
         \"monotonic_ns\": 123456789012345, \"note\": [1, 2.5, null, \"\\u00e9\"], \"ordinal\": 1, \
         \"profile\": \"prof\", \"role\": \"fis\", \"wall_diagnostic\": 1700000000.25}}\n"
    );
    let second = format!(
        "{{\"episode\": \"ep1\", \"host\": {host}, \"kind\": \"fault-end\", \"monotonic_ns\": \
         123456789012345, \"ordinal\": 99, \"profile\": \"prof\", \"role\": \"fis\", \
         \"wall_diagnostic\": 1700000000.25}}\n"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the log reads"),
        first.clone() + &second
    );
    assert_eq!(json::line_sorted(&Value::Object(event)) + "\n", first);
    assert_eq!(clocks.seen.borrow().len(), 4);
}

/// A caller's `ordinal` takes the place of the assigned one, so it can repeat the ordinal the next
/// append assigns: two events of one log then both hold 2.
#[test]
fn a_caller_ordinal_can_repeat_an_assigned_one() {
    let scratch = Scratch::new("observer-repeat");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let observer = observer(scratch.0.as_os_str(), "e");
    let mut fields = Object::new();
    fields.insert("ordinal", Value::Integer(Integer::from(2u64)));
    observer
        .append(&mut clocks, &mut record, "x", fields)
        .expect("the first append succeeds");
    observer
        .append(&mut clocks, &mut record, "y", Object::new())
        .expect("the second append succeeds");
    let ordinals = ordinals(&observer.events(&mut clocks, &mut record).expect("reads"));
    assert_eq!(ordinals, ["2", "2"]);
}

/// `ordinals` preserves the order of `events` and returns each `ordinal` as JSON text. It requires
/// each event to be a JSON object with an `ordinal` field and panics on violations.
fn ordinals(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            Value::Object(event) => json::text(event.get("ordinal").expect("an ordinal")),
            other => panic!("an event is an object: {other:?}"),
        })
        .collect()
}

/// Runs in a child of [`created_files_take_mode_0644`] alone, under umask 0, and returns at once in any
/// other run: it makes a control file of mode 0666, the observer log by an append and `fis.lock` by a
/// reservation in the directory the child is given.
#[test]
fn mode_probe() {
    let Some(directory) = chosen("hardware_host::observer::tests::mode_probe") else {
        return;
    };
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o666)
        .open(directory.join("control"))
        .expect("the control is made");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    observer(directory.as_os_str(), "e")
        .append(
            &mut Scripted::constant(READING),
            &mut record,
            "x",
            Object::new(),
        )
        .expect("the append succeeds");
    let reservation = reserve_host(&directory).expect("the lock opens");
    assert!(reservation.is_some());
    finished(&directory);
}

/// The log and `fis.lock` are made with mode 0644: a child under umask 0 makes both beside a control
/// of mode 0666, whose mode shows that neither the umask nor a default ACL of the directory lessens
/// what a creation asks.
#[test]
fn created_files_take_mode_0644() {
    let scratch = Scratch::new("observer-modes");
    alone(
        "hardware_host::observer::tests::mode_probe",
        &scratch.0,
        Some("umask 0"),
    );
    let mode = |name: &str| {
        fs::metadata(scratch.0.join(name))
            .unwrap_or_else(|error| panic!("{name} stands: {error}"))
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("control"), 0o666);
    assert_eq!(mode("e.jsonl"), 0o644);
    assert_eq!(mode("fis.lock"), 0o644);
}

/// [`a_failed_partial_append_leaves_a_torn_line`] runs `torn_line_probe` as the child's only test,
/// with `SIGXFSZ` ignored and a soft file size limit of 512 bytes. Both fixture events carry the
/// one-byte `host` value `h`, so the first line fits under the limit. The append whose write fails
/// runs beside [`heir`]'s child, started at the append's reading under its lock, and the lock reads
/// free behind the failure while that child stands.
#[test]
fn torn_line_probe() {
    let Some(directory) = chosen("hardware_host::observer::tests::torn_line_probe") else {
        return;
    };
    let log = directory.join("e.jsonl");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let observer = observer(directory.as_os_str(), "e");
    let mut first = Object::new();
    first.insert("host", Value::String(Text::from("h")));
    observer
        .append(&mut clocks, &mut record, "ready", first)
        .expect("the first append fits under the limit");
    let before = fs::read(&log).expect("reads");
    let mut fields = Object::new();
    fields.insert("host", Value::String(Text::from("h")));
    fields.insert("pad", Value::String(Text::from("p".repeat(4000).as_str())));
    let mut expected = Object::new();
    for (key, value) in [
        ("episode", Value::String(Text::from("e"))),
        ("ordinal", Value::Integer(Integer::from(2u64))),
        ("profile", Value::String(Text::from("prof"))),
        ("role", Value::String(Text::from("fis"))),
        ("kind", Value::String(Text::from("x"))),
        ("monotonic_ns", Value::Integer(Integer::from(READING))),
        ("wall_diagnostic", Value::Float(1_700_000_000.25)),
    ] {
        expected.insert(key, value);
    }
    for (key, value) in fields.iter() {
        expected.insert(key.clone(), value.clone());
    }
    let line = json::line_sorted(&Value::Object(expected)) + "\n";
    let (appended, child) = beside_a_copy(&log, 1, |clocks| {
        observer.append(clocks, &mut record, "x", fields)
    });
    match appended {
        Err(ObserverError::Write(error)) => assert_eq!(error.raw_os_error(), Some(libc::EFBIG)),
        other => panic!("the write fails with EFBIG: {other:?}"),
    }
    assert!(free(&log), "the failed write left its lock free");
    let after = fs::read(&log).expect("reads");
    let tail = after
        .strip_prefix(before.as_slice())
        .expect("the earlier event stands");
    assert!(
        !tail.is_empty() && tail.len() < line.len(),
        "{}",
        tail.len()
    );
    assert_eq!(tail, &line.as_bytes()[..tail.len()]);
    assert!(matches!(
        observer.events(&mut clocks, &mut record),
        Err(ObserverError::Malformed { .. })
    ));
    assert!(matches!(
        observer.ready(
            &mut clocks,
            &mut record,
            &Text::from("fis"),
            &Value::Integer(Integer::from(0u64))
        ),
        Err(ObserverError::Malformed { .. })
    ));
    assert!(matches!(
        observer.append(&mut clocks, &mut record, "y", Object::new()),
        Err(ObserverError::Unterminated { .. })
    ));
    assert_eq!(fs::read(&log).expect("reads"), after);
    drop(child);
    left_to_the_close(&directory.join("control.jsonl"));
    finished(&directory);
}

/// When the soft file size limit cuts the second append's line short, `Observer::append` returns
/// [`ObserverError::Write`] with `EFBIG`, and the log holds the first event and a strict prefix of
/// the second line. Both `events` and `ready` return [`ObserverError::Malformed`] on that log, and a
/// third append returns [`ObserverError::Unterminated`], since the torn line ends with no line
/// feed, and leaves the bytes as they stand. The child ignores
/// `SIGXFSZ`, so the write past the limit returns `EFBIG`. The failed write leaves its lock free
/// beside a child that holds a copy of the append's descriptor; the control is [`left_to_the_close`].
#[test]
fn a_failed_partial_append_leaves_a_torn_line() {
    let scratch = Scratch::new("observer-torn");
    alone(
        "hardware_host::observer::tests::torn_line_probe",
        &scratch.0,
        Some("trap '' XFSZ; ulimit -f 1"),
    );
    let log = fs::read(scratch.0.join("e.jsonl")).expect("the child made the log");
    assert_eq!(log.len(), 512);
}

/// The ordinal counts the lines another writer left that are not blank between `\n`, a U+2028 inside a
/// string included, while a read splits at every one of Python's line boundaries, so a log whose one
/// line holds a raw U+2028 inside a string refuses the read.
#[test]
fn an_ordinal_follows_the_nonblank_lines_of_another_writer() {
    let scratch = Scratch::new("observer-behind");
    let log = scratch.0.join("ep2.jsonl");
    fs::write(
        &log,
        b"{\"a\": 1}\r\n\n   \r{\"b\": 2}\r{\"c\": \"\xe2\x80\xa8\"}\n",
    )
    .expect("written");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let observer = observer(scratch.0.as_os_str(), "ep2");
    let event = observer
        .append(&mut clocks, &mut record, "stop", Object::new())
        .expect("the append succeeds")
        .expect("a log stands");
    assert_eq!(
        event.get("ordinal"),
        Some(&Value::Integer(Integer::from(4u64)))
    );
    fs::write(&log, b"{\"c\": \"\xe2\x80\xa8\"}\n").expect("written");
    let refused = observer
        .events(&mut clocks, &mut record)
        .expect_err("a read refuses");
    let path = log.display();
    assert!(
        refused
            .to_string()
            .starts_with(&format!("the observer log {path} is malformed: ")),
        "{refused}"
    );
}

/// A read skips an empty line alone: a line of spaces is no JSON value and refuses the read, while an
/// append skips it.
#[test]
fn a_read_refuses_a_line_of_spaces_that_an_append_skips() {
    let scratch = Scratch::new("observer-spaces");
    fs::write(scratch.0.join("e.jsonl"), "{\"a\": 1}\n \n\n").expect("written");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let observer = observer(scratch.0.as_os_str(), "e");
    assert!(matches!(
        observer.events(&mut clocks, &mut record),
        Err(ObserverError::Malformed { .. })
    ));
    let event = observer
        .append(&mut clocks, &mut record, "x", Object::new())
        .expect("the append succeeds")
        .expect("a log stands");
    assert_eq!(
        event.get("ordinal"),
        Some(&Value::Integer(Integer::from(2u64)))
    );
}

/// A read gives each event in order, each line's JSON value as the line spells it, across `\r\n`, a
/// U+0085 boundary and an empty line between two events.
#[test]
fn a_read_gives_every_event_in_order() {
    let scratch = Scratch::new("observer-read");
    fs::write(
        scratch.0.join("e.jsonl"),
        "{\"a\": 1}\r\n[2]\u{85}4\n\n\"three\"\n",
    )
    .expect("written");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let events = observer(scratch.0.as_os_str(), "e")
        .events(&mut Scripted::constant(READING), &mut record)
        .expect("the read succeeds");
    let expected =
        ["{\"a\": 1}", "[2]", "4", "\"three\""].map(|text| json::parse(text).expect("JSON"));
    assert_eq!(events, expected);
}

/// A log that holds text and does not end at a line boundary refuses an append by the error of
/// an unterminated log and keeps its bytes: a whole event without its line feed, a cut event, and
/// a last line of blanks. The refusal is by the line's end and not by what the joined line would
/// be: an append that writes behind a whole or a cut event joins the two on one line, which is
/// no JSON, so the judge can read no event of the log again, and a last line of blanks is
/// refused as well, though an event behind blanks would parse. The same event behind a
/// line feed, behind a carriage return and a line feed, and behind a lone carriage return, each
/// of which the log's reads take as a line's end, takes the append as its second event.
#[test]
fn an_append_after_an_unterminated_line_is_refused_and_writes_nothing() {
    let scratch = Scratch::new("observer-unterminated");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    for (episode, earlier) in [
        ("whole", "{\"a\": 1}"),
        ("cut", "{\"a\": 1}\n{\"b\""),
        ("blank", "{\"a\": 1}\n  "),
    ] {
        let log = scratch.0.join(format!("{episode}.jsonl"));
        fs::write(&log, earlier).expect("written");
        let observer = observer(scratch.0.as_os_str(), episode);
        let refused = observer.append(&mut clocks, &mut record, "x", Object::new());
        let sentence = format!(
            "the observer log {} ends in a line that no line feed ends",
            log.display()
        );
        match refused {
            Err(error @ ObserverError::Unterminated { .. }) => {
                assert_eq!(error.to_string(), sentence, "{episode}");
            }
            other => panic!("{episode}: the append is refused: {other:?}"),
        }
        let kept = fs::read_to_string(&log).expect("reads");
        assert_eq!(kept, earlier, "{episode}");
    }
    for (episode, end) in [("fed", "\n"), ("both", "\r\n"), ("returned", "\r")] {
        let earlier = format!("{{\"a\": 1}}{end}");
        let log = scratch.0.join(format!("{episode}.jsonl"));
        fs::write(&log, &earlier).expect("written");
        let observer = observer(scratch.0.as_os_str(), episode);
        let event = observer
            .append(&mut clocks, &mut record, "x", Object::new())
            .expect("the append succeeds")
            .expect("a log stands");
        let second = Value::Integer(Integer::from(2u64));
        assert_eq!(event.get("ordinal"), Some(&second), "{episode}");
        let line = json::line_sorted(&Value::Object(event)) + "\n";
        let written = fs::read_to_string(&log).expect("reads");
        assert_eq!(written, format!("{earlier}{line}"), "{episode}");
        let read = observer.events(&mut clocks, &mut record);
        assert_eq!(read.expect("reads").len(), 2, "{episode}");
    }
}

/// The event object consumes one level of `json::MAX_DEPTH`, leaving `json::MAX_DEPTH - 1` levels for
/// each field value.
#[test]
fn an_append_refuses_a_field_that_would_nest_the_line_past_the_reader_limit() {
    let array = |value| Value::Array(vec![Value::Null, value]);
    let object = |value| {
        let mut members = Object::new();
        members.insert("k", value);
        Value::Object(members)
    };
    let scratch = Scratch::new("observer-depth");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let deep = |wrap: fn(Value) -> Value, depth: usize| {
        let mut fields = Object::new();
        fields.insert("a", Value::Integer(Integer::from(1u64)));
        fields.insert("deep", (0..depth).fold(Value::Null, |value, _| wrap(value)));
        fields
    };
    for (episode, wrap) in [("array", array as fn(Value) -> Value), ("object", object)] {
        let log = scratch.0.join(format!("{episode}.jsonl"));
        let observer = observer(scratch.0.as_os_str(), episode);
        observer
            .append(
                &mut clocks,
                &mut record,
                "x",
                deep(wrap, json::MAX_DEPTH - 1),
            )
            .expect("the deepest field is written");
        assert_eq!(
            observer
                .events(&mut clocks, &mut record)
                .expect("reads")
                .len(),
            1
        );
        let before = fs::read(&log).expect("reads");
        match observer.append(&mut clocks, &mut record, "x", deep(wrap, json::MAX_DEPTH)) {
            Err(ObserverError::Depth { key }) => assert_eq!(key, Text::from("deep")),
            other => panic!("the field is refused: {other:?}"),
        }
        assert_eq!(fs::read(&log).expect("reads"), before);
        observer
            .append(&mut clocks, &mut record, "x", Object::new())
            .expect("a shallow append succeeds");
    }
    let fresh = scratch.0.join("fresh");
    let refused = limited(fresh.as_os_str(), "e", LIMIT).append(
        &mut Scripted::new(&[]),
        &mut record,
        "x",
        deep(array, json::MAX_DEPTH),
    );
    assert!(
        matches!(refused, Err(ObserverError::Depth { .. })),
        "{refused:?}"
    );
    assert!(!fresh.exists());
    limited(fresh.as_os_str(), "e", LIMIT)
        .append(&mut clocks, &mut record, "x", Object::new())
        .expect("the control append succeeds");
    assert!(fresh.join("e.jsonl").exists());
}

/// A FIFO at the log's name refuses the append with `ESPIPE`, the error of a log that is no
/// regular file, before the lock, so the append does not wait on the FIFO and leaves no lock held.
#[test]
fn an_append_refuses_a_fifo_at_the_log_name() {
    let scratch = Scratch::new("observer-fifo");
    let pipe = scratch.0.join("e.jsonl");
    fifo(&pipe);
    let directory = scratch.0.clone();
    let refused = within("an append to a FIFO", move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        observer(directory.as_os_str(), "e")
            .append(&mut Scripted::new(&[]), &mut record, "x", Object::new())
            .map(drop)
    });
    match refused {
        Err(ObserverError::Open(error)) => assert_eq!(error.raw_os_error(), Some(libc::ESPIPE)),
        other => panic!("the FIFO is refused: {other:?}"),
    }
    let probe = File::options()
        .read(true)
        .write(true)
        .open(&pipe)
        .expect("the FIFO opens for reading and writing");
    probe.try_lock().expect("no lock of the FIFO is held");
}

/// A FIFO with no writer at the log's name refuses a read with `ESPIPE`, the error of a log that
/// is no regular file, inside the bound: a read that opens the name with a blocking open waits
/// for a writer, and the bound fails the case. A directory there is refused at the open with
/// `EISDIR`.
#[test]
fn a_read_refuses_a_fifo_or_a_directory_at_the_log_name_and_waits_for_no_writer() {
    let scratch = Scratch::new("observer-read-kind");
    fifo(&scratch.0.join("pipe.jsonl"));
    fs::create_dir(scratch.0.join("held.jsonl")).expect("made");
    for (episode, errno) in [("pipe", libc::ESPIPE), ("held", libc::EISDIR)] {
        let directory = scratch.0.clone();
        let refused = within("a read of a log that is no regular file", move || {
            let delivered = Delivered::new();
            let mut record = Record::new(&delivered);
            observer(directory.as_os_str(), episode)
                .events(&mut Scripted::new(&[]), &mut record)
                .map(drop)
        });
        match refused {
            Err(ObserverError::Open(error)) => {
                assert_eq!(error.raw_os_error(), Some(errno), "{episode}");
            }
            other => panic!("{episode}: the log is refused at its open: {other:?}"),
        }
    }
}

/// A malformed line refuses a read with a sentence that names the log, and refuses an append, which
/// then writes nothing; the same log without that line takes the append.
#[test]
fn a_malformed_line_refuses_a_read_and_an_append() {
    let scratch = Scratch::new("observer-malformed");
    let log = scratch.0.join("ep3.jsonl");
    fs::write(&log, "{\"a\": 1}\n{oops\n").expect("written");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let observer = observer(scratch.0.as_os_str(), "ep3");
    let refused = observer
        .events(&mut clocks, &mut record)
        .expect_err("the read refuses");
    assert_eq!(
        refused.to_string(),
        format!(
            "the observer log {} is malformed: expected a key at byte 1",
            log.display()
        )
    );
    let refused = observer
        .append(&mut clocks, &mut record, "stop", Object::new())
        .expect_err("the append refuses");
    assert!(matches!(refused, ObserverError::Line { .. }), "{refused:?}");
    assert_eq!(
        fs::read_to_string(&log).expect("reads"),
        "{\"a\": 1}\n{oops\n"
    );
    fs::write(&log, "{\"a\": 1}\n").expect("written");
    observer
        .append(&mut clocks, &mut record, "stop", Object::new())
        .expect("the control append succeeds");
    assert_ne!(fs::read_to_string(&log).expect("reads"), "{\"a\": 1}\n");
}

/// A byte outside UTF-8 inside a string of the log refuses a read and an append, and the append writes
/// nothing; the same log in UTF-8 reads.
#[test]
fn a_log_outside_utf8_refuses_a_read_and_an_append() {
    let scratch = Scratch::new("observer-undecodable");
    let log = scratch.0.join("e.jsonl");
    fs::write(&log, b"{\"a\": \"\xff\"}\n").expect("written");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let observer = observer(scratch.0.as_os_str(), "e");
    assert!(matches!(
        observer.events(&mut clocks, &mut record),
        Err(ObserverError::Undecodable { .. })
    ));
    assert!(matches!(
        observer.append(&mut clocks, &mut record, "x", Object::new()),
        Err(ObserverError::Undecodable { .. })
    ));
    assert_eq!(fs::read(&log).expect("reads"), b"{\"a\": \"\xff\"}\n");
    fs::write(&log, "{\"a\": \"\u{ff}\"}\n").expect("written");
    assert_eq!(
        observer
            .events(&mut clocks, &mut record)
            .expect("reads")
            .len(),
        1
    );
}

/// A link at the log's name refuses the read and the append with `ELOOP`, and the append writes nothing
/// through it; an append to the link's target by its own name writes there.
#[test]
fn a_link_at_the_log_name_is_refused() {
    let scratch = Scratch::new("observer-link");
    let target = scratch.0.join("target.jsonl");
    fs::write(&target, "").expect("written");
    symlink("target.jsonl", scratch.0.join("link.jsonl")).expect("linked");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let link = observer(scratch.0.as_os_str(), "link");
    for refused in [
        link.events(&mut clocks, &mut record).map(drop),
        link.append(&mut clocks, &mut record, "x", Object::new())
            .map(drop),
    ] {
        match refused {
            Err(ObserverError::Open(error)) => assert_eq!(error.raw_os_error(), Some(libc::ELOOP)),
            other => panic!("the link is refused: {other:?}"),
        }
    }
    assert_eq!(fs::read_to_string(&target).expect("reads"), "");
    observer(scratch.0.as_os_str(), "target")
        .append(&mut clocks, &mut record, "x", Object::new())
        .expect("the control append succeeds");
    assert_ne!(fs::read_to_string(&target).expect("reads"), "");
}

/// An absent log gives no events and makes no file; an empty directory text names no log, gives no
/// events and no append, and makes nothing, while the same append under a directory makes the log.
#[test]
fn an_absent_log_and_no_log_give_nothing() {
    let scratch = Scratch::new("observer-absent");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::new(&[]);
    let absent = observer(scratch.0.as_os_str(), "none");
    assert_eq!(absent.events(&mut clocks, &mut record).expect("reads"), []);
    assert!(!scratch.0.join("none.jsonl").exists());
    let none = observer(OsStr::new(""), "none");
    assert_eq!(none.path(), None);
    assert_eq!(none.events(&mut clocks, &mut record).expect("reads"), []);
    assert_eq!(
        none.append(&mut clocks, &mut record, "x", Object::new())
            .expect("no log is no error"),
        None
    );
    assert!(clocks.seen.borrow().is_empty());
    let mut clocks = Scripted::constant(READING);
    absent
        .append(&mut clocks, &mut record, "x", Object::new())
        .expect("the control append succeeds");
    assert!(scratch.0.join("none.jsonl").exists());
}

/// Holds an exclusive lock of `path` through an open file description of its own. The lock lasts while
/// a descriptor of that description stays open, or until an unlock through any of them. A child forked
/// by another test can keep the lock alive until `exec`.
fn holder(path: &Path) -> File {
    let file = opened(path);
    file.lock().expect("the holder locks");
    file
}

fn opened(path: &Path) -> File {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .expect("the holder opens")
}

/// A lock holder shared by a probe and the test thread; the probe takes it at a scripted sleep. When
/// the case ends, including on a [`within`] timeout, `Shared::drop` attempts to unlock any remaining
/// `File`, then drops it.
struct Shared(Arc<Mutex<Option<File>>>);

impl Shared {
    fn new(file: File) -> Self {
        Self(Arc::new(Mutex::new(Some(file))))
    }

    fn handle(&self) -> Arc<Mutex<Option<File>>> {
        Arc::clone(&self.0)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        if let Some(file) = take(&self.0) {
            let _ = file.unlock();
        }
    }
}

fn take(shared: &Mutex<Option<File>>) -> Option<File> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
}

/// A shared holder lets a read pass at its first attempt and holds an append off until the deadline,
/// so an append's lock is exclusive and a read's shared.
#[test]
fn a_shared_holder_admits_a_read_and_holds_off_an_append() {
    let scratch = Scratch::new("observer-shared");
    let log = scratch.0.join("e.jsonl");
    let shared = opened(&log);
    shared.lock_shared().expect("the holder locks");
    let directory: OsString = scratch.0.as_os_str().to_owned();
    let (events, sleeps, appended) =
        within("a read and an append beside a shared holder", move || {
            let delivered = Delivered::new();
            let mut record = Record::new(&delivered);
            let observer = observer(&directory, "e");
            let mut clocks = Scripted::constant(READING);
            let events = observer
                .events(&mut clocks, &mut record)
                .map_err(|error| error.to_string());
            let limit = u64::try_from(LIMIT.as_nanos()).expect("the limit fits");
            let mut held = Scripted::new(&[READING, READING + limit]);
            let appended = observer.append(&mut held, &mut record, "x", Object::new());
            (
                events,
                clocks.sleeps,
                matches!(appended, Err(ObserverError::Held { .. })),
            )
        });
    assert_eq!(events.expect("reads"), []);
    assert_eq!(sleeps, 0);
    assert!(appended);
    assert_eq!(fs::read_to_string(&log).expect("reads"), "");
}

#[derive(Default)]
struct Turns {
    turn: Mutex<Turn>,
    moved: Condvar,
}

#[derive(Default)]
struct Turn {
    /// Appends returned plus writers ended.
    returned: usize,
    remaining: usize,
    waiting: usize,
    stuck: bool,
}

const STUCK: &str =
    "every remaining writer waits behind a refused attempt: a lock outlived its append";

impl Turns {
    fn of(writers: usize) -> Arc<Self> {
        let turns = Self::default();
        turns.turn().remaining = writers;
        Arc::new(turns)
    }

    fn turn(&self) -> MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn returned(&self, ended: bool) -> usize {
        let mut turn = self.turn();
        turn.returned += 1;
        turn.remaining -= usize::from(ended);
        turn.waiting = 0;
        self.moved.notify_all();
        turn.returned
    }

    /// Blocks until the count differs from `seen`, the count the caller read before its refused
    /// attempt.
    ///
    /// # Panics
    ///
    /// Panics with [`STUCK`] in each waiting writer once every remaining writer waits.
    fn refused(&self, seen: usize) -> usize {
        let mut turn = self.turn();
        if turn.returned == seen {
            turn.waiting += 1;
            if turn.waiting == turn.remaining {
                turn.stuck = true;
                self.moved.notify_all();
            }
            while turn.returned == seen && !turn.stuck {
                turn = self
                    .moved
                    .wait(turn)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
        let (stuck, returned) = (turn.stuck, turn.returned);
        drop(turn);
        assert!(!stuck, "{STUCK}");
        returned
    }
}

struct Writer {
    turns: Arc<Turns>,
    seen: Cell<usize>,
}

impl Writer {
    fn refused(&self) {
        self.seen.set(self.turns.refused(self.seen.get()));
    }

    fn returned(&self) {
        self.seen.set(self.turns.returned(false));
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.turns.returned(true);
    }
}

fn written(
    directory: &OsStr,
    writers: usize,
    appends: usize,
) -> Vec<std::thread::Result<Result<(), String>>> {
    let turns = Turns::of(writers);
    let started: Vec<_> = (0..writers)
        .map(|_| {
            let directory = directory.to_owned();
            let writer = Writer {
                turns: Arc::clone(&turns),
                seen: Cell::new(0),
            };
            std::thread::spawn(move || {
                let delivered = Delivered::new();
                let mut record = Record::new(&delivered);
                let observer = observer(&directory, "e");
                let writer = Rc::new(writer);
                let mut clocks = Scripted::constant(READING);
                let refused = Rc::clone(&writer);
                clocks.on_sleep = Box::new(move |_| refused.refused());
                (0..appends).try_for_each(|_| {
                    let appended = observer
                        .append(&mut clocks, &mut record, "x", Object::new())
                        .map(drop)
                        .map_err(|error| error.to_string());
                    writer.returned();
                    appended
                })
            })
        })
        .collect();
    started.into_iter().map(|writer| writer.join()).collect()
}

#[test]
fn writers_at_once_give_each_ordinal_once() {
    let scratch = Scratch::new("observer-writers");
    let directory = scratch.0.as_os_str().to_owned();
    for writer in written(&directory, 8, 25) {
        writer
            .expect("the writer ends")
            .expect("each append succeeds");
    }
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let ordinals = ordinals(
        &observer(&directory, "e")
            .events(&mut System, &mut record)
            .expect("reads"),
    );
    let expected: Vec<String> = (1..=200).map(|ordinal: u32| ordinal.to_string()).collect();
    assert_eq!(ordinals, expected);
}

#[test]
fn writers_behind_a_lock_that_no_append_holds_end_as_stuck() {
    let scratch = Scratch::new("observer-stuck");
    let log = scratch.0.join("e.jsonl");
    let _held = Shared::new(holder(&log));
    let directory = scratch.0.as_os_str().to_owned();
    let ended = within("two writers behind a held lock", move || {
        written(&directory, 2, 1)
    });
    for writer in ended {
        let panic = writer.expect_err("the writer panics");
        let sentence = panic.downcast_ref::<String>().map(String::as_str);
        assert_eq!(
            sentence.or(panic.downcast_ref::<&str>().copied()),
            Some(STUCK)
        );
    }
    assert_eq!(fs::read_to_string(&log).expect("reads"), "");
}

/// A lock freed before the limit is taken: the wait reads the clock once before the first attempt and
/// once after each refusal, sleeps after each refusal under the deadline, and the append then counts
/// the lines under its lock, the holder's line written while it held the lock included, and takes its
/// own reading. The holder unlocks through `flock`, which frees the lock for every copy of its
/// descriptor, so the wait sleeps exactly twice.
#[test]
fn a_lock_freed_before_the_limit_is_taken() {
    let scratch = Scratch::new("observer-freed");
    let held = Shared::new(holder(&scratch.0.join("e.jsonl")));
    let handle = held.handle();
    let directory = scratch.0.clone();
    let (event, seen, sleeps) = within("the wait for a freed lock", move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut clocks = Scripted::new(&[1_000, 2_000, 3_000]);
        *clocks.beyond.borrow_mut() = Some(4_000);
        clocks.on_sleep = Box::new(move |sleeps| {
            if sleeps == 2
                && let Some(mut file) = take(&handle)
            {
                file.write_all(b"{\"a\": 1}\n").expect("the holder writes");
                file.unlock().expect("the holder unlocks");
            }
        });
        let event = observer(directory.as_os_str(), "e")
            .append(&mut clocks, &mut record, "x", Object::new())
            .map_err(|error| error.to_string());
        let seen = clocks.seen.borrow().clone();
        (event, seen, clocks.sleeps)
    });
    let event = event.expect("the append succeeds").expect("a log stands");
    assert_eq!(sleeps, 2);
    assert_eq!(seen.len(), sleeps + 2);
    assert_eq!(seen[..3], [1_000, 2_000, 3_000]);
    let last = *seen.last().expect("a reading under the lock");
    assert_eq!(
        event.get("monotonic_ns"),
        Some(&Value::Integer(Integer::from(last)))
    );
    assert_eq!(
        event.get("ordinal"),
        Some(&Value::Integer(Integer::from(2u64)))
    );
}

/// The readings of one held wait of an observer of `limit`: whether it ended held with `EWOULDBLOCK`
/// and `limit`, its sentence, its sleeps and the readings the script had left.
fn held_wait(
    directory: PathBuf,
    limit: Duration,
    readings: Vec<u64>,
) -> (bool, String, usize, usize) {
    within("a held wait", move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut clocks = Scripted::new(&readings);
        let refused = limited(directory.as_os_str(), "e", limit)
            .events(&mut clocks, &mut record)
            .expect_err("the wait ends");
        let held = matches!(
            &refused,
            ObserverError::Held { errno, limit: named, .. }
                if *errno == libc::EWOULDBLOCK && *named == limit
        );
        let left = clocks.readings.borrow().len();
        (held, refused.to_string(), clocks.sleeps, left)
    })
}

/// A lock held past the limit ends the wait at the first reading at or past the first reading plus
/// the limit, and a reading one nanosecond before it sleeps and tries again, for a limit of 5 s and of
/// 2 s alike; the error names the refusal's `EWOULDBLOCK` and the limit in Python's float form.
#[test]
fn a_lock_held_past_the_limit_ends_at_the_deadline() {
    let scratch = Scratch::new("observer-held");
    let log = scratch.0.join("e.jsonl");
    let _held = holder(&log);
    let start = 100_000_000_000;
    for (seconds, text) in [(5, "5.0"), (2, "2.0")] {
        let limit = Duration::from_secs(seconds);
        let nanoseconds = seconds * 1_000_000_000;
        let readings = vec![start, start + nanoseconds - 1, start + nanoseconds];
        let (held, sentence, sleeps, left) = held_wait(scratch.0.clone(), limit, readings);
        assert!(held, "{sentence}");
        assert_eq!(sleeps, 1);
        assert_eq!(left, 0);
        assert_eq!(
            sentence,
            format!(
                "the observer log {} stayed locked for {text} s",
                log.display()
            )
        );
    }
}

/// When the clock reads one nanosecond before the deadline after a refused attempt, the observer
/// sleeps once; the holder unlocks during that sleep, and the next attempt takes the lock past the
/// deadline with no further reading.
#[test]
fn a_lock_freed_during_the_sleep_that_crosses_the_deadline_is_taken() {
    let scratch = Scratch::new("observer-late");
    let held = Shared::new(holder(&scratch.0.join("e.jsonl")));
    let handle = held.handle();
    let directory = scratch.0.clone();
    let limit = u64::try_from(LIMIT.as_nanos()).expect("the limit fits");
    let (read, sleeps, seen) = within("a take past the deadline", move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut clocks = Scripted::new(&[READING, READING + limit - 1]);
        clocks.on_sleep = Box::new(move |_| {
            if let Some(file) = take(&handle) {
                file.unlock().expect("the holder unlocks");
            }
        });
        let read = observer(directory.as_os_str(), "e")
            .events(&mut clocks, &mut record)
            .map_err(|error| error.to_string());
        let seen = clocks.seen.borrow().len();
        (read, clocks.sleeps, seen)
    });
    assert_eq!(read.expect("the lock is taken"), []);
    assert_eq!(sleeps, 1);
    assert_eq!(seen, 2);
}

thread_local! {
    /// What [`copied`] found at a read's unlock: the offset of the log's descriptor, the log's
    /// length, and whether an exclusive attempt through another descriptor was refused.
    static AT_UNLOCK: Cell<Option<(u64, u64, bool)>> = const { Cell::new(None) };
}

/// The unlock of [`a_read_copies_the_log_under_its_lock`]: it records where the log's descriptor
/// stands and whether the lock is still held, then unlocks.
fn copied(file: &File) -> io::Result<()> {
    let mut log = file;
    let at = log.stream_position()?;
    let length = file.metadata()?.len();
    let probe = File::open(fs::read_link(format!(
        "/proc/self/fd/{}",
        file.as_raw_fd()
    ))?)?;
    let held = matches!(probe.try_lock(), Err(TryLockError::WouldBlock));
    AT_UNLOCK.with(|found| found.set(Some((at, length, held))));
    file.unlock()
}

/// `events` holds its shared lock for as long as it copies the log, from ahead of the copy's first
/// byte to behind its last. The case holds the log's exclusive lock when the read starts, so the
/// read's first attempt is refused and it sleeps; in that sleep the case appends a second event
/// through its own descriptor and frees its lock. The read returns both events: it took its lock
/// ahead of its copy, where a read that copies first returns the first event alone. At the read's
/// unlock, the unlock in the observer's place finds the log's descriptor at the log's end and an
/// exclusive attempt through another descriptor refused: the copy ended under the lock, where a
/// read that lets the lock go ahead of the copy stands at the log's start there.
#[test]
fn a_read_copies_the_log_under_its_lock() {
    let scratch = Scratch::new("observer-read-locked");
    let log = scratch.0.join("e.jsonl");
    fs::write(&log, "{\"a\": 1}\n").expect("written");
    let holder = File::options()
        .append(true)
        .open(&log)
        .expect("the log opens");
    holder.try_lock().expect("the case takes the lock");
    let mut clocks = Scripted::constant(READING);
    clocks.on_sleep = Box::new(move |sleeps| {
        if sleeps == 1 {
            (&holder)
                .write_all(b"{\"b\": 2}\n")
                .expect("the case appends");
            holder.unlock().expect("the case frees its lock");
        }
    });
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let read = observer(scratch.0.as_os_str(), "e")
        .unlocking(copied)
        .events(&mut clocks, &mut record)
        .expect("the read succeeds");
    let expected = ["{\"a\": 1}", "{\"b\": 2}"].map(|text| json::parse(text).expect("JSON"));
    assert_eq!(read, expected);
    assert_eq!(clocks.sleeps, 1);
    let length = fs::metadata(&log).expect("the log stands").len();
    assert_eq!(AT_UNLOCK.with(Cell::take), Some((length, length, true)));
}

/// Under a zero limit, `events` reads a free log after one clock reading and no sleep, and returns
/// `Held` immediately if the first lock attempt fails.
/// The holder unlocks during the clock reading that reaches the deadline, and the wait still ends
/// `Held`: `events` makes its one lock attempt before that reading.
#[test]
fn a_zero_limit_makes_one_attempt() {
    let scratch = Scratch::new("observer-zero");
    let log = scratch.0.join("e.jsonl");
    fs::write(&log, "{\"a\": 1}\n").expect("written");
    let directory = scratch.0.clone();
    let (read, sleeps) = within("a read under a zero limit", move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut clocks = Scripted::new(&[READING]);
        let read = limited(directory.as_os_str(), "e", Duration::ZERO)
            .events(&mut clocks, &mut record)
            .map(|events| events.len())
            .map_err(|error| error.to_string());
        (read, clocks.sleeps)
    });
    assert_eq!(read.expect("the free log reads"), 1);
    assert_eq!(sleeps, 0);
    let held = Shared::new(holder(&log));
    let handle = held.handle();
    let directory = scratch.0.clone();
    let (ended_held, sleeps, left) = within("a held wait under a zero limit", move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut clocks = Scripted::new(&[READING, READING]);
        *clocks.on_reading.borrow_mut() = Box::new(move |given| {
            if given == 1
                && let Some(file) = take(&handle)
            {
                file.unlock().expect("the holder unlocks");
            }
        });
        let refused = limited(directory.as_os_str(), "e", Duration::ZERO)
            .events(&mut clocks, &mut record)
            .map(drop);
        let left = clocks.readings.borrow().len();
        (
            matches!(refused, Err(ObserverError::Held { .. })),
            clocks.sleeps,
            left,
        )
    });
    assert!(
        ended_held,
        "the wait ends held beside a lock freed at its last reading"
    );
    assert_eq!((sleeps, left), (0, 0));
}

/// The observer immediately returns [`ObserverError::Clock`] if any of three clock readings fails:
/// the one before the first attempt, the one after a refused attempt, and an append's reading under
/// its lock. That append leaves the log's bytes unchanged and its lock free.
#[test]
fn a_failed_clock_reading_is_a_clock_error() {
    let scratch = Scratch::new("observer-clock");
    let log = scratch.0.join("e.jsonl");
    fs::write(&log, "{\"a\": 1}\n").expect("written");
    let clock_error = |directory: PathBuf, fail_at: usize, readings: Vec<u64>, append: bool| {
        within("a wait whose clock fails", move || {
            let delivered = Delivered::new();
            let mut record = Record::new(&delivered);
            let mut clocks = Scripted::new(&readings);
            clocks.fail_at = Some(fail_at);
            let observer = observer(directory.as_os_str(), "e");
            let result = if append {
                observer
                    .append(&mut clocks, &mut record, "x", Object::new())
                    .map(drop)
            } else {
                observer.events(&mut clocks, &mut record).map(drop)
            };
            (
                matches!(result, Err(ObserverError::Clock(_))),
                clocks.sleeps,
            )
        })
    };
    assert_eq!(clock_error(scratch.0.clone(), 0, vec![], false), (true, 0));
    assert_eq!(
        clock_error(scratch.0.clone(), 1, vec![READING], true),
        (true, 0)
    );
    assert_eq!(fs::read_to_string(&log).expect("reads"), "{\"a\": 1}\n");
    assert!(free(&log), "the append left its lock free");
    let _held = holder(&log);
    assert_eq!(
        clock_error(scratch.0.clone(), 1, vec![READING], false),
        (true, 0)
    );
}

/// A deadline past the range of `u64` stands whole: a first reading one second below the top of the
/// range and a limit of 5 s leave a reading at the top of the range below the deadline, so the wait
/// sleeps and takes the lock once the holder frees it.
#[test]
fn a_deadline_past_the_range_of_a_reading_stands_whole() {
    let scratch = Scratch::new("observer-top");
    let held = Shared::new(holder(&scratch.0.join("e.jsonl")));
    let handle = held.handle();
    let directory = scratch.0.clone();
    let (read, sleeps) = within("a wait near the top of the range", move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut clocks = Scripted::new(&[u64::MAX - 1_000_000_000, u64::MAX]);
        *clocks.beyond.borrow_mut() = Some(u64::MAX);
        clocks.still.set(true);
        clocks.on_sleep = Box::new(move |_| {
            if let Some(file) = take(&handle) {
                file.unlock().expect("the holder unlocks");
            }
        });
        let read = observer(directory.as_os_str(), "e")
            .events(&mut clocks, &mut record)
            .map_err(|error| error.to_string());
        (read, clocks.sleeps)
    });
    assert_eq!(read.expect("the lock is taken"), []);
    assert_eq!(sleeps, 1);
}

/// `Late` delivers `Signal::Terminate` between the refused lock attempt and the record check in
/// [`host_stop::sleep`].
struct Late<'a> {
    readings: Scripted,
    delivered: &'a Delivered,
    sleeps: usize,
}

impl Clocks for Late<'_> {
    fn monotonic_ns(&self) -> io::Result<u64> {
        self.readings.monotonic_ns()
    }

    fn wall(&self) -> f64 {
        self.readings.wall()
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        self.sleeps += 1;
        self.delivered.deliver(Signal::Terminate);
        System.sleep(record, length)
    }
}

/// After the first refused lock attempt, the sleep's armed record check consumes `Signal::Terminate`
/// and ends the wait with `ObserverError::Interrupted`. With the record unarmed, the wait ends `Held`
/// at its scripted deadline and the signal stays stored.
#[test]
fn a_signal_during_the_wait_ends_it() {
    let scratch = Scratch::new("observer-signal");
    let _held = holder(&scratch.0.join("e.jsonl"));
    let directory = scratch.0.clone();
    let (armed, unarmed) = within("a wait under a signal", move || {
        let limit = Duration::from_millis(200);
        let nanoseconds = u64::try_from(limit.as_nanos()).expect("the limit fits");
        let observer = limited(directory.as_os_str(), "e", limit);
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        record.arm();
        let mut clocks = Late {
            readings: Scripted::new(&[0, 1]),
            delivered: &delivered,
            sleeps: 0,
        };
        let armed = matches!(
            observer.events(&mut clocks, &mut record),
            Err(ObserverError::Interrupted(Interrupted(Signal::Terminate)))
        ) && clocks.sleeps == 1
            && delivered.stored().is_none();
        let quiet = Delivered::new();
        let mut unarmed = Record::new(&quiet);
        let mut clocks = Late {
            readings: Scripted::new(&[0, 1, nanoseconds]),
            delivered: &quiet,
            sleeps: 0,
        };
        let unarmed = matches!(
            observer.events(&mut clocks, &mut unarmed),
            Err(ObserverError::Held { .. })
        ) && clocks.sleeps == 1
            && quiet.stored() == Some(Signal::Terminate);
        (armed, unarmed)
    });
    assert!(armed, "the signal ends the wait");
    assert!(unarmed, "the unarmed wait runs to its limit");
}

fn ready_log(scratch: &Scratch, episode: &str, lines: &str) -> Observer {
    fs::write(scratch.0.join(format!("{episode}.jsonl")), lines).expect("written");
    observer(scratch.0.as_os_str(), episode)
}

fn ready(observer: &Observer, after: &str) -> Result<Option<Object>, ObserverError> {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    observer.ready(
        &mut Scripted::constant(READING),
        &mut record,
        &Text::from("lane"),
        &json::parse(after).expect("JSON"),
    )
}

fn ordinal_past(observer: &Observer, after: &str) -> Option<String> {
    ready(observer, after)
        .expect("the read succeeds")
        .map(|event| json::text(event.get("ordinal").expect("an ordinal")))
}

/// The first ready event of the role and the observer's profile past `after`: another profile's event,
/// another role's ready event and a start event pass, a float ordinal compares by value and `true`
/// counts as 1.
#[test]
fn ready_is_the_first_ready_event_past_the_frontier() {
    let scratch = Scratch::new("observer-ready");
    let observer = ready_log(
        &scratch,
        "ep4",
        "{\"profile\": \"other\", \"kind\": \"ready\", \"ordinal\": 9}\n\
         {\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": 1}\n\
         {\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"start\", \"ordinal\": 2}\n\
         {\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": 2.5}\n\
         {\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": true}\n\
         {\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": 4}\n\
         {\"profile\": \"prof\", \"role\": \"fis\", \"kind\": \"ready\", \"ordinal\": 5}\n",
    );
    let found: Vec<Option<String>> = ["0", "1", "2", "3", "4"]
        .iter()
        .map(|after| ordinal_past(&observer, after))
        .collect();
    let expected = [Some("1"), Some("2.5"), Some("2.5"), Some("4"), None];
    assert_eq!(found, expected.map(|ordinal| ordinal.map(str::to_owned)));
}

/// An ordinal and a frontier compare by exact value whatever their types: a float frontier passes an
/// equal float and admits a larger integer, a whole float equals an integer, a NaN is past nothing and
/// nothing is past it, infinities order beyond every integer, and booleans count as 0 or 1.
#[test]
fn ready_compares_numbers_by_value() {
    let scratch = Scratch::new("observer-ready-numbers");
    for (at, (ordinal, after, found)) in [
        ("2.5", "2.5", false),
        ("3", "2.5", true),
        ("2", "2.5", false),
        ("-2", "-2.5", true),
        ("-3", "-2.5", false),
        ("2.0", "2", false),
        ("2.0", "1", true),
        ("2", "1.0", true),
        ("2", "2.0", false),
        ("NaN", "0", false),
        ("1", "NaN", false),
        ("Infinity", "9", true),
        ("-Infinity", "0", false),
        ("9", "-Infinity", true),
        ("9", "Infinity", false),
        ("false", "-1", true),
        ("1", "true", false),
        ("2", "true", true),
        ("100000000000000000000001", "1e23", true),
        ("3.5", "2.5", true),
        ("1.5", "2.5", false),
        ("-1.5", "-2.5", true),
        ("NaN", "2.5", false),
        ("2.5", "NaN", false),
        ("Infinity", "2.5", true),
        ("2.5", "Infinity", false),
        ("9007199254740993", "9007199254740992.0", true),
        ("9007199254740996.0", "9007199254740995", true),
        ("9007199254740992.0", "9007199254740993", false),
        ("true", "0", true),
        ("true", "1", false),
        ("\"b\"", "\"a\"", true),
        ("\"a\"", "\"a\"", false),
        ("\"\\u00e9\"", "\"z\"", true),
        ("\"a\"", "\"b\"", false),
        ("\"10\"", "\"9\"", false),
        ("\"9\"", "\"10\"", true),
        ("\"ab\"", "\"a\"", true),
        ("\"a\"", "\"ab\"", false),
        ("\"a\"", "\"\"", true),
        ("\"\"", "\"\"", false),
        ("\"B\"", "\"a\"", false),
        ("\"\\ud83d\\ude00\"", "\"\\uffff\"", true),
        ("\"\\uffff\"", "\"\\ud83d\\ude00\"", false),
    ]
    .into_iter()
    .enumerate()
    {
        let observer = ready_log(
            &scratch,
            &format!("e{at}"),
            &format!(
                "{{\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": {ordinal}}}\n"
            ),
        );
        assert_eq!(
            ready(&observer, after).expect("reads").is_some(),
            found,
            "{ordinal} past {after}"
        );
    }
    let observer = ready_log(
        &scratch,
        "two",
        "{\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": 2.5}\n\
         {\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": 3}\n",
    );
    assert_eq!(ordinal_past(&observer, "2.5"), Some("3".to_owned()));
    let strings = ready_log(
        &scratch,
        "strings",
        "{\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": \"a\"}\n",
    );
    assert_eq!(ordinal_past(&strings, "\"a\""), None);
    fs::write(
        scratch.0.join("strings.jsonl"),
        "{\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": \"a\"}\n\
         {\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": \"b\"}\n",
    )
    .expect("written");
    assert_eq!(ordinal_past(&strings, "\"a\""), Some("\"b\"".to_owned()));
}

/// An event that is no object, an event of the profile without `role`, a ready event of the role whose
/// ordinal is no number, and a frontier that is no number each refuse the read.
#[test]
fn ready_refuses_an_event_it_cannot_judge() {
    let scratch = Scratch::new("observer-ready-refused");
    let found =
        "{\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": 1}\n";
    let cases = [
        (
            format!("{found}[1]\n"),
            "0",
            EventError::NotObject(json::parse("[1]").expect("JSON")),
        ),
        (
            "{\"profile\": \"prof\", \"kind\": \"ready\", \"ordinal\": 1}\n".to_owned(),
            "0",
            EventError::Missing("role"),
        ),
        (
            "{\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": \"x\"}\n"
                .to_owned(),
            "0",
            EventError::Unordered {
                ordinal: "string",
                frontier: "integer",
            },
        ),
        (
            found.to_owned(),
            "\"x\"",
            EventError::Unordered {
                ordinal: "integer",
                frontier: "string",
            },
        ),
        (
            "{\"profile\": \"prof\", \"role\": \"lane\", \"kind\": \"ready\", \"ordinal\": [1]}\n"
                .to_owned(),
            "[0]",
            EventError::Unordered {
                ordinal: "array",
                frontier: "array",
            },
        ),
    ];
    for (at, (lines, after, expected)) in cases.into_iter().enumerate() {
        let observer = ready_log(&scratch, &format!("e{at}"), &lines);
        match ready(&observer, after) {
            Err(ObserverError::Event(error)) => assert_eq!(error, expected),
            other => panic!("the event is refused: {other:?}"),
        }
    }
    let other = ready_log(
        &scratch,
        "control",
        "{\"profile\": \"other\", \"kind\": \"ready\", \"ordinal\": 1}\n",
    );
    assert_eq!(
        ready(&other, "0").expect("another profile's event needs no role"),
        None
    );
}

/// The read judges `kind` and `ordinal` of the role's events up to the one it finds: an event of the
/// role without `kind` or `ordinal` after the found one leaves the result, and the same event before it
/// refuses the read.
#[test]
fn ready_judges_the_role_events_up_to_the_one_found() {
    let scratch = Scratch::new("observer-ready-lazy");
    let found = r#"{"profile": "prof", "role": "lane", "kind": "ready", "ordinal": 1}"#;
    for (name, lacking, missing) in [
        (
            "kind",
            r#"{"profile": "prof", "role": "lane", "ordinal": 2}"#,
            "kind",
        ),
        (
            "ordinal",
            r#"{"profile": "prof", "role": "lane", "kind": "ready"}"#,
            "ordinal",
        ),
    ] {
        let after = ready_log(
            &scratch,
            &format!("after-{name}"),
            &format!("{found}\n{lacking}\n"),
        );
        let event = ready(&after, "0").expect("the found event ends the judging");
        assert!(event.is_some());
        let before = ready_log(
            &scratch,
            &format!("before-{name}"),
            &format!("{lacking}\n{found}\n"),
        );
        match ready(&before, "0") {
            Err(ObserverError::Event(EventError::Missing(member))) => assert_eq!(member, missing),
            other => panic!("the event before is judged: {other:?}"),
        }
    }
}

/// The clock stores `Signal::Terminate` at the reading that reaches the deadline. An armed record
/// consumes the signal before either `events` or `append` sleeps, and the call returns
/// `ObserverError::Interrupted`. With the record unarmed, the same wait ends `Held` and the signal
/// stays stored.
#[test]
fn a_signal_stored_at_the_deadline_reading_ends_a_held_wait() {
    let scratch = Scratch::new("observer-held-signal");
    let _held = holder(&scratch.0.join("e.jsonl"));
    let directory = scratch.0.clone();
    let rows = within("a held wait under a stored signal", move || {
        let states = ["armed", "unarmed", "held"];
        states.map(|state| {
            [true, false].map(|read| {
                let delivered = Arc::new(Delivered::new());
                let mut record = Record::new(&delivered);
                if state != "unarmed" {
                    record.arm();
                }
                if state == "held" {
                    record.hold();
                }
                let mut clocks = Scripted::new(&[READING, READING]);
                let stored = Arc::clone(&delivered);
                *clocks.on_reading.borrow_mut() = Box::new(move |given| {
                    if given == 1 {
                        stored.deliver(Signal::Terminate);
                    }
                });
                let observer = limited(directory.as_os_str(), "e", Duration::ZERO);
                let ended = if read {
                    observer.events(&mut clocks, &mut record).map(drop)
                } else {
                    observer
                        .append(&mut clocks, &mut record, "x", Object::new())
                        .map(drop)
                };
                let ended = match ended {
                    Err(ObserverError::Interrupted(Interrupted(signal))) => Some(Some(signal)),
                    Err(ObserverError::Held { .. }) => Some(None),
                    _ => None,
                };
                (ended, clocks.sleeps, delivered.stored())
            })
        })
    });
    let interrupted = (Some(Some(Signal::Terminate)), 0, None);
    let held = (Some(None), 0, Some(Signal::Terminate));
    assert_eq!(rows, [[interrupted; 2], [held; 2], [held; 2]]);
}

/// The formatter delivers `Signal::Terminate` after it formats the line, before the write. An armed
/// record ends the append with `ObserverError::Interrupted`, and the log keeps its bytes. With the
/// record unarmed, the append writes its line and the signal stays stored.
#[test]
fn a_signal_stored_before_the_write_ends_an_append() {
    let scratch = Scratch::new("observer-append-signal");
    let log = scratch.0.join("e.jsonl");
    let earlier = "{\"a\": 1}\n";
    fs::write(&log, earlier).expect("written");
    let mut written = earlier.to_owned();
    for state in ["armed", "unarmed", "held"] {
        let delivered = Arc::new(Delivered::new());
        let mut record = Record::new(&delivered);
        if state != "unarmed" {
            record.arm();
        }
        if state == "held" {
            record.hold();
        }
        let mut clocks = Scripted::constant(READING);
        let appended = observer(scratch.0.as_os_str(), "e").append_with(
            &mut clocks,
            &mut record,
            "x",
            Object::new(),
            |event| {
                let line = json::line_sorted(event);
                delivered.deliver(Signal::Terminate);
                line
            },
        );
        let bytes = fs::read_to_string(&log).expect("reads");
        if state == "armed" {
            match appended {
                Err(error @ ObserverError::Interrupted(Interrupted(Signal::Terminate))) => {
                    assert_eq!(
                        error.to_string(),
                        "SIGTERM arrived during a call on the observer log"
                    );
                }
                other => panic!("the armed append is interrupted: {other:?}"),
            }
            assert_eq!(delivered.stored(), None);
        } else {
            let event = appended
                .expect("the append succeeds")
                .expect("a log stands");
            assert_eq!(delivered.stored(), Some(Signal::Terminate), "{state}");
            written.push_str(&json::line_sorted(&Value::Object(event)));
            written.push('\n');
        }
        assert_eq!(bytes, written, "{state}");
    }
}

/// A read of the opened log that fails is `ObserverError::Read`: the log's read over a descriptor
/// of a directory, whose read gives `EISDIR`. `events` meets no directory at its read: its open
/// refuses one with `EISDIR`, and the same name as a regular file reads.
#[test]
fn a_failed_read_of_the_log_is_a_read_error() {
    let scratch = Scratch::new("observer-read-error");
    let log = scratch.0.join("e.jsonl");
    fs::create_dir(&log).expect("made");
    let named = super::Log {
        path: log.clone(),
        text: Text::from("e.jsonl"),
    };
    let held = File::open(&log).expect("a directory opens for reading");
    match super::read_text(&held, &named, LOG_BYTES) {
        Err(ObserverError::Read(error)) => assert_eq!(error.raw_os_error(), Some(libc::EISDIR)),
        other => panic!("the read of a directory fails: {other:?}"),
    }
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let observer = observer(scratch.0.as_os_str(), "e");
    match observer.events(&mut clocks, &mut record) {
        Err(ObserverError::Open(error)) => assert_eq!(error.raw_os_error(), Some(libc::EISDIR)),
        other => panic!("the open of a directory is refused: {other:?}"),
    }
    fs::remove_dir(&log).expect("removed");
    fs::write(&log, "{\"a\": 1}\n").expect("written");
    let events = observer.events(&mut clocks, &mut record).expect("reads");
    assert_eq!(events.len(), 1);
}

/// [`an_early_return_discards_a_deep_field_without_recursion`] runs this probe in a separate
/// process, isolating the test run from a stack overflow during recursive drop.
#[test]
fn deep_field_probe() {
    let Some(directory) = chosen("hardware_host::observer::tests::deep_field_probe") else {
        return;
    };
    let array = |value| Value::Array(vec![value]);
    let object = |value| {
        let mut members = Object::new();
        members.insert("k", value);
        Value::Object(members)
    };
    let mixed = |value| {
        let mut members = Object::new();
        members.insert("k", value);
        Value::Array(vec![Value::Object(members)])
    };
    let surrogate = Text::from_code_points([0xdc80]).expect("a code point");
    let rows = [
        (Text::from("deep"), array as fn(Value) -> Value, 2_000_000),
        (Text::from("deep"), object, 100_000),
        (Text::from("deep"), mixed, 100_000),
        (surrogate, array, 100_000),
    ];
    let log = directory.clone();
    let appends = move || {
        let deep = |key: Text, wrap: fn(Value) -> Value, depth: usize| {
            let mut fields = Object::new();
            fields.insert(key, (0..depth).fold(Value::Null, |value, _| wrap(value)));
            fields
        };
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut outcome = Vec::new();
        for (key, wrap, depth) in rows {
            let logged = observer(log.as_os_str(), "e").append(
                &mut Scripted::new(&[]),
                &mut record,
                "x",
                deep(key.clone(), wrap, depth),
            );
            outcome.push(match logged {
                Err(ObserverError::Depth { key }) => format!("depth {}", key.repr()),
                other => format!("other, ok: {}", other.is_ok()),
            });
            let unlogged = observer(OsStr::new(""), "e").append(
                &mut Scripted::new(&[]),
                &mut record,
                "x",
                deep(key, wrap, depth),
            );
            outcome.push(format!("no log: {}", matches!(unlogged, Ok(None))));
        }
        outcome
    };
    let outcome = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(appends)
        .expect("the thread starts")
        .join()
        .expect("the appends return");
    fs::write(directory.join("outcome"), outcome.join("\n")).expect("the outcome is written");
    finished(&directory);
}

/// The rows nest arrays alone, objects alone, and objects inside arrays in turn, each far deeper
/// than a recursive drop survives on the probe's stack of 256 KiB, so each refusal returns only
/// where no drop recurses through the field, whichever kind holds the next level. The case reads
/// the refusals and that they return; whether a field's memory is released is outside what it
/// reads.
#[test]
fn an_early_return_discards_a_deep_field_without_recursion() {
    let scratch = Scratch::new("observer-deep");
    alone(
        "hardware_host::observer::tests::deep_field_probe",
        &scratch.0,
        None,
    );
    let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
    assert_eq!(
        outcome,
        "depth 'deep'\nno log: true\ndepth 'deep'\nno log: true\ndepth 'deep'\nno log: true\n\
         depth '\\udc80'\nno log: true"
    );
    assert!(!scratch.0.join("e.jsonl").exists());
}

/// Whether one lock attempt through a descriptor of its own finds `log` free. The descriptor is open
/// for reading and writing, or for reading alone where `log` is a directory; the attempt's own lock
/// ends by an unlock before the descriptor closes.
fn free(log: &Path) -> bool {
    let directory = fs::metadata(log).expect("the log stands").is_dir();
    let probe = File::options()
        .read(true)
        .write(!directory)
        .open(log)
        .expect("the probe opens the log");
    match probe.try_lock() {
        Ok(()) => {
            probe.unlock().expect("the probe unlocks");
            true
        }
        Err(TryLockError::WouldBlock) => false,
        Err(TryLockError::Error(error)) => panic!("the probe's attempt fails: {error}"),
    }
}

/// Starts a child that holds a copy of the one descriptor through which this process has `log` open:
/// between its fork and its exec the child clears that descriptor's close-on-exec flag. The
/// descriptor is found by the links of `/proc/self/fd` that name the log's canonical path, so no other
/// descriptor's file is looked at. The child's three standard streams are the null device. It sleeps
/// 300 s, which is longer than a probe may run, and is killed and reaped when the returned value
/// drops.
///
/// # Panics
///
/// `heir` panics outside a probe process, since a child forked beside other cases is forked with
/// their descriptors too; where `SIGCHLD` is ignored or carries `SA_NOCLDWAIT`, since the kill at the
/// drop names the child by its process id, which stands only while the child is unreaped; unless
/// exactly one descriptor of the process names the log; and unless the started child holds that one.
fn heir(log: &Path) -> Reaped {
    let mut arguments = std::env::args().skip(1);
    let alone = arguments.next().as_deref() == Some("--exact")
        && arguments.nth(1).as_deref() == Some("--test-threads=1");
    assert!(
        alone && std::env::var_os(DIRECTORY).is_some(),
        "the child is started in a probe process alone"
    );
    if let Err(reason) = crate::process::refuse_ignored_sigchld() {
        panic!("the child is not started: {reason}");
    }
    let named = fs::canonicalize(log).expect("the log stands");
    let numbers = |process: String| -> Vec<libc::c_int> {
        fs::read_dir(format!("/proc/{process}/fd"))
            .expect("the descriptors list")
            .filter_map(|entry| {
                let entry = entry.ok()?;
                if fs::read_link(entry.path()).ok()? != named {
                    return None;
                }
                entry.file_name().to_str()?.parse().ok()
            })
            .collect()
    };
    let [number] = numbers("self".to_owned())[..] else {
        panic!("one descriptor of the process names the log");
    };
    let mut command = Command::new("/usr/bin/sleep");
    command
        .arg("300")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the closure runs in the forked child before its exec and calls `fcntl` alone, which is
    // async-signal-safe and allocates nothing; its error path reads `errno`. `number` names the log
    // in this process, which runs this one case on this thread, so the same number names it in the
    // child, whose descriptors are those of this process at the fork.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(number, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = Reaped(command.spawn().expect("the child starts"));
    assert_eq!(
        numbers(child.0.id().to_string()),
        [number],
        "the child holds the descriptor of the log"
    );
    child
}

/// Runs `call` with clocks that read [`READING`] at every read and start [`heir`]'s child at the
/// reading of index `at`, and gives the call's result with the child. Reading 0 is the one the lock's
/// wait takes behind the open and ahead of its first attempt; reading 1 is an append's under its
/// lock. At either, the observer's descriptor is the one descriptor of the probe process that names
/// the log, so the child's copy is of the observer's open file description.
fn beside_a_copy<T>(log: &Path, at: usize, call: impl FnOnce(&mut Scripted) -> T) -> (T, Reaped) {
    let slot = Rc::new(RefCell::new(None));
    let mut clocks = Scripted::constant(READING);
    let (filled, log) = (Rc::clone(&slot), log.to_owned());
    *clocks.on_reading.borrow_mut() = Box::new(move |given| {
        if given == at {
            *filled.borrow_mut() = Some(heir(&log));
        }
    });
    let result = call(&mut clocks);
    let child = slot.take().expect("the call read the clock at the index");
    (result, child)
}

/// The control of a probe that found a log free beside [`heir`]'s child: a holder of the file at
/// `log`, which this function makes, takes the lock, starts such a child and closes its descriptor
/// with no unlock, as a holder that leaves its lock to the close does. The file reads held while the
/// child stands and free once the child is killed and reaped, so the child's copy alone kept the
/// lock. The probe process runs this one case on one thread, so no other fork holds a copy.
fn left_to_the_close(log: &Path) {
    let holder = holder(log);
    let child = heir(log);
    drop(holder);
    assert!(
        !free(log),
        "the child's copy keeps a lock that its holder left to the close"
    );
    drop(child);
    assert!(free(log), "the lock ends with the child");
}

/// What [`scripted`] does at one call.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Fails as a call that a signal interrupted, with no unlock.
    Interrupted,
    /// Fails with `ENOLCK`, with no unlock.
    Refused,
    Panics,
    /// Calls [`File::unlock`].
    Unlocks,
}

/// The steps left for [`scripted`] on this thread, and at each call so far the length of the file
/// and a copy of its descriptor.
#[derive(Default)]
struct Unlocks {
    steps: VecDeque<Step>,
    lengths: Vec<u64>,
    copies: Vec<File>,
}

thread_local! {
    static UNLOCKS: RefCell<Unlocks> = RefCell::default();
}

/// An observer on `<directory>/<episode>.jsonl` under a zero limit whose unlock is [`scripted`],
/// with `steps` as that function's steps on this thread.
fn scripted_observer(directory: &OsStr, episode: &str, steps: &[Step]) -> Observer {
    UNLOCKS.with(|unlocks| *unlocks.borrow_mut() = Unlocks::default());
    UNLOCKS.with(|unlocks| unlocks.borrow_mut().steps.extend(steps));
    let mut observer = limited(directory, episode, Duration::ZERO);
    observer.unlock = scripted;
    observer
}

/// The unlock a case puts in an observer's place of [`File::unlock`]: it records the file's length
/// and keeps a copy of its descriptor open, then takes this thread's next step, or unlocks once the
/// steps are spent, so a call past the script shows in the record's lengths.
fn scripted(file: &File) -> io::Result<()> {
    let length = file.metadata()?.len();
    let copy = file.try_clone()?;
    let step = UNLOCKS.with(|unlocks| {
        let mut unlocks = unlocks.borrow_mut();
        unlocks.lengths.push(length);
        unlocks.copies.push(copy);
        unlocks.steps.pop_front()
    });
    match step.unwrap_or(Step::Unlocks) {
        Step::Interrupted => Err(io::ErrorKind::Interrupted.into()),
        Step::Refused => Err(io::Error::from_raw_os_error(libc::ENOLCK)),
        Step::Panics => panic!("the scripted unlock panics"),
        Step::Unlocks => file.unlock(),
    }
}

/// The record of [`scripted`]'s calls on this thread, taken out: the steps left, the lengths and the
/// copies, which stay open until the returned value drops.
fn unlocks() -> Unlocks {
    UNLOCKS.with(|unlocks| std::mem::take(&mut *unlocks.borrow_mut()))
}

/// [`a_read_leaves_no_lock_to_a_copy_of_its_descriptor_in_a_child`] runs `read_copy_probe` as the
/// child's only test.
#[test]
fn read_copy_probe() {
    let Some(directory) = chosen("hardware_host::observer::tests::read_copy_probe") else {
        return;
    };
    let log = directory.join("e.jsonl");
    fs::write(&log, "{\"a\": 1}\n").expect("written");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let observer = limited(directory.as_os_str(), "e", Duration::ZERO);
    let (read, child) = beside_a_copy(&log, 0, |clocks| observer.events(clocks, &mut record));
    assert_eq!(read.expect("the read succeeds").len(), 1);
    let mut clocks = Scripted::new(&[READING, READING]);
    limited(directory.as_os_str(), "e", Duration::ZERO)
        .append(&mut clocks, &mut record, "x", Object::new())
        .expect("the append takes the lock at its one attempt");
    assert_eq!((clocks.sleeps, clocks.readings.borrow().len()), (0, 0));
    drop(child);
    left_to_the_close(&directory.join("control.jsonl"));
    finished(&directory);
}

/// A read returns with its lock released though a child holds a copy of its descriptor: a child
/// forked at the read's one clock reading, behind the open, outlives the read, and an append by a
/// second observer under a zero limit takes the exclusive lock at its one attempt, with its two
/// readings and no sleep. The control is [`left_to_the_close`].
#[test]
fn a_read_leaves_no_lock_to_a_copy_of_its_descriptor_in_a_child() {
    let scratch = Scratch::new("observer-read-copy");
    let case = "hardware_host::observer::tests::read_copy_probe";
    alone(case, &scratch.0, None);
}

/// [`an_append_leaves_no_lock_to_a_copy_of_its_descriptor_in_a_child`] runs `append_copy_probe` as
/// the child's only test.
#[test]
fn append_copy_probe() {
    let Some(directory) = chosen("hardware_host::observer::tests::append_copy_probe") else {
        return;
    };
    let log = directory.join("e.jsonl");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let observer = limited(directory.as_os_str(), "e", Duration::ZERO);
    let (appended, child) = beside_a_copy(&log, 1, |clocks| {
        observer.append(clocks, &mut record, "x", Object::new())
    });
    appended
        .expect("the append succeeds")
        .expect("a log stands");
    let mut clocks = Scripted::new(&[READING, READING]);
    let read = limited(directory.as_os_str(), "e", Duration::ZERO)
        .events(&mut clocks, &mut record)
        .expect("the read takes the lock at its one attempt");
    assert_eq!(read.len(), 1);
    assert_eq!((clocks.sleeps, clocks.readings.borrow().len()), (0, 1));
    drop(child);
    left_to_the_close(&directory.join("control.jsonl"));
    finished(&directory);
}

/// An append returns with its lock released though a child holds a copy of its descriptor: a child
/// forked at the append's reading under its lock outlives the append, and a read by a second
/// observer under a zero limit takes the shared lock at its one attempt, with the first of its two
/// scripted readings and no sleep; a refused attempt would take the second and end held. The control
/// is [`left_to_the_close`].
#[test]
fn an_append_leaves_no_lock_to_a_copy_of_its_descriptor_in_a_child() {
    let scratch = Scratch::new("observer-append-copy");
    let case = "hardware_host::observer::tests::append_copy_probe";
    alone(case, &scratch.0, None);
}

/// How a row of [`error_copy_probe`] makes its call.
#[derive(Clone, Copy)]
enum Way {
    Read,
    /// A read whose unlock panics at its first call.
    UnlockPanics,
    Append,
    /// An append whose clock fails at the reading under the lock.
    FailedClock,
    /// An append under an armed record, whose formatter delivers a signal.
    Signal,
    /// An append whose formatter finds the log held and panics.
    FormatterPanics,
}

/// How a call ended, as a word: an error by its variant, a panic by its message.
fn ending(ended: std::thread::Result<Result<(), ObserverError>>) -> String {
    match ended {
        Ok(Ok(())) => "returned".to_owned(),
        Ok(Err(ObserverError::Malformed { .. })) => "malformed".to_owned(),
        Ok(Err(ObserverError::Undecodable { .. })) => "undecodable".to_owned(),
        Ok(Err(ObserverError::Unterminated { .. })) => "unterminated".to_owned(),
        Ok(Err(ObserverError::Line { .. })) => "line".to_owned(),
        Ok(Err(ObserverError::Clock(_))) => "clock".to_owned(),
        Ok(Err(ObserverError::Interrupted(_))) => "interrupted".to_owned(),
        Ok(Err(other)) => format!("{other:?}"),
        Err(panic) => match panic.downcast_ref::<&str>() {
            Some(message) => format!("panic: {message}"),
            None => "panic".to_owned(),
        },
    }
}

/// [`an_error_or_a_panic_behind_the_lock_leaves_no_lock_to_a_copy_in_a_child`] runs
/// `error_copy_probe` as the child's only test. Each row has its own log, whose bytes the row writes,
/// and a child forked at the call's first clock reading. A
/// formatter that panics first finds the log held, so the panic starts under the lock. The row whose
/// unlock panics has [`scripted`] as its observer's unlock, which panics at the read's release and
/// unlocks at the call the unwinding guard makes; every other row's observer unlocks as
/// [`Observer::new`] sets it.
#[test]
fn error_copy_probe() {
    let Some(directory) = chosen("hardware_host::observer::tests::error_copy_probe") else {
        return;
    };
    let unlock_panic = "panic: the scripted unlock panics";
    let rows: [(&str, &[u8], Way, &str); 9] = [
        ("r1", b"{oops\n", Way::Read, "malformed"),
        ("r2", b"\xff\n", Way::Read, "undecodable"),
        ("r4", b"", Way::UnlockPanics, unlock_panic),
        ("a1", b"{oops\n", Way::Append, "line"),
        ("a6", b"{\"a\": 1}", Way::Append, "unterminated"),
        ("a2", b"\xff\n", Way::Append, "undecodable"),
        ("a3", b"", Way::FailedClock, "clock"),
        ("a4", b"", Way::Signal, "interrupted"),
        (
            "a5",
            b"",
            Way::FormatterPanics,
            "panic: the formatter panics",
        ),
    ];
    for (episode, bytes, way, expected) in rows {
        let log = directory.join(format!("{episode}.jsonl"));
        fs::write(&log, bytes).expect("written");
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let observer = match way {
            Way::UnlockPanics => scripted_observer(
                directory.as_os_str(),
                episode,
                &[Step::Panics, Step::Unlocks],
            ),
            _ => limited(directory.as_os_str(), episode, Duration::ZERO),
        };
        let (ended, child) = beside_a_copy(&log, 0, |clocks| {
            if matches!(way, Way::FailedClock) {
                clocks.fail_at = Some(1);
            }
            if matches!(way, Way::Signal) {
                record.arm();
            }
            let format = |event: &Value| {
                match way {
                    Way::Signal => delivered.deliver(Signal::Terminate),
                    Way::FormatterPanics => {
                        assert!(!free(&log), "the formatter runs under the lock");
                        panic!("the formatter panics");
                    }
                    _ => {}
                }
                json::line_sorted(event)
            };
            catch_unwind(AssertUnwindSafe(|| match way {
                Way::Read | Way::UnlockPanics => observer.events(clocks, &mut record).map(drop),
                _ => observer
                    .append_with(clocks, &mut record, "x", Object::new(), format)
                    .map(drop),
            }))
        });
        assert_eq!(ending(ended), expected, "{episode}");
        let unlocks = unlocks();
        let scripted = if matches!(way, Way::UnlockPanics) {
            2
        } else {
            0
        };
        assert_eq!(
            (unlocks.steps.len(), unlocks.lengths.len()),
            (0, scripted),
            "{episode} made each scripted unlock"
        );
        assert!(free(&log), "{episode} left its lock free");
        drop((unlocks, child));
    }
    left_to_the_close(&directory.join("control.jsonl"));
    finished(&directory);
}

/// Each error behind the lock's taking leaves the lock free though a child holds a copy of the
/// descriptor: a read of a line that is no JSON, and of bytes outside UTF-8, and an
/// append beside a line that is no JSON, behind a line that no line feed ends, beside bytes outside
/// UTF-8, with a failed clock reading under
/// its lock and with a signal stored before its write. So does a panic that unwinds through the lock:
/// of a read's unlock at its first call, and of an append's formatter. The control is
/// [`left_to_the_close`].
#[test]
fn an_error_or_a_panic_behind_the_lock_leaves_no_lock_to_a_copy_in_a_child() {
    let scratch = Scratch::new("observer-error-copy");
    let case = "hardware_host::observer::tests::error_copy_probe";
    alone(case, &scratch.0, None);
}

/// [`a_child_copy_is_not_started_where_its_exit_cannot_be_read`] runs `refused_child_probe` as the
/// child's only test.
#[test]
fn refused_child_probe() {
    let Some(directory) = chosen("hardware_host::observer::tests::refused_child_probe") else {
        return;
    };
    let log = directory.join("e.jsonl");
    fs::write(&log, "").expect("written");
    let refused = || {
        let refused = catch_unwind(|| heir(&log))
            .err()
            .expect("the start is refused");
        assert!(childless(), "no child was started");
        let sentence = refused.downcast_ref::<String>().map(String::as_str);
        sentence
            .or(refused.downcast_ref::<&str>().copied())
            .expect("a sentence")
            .to_owned()
    };
    let count = "one descriptor of the process names the log";
    assert_eq!(refused(), count, "no descriptor names the log");
    let held = opened(&log);
    let second = opened(&log);
    assert_eq!(refused(), count, "two descriptors name the log");
    drop(second);
    drop(heir(&log));
    for mode in ["ignored", "nocldwait"] {
        sigchld(mode);
        let reason = refused();
        assert!(
            reason.starts_with("the child is not started: "),
            "{mode}: {reason}"
        );
    }
    drop(held);
    finished(&directory);
}

/// [`heir`] starts its child where one descriptor names the log and `SIGCHLD` waits. It refuses and
/// starts no child where no descriptor or two name the log, and under an ignored `SIGCHLD` and under
/// `SA_NOCLDWAIT`, with the reason.
#[test]
fn a_child_copy_is_not_started_where_its_exit_cannot_be_read() {
    let scratch = Scratch::new("observer-child-refused");
    let case = "hardware_host::observer::tests::refused_child_probe";
    alone(case, &scratch.0, None);
}

/// A read's result behind its unlock and its close, for each of the eight ways the three can end:
/// behind a read that gave its text the unlock's failure as [`ObserverError::Lock`], then the close's
/// as [`ObserverError::Read`], then the text; behind a failed read the close's failure, then the
/// read's own, whatever the unlock gave.
#[test]
fn a_read_settles_by_its_unlock_then_its_close_then_its_text() {
    let ended = |read: bool, unlocked: bool, closed: bool| {
        let result = |passed: bool, what: &str| match passed {
            true => Ok(()),
            false => Err(io::Error::other(what.to_owned())),
        };
        let read = result(read, "read")
            .map(|()| "text".to_owned())
            .map_err(ObserverError::Read);
        match settled(read, result(unlocked, "unlock"), result(closed, "close")) {
            Ok(text) => text,
            Err(ObserverError::Lock(error)) => format!("Lock: {error}"),
            Err(ObserverError::Read(error)) => format!("Read: {error}"),
            Err(other) => panic!("another error: {other:?}"),
        }
    };
    let rows = [
        (true, true, true, "text"),
        (true, false, true, "Lock: unlock"),
        (true, true, false, "Read: close"),
        (true, false, false, "Lock: unlock"),
        (false, true, true, "Read: read"),
        (false, false, true, "Read: read"),
        (false, true, false, "Read: close"),
        (false, false, false, "Read: close"),
    ];
    for (read, unlocked, closed, expected) in rows {
        assert_eq!(
            ended(read, unlocked, closed),
            expected,
            "{read} {unlocked} {closed}"
        );
    }
}

/// A held lock ends at its release and at its drop, beside a second descriptor of the same open file
/// description that stays open: the log reads free behind each while the first descriptor is still
/// open. The control drops the first descriptor with no [`Held`] over it, and the log reads held
/// through the second. A release through a descriptor opened with `O_PATH`, which `flock` refuses,
/// gives the unlock's `EBADF`, and a drop over it returns.
#[test]
fn a_held_lock_ends_at_its_release_and_at_its_drop() {
    let scratch = Scratch::new("observer-held");
    let log = scratch.0.join("e.jsonl");
    let file = opened(&log);
    let copy = file.try_clone().expect("the descriptor is copied");
    file.lock().expect("the lock is taken");
    assert!(!free(&log));
    Held(&file, File::unlock)
        .release()
        .expect("the release unlocks");
    assert!(free(&log), "the release ended the lock");
    file.lock().expect("the lock is taken again");
    drop(Held(&file, File::unlock));
    assert!(free(&log), "the drop ended the lock");
    file.lock().expect("the lock is taken a third time");
    drop(file);
    assert!(!free(&log), "a close beside a copy ends no lock");
    copy.unlock().expect("the copy unlocks");
    let path = File::options()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(&log)
        .expect("the path opens");
    let refused = Held(&path, File::unlock)
        .release()
        .expect_err("the unlock is refused");
    assert_eq!(refused.raw_os_error(), Some(libc::EBADF));
    drop(Held(&path, File::unlock));
}

/// An unlock that a signal interrupts is made again, behind a read, behind an append's write and on
/// an append's error: the scripted unlock fails once as interrupted and unlocks at its second call.
/// Each call returns as it does with no interruption, the append writes its line once, and the log
/// reads free while the copies the scripted unlock keeps of the observer's descriptor are open.
#[test]
fn an_interrupted_unlock_is_made_again() {
    let scratch = Scratch::new("observer-interrupted-unlock");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for (episode, bytes, append, expected) in [
        ("r", "{\"a\": 1}\n", false, "returned"),
        ("a", "{\"a\": 1}\n", true, "returned"),
        ("e", "{oops\n", true, "line"),
    ] {
        let log = scratch.0.join(format!("{episode}.jsonl"));
        fs::write(&log, bytes).expect("written");
        let steps = [Step::Interrupted, Step::Unlocks];
        let observer = scripted_observer(scratch.0.as_os_str(), episode, &steps);
        let mut clocks = Scripted::constant(READING);
        let ended = if append {
            observer
                .append(&mut clocks, &mut record, "x", Object::new())
                .map(drop)
        } else {
            observer.events(&mut clocks, &mut record).map(drop)
        };
        assert_eq!(ending(Ok(ended)), expected, "{episode}");
        let unlocks = unlocks();
        assert_eq!((unlocks.steps.len(), unlocks.copies.len()), (0, 2));
        assert!(free(&log), "{episode} left its lock free");
        let lines = fs::read_to_string(&log).expect("reads").lines().count();
        let written = usize::from(append && expected == "returned");
        assert_eq!(lines, 1 + written, "{episode}");
    }
}

/// An unlock that fails other than by an interruption is made once. Behind a read that gave its text
/// it is the call's error, [`ObserverError::Lock`] with the unlock's error number. Behind an
/// append's write it is that error under [`ObserverError::Written`], written by the same words,
/// and the append's whole line stands in the log; the scripted unlock saw the log at
/// its final length, so the write came first. The variant holds the event of that line: the
/// line is that event as the append writes one. Behind a read of bytes outside UTF-8 and on an
/// append's error the first error stands. An append that returns the lock error itself behind
/// its write does not tell its caller that the line stands, and one whose variant holds
/// another event than the line's hands its caller an event that the log does not hold.
#[test]
fn a_failed_unlock_is_the_lock_error_behind_a_read_and_behind_a_write() {
    let scratch = Scratch::new("observer-failed-unlock");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let said = format!(
        "the flock of the observer log failed: {}",
        io::Error::from_raw_os_error(libc::ENOLCK)
    );
    for (episode, bytes, append, expected) in [
        ("r", &b"{\"a\": 1}\n"[..], false, "lock"),
        ("a", b"{\"a\": 1}\n", true, "written"),
        ("u", b"\xff\n", false, "undecodable"),
        ("e", b"{oops\n", true, "line"),
    ] {
        let log = scratch.0.join(format!("{episode}.jsonl"));
        fs::write(&log, bytes).expect("written");
        let observer = scripted_observer(scratch.0.as_os_str(), episode, &[Step::Refused]);
        let mut clocks = Scripted::constant(READING);
        let ended = if append {
            observer
                .append(&mut clocks, &mut record, "x", Object::new())
                .map(drop)
        } else {
            observer.events(&mut clocks, &mut record).map(drop)
        };
        let errno = |error: &ObserverError| match error {
            ObserverError::Lock(error) => error.raw_os_error(),
            other => panic!("{episode}: the unlock's error, not {other:?}"),
        };
        let mut carried = None;
        let ended = match ended {
            Err(error @ ObserverError::Lock(_)) => {
                assert_eq!(errno(&error), Some(libc::ENOLCK), "{episode}");
                assert_eq!(error.to_string(), said);
                "lock".to_owned()
            }
            Err(ObserverError::Written { event, error }) => {
                assert_eq!(errno(&error), Some(libc::ENOLCK), "{episode}");
                carried = Some(json::line_sorted(&Value::Object(event.clone())));
                assert_eq!(ObserverError::Written { event, error }.to_string(), said);
                "written".to_owned()
            }
            other => ending(Ok(other)),
        };
        assert_eq!(ended, expected, "{episode}");
        let after = fs::read(&log).expect("reads");
        let unlocks = unlocks();
        assert_eq!(unlocks.lengths, [after.len() as u64], "{episode}");
        let added = after.strip_prefix(bytes).expect("the earlier bytes stand");
        if append && expected == "written" {
            let line = added.strip_suffix(b"\n").expect("the line ends");
            let line = std::str::from_utf8(line).expect("UTF-8");
            assert_eq!(carried.as_deref(), Some(line), "{episode}");
            let event = json::parse(line).expect("JSON");
            assert_eq!(ordinals(&[event]), ["2"]);
        } else {
            assert_eq!(added, b"", "{episode}");
        }
    }
}

/// What [`refused_close`] saw at one call: the log's length, whether a lock attempt through another
/// descriptor found the log free, and how many descriptors of this process named the log.
type Closed = (u64, bool, usize);

thread_local! {
    static CLOSES: RefCell<Vec<Closed>> = RefCell::default();
}

/// How many descriptors of this process name `log`, a canonical path, by the links of
/// `/proc/self/fd`.
fn descriptors_of(log: &Path) -> usize {
    let links = fs::read_dir("/proc/self/fd").expect("the descriptors list");
    links
        .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
        .filter(|named| named == log)
        .count()
}

/// The close a case puts in an observer's place of an append's checked close. It records on this
/// thread what the log shows at the call, closes the file it is given, which it alone owns, once,
/// by the observer's own close, and returns `EIO` in the place of that close's result.
fn refused_close(file: File) -> io::Result<()> {
    let length = file.metadata()?.len();
    let log = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    let named = descriptors_of(&log);
    let seen = (length, free(&log), named);
    CLOSES.with(|closes| closes.borrow_mut().push(seen));
    crate::fixtures::close(file).expect("the one close of the append's descriptor succeeds");
    Err(io::Error::from_raw_os_error(libc::EIO))
}

/// A close that fails behind an append's whole line and its good unlock is that close's error as
/// [`ObserverError::Write`] under [`ObserverError::Written`], written by the write error's words.
/// The variant holds the event of the line that stands in the log: the line is that event as the
/// append writes one. The close is made once, behind the write and the unlock: at its one call the
/// log has its final length, a lock attempt through another descriptor finds the log free, and one
/// descriptor of this process names the log, the one the call closes, so none names it behind the
/// append. An append that returns the write error itself behind its line does not tell its caller
/// that the line stands; one that drops the close's failure reports a whole append where its close
/// failed; one that wraps the failure as the lock's names the wrong step; and one whose variant
/// holds another event than the line's hands its caller an event that the log does not hold.
#[test]
fn a_failed_close_behind_an_append_s_unlock_is_the_write_error_under_the_line_s_event() {
    let scratch = Scratch::new("observer-failed-close");
    let log = scratch.0.join("c.jsonl");
    let earlier = b"{\"a\": 1}\n";
    fs::write(&log, earlier).expect("written");
    let named = fs::canonicalize(&log).expect("the log stands");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    CLOSES.with(|closes| closes.borrow_mut().clear());
    let observer = limited(scratch.0.as_os_str(), "c", Duration::ZERO).closing(refused_close);
    let mut clocks = Scripted::constant(READING);
    let ended = observer.append(&mut clocks, &mut record, "x", Object::new());
    let after = fs::read(&log).expect("reads");
    let closes = CLOSES.with(|closes| std::mem::take(&mut *closes.borrow_mut()));
    assert_eq!(
        (closes, descriptors_of(&named)),
        (vec![(after.len() as u64, true, 1)], 0),
        "(at each close: the log's length, its lock free, the descriptors that name it; the \
         descriptors that name it behind the append)"
    );
    let added = after
        .strip_prefix(earlier)
        .expect("the earlier bytes stand");
    let line = added.strip_suffix(b"\n").expect("the line ends");
    let line = std::str::from_utf8(line).expect("UTF-8");
    let (event, error) = match ended {
        Err(ObserverError::Written { event, error }) => (event, error),
        other => panic!("the close's error behind the whole line, not {other:?}"),
    };
    let errno = match &*error {
        ObserverError::Write(error) => error.raw_os_error(),
        other => panic!("the close's error as the write's, not {other:?}"),
    };
    assert_eq!(errno, Some(libc::EIO));
    assert_eq!(json::line_sorted(&Value::Object(event.clone())), line);
    let said = format!(
        "the observer log cannot be written: {}",
        io::Error::from_raw_os_error(libc::EIO)
    );
    assert_eq!(ObserverError::Written { event, error }.to_string(), said);
    assert!(free(&log), "the append left its lock free");
}

/// An append holds its lock at its reading under the lock and while it formats its line, and unlocks
/// once the whole line stands in the log: a lock attempt through another descriptor is refused at
/// each of the two, and the scripted unlock, called once, sees the log at its final length.
#[test]
fn an_append_unlocks_behind_its_readings_and_its_write() {
    let scratch = Scratch::new("observer-unlock-order");
    let log = scratch.0.join("e.jsonl");
    fs::write(&log, "{\"a\": 1}\n").expect("written");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let observer = scripted_observer(scratch.0.as_os_str(), "e", &[Step::Unlocks]);
    let mut clocks = Scripted::constant(READING);
    let path = log.clone();
    *clocks.on_reading.borrow_mut() = Box::new(move |given| {
        if given == 1 {
            assert!(!free(&path), "the reading is taken under the lock");
        }
    });
    let format = |event: &Value| {
        assert!(!free(&log), "the line is formatted under the lock");
        json::line_sorted(event)
    };
    observer
        .append_with(&mut clocks, &mut record, "x", Object::new(), format)
        .expect("the append succeeds");
    assert_eq!(clocks.seen.borrow().len(), 2);
    let unlocks = unlocks();
    let length = fs::metadata(&log).expect("the log stands").len();
    assert_eq!(unlocks.lengths, [length]);
    assert!(free(&log), "the append left its lock free");
}

/// A log of more bytes than the budget of a log is refused whole by a read and by an append, in
/// words that name the log and the budget, and an append writes nothing to it. The log is a
/// whole event with its line feed and a hole behind it, one byte past the budget: a read with no
/// bound takes the hole as a line and fails by that line, and an append with none fails by the
/// line that no line feed ends. The log's reader holds the budget as an argument: a log of 9
/// bytes reads whole at a budget of 9 and is refused at 8, so the refusal stands one byte past
/// the budget and not below it.
#[test]
fn a_log_past_its_budget_is_refused_whole_by_a_read_and_by_an_append() {
    let scratch = Scratch::new("observer-budget");
    let log = scratch.0.join("e.jsonl");
    fs::write(&log, "{\"a\": 1}\n").expect("written");
    let named = super::Log {
        path: log.clone(),
        text: Text::from("the log"),
    };
    let text = |most: usize| {
        let file = File::open(&log).expect("opens");
        super::read_text(&file, &named, most).map_err(|error| error.to_string())
    };
    assert_eq!(text(9), Ok("{\"a\": 1}\n".to_owned()));
    let refused = "the observer log the log is longer than 8 bytes";
    assert_eq!(text(8), Err(refused.to_owned()));
    let past = u64::try_from(LOG_BYTES).expect("the budget fits") + 1;
    let file = File::options().write(true).open(&log).expect("opens");
    crate::hit_gate::test_support::sparse(&file, past);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clocks = Scripted::constant(READING);
    let observer = observer(scratch.0.as_os_str(), "e");
    let long = format!(
        "the observer log {} is longer than 67108864 bytes",
        log.display()
    );
    let read = observer.events(&mut clocks, &mut record).map(drop);
    assert_eq!(read.map_err(|error| error.to_string()), Err(long.clone()));
    let appended = observer.append(&mut clocks, &mut record, "x", Object::new());
    assert_eq!(
        appended.map(drop).map_err(|error| error.to_string()),
        Err(long)
    );
    let kept = fs::metadata(&log).expect("the log stands").len();
    assert_eq!(kept, past, "the append writes nothing");
}

/// The log's open, which keeps `O_NOFOLLOW` and its own errors, holds the rule of an open that
/// does not wait, for a read and for an append.
#[test]
fn the_log_s_open_waits_for_no_end_and_gives_a_regular_file_alone() {
    let log = |path: &Path| super::Log {
        path: path.to_owned(),
        text: Text::from("the log"),
    };
    crate::hardware_host::within::waits_for_no_end("the log's open for a read", move |path| {
        log(path).open(fs::OpenOptions::new().read(true)).is_ok()
    });
    crate::hardware_host::within::waits_for_no_end("the log's open for an append", move |path| {
        let mut options = fs::OpenOptions::new();
        log(path).open(options.read(true).append(true)).is_ok()
    });
}
