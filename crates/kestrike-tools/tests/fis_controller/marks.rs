//! The marks: each mark's bytes, the ordinal it records in `effect_window`, the event it appends,
//! and a mark whose append or write fails; and [`event`] over a log of three roles. Each row's
//! values are the mark's on the same log.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use kestrike_tools::fis_controller::{
    Failure, Marks, Opening, Section, event, observer, observer_failure,
};
use kestrike_tools::hardware_host::{Observer, ObserverError, POLL};
use kestrike_tools::host_stop::{Delivered, Disk, Interrupted, Record, Signal};
use kestrike_tools::json::{self, Integer, Object, Text, Value};
use kestrike_tools::python::repr;

use crate::fis_support::Folder;
use crate::fis_support::clock::{Clock, nanoseconds};

fn text(value: &str) -> Text {
    Text::from(value)
}

fn integer(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn section() -> Section {
    Section::new(Opening {
        profile: text("fis-read-latency"),
        episode: text("e1"),
        action: Value::Null,
        attachment: Value::Null,
        targets: Value::Null,
        test_timeout_io_us: Value::Null,
        production_timeout_io_us: Value::Null,
        kernel_nvme_io_timeout: None,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Which {
    Started,
    Ended,
    Abandoned,
}

/// One mark's arrangement: the log's lines before it, the `effect_window` before it, whether the
/// episode has a log, and whether a directory stands at the mark's name.
struct Arranged {
    which: Which,
    logged: bool,
    prior: u64,
    window: Option<&'static [(&'static str, Option<u64>)]>,
    blocked: bool,
}

/// What a mark left: its error's kind and text, the section's `effect_window`, the mark's text and
/// each event of the log with a `kind` as `kind ordinal experiment role profile`.
#[derive(Debug, PartialEq)]
struct Marked {
    ordinal: Option<u64>,
    error: Option<String>,
    window: Option<String>,
    mark: Option<String>,
    events: Vec<String>,
}

fn marked(scratch: &Folder, name: &str, arranged: &Arranged) -> (Marked, usize) {
    let directory = scratch.path().join(format!("marks-{name}"));
    fs::create_dir(&directory).expect("the directory is made");
    let log = directory.join("obs");
    if arranged.prior > 0 {
        fs::create_dir(&log).expect("the log's directory is made");
        let lines: String = (0..arranged.prior)
            .map(|n| format!("{{\"n\": {n}}}\n"))
            .collect();
        fs::write(log.join("e1.jsonl"), lines).expect("the log is written");
    }
    let observer = observer(
        if arranged.logged {
            log.as_os_str()
        } else {
            OsStr::new("")
        },
        OsStr::new("e1"),
        text("p"),
    );
    let marks = Marks::new(&directory.join("art"), OsStr::new("e1")).expect("the marks resolve");
    let mark = match arranged.which {
        Which::Started => marks.started(),
        Which::Ended => marks.ended(),
        Which::Abandoned => marks.abandoned(),
    }
    .to_path_buf();
    if arranged.blocked {
        fs::create_dir_all(&mark).expect("the directory is made");
    }
    let mut section = section();
    if let Some(window) = arranged.window {
        let mut members = Object::new();
        for (key, value) in window {
            members.insert(*key, value.map_or(Value::Null, integer));
        }
        section
            .insert("effect_window", Value::Object(members))
            .expect("effect_window is the caller's");
    }
    let clock = Clock::at(100.0).patient();
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let experiment = text("EXP1");
    let result = match arranged.which {
        Which::Started => marks
            .start(
                &Disk,
                &observer,
                &mut clock.clone(),
                &mut record,
                &mut section,
                &experiment,
            )
            .map(Some),
        Which::Ended => marks
            .end(
                &Disk,
                &observer,
                &mut clock.clone(),
                &mut record,
                &mut section,
                &experiment,
            )
            .map(Some),
        Which::Abandoned => marks.abandon(&Disk, &mut record).map(|()| None),
    };
    let ordinal = result
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map(|ordinal| ordinal.to_string().parse().expect("an ordinal is digits"));
    let error = result.err().map(|error| match error {
        Failure::System(error) => format!("system: {error}"),
        Failure::Unreadable(_) => "unreadable".to_owned(),
        other => panic!("{other:?} is no failure of a mark"),
    });
    if !arranged.logged {
        assert!(
            crate::fis_support::listing(&directory).is_empty(),
            "{name}: with no log the mark makes nothing"
        );
    }
    let events = read_events(&log.join("e1.jsonl"));
    let marked = Marked {
        ordinal,
        error,
        window: section.get("effect_window").map(json::line_sorted),
        mark: mark
            .is_file()
            .then(|| fs::read_to_string(&mark).expect("the mark reads")),
        events,
    };
    (marked, uncontended(&clock))
}

fn read_events(log: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(log) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(
            |line| match json::parse(line).expect("a line of the log is JSON") {
                Value::Object(event) if event.get("kind").is_some() => Some(
                    ["kind", "ordinal", "experiment", "role", "profile"]
                        .iter()
                        .map(|key| event.get(key).map_or_else(|| "None".to_owned(), repr))
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                _ => None,
            },
        )
        .collect()
}

fn expected(
    error: Option<&str>,
    window: Option<&str>,
    mark: Option<&str>,
    events: &[&str],
) -> Marked {
    Marked {
        ordinal: None,
        error: error.map(str::to_owned),
        window: window.map(str::to_owned),
        mark: mark.map(str::to_owned),
        events: events.iter().map(|event| (*event).to_owned()).collect(),
    }
}

impl Marked {
    /// The row's outcome with the ordinal the mark returns.
    fn returning(mut self, ordinal: u64) -> Self {
        self.ordinal = Some(ordinal);
        self
    }
}

const fn arranged(
    which: Which,
    prior: u64,
    window: Option<&'static [(&'static str, Option<u64>)]>,
) -> Arranged {
    Arranged {
        which,
        logged: true,
        prior,
        window,
        blocked: false,
    }
}

/// A mark appends its event, records its ordinal in `effect_window`, then writes the ordinal: the
/// start's mark replaces any window that stood, the end's adds `end_ordinal` to it, and the abandon
/// mark holds `abandoned`. An append reads the clock twice.
#[test]
fn each_mark_appends_its_event_then_records_and_writes_its_ordinal() {
    let scratch = Folder::new("marks");
    let started = |ordinal: u64| format!("'fault-start' {ordinal} 'EXP1' 'fis' 'p'");
    let ended = |ordinal: u64| format!("'fault-end' {ordinal} 'EXP1' 'fis' 'p'");
    for (name, arrangement, want, readings) in [
        (
            "start",
            arranged(Which::Started, 0, None),
            expected(
                None,
                Some(r#"{"start_ordinal": 1}"#),
                Some("1"),
                &[&started(1)],
            )
            .returning(1),
            2,
        ),
        (
            "start-after-two",
            arranged(Which::Started, 2, None),
            expected(
                None,
                Some(r#"{"start_ordinal": 3}"#),
                Some("3"),
                &[&started(3)],
            )
            .returning(3),
            2,
        ),
        (
            "start-again",
            arranged(
                Which::Started,
                4,
                Some(&[("start_ordinal", Some(1)), ("end_ordinal", Some(2))]),
            ),
            expected(
                None,
                Some(r#"{"start_ordinal": 5}"#),
                Some("5"),
                &[&started(5)],
            )
            .returning(5),
            2,
        ),
        (
            "end",
            arranged(
                Which::Ended,
                3,
                Some(&[("start_ordinal", Some(2)), ("start_time", None)]),
            ),
            expected(
                None,
                Some(r#"{"end_ordinal": 4, "start_ordinal": 2, "start_time": null}"#),
                Some("4"),
                &[&ended(4)],
            )
            .returning(4),
            2,
        ),
        (
            "abandon",
            arranged(Which::Abandoned, 0, None),
            expected(None, None, Some("abandoned"), &[]),
            0,
        ),
    ] {
        let (got, read) = marked(&scratch, name, &arrangement);
        assert_eq!(got, want, "{name}");
        assert_eq!(read, readings, "{name}: the clock's readings");
    }
}

/// A mark whose append gives no event, as an episode with no observer log gives none, fails before
/// `effect_window` changes; an end with no window fails after its event was appended; and a write
/// that fails returns its system error with the ordinal recorded.
#[test]
fn a_mark_that_fails_leaves_the_section_as_its_steps_left_it() {
    // The scratch directory's name holds a single quote, so each error's quoted path stands
    // between double quotes.
    let scratch = Folder::new("mark's-failing");
    let blocked = |which, prior, window| Arranged {
        blocked: true,
        ..arranged(which, prior, window)
    };
    let unlogged = |which, window| Arranged {
        logged: false,
        ..arranged(which, 0, window)
    };
    let rename = |name: &str, mark: &str| {
        scratch.filled(&format!(
            "system: [Errno 21] Is a directory: '<d>/marks-{name}/art/fis-e1.{mark}.partial' -> \
             '<d>/marks-{name}/art/fis-e1.{mark}'"
        ))
    };
    for (name, arrangement, want) in [
        (
            "start-unlogged",
            unlogged(Which::Started, Some(&[("start_ordinal", Some(9))][..])),
            expected(
                Some("unreadable"),
                Some(r#"{"start_ordinal": 9}"#),
                None,
                &[],
            ),
        ),
        (
            "start-blocked",
            blocked(Which::Started, 0, None),
            expected(
                Some(&rename("start-blocked", "started")),
                Some(r#"{"start_ordinal": 1}"#),
                None,
                &["'fault-start' 1 'EXP1' 'fis' 'p'"],
            ),
        ),
        (
            "end-no-window",
            arranged(Which::Ended, 1, None),
            expected(
                Some("unreadable"),
                None,
                None,
                &["'fault-end' 2 'EXP1' 'fis' 'p'"],
            ),
        ),
        (
            "end-unlogged",
            unlogged(Which::Ended, Some(&[("start_ordinal", Some(2))][..])),
            expected(
                Some("unreadable"),
                Some(r#"{"start_ordinal": 2}"#),
                None,
                &[],
            ),
        ),
        (
            "end-blocked",
            blocked(Which::Ended, 1, Some(&[("start_ordinal", Some(1))][..])),
            expected(
                Some(&rename("end-blocked", "ended")),
                Some(r#"{"end_ordinal": 2, "start_ordinal": 1}"#),
                None,
                &["'fault-end' 2 'EXP1' 'fis' 'p'"],
            ),
        ),
    ] {
        let (got, _) = marked(&scratch, name, &arrangement);
        assert_eq!(got, want, "{name}");
    }
}

/// The log of three roles, `fis`, `r` and `w`, under the profiles `p` and `q`, as JSON lines.
const LOG: &[&str] = &[
    r#"{"name": "timeout", "ordinal": 1, "profile": "p", "role": "fis"}"#,
    r#"{"name": "timeout", "ordinal": 2, "profile": "p", "role": "r"}"#,
    r#"{"name": "timeout", "ordinal": 3, "profile": "p", "role": "w"}"#,
    r#"{"name": "restored", "ordinal": 4, "profile": "p", "role": "r"}"#,
    r#"{"name": "timeout", "ordinal": 5, "profile": "q", "role": "r"}"#,
    r#"{"name": "timeout", "ordinal": 6.5, "profile": "p", "role": "r"}"#,
    r#"{"name": "restored", "ordinal": true, "profile": "p", "role": "w"}"#,
    r#"{"kind": "ready", "ordinal": 8, "profile": "p", "role": "r"}"#,
    r#"{"name": "late", "profile": "p", "role": "r"}"#,
];

/// The ordinal of each query's event as Python's `repr` writes it, `None` for no event and `error`
/// for a refusal, with the count of the clock's readings of an uncontended run.
fn found(
    scratch: &Folder,
    name: &str,
    lines: &[&str],
    queries: &[(&str, i64, &str)],
) -> (Vec<String>, usize) {
    let frontiers: Vec<String> = queries
        .iter()
        .map(|(_, after, _)| after.to_string())
        .collect();
    let queries: Vec<(&str, &str, &str)> = queries
        .iter()
        .zip(&frontiers)
        .map(|((query, _, role), after)| (*query, after.as_str(), *role))
        .collect();
    found_json(scratch, name, lines, &queries)
}

/// [`found`] with each frontier given as JSON text.
fn found_json(
    scratch: &Folder,
    name: &str,
    lines: &[&str],
    queries: &[(&str, &str, &str)],
) -> (Vec<String>, usize) {
    let directory = scratch.path().join(format!("event-{name}"));
    fs::create_dir_all(directory.join("obs")).expect("the directory is made");
    let log: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(directory.join("obs/e1.jsonl"), log).expect("the log is written");
    let observer: Observer = observer(
        directory.join("obs").as_os_str(),
        OsStr::new("e1"),
        text("p"),
    );
    let mut clock = Clock::at(100.0).patient();
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut got = Vec::new();
    for (query, after, role) in queries {
        let after = json::parse(after).expect("the frontier is JSON");
        let read = event(
            &observer,
            &mut clock,
            &mut record,
            query,
            &after,
            &text("p"),
            &text(role),
        );
        got.push(match read {
            Ok(Some(event)) => repr(event.get("ordinal").expect("a found event has an ordinal")),
            Ok(None) => "None".to_owned(),
            Err(Failure::Unreadable(_)) => "error".to_owned(),
            Err(other) => panic!("{other:?} is no refusal of an event"),
        });
    }
    (got, uncontended(&clock))
}

/// Each query finds its event: the first of its name past the ordinal, of the lane's
/// profile and role, an event of another role or profile passed over; a boolean ordinal counts as 0
/// or 1 and a fraction compares by its value; each query reads the log anew, with one reading of the
/// clock.
#[test]
fn an_event_is_the_first_of_its_name_past_the_ordinal_of_the_lane_s_role() {
    let scratch = Folder::new("event");
    let queries = [
        ("timeout", 0, "r"),
        ("timeout", 2, "r"),
        ("timeout", 6, "r"),
        ("timeout", 7, "r"),
        ("timeout", 0, "w"),
        ("timeout", 0, "fis"),
        ("restored", 0, "r"),
        ("restored", 4, "r"),
        ("restored", 0, "w"),
        ("restored", 1, "w"),
        ("ready", 0, "r"),
        ("late", 0, "w"),
    ];
    let (got, readings) = found(&scratch, "three-roles", LOG, &queries);
    assert_eq!(
        got,
        [
            "2", "6.5", "6.5", "None", "3", "1", "4", "None", "True", "None", "None", "error"
        ]
    );
    assert_eq!(readings, queries.len(), "one reading per read of the log");
    let fraction = [
        r#"{"name": "timeout", "ordinal": 2.5, "profile": "p", "role": "r"}"#,
        r#"{"name": "timeout", "ordinal": -0.5, "profile": "p", "role": "r"}"#,
    ];
    let (got, _) = found(
        &scratch,
        "fraction",
        &fraction,
        &[
            ("timeout", 2, "r"),
            ("timeout", 3, "r"),
            ("timeout", -1, "r"),
        ],
    );
    assert_eq!(got, ["2.5", "None", "2.5"]);
}

/// An event up to the one found that is no object, and one of the name with no ordinal or with one
/// of no order, is refused; the same shapes past the event found, or under another name, are decoded
/// with the rest of the log and their members are not checked.
#[test]
fn an_event_of_another_shape_before_the_one_found_is_refused() {
    let scratch = Folder::new("event-refused");
    let mut listed = vec!["[1]"];
    listed.extend_from_slice(LOG);
    let (got, _) = found(
        &scratch,
        "not-object-first",
        &listed,
        &[("timeout", 0, "r")],
    );
    assert_eq!(got, ["error"]);
    let after = [LOG[0], LOG[1], "[1]"];
    let (got, _) = found(
        &scratch,
        "not-object-after",
        &after,
        &[("timeout", 0, "r"), ("timeout", 2, "r")],
    );
    assert_eq!(got, ["2", "error"]);
    let (got, _) = found(&scratch, "late-without-ordinal", LOG, &[("late", 0, "r")]);
    assert_eq!(got, ["error"]);
    let texted = [r#"{"name": "timeout", "ordinal": "3", "role": "r", "profile": "p"}"#];
    let (got, _) = found(
        &scratch,
        "text-ordinal",
        &texted,
        &[("timeout", 0, "r"), ("restored", 0, "r")],
    );
    assert_eq!(got, ["error", "None"]);
    let other = [r#"{"name": "x", "ordinal": null}"#, LOG[1]];
    let (got, _) = found(&scratch, "null-ordinal", &other, &[("timeout", 0, "r")]);
    assert_eq!(got, ["2"]);
}

/// An append failure leaves `effect_window` and the mark as they were, both where neither stood and
/// where an earlier start left the ordinal 9 in each. Control: the same start with its append
/// passing records the ordinal 1 in both, over what stood.
#[test]
fn a_failed_append_leaves_the_section_and_the_mark_as_they_were() {
    for seeded in [false, true] {
        let scratch = Folder::new("marks-append");
        for arm in ["signal", "file", "open", "control"] {
            let directory = scratch.path().join(format!("append-{arm}"));
            fs::create_dir(&directory).expect("the directory is made");
            let log = directory.join("obs");
            if arm == "file" {
                fs::write(&log, "x").expect("the file is written");
            }
            if arm == "open" {
                fs::create_dir_all(log.join("deeper/e1.jsonl")).expect("the directory is made");
            }
            let observer = observer(log.join("deeper").as_os_str(), OsStr::new("e1"), text("p"));
            let marks = Marks::new(&directory.join("art"), OsStr::new("e1")).expect("resolves");
            let store = crate::fis_support::delivered();
            let mut record = Record::new(store);
            record.arm();
            let mut clock = if arm == "signal" {
                Clock::at(100.0)
            } else {
                Clock::at(100.0).patient()
            };
            let held = (arm == "signal").then(|| {
                fs::create_dir_all(log.join("deeper")).expect("the directory is made");
                let holder =
                    fs::File::create(log.join("deeper/e1.jsonl")).expect("the log is made");
                holder.lock().expect("the lock is held");
                clock.signal_at(100.02, Signal::Terminate, store);
                holder
            });
            let mut section = section();
            if seeded {
                let mut window = Object::new();
                window.insert("start_ordinal", integer(9));
                section
                    .insert("effect_window", Value::Object(window))
                    .expect("effect_window is the caller's");
                fs::create_dir(directory.join("art")).expect("the directory is made");
                fs::write(marks.started(), "9").expect("the earlier mark is written");
            }
            let before = section.clone();
            let marked = marks.start(
                &Disk,
                &observer,
                &mut clock,
                &mut record,
                &mut section,
                &text("EXP1"),
            );
            let name = format!("{arm}, seeded {seeded}");
            match arm {
                "signal" => {
                    assert_eq!(
                        marked,
                        Err(Failure::Interrupted(Interrupted(Signal::Terminate))),
                        "{name}"
                    );
                    assert_eq!(
                        clock.readings(),
                        2,
                        "{name}: the entry's read passed, one try refused"
                    );
                    assert_eq!(
                        clock.sleeps(),
                        [POLL],
                        "{name}: the wait's first sleep raises it"
                    );
                    assert_eq!(clock.now(), nanoseconds(100.02), "{name}");
                }
                "file" => assert!(
                    matches!(marked, Err(Failure::System(_))),
                    "{name}: {marked:?}"
                ),
                "open" => {
                    let Err(Failure::System(error)) = &marked else {
                        panic!("{name}: {marked:?} is a system error");
                    };
                    assert_eq!(
                        error.to_string(),
                        scratch.filled(
                            "[Errno 21] Is a directory: '<d>/append-open/obs/deeper/e1.jsonl'"
                        ),
                        "{name}: a failed open names the log"
                    );
                }
                _ => assert_eq!(marked, Ok(Integer::from(1u64)), "{name}"),
            }
            let mark = fs::read_to_string(marks.started()).ok();
            if arm == "control" {
                assert_eq!(
                    section
                        .get("effect_window")
                        .map(json::line_sorted)
                        .as_deref(),
                    Some(r#"{"start_ordinal": 1}"#),
                    "{name}"
                );
                assert_eq!(mark.as_deref(), Some("1"), "{name}");
            } else {
                assert_eq!(section, before, "{name}: the section is as it was");
                assert_eq!(
                    mark.as_deref(),
                    seeded.then_some("9"),
                    "{name}: the mark is as it was"
                );
            }
            drop(held);
        }
    }
}

/// The marks stand under the artifacts directory with its links resolved, and a link at a mark's
/// own name stays a link: the start's write refuses it with `ELOOP`, its window recorded.
#[test]
fn the_marks_stand_under_the_resolved_directory_and_a_link_at_a_mark_is_refused() {
    let scratch = Folder::new("marks-resolved");
    let real = scratch.path().join("real");
    fs::create_dir(&real).expect("the directory is made");
    let via = scratch.path().join("via");
    std::os::unix::fs::symlink(&real, &via).expect("linked");
    let marks = Marks::new(&via, OsStr::new("e1")).expect("resolves");
    assert_eq!(marks.started(), real.join("fis-e1.started"));
    assert_eq!(marks.ended(), real.join("fis-e1.ended"));
    assert_eq!(marks.abandoned(), real.join("fis-e1.abandoned"));
    std::os::unix::fs::symlink(real.join("elsewhere"), marks.started()).expect("linked");
    let observer = observer(
        scratch.path().join("obs").as_os_str(),
        OsStr::new("e1"),
        text("p"),
    );
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut section = section();
    let marked = marks.start(
        &Disk,
        &observer,
        &mut Clock::at(100.0).patient(),
        &mut record,
        &mut section,
        &text("EXP1"),
    );
    let Err(Failure::System(error)) = marked else {
        panic!("{marked:?} is a system error");
    };
    assert_eq!(
        error.to_string(),
        scratch.filled("[Errno 40] Too many levels of symbolic links: '<d>/real/fis-e1.started'")
    );
    assert_eq!(
        section
            .get("effect_window")
            .map(json::line_sorted)
            .as_deref(),
        Some(r#"{"start_ordinal": 1}"#)
    );
    assert!(
        fs::symlink_metadata(marks.started())
            .expect("lstat")
            .file_type()
            .is_symlink()
    );
    assert!(
        !real.join("elsewhere").exists(),
        "the link's target is not made"
    );
}

/// A frontier a caller took from the log compares by exact value as an ordinal does: an infinite
/// ordinal is past every whole frontier, a float equal to the frontier is not past it, a boolean or
/// a float frontier compares by its value, nothing is past a NaN or an infinite frontier, two
/// strings compare by code point and an equal one is not past, integers past 2^53 compare exactly
/// beside a float, a whole ordinal is past a fractional frontier below it and not past an equal
/// float, and a string beside a number, or two arrays, are refused at the first comparison.
#[test]
fn a_frontier_compares_by_exact_value_or_by_code_point() {
    let scratch = Folder::new("event-numbers");
    let lines = [
        r#"{"name": "t", "ordinal": NaN, "profile": "p", "role": "r"}"#,
        r#"{"name": "t", "ordinal": Infinity, "profile": "p", "role": "r"}"#,
        r#"{"name": "u", "ordinal": -Infinity, "profile": "p", "role": "r"}"#,
        r#"{"name": "u", "ordinal": 2.0, "profile": "p", "role": "r"}"#,
        r#"{"name": "u", "ordinal": 3, "profile": "p", "role": "r"}"#,
        r#"{"name": "s", "ordinal": "b", "profile": "p", "role": "r"}"#,
        r#"{"name": "w", "ordinal": 9007199254740993, "profile": "p", "role": "r"}"#,
        r#"{"name": "x", "ordinal": 9007199254740996.0, "profile": "p", "role": "r"}"#,
        r#"{"name": "z", "ordinal": 0, "profile": "p", "role": "r"}"#,
        r#"{"name": "a", "ordinal": [2], "profile": "p", "role": "r"}"#,
    ];
    let queries = [
        ("t", "0", "r"),
        ("t", "1000000000000000000000000000000", "r"),
        ("u", "2", "r"),
        ("u", "1.5", "r"),
        ("u", "2.0", "r"),
        ("u", "true", "r"),
        ("u", "NaN", "r"),
        ("u", "Infinity", "r"),
        ("u", "-Infinity", "r"),
        ("u", r#""x""#, "r"),
        ("s", r#""a""#, "r"),
        ("s", r#""c""#, "r"),
        ("s", r#""b""#, "r"),
        ("w", "9007199254740992.0", "r"),
        ("x", "9007199254740995", "r"),
        ("z", "-0.5", "r"),
        ("u", "3.0", "r"),
        ("a", "[1]", "r"),
    ];
    let (got, _) = found_json(&scratch, "numbers", &lines, &queries);
    assert_eq!(
        got,
        [
            "inf",
            "inf",
            "3",
            "2.0",
            "3",
            "2.0",
            "None",
            "None",
            "2.0",
            "error",
            "'b'",
            "None",
            "None",
            "9007199254740993",
            "9007199254740996.0",
            "0",
            "None",
            "error",
        ]
    );
}

/// A lock another holder keeps past the observer's 5 s limit is the refused attempt's system error, worded as
/// the wait, with the clock read until the limit passed; a log line that is no JSON is refused as
/// unreadable by a mark's append and by an event's read alike; a log that ends within a line is
/// refused as unreadable by a mark's append alone, since a read refuses no log for its last
/// line's end; and a log that is no regular file, by the error of one that cannot seek, is the
/// system error naming no file. Each leaves the section without a window.
#[test]
fn an_observer_failure_reaches_a_mark_and_an_event_by_its_kind() {
    let scratch = Folder::new("marks-observer");
    let directory = scratch.path().join("held");
    fs::create_dir_all(directory.join("obs")).expect("the directory is made");
    let holder = fs::File::create(directory.join("obs/e1.jsonl")).expect("the log is made");
    holder.lock().expect("the lock is held");
    let log = observer(
        directory.join("obs").as_os_str(),
        OsStr::new("e1"),
        text("p"),
    );
    let marks = Marks::new(&directory.join("art"), OsStr::new("e1")).expect("resolves");
    let mut clock = Clock::at(100.0);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut section = section();
    let marked = marks.start(
        &Disk,
        &log,
        &mut clock,
        &mut record,
        &mut section,
        &text("EXP1"),
    );
    let Err(Failure::System(error)) = marked else {
        panic!("{marked:?} is a system error");
    };
    assert_eq!(error.errno(), Some(libc::EWOULDBLOCK));
    assert_eq!(
        error.to_string(),
        scratch.filled("[Errno 11] the observer log <d>/held/obs/e1.jsonl stayed locked for 5.0 s")
    );
    assert!(
        clock.now() >= crate::fis_support::clock::nanoseconds(105.0),
        "the wait ran its 5 s"
    );
    assert!(!section.contains("effect_window"));
    drop(holder);

    let directory = scratch.path().join("malformed");
    fs::create_dir_all(directory.join("obs")).expect("the directory is made");
    let mut clock = Clock::at(100.0).patient();
    let matching = "{\"name\": \"t\", \"ordinal\": 1, \"profile\": \"p\", \"role\": \"r\"}\n";
    fs::write(directory.join("obs/e1.jsonl"), matching).expect("the log is written");
    let log = observer(
        directory.join("obs").as_os_str(),
        OsStr::new("e1"),
        text("p"),
    );
    let alone = event(
        &log,
        &mut clock,
        &mut record,
        "t",
        &Value::Integer(Integer::from(0u64)),
        &text("p"),
        &text("r"),
    )
    .expect("the read ends")
    .expect("the control finds the event");
    assert_eq!(
        alone.get("ordinal"),
        Some(&Value::Integer(Integer::from(1u64)))
    );
    fs::write(
        directory.join("obs/e1.jsonl"),
        format!("{matching}not json\n"),
    )
    .expect("the log is written");
    let marks = Marks::new(&directory.join("art"), OsStr::new("e1")).expect("resolves");
    let marked = marks.start(
        &Disk,
        &log,
        &mut clock,
        &mut record,
        &mut section,
        &text("EXP1"),
    );
    assert!(matches!(marked, Err(Failure::Unreadable(_))), "{marked:?}");
    let read = event(
        &log,
        &mut clock,
        &mut record,
        "t",
        &Value::Integer(Integer::from(0u64)),
        &text("p"),
        &text("r"),
    );
    assert!(
        matches!(read, Err(Failure::Unreadable(_))),
        "a line past a real match fails the read: {read:?}"
    );
    assert!(!section.contains("effect_window"));

    let seek = ObserverError::Open(std::io::Error::from_raw_os_error(libc::ESPIPE));
    let open = ObserverError::Open(std::io::Error::from_raw_os_error(libc::EACCES));
    let unseekable = observer_failure(seek, &log);
    let refused = observer_failure(open, &log);
    assert_eq!(unseekable.to_string(), "[Errno 29] Illegal seek");
    assert_eq!(
        refused.to_string(),
        scratch.filled("[Errno 13] Permission denied: '<d>/malformed/obs/e1.jsonl'")
    );
    let long = ObserverError::TooLong {
        log: text("a/log"),
        most: 8,
    };
    assert_eq!(
        observer_failure(long, &log).to_string(),
        "the observer log a/log is longer than 8 bytes"
    );
    let cut = ObserverError::Unterminated { log: text("a/log") };
    assert_eq!(
        observer_failure(cut, &log).to_string(),
        "the observer log a/log ends in a line that no line feed ends"
    );
}

/// A log name that holds the byte 0xff keeps it in the observer's failure texts as the code point
/// U+DCFF: the held lock's text writes it as `\udcff` once, and a malformed log's text, written as
/// JSON, holds the one escape `\udcff` for it. Control: the UTF-8 name `e1`, whose texts name it as
/// it is.
/// Each suffix assertion starts at `/<label>/obs/` because the scratch path varies by run.
#[test]
fn an_observer_failure_keeps_a_log_name_that_is_no_utf8() {
    use std::os::unix::ffi::OsStrExt;

    let scratch = Folder::new("marks-observer-name");
    let names: [(&str, &[u8], &str); 2] = [("utf8", b"e1", "e1"), ("byte", b"e\xff1", "e\\udcff1")];
    for (label, episode, shown) in names {
        let episode = OsStr::from_bytes(episode);
        let directory = scratch.path().join(label);
        fs::create_dir_all(directory.join("obs")).expect("the directory is made");
        let mut name = episode.to_os_string();
        name.push(".jsonl");
        let path = directory.join("obs").join(&name);
        let holder = fs::File::create(&path).expect("the log is made");
        holder.lock().expect("the lock is held");
        let log = observer(directory.join("obs").as_os_str(), episode, text("p"));
        let marks = Marks::new(&directory.join("art"), episode).expect("resolves");
        let mut clock = Clock::at(100.0);
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut section = section();
        let marked = marks.start(
            &Disk,
            &log,
            &mut clock,
            &mut record,
            &mut section,
            &text("EXP1"),
        );
        let Err(Failure::System(error)) = marked else {
            panic!("{marked:?} is a system error");
        };
        let named = format!("/{label}/obs/{shown}.jsonl");
        let own = |text: &str| {
            let at = text
                .rfind(&format!("/{label}/obs/"))
                .unwrap_or_else(|| panic!("{text} names the log"));
            text[at..].to_owned()
        };
        let held = error.to_string();
        assert!(held.starts_with("[Errno 11] the observer log /"), "{held}");
        assert_eq!(
            own(&held),
            format!("{named} stayed locked for 5.0 s"),
            "{label}"
        );
        let errno = error.errno().expect("the held lock's error holds a number");
        let words = held
            .strip_prefix(&format!("[Errno {errno}] "))
            .expect("the text opens with the error number");
        let flattened =
            kestrike_tools::fis_controller::SystemError::worded(Some(errno), words, &[]);
        assert_eq!(
            error == flattened,
            label == "utf8",
            "{label}: the text holds the name's code points, where its printed form holds an escape"
        );
        drop(holder);

        fs::write(&path, "not json\n").expect("the log is written");
        let mut clock = Clock::at(100.0).patient();
        let marked = marks.start(
            &Disk,
            &log,
            &mut clock,
            &mut record,
            &mut section,
            &text("EXP1"),
        );
        let Err(Failure::Unreadable(words)) = marked else {
            panic!("{marked:?} is unreadable");
        };
        let written = json::line(&Value::String(words));
        let read = event(
            &log,
            &mut clock,
            &mut record,
            "t",
            &Value::Integer(Integer::from(0u64)),
            &text("p"),
            &text("r"),
        );
        let Err(Failure::Unreadable(words)) = read else {
            panic!("{read:?} is unreadable");
        };
        let read = json::line(&Value::String(words));
        assert!(
            written.starts_with("\"a line of the observer log /"),
            "{written}"
        );
        assert_eq!(
            own(&written),
            format!("{named} is no JSON: expected a value at byte 0\""),
            "{label}"
        );
        assert!(read.starts_with("\"the observer log /"), "{read}");
        assert_eq!(
            own(&read),
            format!("{named} is malformed: expected a value at byte 0\""),
            "{label}"
        );
        let escapes = usize::from(label == "byte");
        for json in [own(&written), own(&read)] {
            assert_eq!(json.matches("\\udcff").count(), escapes, "{label}: {json}");
            assert_eq!(json.matches("\\u").count(), escapes, "{label}: {json}");
        }
    }
}

/// The clock's readings less one for each sleep: a lock attempt that a child another case forked
/// refuses for a moment adds one reading and one sleep, so this is the count an uncontended run reads.
fn uncontended(clock: &Clock) -> usize {
    clock.readings() - clock.sleeps().len()
}

#[test]
fn a_stored_signal_ends_a_mark_before_its_append_makes_anything() {
    let scratch = Folder::new("marks-stored");
    for signalled in [true, false] {
        let directory = scratch.path().join(format!("stored-{signalled}"));
        fs::create_dir(&directory).expect("the directory is made");
        let log = observer(
            directory.join("obs").as_os_str(),
            OsStr::new("e1"),
            text("p"),
        );
        let marks = Marks::new(&directory.join("art"), OsStr::new("e1")).expect("resolves");
        let store = crate::fis_support::delivered();
        if signalled {
            store.deliver(Signal::Terminate);
        }
        let mut record = Record::new(store);
        record.arm();
        let mut clock = Clock::at(100.0).patient();
        let mut section = section();
        let marked = marks.start(
            &Disk,
            &log,
            &mut clock,
            &mut record,
            &mut section,
            &text("EXP1"),
        );
        let made = crate::fis_support::listing(&directory);
        if signalled {
            assert_eq!(
                marked,
                Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
            );
            assert!(made.is_empty(), "{made:?}");
            assert_eq!(clock.readings(), 0);
        } else {
            assert_eq!(marked, Ok(Integer::from(1u64)));
            assert_eq!(made, ["art/", "obs/"]);
        }
        assert_eq!(section.contains("effect_window"), !signalled);
    }
}

#[test]
fn a_stored_signal_ends_an_event_s_read_before_the_log_is_read() {
    let scratch = Folder::new("event-stored");
    let directory = scratch.path().join("obs");
    fs::create_dir(&directory).expect("the directory is made");
    fs::write(directory.join("e1.jsonl"), format!("{}\n", LOG[1])).expect("the log is written");
    let log = observer(directory.as_os_str(), OsStr::new("e1"), text("p"));
    for signalled in [true, false] {
        let store = crate::fis_support::delivered();
        if signalled {
            store.deliver(Signal::Terminate);
        }
        let mut record = Record::new(store);
        record.arm();
        let mut clock = Clock::at(100.0).patient();
        let read = event(
            &log,
            &mut clock,
            &mut record,
            "timeout",
            &integer(0),
            &text("p"),
            &text("r"),
        );
        if signalled {
            assert_eq!(
                read,
                Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
            );
            assert_eq!(clock.readings(), 0, "the log's lock is not tried");
        } else {
            let found = read.expect("the log reads").expect("the event is found");
            assert_eq!(found.get("ordinal"), Some(&integer(2)));
            assert_eq!(uncontended(&clock), 1);
        }
    }
}
