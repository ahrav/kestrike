//! These cases cover lane state, waiting for predecessor readiness, and relay behavior. Each case
//! assigns custody and observer paths and creates a boot identity file and a process table in a
//! scratch directory; the table's `self/status` holds the `NStgid` line of this process.
//!
//! The hardware lane script produced the rows in `supervise_recorded.json` at the commit and the
//! blobs named in the fixture's head. The head's `in_source` member names each expected value the
//! cases state themselves. When replay behavior intentionally differs from a recorded script rule,
//! maintainers remove the rows governed by that rule, identify each removed row and the reason for
//! removal, and set `Family.rows` to the remaining row count.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{Case, Error, Host, Lane, Role};
use crate::hardware_host::{Clocks, EventError, ObserverError, POLL, System, TRANSCRIPT_BYTES};
use crate::hardware_run::recorded::{Family, SCRIPTS, admitted, output, rows_of};
use crate::hit_gate::test_support::sparse;
use crate::host_stop::{Interrupted, Record};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::test_run::REJECTED;
use crate::text::Text;

pub(crate) const BOOT: &str = "0123abcd-0000-4000-8000-00000000beef";

const VOLATILE: [&str; 3] = ["monotonic_ns", "wall_diagnostic", "host"];

/// Each `Place` names the custody directory, a process table whose `self/status` holds this
/// process's one id, the boot identity and the observer directory.
pub(crate) struct Place {
    pub(crate) scratch: Scratch,
    pub(crate) custody: PathBuf,
    pub(crate) proc: PathBuf,
    pub(crate) boot: PathBuf,
    pub(crate) observer: PathBuf,
    out: PathBuf,
    err: PathBuf,
    ready: PathBuf,
}

impl Place {
    pub(crate) fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let proc = scratch.0.join("proc");
        fs::create_dir_all(proc.join("self")).expect("the table is made");
        let status = format!("Name:\tcase\nNStgid:\t{}\n", std::process::id());
        fs::write(proc.join("self/status"), status).expect("the status is written");
        let boot = scratch.0.join("boot_id");
        fs::write(&boot, format!("{BOOT}\n")).expect("the boot identity is written");
        Self {
            custody: scratch.0.join("custody"),
            observer: scratch.0.join("observer"),
            out: scratch.0.join("out"),
            err: scratch.0.join("err"),
            ready: scratch.0.join("ready"),
            proc,
            boot,
            scratch,
        }
    }

    pub(crate) fn stdout(&self) -> &Path {
        &self.out
    }

    pub(crate) fn stderr(&self) -> &Path {
        &self.err
    }

    /// The path a case of this place is named as its readiness file, at which nothing stands
    /// until a case makes a file there.
    pub(crate) fn ready(&self) -> &Path {
        &self.ready
    }

    pub(crate) fn host<'p>(&'p self, observer: &'p OsStr) -> Host<'p> {
        Host {
            custody: &self.custody,
            boot: &self.boot,
            observer,
        }
    }

    /// `markers` returns custody entry names in ascending order. It returns an empty vector if
    /// `read_dir` fails.
    pub(crate) fn markers(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.custody) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .map(|entry| {
                let entry = entry.expect("an entry lists");
                entry.file_name().to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

pub(crate) fn role(name: &str, declaration: &str) -> Role {
    let Value::Object(declaration) = json::parse(declaration).expect("a declaration is JSON")
    else {
        panic!("a declaration is an object");
    };
    Role::new(
        OsStr::new("e1"),
        Text::from("host-pair"),
        Text::from(name),
        &declaration,
    )
    .expect("the declaration is admitted")
}

pub(crate) fn case(deadline: &str) -> Case {
    let case = format!(
        r#"{{"id":"the::case","deadline":{deadline},"grace":1,"closes_on_sigterm":false,"restoration":"none"}}"#
    );
    let Value::Object(case) = json::parse(&case).expect("a case is JSON") else {
        panic!("a case is an object");
    };
    Case::new(&case).expect("the case is admitted")
}

pub(crate) fn entry() -> Object {
    let mut entry = Object::new();
    entry.insert("id", Value::String(Text::from("the::case")));
    entry
}

/// `Hooked` reads the system's clocks. Before each `System.monotonic_ns()` call, `Hooked` passes the
/// zero-based monotonic read index to `on_read`, and before each lane sleep the count of earlier lane
/// sleeps to `on_sleep`. `sleep` panics unless `length` equals `POLL`, and runs on the system's clock
/// where `sleeps` holds and returns at once elsewhere. Where `step` is set, `monotonic_ns` returns
/// `step * slept + poll_ns() * waited` plus what `jump` gives, so a case scripts the time a turn
/// sees. Where `fault` gives an error for a read index, that read returns it in place of a reading.
/// Where `log` is set
/// and this process holds a descriptor of that file, the sleep is the observer's wait for its lock:
/// it adds one to `waited` and leaves `slept` and `on_sleep` alone, so `slept` counts the lane's
/// polls whoever holds the lock.
pub(crate) struct Hooked<'h> {
    pub(crate) reads: Cell<usize>,
    pub(crate) slept: usize,
    pub(crate) waited: usize,
    pub(crate) sleeps: bool,
    pub(crate) step: Option<u64>,
    pub(crate) log: Option<PathBuf>,
    pub(crate) on_read: Box<dyn Fn(usize) + 'h>,
    pub(crate) on_sleep: Box<dyn FnMut(usize) + 'h>,
    pub(crate) jump: Box<dyn Fn() -> u64 + 'h>,
    pub(crate) fault: Box<dyn Fn(usize) -> Option<io::Error> + 'h>,
}

impl Hooked<'_> {
    pub(crate) fn new() -> Self {
        Self {
            reads: Cell::new(0),
            slept: 0,
            waited: 0,
            sleeps: true,
            step: None,
            log: None,
            on_read: Box::new(|_| {}),
            on_sleep: Box::new(|_| {}),
            jump: Box::new(|| 0),
            fault: Box::new(|_| None),
        }
    }
}

fn open_in_this_process(log: &Path) -> bool {
    let Ok(wanted) = fs::metadata(log) else {
        return false;
    };
    let entries = fs::read_dir("/proc/self/fd").expect("this process's descriptors list");
    entries.filter_map(Result::ok).any(|entry| {
        fs::metadata(entry.path())
            .is_ok_and(|open| (open.dev(), open.ino()) == (wanted.dev(), wanted.ino()))
    })
}

impl Clocks for Hooked<'_> {
    fn monotonic_ns(&self) -> io::Result<u64> {
        let at = self.reads.get();
        self.reads.set(at + 1);
        (self.on_read)(at);
        if let Some(error) = (self.fault)(at) {
            return Err(error);
        }
        let count = |count: usize| u64::try_from(count).expect("a count fits u64");
        match self.step {
            Some(step) => {
                Ok(step * count(self.slept) + poll_ns() * count(self.waited) + (self.jump)())
            }
            None => System.monotonic_ns(),
        }
    }

    fn wall(&self) -> f64 {
        System.wall()
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        assert_eq!(
            length, POLL,
            "every sleep of the lane and the observer is one poll"
        );
        if self.log.as_deref().is_some_and(open_in_this_process) {
            self.waited += 1;
        } else {
            (self.on_sleep)(self.slept);
            self.slept += 1;
        }
        if self.sleeps {
            System.sleep(record, length)
        } else {
            Ok(())
        }
    }
}

fn poll_ns() -> u64 {
    u64::try_from(POLL.as_nanos()).expect("the poll fits u64")
}

pub(crate) fn lane_in<'a, C: Clocks>(
    place: &Place,
    role: Role,
    interrupt: &'a Interrupt,
    clocks: C,
) -> Lane<'a, C> {
    let host = place.host(place.observer.as_os_str());
    match Lane::new_over(&host, &place.proc, role, interrupt, clocks) {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made: {error}"),
    }
}

/// The families of `supervise_recorded.json` with the pinned count of rows and the recorded
/// outputs of each.
const FAMILIES: [Family; 3] = [
    Family {
        name: "wait_after",
        rows: 13,
        outputs: &["log", "snapshots", "sleeps", "result", "raises"],
    },
    Family {
        name: "relay",
        rows: 6,
        outputs: &["polls"],
    },
    Family {
        name: "supervise",
        rows: 6,
        outputs: &[
            "argv",
            "entry",
            "files",
            "first_failure",
            "listing",
            "ran",
            "result",
            "raises",
            "text",
            "written",
        ],
    },
];

pub(crate) fn recorded(name: &str) -> Vec<Object> {
    let text = include_str!("supervise_recorded.json");
    match admitted(text, "recorded", &SCRIPTS, &FAMILIES) {
        Ok(document) => rows_of(&document, name),
        Err(refusal) => panic!("supervise_recorded.json: {refusal}"),
    }
}

pub(crate) fn text_of(row: &Object, name: &str) -> String {
    match row.get(name) {
        Some(Value::String(text)) => text.to_str().expect("a recorded text is UTF-8").to_owned(),
        other => panic!("the row's {name} is a text, not {other:?}"),
    }
}

fn stable(event: &Object) -> Value {
    let mut event = event.clone();
    for member in VOLATILE {
        event.remove(member);
    }
    Value::Object(event)
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("a hex byte"))
        .collect()
}

fn append(path: &Path, data: &[u8]) {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .expect("the stream opens");
    file.write_all(data).expect("the piece is written");
}

fn observed(entry: &Object) -> Vec<Value> {
    match entry.get("observed") {
        Some(Value::Array(events)) => events.clone(),
        None => Vec::new(),
        other => panic!("the entry's observed is a list, not {other:?}"),
    }
}

/// `seen` gives the `name`, `detail`, `case` and `after` of each event, the members a relay row
/// records.
fn seen(events: &[Value]) -> Vec<Value> {
    events
        .iter()
        .map(|event| {
            let Value::Object(event) = event else {
                panic!("an observed event is an object");
            };
            let member = |name: &str| event.get(name).cloned().unwrap_or(Value::Null);
            Value::Array(vec![
                member("name"),
                member("detail"),
                member("case"),
                member("after"),
            ])
        })
        .collect()
}

#[test]
fn a_readiness_published_just_before_the_end_still_acknowledges() {
    let place = Place::new("lane-snapshot");
    let log = place.observer.join("e1.jsonl");
    fs::create_dir_all(&place.observer).expect("the observer directory is made");
    fs::write(&log, "").expect("the log is made");
    let mut clocks = Hooked::new();
    clocks.sleeps = false;
    clocks.log = Some(log.clone());
    let holder = RefCell::new(None);
    clocks.on_read = Box::new(move |at| {
        if at == 3 {
            let ready =
                r#"{"profile": "host-pair", "role": "owner", "kind": "ready", "ordinal": 1}"#;
            let end = r#"{"profile": "host-pair", "role": "owner", "kind": "end", "ordinal": 2}"#;
            fs::write(&log, format!("{ready}\n{end}\n")).expect("the log is written");
            let file = File::open(&log).expect("the holder opens the log");
            assert!(file.try_lock().is_ok(), "the holder locks the log");
            holder.replace(Some(file));
        }
        if at == 5 {
            assert!(
                holder.take().is_some(),
                "the snapshot's first attempt was refused"
            );
        }
    });
    let interrupt = Interrupt::new();
    let waiter = role("client", r#"{"after": "owner"}"#);
    let mut lane = lane_in(&place, waiter, &interrupt, clocks);
    let ack = match lane.wait_after(&case("5"), Duration::from_secs(5)) {
        Ok(Some(ack)) => ack,
        other => panic!("the readiness the log holds is acknowledged, not {other:?}"),
    };
    assert_eq!(ack.get("acknowledges"), Some(&Value::Integer(1_u64.into())));
    assert_eq!(ack.get("kind"), Some(&Value::String(Text::from("ack"))));
    assert!(
        lane.clocks.waited >= 1,
        "the second snapshot waits for the holder's lock"
    );
    assert_eq!(
        lane.clocks.slept, 1,
        "the first snapshot is empty and the second holds the readiness and the end"
    );
}

#[test]
fn every_recorded_wait_after_row_gives_the_script_s_acknowledgement_or_its_fault() {
    let mut ran = 0;
    for row in recorded("wait_after") {
        let name = text_of(&row, "name");
        let place = Place::new("lane-wait");
        fs::create_dir_all(&place.observer).expect("the observer directory is made");
        let log = place.observer.join("e1.jsonl");
        fs::write(&log, text_of(&row, "log")).expect("the log is written");
        let interrupt = Interrupt::new();
        let waiter = role("client", r#"{"after": "owner"}"#);
        let mut clocks = Hooked::new();
        clocks.log = Some(log.clone());
        clocks.step = Some(poll_ns());
        clocks.sleeps = false;
        let mut lane = lane_in(&place, waiter, &interrupt, clocks);
        let waited = lane.wait_after(&case("5"), Duration::from_millis(300));
        let acknowledged = matches!(waited, Ok(Some(_)));
        let raises = match output(&row, "raises") {
            Value::Null => None,
            Value::String(class) => Some(class.to_string()),
            other => panic!("{name}: the recorded fault is a class name, not {other:?}"),
        };
        match (waited, output(&row, "result"), raises.as_deref()) {
            (Ok(None), Value::Null, None) => {}
            (Ok(Some(ack)), expected @ Value::Object(_), None) => {
                assert_eq!(stable(&ack), *expected, "{name}");
            }
            (
                Err(Error::Observer(ObserverError::Event(EventError::Missing(member)))),
                Value::Null,
                Some("KeyError"),
            ) => assert_eq!(text_of(&row, "text"), format!("'{member}'"), "{name}"),
            (
                Err(Error::Observer(ObserverError::Event(EventError::NotObject(line)))),
                Value::Null,
                Some("AttributeError"),
            ) => assert_eq!(
                text_of(&row, "text"),
                "'list' object has no attribute 'get'",
                "{name}: {line:?}"
            ),
            (waited, result, raised) => {
                panic!("{name}: {waited:?} where the row gives {result:?} and {raised:?}")
            }
        }
        let (slept, reads, waited) = (
            lane.clocks.slept,
            lane.clocks.reads.get(),
            lane.clocks.waited,
        );
        let count = |member: &str| match output(&row, member) {
            Value::Integer(count) => count.to_string().parse::<usize>().expect("a count"),
            other => panic!("{name}: the recorded {member} is a count, not {other:?}"),
        };
        let (snapshots, sleeps) = (count("snapshots"), count("sleeps"));
        assert_eq!(slept, sleeps, "{name}: the sleeps");
        if !acknowledged {
            let ahead = if sleeps == snapshots { 2 } else { 1 };
            assert_eq!(
                reads,
                ahead + 2 * snapshots + waited,
                "{name}: one snapshot a turn"
            );
        }
        ran += 1;
    }
    assert_eq!(ran, 13, "each recorded wait ran");
}

#[test]
fn every_recorded_relay_row_gives_the_script_s_offsets_and_observations() {
    let mut ran = 0;
    for row in recorded("relay") {
        let name = text_of(&row, "name");
        let place = Place::new("lane-relay");
        let streams = [
            place.scratch.0.join("case.stdout"),
            place.scratch.0.join("case.stderr"),
        ];
        for stream in &streams {
            fs::write(stream, "").expect("the stream is made");
        }
        if name == "an append that fails" {
            fs::write(&place.observer, "").expect("a file stands at the observer's directory");
        }
        let interrupt = Interrupt::new();
        let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
        let mut relayed: Vec<(PathBuf, u64)> =
            streams.iter().map(|path| (path.clone(), 0)).collect();
        let mut entry = Object::new();
        let Some(Value::Array(polls)) = row.get("polls") else {
            panic!("{name}: the row holds its polls");
        };
        for poll in polls {
            let Value::Object(poll) = poll else {
                panic!("a poll is an object");
            };
            let Some(Value::Array(writes)) = poll.get("writes") else {
                panic!("a poll holds its writes");
            };
            for (stream, piece) in streams.iter().zip(writes) {
                let Value::String(piece) = piece else {
                    panic!("a write is hex");
                };
                append(stream, &bytes(piece.to_str().expect("hex")));
            }
            let before = observed(&entry).len();
            match (
                lane.relay(&case("5"), &mut entry, &mut relayed),
                output(poll, "raises"),
            ) {
                (Ok(()), Value::Null) => {}
                (
                    Err(Error::Observer(error @ ObserverError::Directory(_))),
                    Value::String(class),
                ) => {
                    assert_eq!(*class, "FileExistsError", "{name}");
                    assert!(super::failure(&error), "{name}: {error}");
                }
                (relayed, raised) => panic!("{name}: {relayed:?} where the row gives {raised:?}"),
            }
            let offsets: Vec<Value> = relayed
                .iter()
                .map(|(_, offset)| Value::Integer((*offset).into()))
                .collect();
            assert_eq!(&Value::Array(offsets), output(poll, "offsets"), "{name}");
            let fresh = seen(&observed(&entry)[before..]);
            assert_eq!(&Value::Array(fresh), output(poll, "observed"), "{name}");
            ran += 1;
        }
    }
    assert_eq!(ran, 10, "each recorded poll of the six relay rows ran");
}

#[test]
fn invalid_bytes_and_a_line_written_in_pieces_relay_each_observation_once_whole() {
    let place = Place::new("lane-pieces");
    let (out, err) = (
        place.scratch.0.join("case.stdout"),
        place.scratch.0.join("case.stderr"),
    );
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
    let mut relayed = vec![(out.clone(), 0), (err, 0)];
    let mut entry = entry();
    let pieces: [&[u8]; 5] = [
        b"\xff\xfe diagnostic\n",
        b"observe: torn \xc2",
        b"\xb5s whole\n",
        b"observe: after the pieces\n",
        b"\xfe diagnostic\nobserve: bad \xff byte\n",
    ];
    for piece in pieces {
        append(&out, piece);
        if let Err(error) = lane.relay(&case("5"), &mut entry, &mut relayed) {
            panic!("the relay records each observation: {error}");
        }
    }
    let pairs: Vec<(Value, Value)> = observed(&entry)
        .into_iter()
        .map(|event| {
            let Value::Object(event) = event else {
                panic!("an event is an object");
            };
            let member = |name: &str| event.get(name).cloned().expect("a member");
            assert_eq!(member("kind"), Value::String(Text::from("observed")));
            (member("name"), member("detail"))
        })
        .collect();
    let text = |text: &str| Value::String(Text::from(text));
    assert_eq!(
        pairs,
        [
            (text("torn"), text("\u{b5}s whole")),
            (text("after"), text("the pieces")),
            (text("bad"), text("\u{fffd} byte"))
        ]
    );
}

#[test]
fn a_process_table_of_another_pid_namespace_is_refused_before_any_file() {
    let place = Place::new("lane-view");
    let foreign = place.scratch.0.join("foreign");
    fs::create_dir_all(foreign.join("self")).expect("the table is made");
    let status = format!("NStgid:\t{}\t1\n", std::process::id());
    fs::write(foreign.join("self/status"), status).expect("the status is written");
    let interrupt = Interrupt::new();
    let host = place.host(place.observer.as_os_str());
    match Lane::new_over(&host, &foreign, role("owner", "{}"), &interrupt, System) {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            let reason = reason.to_string();
            assert!(reason.contains(&foreign.display().to_string()), "{reason}");
            assert!(reason.contains("another PID namespace"), "{reason}");
        }
        Err(error) => panic!("the table is refused, not failed: {error}"),
        Ok(_) => panic!("a table that shows two ids is refused"),
    }
    assert!(
        !place.custody.exists() && place.markers().is_empty(),
        "the refusal writes no marker"
    );
    let own = place.host(place.observer.as_os_str());
    assert!(
        Lane::new_over(&own, &place.proc, role("owner", "{}"), &interrupt, System).is_ok(),
        "a table whose NStgid line holds this process's one id is admitted"
    );
}

#[test]
fn a_declaration_or_a_case_of_another_shape_is_refused() {
    for declaration in [
        r#"{"ready": 1}"#,
        r#"{"kill": "1"}"#,
        r#"{"kill": null}"#,
        r#"{"after": 3}"#,
        r#"{"kill": 1}"#,
        r#"{"ready": "R", "kill": -1}"#,
        r#"{"ready": "R", "kill": 1e999}"#,
    ] {
        let Value::Object(declaration) = json::parse(declaration).expect("JSON") else {
            panic!("an object");
        };
        let made = Role::new(
            OsStr::new("e1"),
            Text::from("p"),
            Text::from("r"),
            &declaration,
        );
        assert!(
            matches!(made, Err(Error::Refused { code: REJECTED, .. })),
            "{declaration:?}: {made:?}"
        );
    }
    let admitted = role("r", r#"{"ready": "R", "kill": 1, "after": null}"#);
    assert_eq!(
        (admitted.ready, admitted.kill, admitted.after),
        (Some(Text::from("R")), Some(1.0), None)
    );
    assert_eq!(role("r", r#"{"ready": ""}"#).ready, None);
    let Value::Object(valid) = json::parse(
        r#"{"id":"c","deadline":1,"grace":2,"closes_on_sigterm":true,"restoration":null}"#,
    )
    .unwrap() else {
        unreachable!()
    };
    for (name, replacement) in [
        ("id", None),
        ("deadline", Some(Value::String(Text::from("1")))),
        ("deadline", Some(Value::Bool(true))),
        ("deadline", Some(json::parse("0").unwrap())),
        ("deadline", Some(Value::Float(-1.5))),
        ("deadline", Some(Value::Float(f64::INFINITY))),
        ("grace", None),
        ("grace", Some(Value::Float(0.0))),
        ("grace", Some(Value::Float(f64::INFINITY))),
        ("grace", Some(Value::Bool(true))),
        ("closes_on_sigterm", None),
        ("closes_on_sigterm", Some(Value::Null)),
        ("restoration", None),
    ] {
        let mut row = valid.clone();
        row.remove(name);
        if let Some(value) = replacement {
            row.insert(name, value);
        }
        assert!(
            matches!(Case::new(&row), Err(Error::Refused { code: REJECTED, .. })),
            "{row:?}"
        );
    }
    let accepted = Case::new(&valid).unwrap();
    assert_eq!(accepted.grace, 2.0);
    assert!(accepted.closes_on_sigterm);
    assert_eq!(accepted.restoration, Value::Null);
    assert_eq!(case("1.5").deadline, 1.5);
}

#[test]
fn each_kind_of_observer_error_is_a_recorded_failure_or_an_error_of_the_case() {
    let io = || io::Error::from_raw_os_error(libc::EIO);
    let log = || Text::from("log");
    let malformed = || json::parse("{").expect_err("no JSON");
    let kinds = [
        (ObserverError::Directory(io()), true),
        (ObserverError::Open(io()), true),
        (ObserverError::Lock(io()), true),
        (
            ObserverError::Held {
                log: log(),
                errno: libc::EWOULDBLOCK,
                limit: Duration::from_secs(5),
            },
            true,
        ),
        (ObserverError::Clock(io()), true),
        (ObserverError::Read(io()), true),
        (ObserverError::Node(io()), true),
        (ObserverError::Write(io()), true),
        (
            ObserverError::Written {
                event: Object::new(),
                error: Box::new(ObserverError::Lock(io())),
            },
            false,
        ),
        (
            ObserverError::Interrupted(Interrupted(crate::host_stop::Signal::Terminate)),
            false,
        ),
        (ObserverError::Undecodable { log: log() }, false),
        (
            ObserverError::TooLong {
                log: log(),
                most: 8,
            },
            false,
        ),
        (
            ObserverError::Malformed {
                log: log(),
                error: malformed(),
            },
            false,
        ),
        (
            ObserverError::Line {
                log: log(),
                error: malformed(),
            },
            false,
        ),
        (ObserverError::Unterminated { log: log() }, false),
        (ObserverError::Depth { key: log() }, false),
        (ObserverError::Event(EventError::Missing("role")), false),
    ];
    for (error, recorded) in kinds {
        assert_eq!(super::failure(&error), recorded, "{error:?}");
    }
}

/// The lane's reading of an append's result takes one failure for the event it recorded: the
/// append whose unlock or close failed behind the write of its whole line, which gives the
/// event that the observer's variant holds. An append that returned stays as it returned, with
/// its event or with none, and every other failure stays the failure it is, by its variant and
/// its words: a failed write, behind which a part of the line may stand, and a failed lock,
/// which is also the step that failed behind the whole line. A reading that takes a failed
/// write for a recorded event, or that takes the whole line's variant by the step it holds,
/// gives another result here.
#[test]
fn an_append_s_result_reads_as_its_event_behind_its_whole_line_and_as_itself_otherwise() {
    let io = || io::Error::from_raw_os_error(libc::EIO);
    let event = || {
        let mut event = Object::new();
        event.insert("kind", Value::String(Text::from("exit")));
        event
    };
    for step in [ObserverError::Lock(io()), ObserverError::Write(io())] {
        let written = ObserverError::Written {
            event: event(),
            error: Box::new(step),
        };
        assert_eq!(super::recorded(Err(written)).ok(), Some(Some(event())));
    }
    assert_eq!(super::recorded(Ok(Some(event()))).ok(), Some(Some(event())));
    assert_eq!(super::recorded(Ok(None)).ok(), Some(None));
    for failed in [ObserverError::Write(io()), ObserverError::Lock(io())] {
        let (kind, said) = (std::mem::discriminant(&failed), failed.to_string());
        match super::recorded(Err(failed)) {
            Err(kept) => assert_eq!(
                (std::mem::discriminant(&kept), kept.to_string()),
                (kind, said)
            ),
            Ok(event) => panic!("{said} reads as the event {event:?}"),
        }
    }
}

fn refusal<C: Clocks>(made: Result<Lane<'_, C>, Error>) -> String {
    match made {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            reason.to_string()
        }
        Err(error) => panic!("the lane is refused, not failed: {error}"),
        Ok(_) => panic!("the lane is refused"),
    }
}

#[test]
fn an_empty_process_table_path_is_refused_before_any_file() {
    let place = Place::new("lane-unnamed-table");
    let interrupt = Interrupt::new();
    let host = place.host(place.observer.as_os_str());
    let reason = refusal(Lane::new_over(
        &host,
        Path::new(""),
        role("owner", "{}"),
        &interrupt,
        System,
    ));
    assert!(reason.contains("path is empty"), "{reason}");
    assert!(!place.custody.exists(), "the refusal writes no marker");
}

#[test]
fn an_empty_custody_path_is_refused_beside_a_valid_table() {
    let place = Place::new("lane-unnamed-custody");
    let interrupt = Interrupt::new();
    let host = Host {
        custody: Path::new(""),
        ..place.host(place.observer.as_os_str())
    };
    match Lane::new_over(&host, &place.proc, role("owner", "{}"), &interrupt, System) {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            assert!(reason.to_string().contains("path is empty"), "{reason}");
        }
        Err(error) => panic!("the empty custody path is refused, not failed: {error}"),
        Ok(_) => panic!("an empty custody path is refused"),
    }
}

#[test]
fn spellings_and_links_of_one_custody_directory_hold_one_claim() {
    let place = Place::new("lane-spellings");
    fs::create_dir_all(place.scratch.0.join("spare")).expect("a sibling is made");
    fs::create_dir_all(&place.custody).expect("the custody directory is made");
    let link = place.scratch.0.join("linked");
    std::os::unix::fs::symlink(&place.custody, &link).expect("the link is made");
    let interrupt = Interrupt::new();
    let first = lane_in(&place, role("owner", "{}"), &interrupt, System);
    assert!(first.directory.is_absolute());
    let mut doubled = OsString::from("/");
    doubled.push(place.custody.as_os_str());
    let doubled = PathBuf::from(doubled);
    for spelled in [
        place.scratch.0.join("spare/../custody"),
        doubled,
        link,
        place.custody.join("."),
    ] {
        let host = Host {
            custody: &spelled,
            ..place.host(place.observer.as_os_str())
        };
        let reason = refusal(Lane::new_over(
            &host,
            &place.proc,
            role("client", "{}"),
            &interrupt,
            System,
        ));
        assert!(
            reason.contains("held by another lane"),
            "{spelled:?}: {reason}"
        );
    }
    let missing = place.scratch.0.join("absent/../custody");
    let host = Host {
        custody: &missing,
        ..place.host(place.observer.as_os_str())
    };
    let reason = refusal(Lane::new_over(
        &host,
        &place.proc,
        role("client", "{}"),
        &interrupt,
        System,
    ));
    assert!(reason.contains("cannot be resolved"), "{reason}");
    let dangling = place.scratch.0.join("dangling");
    std::os::unix::fs::symlink(place.scratch.0.join("later"), &dangling).expect("the link is made");
    let host = Host {
        custody: &dangling,
        ..place.host(place.observer.as_os_str())
    };
    let reason = refusal(Lane::new_over(
        &host,
        &place.proc,
        role("client", "{}"),
        &interrupt,
        System,
    ));
    assert!(reason.contains("cannot be resolved"), "{reason}");
    let mut slashed = dangling.clone().into_os_string();
    slashed.push("/");
    let slashed = PathBuf::from(slashed);
    let host = Host {
        custody: &slashed,
        ..place.host(place.observer.as_os_str())
    };
    let reason = refusal(Lane::new_over(
        &host,
        &place.proc,
        role("client", "{}"),
        &interrupt,
        System,
    ));
    assert!(
        reason.contains("cannot be resolved"),
        "{slashed:?}: {reason}"
    );
    let other = place.scratch.0.join("spare");
    let host = Host {
        custody: &other,
        ..place.host(place.observer.as_os_str())
    };
    assert!(
        Lane::new_over(&host, &place.proc, role("client", "{}"), &interrupt, System).is_ok(),
        "another directory is admitted beside the first lane"
    );
    drop(first);
}

#[test]
fn two_lanes_of_one_process_over_one_custody_directory_are_refused() {
    let place = Place::new("lane-claimed");
    let interrupt = Interrupt::new();
    let first = lane_in(&place, role("owner", "{}"), &interrupt, System);
    let host = place.host(place.observer.as_os_str());
    let spelled = place.custody.join(".");
    let again = Host {
        custody: &spelled,
        ..host
    };
    let reason = refusal(Lane::new_over(
        &again,
        &place.proc,
        role("client", "{}"),
        &interrupt,
        System,
    ));
    assert!(reason.contains("held by another lane"), "{reason}");
    drop(first);
    assert!(
        Lane::new_over(&host, &place.proc, role("client", "{}"), &interrupt, System).is_ok(),
        "the claim goes with the lane that held it"
    );
}

#[test]
fn an_episode_that_names_a_path_is_refused() {
    for episode in ["../x", "/x", "a/b", ""] {
        let made = Role::new(
            OsStr::new(episode),
            Text::from("p"),
            Text::from("r"),
            &Object::new(),
        );
        assert!(
            matches!(made, Err(Error::Refused { code: REJECTED, .. })),
            "{episode:?}: {made:?}"
        );
    }
}

#[test]
fn the_first_failure_stays_behind_a_later_one() {
    let place = Place::new("lane-failures");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
    lane.fail(Text::from("first"));
    lane.fail(Text::from("second"));
    assert_eq!(lane.first_failure(), Some(&Text::from("first")));
}

#[test]
fn an_entry_whose_observed_is_no_list_ends_the_relay_behind_the_append() {
    let place = Place::new("lane-entry");
    let out = place.scratch.0.join("case.stdout");
    fs::write(&out, "observe: x y\n").expect("the stream is written");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
    let mut relayed = vec![(out, 0)];
    let mut entry = entry();
    entry.insert("observed", Value::String(Text::from("x")));
    let relay = lane.relay(&case("5"), &mut entry, &mut relayed);
    assert!(matches!(relay, Err(Error::Entry)), "{relay:?}");
    assert_eq!(relayed[0].1, 13, "the offset moved past the line");
    let log = fs::read_to_string(place.observer.join("e1.jsonl")).expect("the log reads");
    assert_eq!(log.matches("\"kind\": \"observed\"").count(), 1, "{log}");
    assert_eq!(entry.get("observed"), Some(&Value::String(Text::from("x"))));
}

#[test]
fn a_stream_that_cannot_be_opened_is_skipped_and_the_next_one_relays() {
    let place = Place::new("lane-missing");
    let missing = place.scratch.0.join("case.stdout");
    let err = place.scratch.0.join("case.stderr");
    fs::write(&err, "observe: x y\n").expect("the stream is written");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
    let mut relayed = vec![(missing.clone(), 0), (err, 0)];
    let mut entry = entry();
    if let Err(error) = lane.relay(&case("5"), &mut entry, &mut relayed) {
        panic!("the relay skips the stream it cannot open: {error}");
    }
    assert_eq!((relayed[0].1, relayed[1].1), (0, 13));
    assert_eq!(seen(&observed(&entry)).len(), 1);
    fs::write(&missing, "observe: a b\n").expect("the stream is made");
    if let Err(error) = lane.relay(&case("5"), &mut entry, &mut relayed) {
        panic!("the relay reads the stream once it opens: {error}");
    }
    assert_eq!((relayed[0].1, relayed[1].1), (13, 13));
    assert_eq!(seen(&observed(&entry)).len(), 2);
}

#[test]
fn a_relayed_observation_carries_the_other_roles_last_ordinals() {
    let place = Place::new("lane-frontier");
    fs::create_dir_all(&place.observer).expect("the observer directory is made");
    let peer = r#"{"profile": "host-pair", "role": "peer", "kind": "ready", "ordinal": 1}"#;
    let other = r#"{"profile": "other", "role": "far", "kind": "ready", "ordinal": 2}"#;
    let log = place.observer.join("e1.jsonl");
    fs::write(&log, format!("{peer}\n{other}\n")).expect("the log is written");
    let out = place.scratch.0.join("case.stdout");
    fs::write(&out, "observe: x y\n").expect("the stream is written");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
    let mut relayed = vec![(out, 0)];
    let mut entry = entry();
    if let Err(error) = lane.relay(&case("5"), &mut entry, &mut relayed) {
        panic!("the relay records the observation: {error}");
    }
    let mut after = Object::new();
    after.insert("peer", Value::Integer(1_u64.into()));
    let events = observed(&entry);
    let Some(Value::Object(event)) = events.first() else {
        panic!("one observation is relayed");
    };
    assert_eq!(event.get("after"), Some(&Value::Object(after)));
    assert_eq!(event.get("ordinal"), Some(&Value::Integer(3_u64.into())));
}

#[test]
fn a_recorded_signal_ends_the_wait_before_any_snapshot() {
    let place = Place::new("lane-wait-signal");
    fs::create_dir_all(&place.observer).expect("the observer directory is made");
    let ready = r#"{"profile": "host-pair", "role": "owner", "kind": "ready", "ordinal": 1}"#;
    let log = place.observer.join("e1.jsonl");
    fs::write(&log, format!("{ready}\n")).expect("the log is written");
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let waiter = role("client", r#"{"after": "owner"}"#);
    let mut lane = lane_in(&place, waiter, &interrupt, Hooked::new());
    let waited = lane.wait_after(&case("5"), Duration::from_secs(5));
    assert!(matches!(waited, Ok(None)), "{waited:?}");
    assert_eq!(lane.clocks.slept, 0);
    let after = fs::read_to_string(&log).expect("the log reads");
    assert_eq!(
        after,
        format!("{ready}\n"),
        "no acknowledgement is appended"
    );
    drop(lane);
    let unsignalled = Interrupt::new();
    let waiter = role("client", r#"{"after": "owner"}"#);
    let mut lane = lane_in(&place, waiter, &unsignalled, System);
    let waited = lane.wait_after(&case("5"), Duration::from_secs(5));
    assert!(
        matches!(waited, Ok(Some(_))),
        "with no signal the readiness is acknowledged"
    );
}

#[test]
fn with_no_log_the_wait_runs_to_its_limit() {
    let place = Place::new("lane-wait-unlogged");
    let interrupt = Interrupt::new();
    let waiter = role("client", r#"{"after": "owner"}"#);
    let host = place.host(OsStr::new(""));
    let mut clocks = Hooked::new();
    clocks.step = Some(poll_ns());
    clocks.sleeps = false;
    let mut lane = match Lane::new_over(&host, &place.proc, waiter, &interrupt, clocks) {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made: {error}"),
    };
    let waited = lane.wait_after(&case("5"), Duration::from_millis(300));
    assert!(matches!(waited, Ok(None)), "{waited:?}");
    assert_eq!(
        lane.clocks.slept, 6,
        "the wait polls until its limit of 0.3 seconds"
    );
}

#[test]
fn a_signal_recorded_during_the_wait_ends_it_at_the_next_turn() {
    let place = Place::new("lane-wait-signal-later");
    fs::create_dir_all(&place.observer).expect("the observer directory is made");
    let log = place.observer.join("e1.jsonl");
    let interrupt = Interrupt::new();
    let mut clocks = Hooked::new();
    clocks.step = Some(poll_ns());
    clocks.sleeps = false;
    clocks.log = Some(log.clone());
    clocks.on_sleep = Box::new(|_| {
        interrupt.record(libc::SIGTERM);
        fs::write(&log, "{\n").expect("a line that is no JSON is written");
    });
    let waiter = role("client", r#"{"after": "owner"}"#);
    let mut lane = lane_in(&place, waiter, &interrupt, clocks);
    let waited = lane.wait_after(&case("5"), Duration::from_secs(5));
    assert!(matches!(waited, Ok(None)), "{waited:?}");
    assert_eq!(
        lane.clocks.slept, 1,
        "the turn behind the signal takes no snapshot"
    );
    let written = fs::read_to_string(place.observer.join("e1.jsonl")).expect("the log reads");
    assert_eq!(written, "{\n", "no acknowledgement is appended");
}

#[test]
fn a_lock_held_past_the_observer_s_limit_fails_the_snapshot_on_the_scripted_clock() {
    let place = Place::new("lane-wait-held");
    fs::create_dir_all(&place.observer).expect("the observer directory is made");
    let log = place.observer.join("e1.jsonl");
    fs::write(&log, "").expect("the log is made");
    let holder = File::open(&log).expect("the holder opens the log");
    assert!(holder.try_lock().is_ok(), "the holder locks the log");
    let interrupt = Interrupt::new();
    let mut clocks = Hooked::new();
    clocks.step = Some(poll_ns());
    clocks.sleeps = false;
    clocks.log = Some(log.clone());
    let waiter = role("client", r#"{"after": "owner"}"#);
    let mut lane = lane_in(&place, waiter, &interrupt, clocks);
    let waited = lane.wait_after(&case("5"), Duration::from_secs(60));
    drop(holder);
    assert!(
        matches!(waited, Err(Error::Observer(ObserverError::Held { .. }))),
        "{waited:?}"
    );
    assert!(lane.clocks.waited >= 100, "{}", lane.clocks.waited);
    assert_eq!(lane.clocks.slept, 0, "a lock wait is no poll of the lane");
}

#[test]
fn a_role_with_no_after_waits_for_nothing() {
    let place = Place::new("lane-wait-none");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("client", "{}"), &interrupt, Hooked::new());
    let waited = lane.wait_after(&case("5"), Duration::from_secs(5));
    assert!(matches!(waited, Ok(None)), "{waited:?}");
    assert_eq!((lane.clocks.reads.get(), lane.clocks.slept), (0, 0));
}

#[test]
fn role_events_refuses_a_line_that_is_no_object_and_an_event_of_this_profile_with_no_role() {
    let place = Place::new("lane-role-events");
    let interrupt = Interrupt::new();
    let lane = lane_in(&place, role("client", "{}"), &interrupt, System);
    let owner = Text::from("owner");
    let parsed = |line: &str| json::parse(line).expect("JSON");
    let scalar = [parsed("[1]")];
    let not_object = lane.observer.role_events(&scalar, &owner);
    assert!(
        matches!(
            not_object,
            Err(ObserverError::Event(EventError::NotObject(_)))
        ),
        "{not_object:?}"
    );
    let roleless = [parsed(r#"{"profile": "host-pair", "kind": "ready"}"#)];
    let missing = lane.observer.role_events(&roleless, &owner);
    assert!(
        matches!(
            missing,
            Err(ObserverError::Event(EventError::Missing("role")))
        ),
        "{missing:?}"
    );
    let elsewhere = [parsed(r#"{"profile": "other", "kind": "ready"}"#)];
    let kept = lane.observer.role_events(&elsewhere, &owner);
    assert!(kept.is_ok_and(|kept| kept.is_empty()));
}

/// A FIFO with no writer at a relayed stream's name is skipped, and the next stream relays, inside
/// the case's bound: the relay's open of a stream waits for no writer. A relay that opens the
/// stream with a blocking open waits there, and the bound fails the case.
#[test]
fn a_fifo_at_a_stream_s_name_is_skipped_with_no_wait_and_the_next_stream_relays() {
    let relayed = crate::gameday::test_support::within_deadline("a relay beside a FIFO", || {
        let place = Place::new("lane-fifo");
        let pipe = place.scratch.0.join("case.stdout");
        super::super::kill::tests::fifo(&pipe);
        let err = place.scratch.0.join("case.stderr");
        fs::write(&err, "observe: x y\n").expect("the stream is written");
        let interrupt = Interrupt::new();
        let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
        let mut relayed = vec![(pipe, 0), (err, 0)];
        let mut entry = entry();
        let ended = lane.relay(&case("5"), &mut entry, &mut relayed);
        let ended = ended.map_err(|error| error.to_string());
        (
            ended,
            relayed[0].1,
            relayed[1].1,
            seen(&observed(&entry)).len(),
        )
    });
    assert_eq!(relayed, (Ok(()), 0, 13, 1));
}

/// The lane's reads of a transcript during a case stop at the budget of a transcript. A stream
/// whose hole reaches five bytes past the budget gives the relay's read the budget's count of
/// bytes from its start and the five behind them from the budget's offset; a read to the
/// stream's end returns it whole at the first. The case moves the offset itself; the relay's own
/// move past a chunk of the full budget that holds no line feed is held by
/// `the_relay_moves_past_a_line_longer_than_the_budget_and_relays_no_part_of_it`. The
/// reader of a whole
/// transcript gives no text of that stream, of which no part is read as the case's output, and
/// gives the text of a stream within the budget.
#[test]
fn a_transcript_past_the_lane_s_budget_is_read_in_turns_by_the_relay_and_whole_by_no_reader() {
    let scratch = Scratch::new("lane-budget");
    let (long, short) = (scratch.0.join("long"), scratch.0.join("short"));
    let budget = u64::try_from(TRANSCRIPT_BYTES).expect("the budget fits");
    let hole = File::create(&long).expect("the stream is made");
    sparse(&hole, budget + 5);
    fs::write(&short, "READY\n").expect("the stream is written");
    let read = |offset: u64| super::past(&long, offset, budget).map(|bytes| bytes.len());
    assert_eq!(read(0), Some(TRANSCRIPT_BYTES));
    assert_eq!(read(budget), Some(5));
    assert_eq!(super::transcript(&long), None);
    assert_eq!(super::transcript(&short), Some(Text::from("READY")));
}

/// No part of a line longer than the budget of a transcript is an observation, and the relay
/// goes on behind such a line. The stream holds one line of the budget's count of bytes and
/// seventeen more, whose last seventeen read `observe: inside 0`, and behind its line feed the
/// line `observe: behind 1`. The first turn reads a chunk of the full budget with no line feed
/// and moves past it; the second stands inside the line, drops its rest and relays the line
/// behind it. A relay that stays at the line's start relays nothing, and one that reads the
/// line's rest as a line of its own relays `inside` as well.
#[test]
fn the_relay_moves_past_a_line_longer_than_the_budget_and_relays_no_part_of_it() {
    let place = Place::new("lane-long-line");
    let out = place.scratch.0.join("case.stdout");
    let budget = u64::try_from(TRANSCRIPT_BYTES).expect("the budget fits");
    let behind = b"observe: inside 0\nobserve: behind 1\n";
    let end = budget + u64::try_from(behind.len()).expect("the length fits");
    let stream = File::create(&out).expect("the stream is made");
    sparse(&stream, end);
    stream
        .write_all_at(behind, budget)
        .expect("the line's end and the line behind it are written");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
    let mut relayed = vec![(out, 0)];
    let mut entry = entry();
    for turn in 0..3 {
        if let Err(error) = lane.relay(&case("5"), &mut entry, &mut relayed) {
            panic!("turn {turn}: the relay reads the stream: {error}");
        }
    }
    let names: Vec<Value> = seen(&observed(&entry))
        .into_iter()
        .map(|event| match event {
            Value::Array(members) => members[0].clone(),
            other => panic!("a seen event is a list, not {other:?}"),
        })
        .collect();
    assert_eq!(names, [Value::String(Text::from("behind"))]);
    assert_eq!(relayed[0].1, end);
}
