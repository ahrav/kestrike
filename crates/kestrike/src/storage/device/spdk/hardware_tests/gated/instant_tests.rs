//! The nine names, the two words a gated command reads, what the words arm beside a writes record, and what a
//! gated start hands its owner's unit.

use std::cell::Cell;
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::super::cell::binding::{Binder, Host};
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{
    PATTERN, Seen, checked_held, lifecycle, opened_by, own_euid, patterned, readied, submitted,
};
use super::super::cell::exercise::{
    Exercise, blank_book, last_start, open_record, record_name, start_record, tenure_record,
};
use super::super::cell::inputs::{Base, Launch, Reader};
use super::super::cell::ledger::{FAILED_SYNCS, LEDGER, Ledger};
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{OpenRecord, Opened};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::Opening;
use super::super::cell::sim::{CYCLE, RUN};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{
    Live, Runner, Stopped as UnitStopped, Units, Unlaunched, unit_name,
};
use super::commands::{
    Cased, Worded, admitted, arms, earlier, one_exercise, owner_under, reached, recorded,
    start_under, worded,
};
use super::commands_tests::Lingering;
use super::commands_tests::custody::{self, Cycle};
use super::crash::Shared;
use super::hold::{self, Armed, Arming, Header, PENDING, PIECE, TRIP, Trip, WRITES, Writes};
use super::instant::{
    ARM, Gate, INSTANT, Instant, Look, Owned, Synced, WORDS, crash_words, dispatched, held_at,
    held_fill, held_filled, held_printed, held_submitted, named, observed, own_row, watched,
};
use super::instants::{self, Given};
use super::owner_tests::{Doubled, Run, rig, shape};
use super::reading::{self, Observed, READING, Report, Road, Start, launched};
use super::reading_tests::By;
use crate::bind::authority_tests::owner_setup;
use crate::storage::owner_fixture::TestPlatform;

const NAMES: [&str; 9] = [
    "activation-write",
    "root-slot-write",
    "root-slot-landed",
    "segment-write",
    "segment-landed",
    "header-write",
    "header-landed",
    "suffix-write",
    "suffix-landed",
];

#[test]
fn the_nine_states_parse_from_their_names_and_from_no_other_word() {
    assert_eq!(Instant::ALL.map(Instant::name), NAMES);
    let listed = WORDS.split("unset, or one of ").nth(1).unwrap();
    let listed = listed.split("; another word").next().unwrap();
    let listed: Vec<&str> = listed.split([',', ' ', '\n']).collect();
    let listed: Vec<&str> = listed.into_iter().filter(|word| !word.is_empty()).collect();
    assert_eq!(listed, NAMES, "the names the refusal's text lists");
    for instant in Instant::ALL {
        assert_eq!(Instant::parse(instant.name()), Some(instant));
    }
    let others = [
        "",
        "Segment-write",
        "segment_write",
        "segment-write ",
        "root-slot",
        "flush",
    ];
    for word in others {
        assert_eq!(Instant::parse(word), None, "{word:?}");
    }
}

fn words<'w>(arm: Option<&'w str>, instant: Option<&'w str>) -> impl Fn(&str) -> Option<OsString> {
    move |name: &str| match name {
        "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
        "KESTRIKE_CELL_INSTANT" => instant.map(OsString::from),
        _ => None,
    }
}

/// EVENT-ALONE: the control arm names no instant whatever the instant's word holds, and a word outside the nine
/// names is refused with the gated module's text of the two words.
#[test]
fn the_instant_s_word_is_read_under_the_event_arm_alone() {
    let read = |arm, instant| named(&words(arm, instant));
    assert_eq!(read(None, None), Ok(None));
    assert_eq!(read(Some("event"), None), Ok(None));
    for name in NAMES {
        let instant = Instant::parse(name);
        assert_eq!(read(None, Some(name)), Ok(instant), "{name}");
        assert_eq!(read(Some("event"), Some(name)), Ok(instant), "{name}");
        assert_eq!(read(Some("control"), Some(name)), Ok(None), "{name}");
    }
    assert_eq!(read(Some("control"), Some("no state")), Ok(None));
    for word in ["no state", "SEGMENT-WRITE"] {
        let refused = read(None, Some(word)).unwrap_err();
        assert!(
            refused.starts_with("KESTRIKE_CELL_INSTANT: ") && refused.ends_with(WORDS),
            "{word:?}: {refused}"
        );
    }
    assert_eq!(
        read(Some("events"), Some("segment-write")),
        Err("KESTRIKE_CELL_ARM: events: event or control".to_owned())
    );
    let raw = |name: &str| {
        use std::os::unix::ffi::OsStringExt;
        (name == "KESTRIKE_CELL_INSTANT").then(|| OsString::from_vec(vec![0xff]))
    };
    assert!(named(&raw).unwrap_err().ends_with(WORDS));
    let unread = |name: &str| match name {
        "KESTRIKE_CELL_ARM" => Some(OsString::from("control")),
        _ => raw(name),
    };
    assert_eq!(named(&unread), Ok(None), "control reads no instant's word");
    for instant in Instant::ALL {
        let passed = instant.passed();
        let set = |name: &str| {
            let found = passed.iter().find(|(passed, _)| passed == name);
            found.map(|(_, value)| OsString::from(value))
        };
        assert_eq!(named(&set), Ok(Some(instant)), "the words a start passes");
    }
}

/// The crash reader's own list of its words, as its refusal states it: the words between "one of" and the
/// line's end, whatever their count.
fn crash_list() -> Vec<String> {
    let listed = Given::read(&words(None, Some("no state"))).unwrap_err();
    let listed = listed.strip_prefix("KESTRIKE_CELL_INSTANT: it admits one of ");
    let listed = listed.expect("the crash reader's list");
    listed.split(", ").map(str::to_owned).collect()
}

/// ONE-WORD-TWO-READERS: the instant's variable has two readers, and each word is taken by exactly one. The
/// case walks both lists as they stand and pins no count: the crash's words come from that reader's own
/// refusal, which lists them, and the write path's from this module's list. The two lists share no word. Each
/// reader's entry, as the gated start and owner call it, is called with every word of both lists: under the
/// default arm and under the event arm each word selects exactly its own reader and is absent to the other.
/// Under the control arm a crash's word still selects the crash's reader, and a state of the write path
/// selects neither. Handed a word of the write path unfiltered, the crash's reader refuses it, so the filter
/// is what stands between the two. An unset and an empty word select neither. A word either list gains that
/// the other reader also takes fails here.
#[test]
fn the_instant_s_variable_has_two_readers_and_each_word_is_taken_by_exactly_one() {
    let crash = |arm, word| Given::read(&crash_words(&words(arm, word)));
    let theirs = crash_list();
    let ours = Instant::ALL.map(Instant::name);
    assert!(!theirs.is_empty() && theirs.iter().all(|word| !word.is_empty()));
    for word in &theirs {
        let own = instants::Instant::parse(word);
        assert!(own.is_some(), "{word}: a word of the crash's own list");
        assert_eq!(
            Instant::parse(word),
            None,
            "{word}: no name of the write path"
        );
        for arm in [None, Some("event"), Some("control")] {
            let taken = crash(arm, Some(word)).map(|given| given.instant);
            assert_eq!(
                taken,
                Ok(own),
                "{word}, {arm:?}: the crash's reader takes it"
            );
            assert_eq!(named(&words(arm, Some(word))), Ok(None), "{word}: no state");
        }
    }
    for name in ours {
        assert!(
            !theirs.iter().any(|word| word == name),
            "{name}: in both lists"
        );
        assert_eq!(
            instants::Instant::parse(name),
            None,
            "{name}: no crash's word"
        );
        let state = Instant::parse(name);
        assert!(state.is_some(), "{name}");
        for arm in [None, Some("event")] {
            assert_eq!(named(&words(arm, Some(name))), Ok(state), "{name}, {arm:?}");
            assert_eq!(
                crash(arm, Some(name)),
                Ok(Given::default()),
                "{name}: absent"
            );
        }
        let control = Some("control");
        assert_eq!(
            named(&words(control, Some(name))),
            Ok(None),
            "{name}: control"
        );
        assert_eq!(crash(control, Some(name)), Ok(Given::default()), "{name}");
        for arm in [None, Some("event"), control] {
            let unfiltered = Given::read(&words(arm, Some(name)));
            assert!(unfiltered.is_err(), "{name}, {arm:?}: unfiltered");
        }
    }
    for unset in [None, Some("")] {
        assert_eq!(crash(None, unset), Ok(Given::default()), "{unset:?}");
        assert_eq!(named(&words(None, unset)), Ok(None), "{unset:?}");
    }
    for word in ["no state", "SEGMENT-WRITE", "suffix-write-outstanding "] {
        assert!(
            crash(None, Some(word)).is_err(),
            "{word:?}: the crash's reader"
        );
        assert!(
            named(&words(None, Some(word))).is_err(),
            "{word:?}: the nine's"
        );
    }
    let raw = |name: &str| {
        use std::os::unix::ffi::OsStringExt;
        (name == "KESTRIKE_CELL_INSTANT").then(|| OsString::from_vec(vec![0xff]))
    };
    assert!(
        Given::read(&crash_words(&raw)).is_err(),
        "a word that is no text passes on"
    );
    let other = |name: &str| (name == "KESTRIKE_CELL_RUN").then(|| OsString::from("segment-write"));
    let passed = crash_words(&other)("KESTRIKE_CELL_RUN");
    assert_eq!(
        passed,
        Some(OsString::from("segment-write")),
        "another variable's value"
    );
}

/// One row of what a start's owner object hands the unit: the arm's word, the instant's word, whether the
/// crash's reader arms, and the settings handed on behind the binder's own.
type Routed<'r> = (
    Option<&'r str>,
    Option<&'r str>,
    bool,
    Vec<(String, String)>,
);

/// The start and the owner each route one observed value. [`observed`] reads the instant's variable once: over
/// a lookup that gives a crash's word at its first read and a state of the write path at every later one, both
/// readers take the first, so the crash's reader arms and the writes record's reads no state. Both commands
/// observe ahead of the crash's reader. Only the selected reader's settings reach the owner's unit: the
/// start's owner object hands on the crash's word alone for a crash's word, under the control arm too, where
/// the crash's word still arms; the writes record's two words alone for a state of the write path; and
/// neither for an unset word, an empty one, and a state of the write path under the control arm.
#[test]
fn the_start_and_the_owner_route_one_observed_value_and_hand_the_unit_one_reader_s_settings() {
    let reads = Cell::new(0);
    let changing = |name: &str| {
        (name == "KESTRIKE_CELL_INSTANT").then(|| {
            reads.set(reads.get() + 1);
            let word = match reads.get() {
                1 => "payload-write-outstanding",
                _ => "segment-write",
            };
            OsString::from(word)
        })
    };
    let seen = observed(&changing);
    let crash = Given::read(&crash_words(&seen)).map(|given| given.instant);
    assert_eq!(
        crash,
        Ok(instants::Instant::parse("payload-write-outstanding"))
    );
    assert_eq!(named(&seen), Ok(None), "the same value: no state");
    assert_eq!(reads.get(), 1, "the variable is read once");
    let source = include_str!("commands.rs");
    for command in ["pub(crate) fn owner_under(", "pub(crate) fn start_kinded<"] {
        let (_, body) = source.split_once(command).unwrap();
        let (body, _) = body.split_once("\n}\n").unwrap();
        let steps = [
            "let var: Var<'_> = &instant::observed(var);",
            "Given::launching(&instant::crash_words(var))",
            "usage(&instant::beside(&why))",
        ];
        let places = steps.map(|step| body.find(step).unwrap_or_else(|| panic!("{step}")));
        assert!(places.is_sorted(), "{command}: {places:?}");
        assert_eq!(body.matches("Given::launching(").count(), 1, "{command}");
    }
    let mut cycle = Cycle::new();
    cycle.started(1);
    let instant = Reader::name(INSTANT);
    let handed = |cycle: &Cycle| {
        let var = cycle.var();
        let seen = observed(&var);
        let crash = Given::read(&crash_words(&seen)).unwrap();
        let binder = || Binder::new(cycle.host.clone(), cycle.state.clone());
        let plain = super::commands::ebs(binder(), None).unwrap().passed();
        let owner = worded(&seen, Cased(binder(), crash)).unwrap();
        let passed = owner.passed();
        assert_eq!(passed[..plain.len()], plain[..], "the binder's words first");
        (crash.instant.is_some(), passed[plain.len()..].to_vec())
    };
    let event = (Reader::name(ARM), "event".to_owned());
    let rows: [Routed<'_>; 9] = [
        (None, None, false, Vec::new()),
        (None, Some(""), false, Vec::new()),
        (Some("control"), None, false, Vec::new()),
        (
            None,
            Some("payload-write-outstanding"),
            true,
            vec![(instant.clone(), "payload-write-outstanding".to_owned())],
        ),
        (
            Some("control"),
            Some("payload-write-outstanding"),
            true,
            vec![(instant.clone(), "payload-write-outstanding".to_owned())],
        ),
        (
            Some("control"),
            Some("suffix-write-outstanding"),
            true,
            vec![(instant.clone(), "suffix-write-outstanding".to_owned())],
        ),
        (
            None,
            Some("segment-write"),
            false,
            vec![event.clone(), (instant.clone(), "segment-write".to_owned())],
        ),
        (
            Some("event"),
            Some("suffix-write"),
            false,
            vec![event, (instant.clone(), "suffix-write".to_owned())],
        ),
        (Some("control"), Some("suffix-write"), false, Vec::new()),
    ];
    for (arm, word, armed, settings) in rows {
        worded_as(&mut cycle, arm, word);
        let (crash, passed) = handed(&cycle);
        assert_eq!((crash, &passed), (armed, &settings), "{arm:?}, {word:?}");
        let instants = passed.iter().filter(|(name, _)| *name == instant).count();
        assert!(
            instants <= 1,
            "{arm:?}, {word:?}: one reader's word at most"
        );
    }
}

pub(super) fn unnamed_sink() -> std::fs::File {
    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "gated-sink", 0o700);
    let opened = std::fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.join("standard-error"));
    std::fs::remove_dir_all(&dir).unwrap();
    opened.unwrap()
}

/// `heard` runs `body` and returns it with what the process wrote to its standard error meanwhile. Its caller
/// is a child that writes the cell's lines to its own descriptors.
pub(super) fn heard<T>(body: impl FnOnce() -> T) -> (Option<T>, String) {
    use std::io::{Read, Seek};
    use std::os::fd::AsFd;
    let mut sink = unnamed_sink();
    let ran = crate::exact_child::on_standard_error(sink.as_fd(), body);
    let mut written = String::new();
    sink.rewind().unwrap();
    sink.read_to_string(&mut written).unwrap();
    (ran.ok(), written)
}

/// ONE-WORD-TWO-READERS, the refusal of a word in neither list. The gated start and the gated owner each end
/// with 2 ahead of the launch and of every custody step, and each tells exactly one refusal: the crash
/// reader's line once, this module's text of the two words once beside it, and the cell's usage text once. The
/// refusal names every word the variable admits at this head: each word of the crash reader's list, as it
/// stands, and each of the nine. The control arm changes none of it.
#[test]
fn a_word_of_neither_list_gives_the_start_and_the_owner_one_refusal_that_names_every_word() {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was told.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::a_word_of_neither_list_gives_the_start_and_the_owner_one_refusal_that_names_every_word",
        std::time::Duration::from_secs(120),
        || {
            let cycle = Cycle::new();
            let host = Host::system();
            let caller = (own_euid(), (0, &host));
            let records = cycle.records(&cycle.host.0);
            let admitted: Vec<String> = (crash_list().into_iter())
                .chain(Instant::ALL.map(|instant| instant.name().to_owned()))
                .collect();
            let one_refusal = |who: &str, told: &str| {
                let line = "cell: KESTRIKE_CELL_INSTANT: it admits one of ";
                let closing = "cell: refused with 2: KESTRIKE_CELL_INSTANT: it admits one of ";
                let usage = super::super::cell::exercise::USAGE;
                let texts = [
                    ("line", line),
                    ("closing line", closing),
                    ("words", WORDS),
                    ("usage", usage),
                ];
                for (what, text) in texts {
                    assert_eq!(told.matches(text).count(), 1, "{who}: the {what}: {told}");
                }
                let last = told.lines().last().unwrap_or_default();
                assert!(
                    told.starts_with(line) && last.starts_with(closing),
                    "{who}: {told}"
                );
                for word in &admitted {
                    assert!(told.contains(word.as_str()), "{who}: {word}: {told}");
                }
            };
            for arm in [None, Some("control")] {
                let given = words(arm, Some("no state"));
                let launched = Cell::new(0);
                let start = || {
                    start_under(
                        &given,
                        caller,
                        |_| -> Lingering { panic!("a refused word makes no units") },
                        |_, _, _, _, _, _| {
                            launched.set(launched.get() + 1);
                            7
                        },
                    )
                };
                let (started, told) = heard(start);
                assert_eq!((started, launched.get()), (Some(2), 0), "{arm:?}: {told}");
                one_refusal("the start", &told);
                let log = custody::Log::default();
                let owner = || owner_under(&given, caller, &cycle.kind(&log), &records);
                let (owned, told) = heard(owner);
                assert_eq!(owned, Some(2), "{arm:?}: {told}");
                assert!(log.borrow().is_empty(), "{arm:?}: no custody step");
                one_refusal("the owner", &told);
            }
        },
    );
}

/// Readers who see only the final line of a status-2 refusal get the first line of `why`.
#[test]
fn a_refusal_with_2_ends_its_text_with_the_first_line_of_its_reason() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::a_refusal_with_2_ends_its_text_with_the_first_line_of_its_reason",
        std::time::Duration::from_secs(120),
        || {
            let usage = super::super::cell::exercise::USAGE;
            let refusals = [
                ("KESTRIKE_CELL_STATE", "KESTRIKE_CELL_STATE"),
                (
                    "KESTRIKE_CELL_INSTANCE: its rule\nthe case's inputs\non two lines",
                    "KESTRIKE_CELL_INSTANCE: its rule",
                ),
            ];
            for (why, reason) in refusals {
                let (status, told) = heard(|| super::commands::usage(why));
                assert_eq!(status, Some(2), "{told}");
                let whole = format!("cell: {why}\n{usage}\ncell: refused with 2: {reason}\n");
                assert_eq!(told, whole);
            }
        },
    );
}

/// ONE-WORD-TWO-READERS, a word neither reader takes: the gated start and the gated owner each end with 2 at
/// their first read of the variable, the crash reader's, under any arm's word. Each reads the variable once and
/// no other, the start makes no units and no launch, and the owner builds no owner object.
#[test]
fn a_word_neither_reader_takes_ends_the_start_and_the_owner_with_2_at_their_first_read() {
    let cycle = Cycle::new();
    let host = Host::system();
    let caller = (own_euid(), (0, &host));
    let records = cycle.records(&cycle.host.0);
    for word in ["no state", "SEGMENT-WRITE", "payload-write"] {
        for arm in [None, Some("event"), Some("control")] {
            let read = std::cell::RefCell::new(Vec::new());
            let given = words(arm, Some(word));
            let looked = |name: &str| {
                read.borrow_mut().push(name.to_owned());
                given(name)
            };
            let launched = Cell::new(0);
            let started = start_under(
                &looked,
                caller,
                |_| -> Lingering { panic!("a refused word makes no units") },
                |_, _, _, _, _, _| {
                    launched.set(launched.get() + 1);
                    7
                },
            );
            assert_eq!((started, launched.get()), (2, 0), "{word:?} {arm:?}");
            assert_eq!(
                *read.borrow(),
                ["KESTRIKE_CELL_INSTANT"],
                "{word:?}: the start"
            );
            read.borrow_mut().clear();
            let built = Cell::new(0);
            let kind = |binder: Binder, word: Option<&str>| {
                built.set(built.get() + 1);
                super::commands::ebs(binder, word)
            };
            let owned = owner_under(&looked, caller, &kind, &records);
            assert_eq!((owned, built.get()), (2, 0), "{word:?} {arm:?}");
            assert_eq!(
                *read.borrow(),
                ["KESTRIKE_CELL_INSTANT"],
                "{word:?}: the owner"
            );
        }
    }
}

/// A timeout beside a word or a point that arms the writes record, or beside a takeover's form: the pairs of a
/// start's settings that no tenure is specified for. Under the event arm, each name that arms the record on this
/// kind ends a start that was given the timeout with 2 ahead of its bind, and so does each point under any arm's
/// word and each of the three forms of a takeover. The start reads
/// the instant's variable, the point's, the timeout's, the endings record's, the capture ceiling's, the
/// takeover's, the count of bytes, the arm's word and the clock's word, and no other: it reads neither the state
/// directory's path nor the device's, makes
/// no units and no launch, and leaves the state directory as it stood. It tells one line, which names the
/// timeout's variable, the word and the instant's variable, or the point and the point's variable, or the form
/// and the takeover's variable, and the cell's usage text once. `root-slot-landed`
/// keeps the kind's own refusal. Each row beside the pair differs from it in one setting and is told no such
/// line: the word with no timeout, the timeout with no word, the pair under the control arm, where the word
/// names no state, the point with no timeout, the timeout beside a crash's instant, and a form with no timeout.
/// In the host's PID namespace the first three of those rows reach their launch.
#[test]
fn a_timeout_beside_a_word_that_arms_the_writes_record_ends_the_start_with_2_ahead_of_its_bind() {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was told.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::a_timeout_beside_a_word_that_arms_the_writes_record_ends_the_start_with_2_ahead_of_its_bind",
        std::time::Duration::from_secs(120),
        || {
            let host = Host::system();
            let namespaced = host.in_initial_pid_namespace().ok() == Some(true);
            let timeout = super::late_completion::TIMEOUT;
            let entries = |dir: &std::path::Path| {
                let listed = std::fs::read_dir(dir).unwrap();
                let mut entries: Vec<_> = listed
                    .map(|entry| {
                        let path = entry.unwrap().path();
                        let bytes = std::fs::read(&path).ok();
                        (path, bytes)
                    })
                    .collect();
                entries.sort();
                entries
            };
            // One start over a cycle that can launch: its exit, the units it made and the launches it ran, the
            // variables it read, what it told, and whether the state directory stands as it stood.
            let started = |words: (Option<&str>, Option<&str>, Option<&str>),
                           micros: Option<&str>,
                           form: Option<&str>| {
                let (arm, word, point) = words;
                let mut cycle = Cycle::new();
                cycle.manifested();
                worded_as(&mut cycle, arm, word);
                if let Some(point) = point {
                    let name = "KESTRIKE_CELL_POINT".to_owned();
                    cycle.vars.insert(name, point.to_owned());
                }
                if let Some(micros) = micros {
                    cycle.vars.insert(timeout.to_owned(), micros.to_owned());
                }
                if let Some(form) = form {
                    let name = "KESTRIKE_CELL_TAKEOVER".to_owned();
                    cycle.vars.insert(name, form.to_owned());
                }
                let stood = entries(&cycle.state);
                let (made, launched) = (Cell::new(0), Cell::new(0));
                let read = std::cell::RefCell::new(Vec::new());
                let var = cycle.var();
                let looked = |name: &str| {
                    read.borrow_mut().push(name.to_owned());
                    var(name)
                };
                let start = || {
                    start_under(
                        &looked,
                        (own_euid(), (0, &host)),
                        |_| {
                            made.set(made.get() + 1);
                            lingering()
                        },
                        |_, _, _, _, _, _| {
                            launched.set(launched.get() + 1);
                            7
                        },
                    )
                };
                let (exit, told) = heard(start);
                let kept = entries(&cycle.state) == stood;
                let counts = (made.get(), launched.get());
                (exit, counts, read.into_inner(), told, kept)
            };
            let pair = "a start takes no timeout beside the word";
            let pointed = "a start takes no timeout beside the point";
            let formed = "a start takes no timeout beside the form";
            let usage = super::super::cell::exercise::USAGE;
            let observed = [
                "KESTRIKE_CELL_INSTANT",
                "KESTRIKE_CELL_POINT",
                timeout,
                "KESTRIKE_CELL_ENDINGS",
                "KESTRIKE_CELL_CEILING",
                "KESTRIKE_CELL_TAKEOVER",
                "KESTRIKE_CELL_BYTES",
                "KESTRIKE_CELL_ARM",
                "KESTRIKE_CELL_CLOCK",
            ];
            for state in Instant::ALL {
                let name = state.name();
                for arm in [None, Some("event")] {
                    let words = (arm, Some(name), None);
                    let (exit, counts, read, told, kept) = started(words, Some("200000"), None);
                    let row = format!("{name} {arm:?}");
                    assert_eq!((exit, counts), (Some(2), (0, 0)), "{row}: {told}");
                    if state == Instant::RootSlotLanded {
                        assert!(!told.contains(pair), "{row}: the kind's refusal: {told}");
                        continue;
                    }
                    assert!(kept, "{row}: the state directory stands as it stood");
                    assert_eq!(read, observed, "{row}: the start reads no other variable");
                    let line = format!("{timeout}: {pair} {name} of KESTRIKE_CELL_INSTANT: ");
                    // The line is told once, and the cell's closing line states it once more as the reason.
                    let told_as = |lead: &str| told.matches(&format!("cell: {lead}{line}")).count();
                    let named = (
                        told.matches(timeout).count(),
                        told_as(""),
                        told_as("refused with 2: "),
                    );
                    assert_eq!(
                        named,
                        (2, 1, 1),
                        "{row}: one line that names the timeout's variable and the word: {told}"
                    );
                    assert_eq!(told.matches(usage).count(), 1, "{row}: {told}");
                }
            }
            // A point arms the writes record whatever the arm's word reads, so the timeout beside a point is
            // the same pair: the start ends with 2 on a line that names the point and the point's variable.
            for point in Instant::POINTS {
                let name = point.name();
                for arm in [None, Some("event"), Some("control")] {
                    let words = (arm, None, Some(name));
                    let (exit, counts, read, told, kept) = started(words, Some("200000"), None);
                    let row = format!("the point {name} {arm:?}");
                    assert_eq!((exit, counts), (Some(2), (0, 0)), "{row}: {told}");
                    assert!(kept, "{row}: the state directory stands as it stood");
                    assert_eq!(read, observed, "{row}: the start reads no other variable");
                    let line = format!("{timeout}: {pointed} {name} of KESTRIKE_CELL_POINT: ");
                    let told_as = |lead: &str| told.matches(&format!("cell: {lead}{line}")).count();
                    let named = (
                        told.matches(timeout).count(),
                        told_as(""),
                        told_as("refused with 2: "),
                    );
                    assert_eq!(
                        named,
                        (2, 1, 1),
                        "{row}: one line that names the timeout's variable and the point: {told}"
                    );
                    assert_eq!(told.matches(usage).count(), 1, "{row}: {told}");
                }
            }
            // A takeover's tenure runs over its recording disk, for which no tenure under the timeout is
            // specified, so the timeout beside a form is refused as well: the start ends with 2 on a line that
            // names the form and the takeover's variable.
            for form in ["self", "foreign", "refused"] {
                let (exit, counts, read, told, kept) =
                    started((None, None, None), Some("200000"), Some(form));
                let row = format!("the form {form}");
                assert_eq!((exit, counts), (Some(2), (0, 0)), "{row}: {told}");
                assert!(kept, "{row}: the state directory stands as it stood");
                assert_eq!(read, observed, "{row}: the start reads no other variable");
                let line = format!(
                    "{timeout}: {formed} {form} of KESTRIKE_CELL_TAKEOVER: the takeover's tenure runs over its \
                     recording disk, for which no tenure under the timeout is specified\n"
                );
                let told_as = |lead: &str| told.matches(&format!("cell: {lead}{line}")).count();
                let named = (
                    told.matches(timeout).count(),
                    told_as(""),
                    told_as("refused with 2: "),
                );
                assert_eq!(
                    named,
                    (2, 1, 1),
                    "{row}: one line that names the timeout's variable and the form: {told}"
                );
                assert_eq!(told.matches(usage).count(), 1, "{row}: {told}");
            }
            let beside = [
                ((Some("event"), Some("segment-write"), None), None, true),
                ((None, None, None), Some("200000"), true),
                (
                    (Some("control"), Some("segment-write"), None),
                    Some("200000"),
                    true,
                ),
                ((None, None, Some("segment-write")), None, false),
                (
                    (None, Some("payload-write-outstanding"), None),
                    Some("200000"),
                    false,
                ),
            ];
            for (words, micros, launches) in beside {
                let (exit, (_, launched), _, told, _) = started(words, micros, None);
                let row = format!("{words:?} {micros:?}");
                assert!(
                    !told.contains(pair) && !told.contains(pointed),
                    "{row}: no refusal of the pair: {told}"
                );
                if namespaced && launches {
                    assert_eq!((exit, launched), (Some(7), 1), "{row}: {told}");
                }
            }
            // A form with no timeout is no such pair.
            let (_, _, _, told, _) = started((None, None, None), None, Some("self"));
            assert!(
                !told.contains(formed),
                "the form self with no timeout: no refusal of the pair: {told}"
            );
        },
    );
}

/// The owner's half of the rule that a start takes no timeout beside a takeover's form: `served`, given both,
/// ends with 2 at its own refusal, ahead of its watch and of every record. It tells the line of `untimed_form`
/// once and once more as its closing line's reason, and leaves the state directory as it stood.
#[test]
fn a_timeout_beside_a_takeover_s_form_ends_the_owner_with_2_ahead_of_every_record() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::a_timeout_beside_a_takeover_s_form_ends_the_owner_with_2_ahead_of_every_record",
        std::time::Duration::from_secs(120),
        || {
            let mut cycle = Cycle::new();
            cycle.started(1);
            let exercise = super::super::cell::exercise::Exercise::read(&cycle.var()).unwrap();
            let (digest, (_, shape)) = (sha256_of(custody::WORKLOAD), exercise.loaded().unwrap());
            let entries = |dir: &std::path::Path| {
                let listed = std::fs::read_dir(dir).unwrap();
                let paths = listed.map(|entry| entry.unwrap().path());
                let read = |path: std::path::PathBuf| (std::fs::read(&path).ok(), path);
                paths.map(read).collect::<std::collections::BTreeSet<_>>()
            };
            let stood = entries(&cycle.state);
            let records = cycle.records(&cycle.host.0);
            let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
            let binder = cycle.kind(&custody::Log::default())(binder, None).unwrap();
            let (mut given, form) = (Given::default(), Some(super::takeover::Form::Own));
            (given.timeout_us, given.takeover) = (Some(200_000), form);
            let of = (1, ("vol0123456789abcdef", digest.as_str()), &shape);
            let (crash, clock) = ((&records, &given), super::clock::Provider::Scripted);
            let served = super::commands::served;
            let owner = || served(&exercise, of, &*binder, crash, Armed::Nothing, clock);
            let (owned, told) = heard(owner);
            let line = super::commands::untimed_form(true, form).unwrap_err();
            let told_as = |lead: &str| told.matches(&format!("cell: {lead}{line}\n")).count();
            let lines = (told_as(""), told_as("refused with 2: "));
            assert_eq!((owned, lines), (Some(2), (1, 1)), "{told}");
            let stands = entries(&cycle.state) == stood;
            assert!(stands, "the state directory stands as it stood");
        },
    );
}

/// A header of the start 1, bound to a start record of this text: the cases that arm beside a record read no
/// start record, and the cases that hold a record to its start state the digest of the record they lay.
const START_RECORD: &[u8] = b"the record of the start 1";

fn header(run: &str, cycle: u64, instant: Instant) -> Header {
    Header {
        run: run.to_owned(),
        cycle,
        ordinal: 1,
        started: sha256_of(START_RECORD),
        instant,
    }
}

/// ONE-RECORD-A-CYCLE: a command arms as the cycle's first tenure beside no writes record and as a later one
/// beside the record of its own run, cycle and instant, whatever lines follow the header. A record of another
/// run, cycle or instant, or one that opens with no header, is refused; so is `root-slot-landed`. The header is
/// the one line its writer writes: the ordinal 0, a start record's digest of another form, a member stated
/// twice, a run outside a run's name and another
/// form, composition or piece length read as no header. An entry that is no regular file is refused, a FIFO
/// without a wait for its writer. The control arm and a command with no instant arm nothing beside any record.
#[test]
fn a_command_arms_first_beside_no_writes_record_and_later_beside_its_own_cycle_s() {
    let cycle = Cycle::new();
    let dir = cycle.state.as_path();
    let event = words(None, Some("header-landed"));
    let control = words(Some("control"), Some("header-landed"));
    let (own, held) = (("made-run-1", 4), Instant::HeaderLanded);
    assert_eq!(arms(&event, dir, own), Ok(Armed::First(held)));
    assert_eq!(arms(&words(None, None), dir, own), Ok(Armed::Nothing));
    assert_eq!(arms(&control, dir, own), Ok(Armed::Nothing));
    let landed = arms(&words(None, Some("root-slot-landed")), dir, own).unwrap_err();
    assert!(
        landed.contains("no point") && landed.ends_with(WORDS),
        "{landed}"
    );
    drop(Writes::begin(dir, &header("made-run-1", 4, held)).unwrap());
    let later = Armed::Later(held, 1);
    assert_eq!(arms(&event, dir, own), Ok(later));
    // The refusal of another cycle's record names the wipe with what a wipe waits for, the custody mark it
    // never clears among it, in this case's own words.
    let foreign = "of run made-run-1 and cycle 4: a wipe removes it ahead of a cycle's first start, only once \
                   no command or owner still uses the state directory and the device of an earlier cycle is \
                   confirmed handed back, by a stop of the cell that ended with 0 or by a directory that \
                   holds no mappings record; a custody mark of this boot is no wipe's to clear, and the \
                   cell answers it with a reboot or with a start whose owner makes the proof of a quiet \
                   controller";
    let refusals = [
        (
            words(None, Some("header-landed")),
            ("made-run-1", 5),
            foreign,
        ),
        (
            words(None, Some("header-landed")),
            ("made-run-2", 4),
            foreign,
        ),
        (
            words(None, Some("suffix-write")),
            own,
            "states the instant header-landed",
        ),
    ];
    for (var, scope, why) in refusals {
        let refused = arms(&var, dir, scope).unwrap_err();
        assert!(
            refused.contains(why) && refused.ends_with(WORDS),
            "{refused}"
        );
        assert_eq!(arms(&control, dir, scope), Ok(Armed::Nothing));
    }
    let path = dir.join(WRITES);
    let line = header("made-run-1", 4, held).line();
    let members: serde_json::Value =
        serde_json::from_str(line.strip_suffix('\n').unwrap()).unwrap();
    let digest = sha256_of(START_RECORD);
    let stated = serde_json::json!({
        "record": "cell-writes", "form": 2, "run": "made-run-1", "cycle": 4, "ordinal": 1,
        "started": digest,
        "authority": "gated", "coverage": "store", "instant": "header-landed", "piece": 4096,
    });
    assert_eq!(members, stated, "the header's members");
    // Each plant is no header of the record: a line cut ahead of its line feed, another record's, another form,
    // composition or piece length, the ordinal no start draws, a start record's digest of another form, a run
    // outside a run's name, and a run stated twice.
    let of_another = line.replace(WRITES, "cell-other");
    let altered = [
        ("\"form\":2", "\"form\":1"),
        ("\"gated\"", "\"fixture\""),
        ("\"store\"", "\"none\""),
        ("\"piece\":4096", "\"piece\":512"),
        ("\"ordinal\":1", "\"ordinal\":0"),
        (digest.as_str(), "no digest"),
        ("made-run-1", "made run\\n1"),
        ("{", "{\"run\":\"made-run-2\","),
    ];
    let altered = altered.map(|(from, to)| {
        assert_eq!(line.matches(from).count(), 1, "{from}");
        line.replacen(from, to, 1)
    });
    let plants = ["", "{}\n", line.trim_end(), of_another.as_str()];
    for planted in plants.into_iter().chain(altered.iter().map(String::as_str)) {
        std::fs::write(&path, planted).unwrap();
        let refused = arms(&event, dir, own).unwrap_err();
        // The reason itself: the command's usage text, which ends every refusal of `arms`, holds the
        // words "no header" too, so those words alone would be true of any refusal.
        let reason = "opens with no header of the record";
        assert!(refused.contains(reason), "{planted:?}: {refused}");
        let unarmed = words(None, None);
        assert_eq!(arms(&control, dir, own), Ok(Armed::Nothing), "{planted:?}");
        assert_eq!(arms(&unarmed, dir, own), Ok(Armed::Nothing), "{planted:?}");
    }
    for tail in ["{\"write\":0}\n", "{\"write\":0}\n{\"comp"] {
        std::fs::write(&path, format!("{line}{tail}")).unwrap();
        assert_eq!(arms(&event, dir, own), Ok(later), "{tail:?}");
    }
    // An entry that is no regular file does not read: a link to the cycle's own record, a directory, and a FIFO,
    // whose open would wait for a writer. The thread holds the read to a bound, and the bound's end opens the
    // FIFO for writing, which lets a waiting open return.
    let own_record = dir.join("own-record");
    std::fs::rename(&path, &own_record).unwrap();
    for plant in ["link", "directory", "fifo"] {
        match plant {
            "link" => std::os::unix::fs::symlink(&own_record, &path).unwrap(),
            "directory" => std::fs::create_dir(&path).unwrap(),
            _ => {
                let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
                // SAFETY: `name` is a NUL-terminated path that outlives the call.
                assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            }
        }
        let refused = std::thread::scope(|threads| {
            let (answer, answered) = std::sync::mpsc::channel();
            threads.spawn(move || {
                let event = words(None, Some("header-landed"));
                answer.send(arms(&event, dir, own)).unwrap();
            });
            let bounded = answered.recv_timeout(std::time::Duration::from_secs(20));
            if bounded.is_err() {
                // The open for writing waits on no reader: it lets a reader that waits go, and fails at once
                // where none does.
                use std::os::unix::fs::OpenOptionsExt;
                let released = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&path);
                drop(released);
            }
            bounded.expect("the entry's read waits on no writer")
        });
        let refused = refused.unwrap_err();
        assert!(refused.contains("does not read"), "{plant}: {refused}");
        assert_eq!(arms(&control, dir, own), Ok(Armed::Nothing), "{plant}");
        match plant {
            "directory" => std::fs::remove_dir(&path).unwrap(),
            _ => std::fs::remove_file(&path).unwrap(),
        }
    }
}

fn refused_as(refused: &str, why: &str) {
    let stated = refused.contains("states the start 3, no earlier start");
    assert!(
        stated && refused.contains(why) && refused.ends_with(WORDS),
        "{why}: {refused}"
    );
}

/// `held_to_its_start` begins a writes record of the start 3 and requires `hold` to refuse it beside no start
/// record of that start, beside one of another cycle and beside the cycle's start record with no tenure record.
/// It leaves both records standing, and `hold` then passes. The record's header states the digest of that start
/// record: beside both records of another start that drew the same ordinal, `hold` refuses the record too.
fn held_to_its_start(cycle: &Cycle, hold: &dyn Fn() -> Result<(), String>) {
    let (base, dir) = (cycle.base(), cycle.state.as_path());
    let left = |kind: &str, record: String| {
        state::publish(dir, &record_name(kind, 3), record.as_bytes()).unwrap();
    };
    let start = |base: &Base| start_record(base, 3, "boot", (1, None, None), true);
    let stated = Header {
        ordinal: 3,
        started: sha256_of(start(&base).as_bytes()),
        ..header(&base.run, base.cycle, Instant::HeaderLanded)
    };
    drop(Writes::begin(dir, &stated).unwrap());
    let foreign = Base {
        cycle: base.cycle + 1,
        ..base.clone()
    };
    let steps = [
        (None, "no start record stands"),
        (
            Some(start(&foreign)),
            "of another form, run, cycle or ordinal",
        ),
        (Some(start(&base)), "its tenure record does not stand"),
    ];
    for (laid, why) in steps {
        if let Some(record) = laid {
            left("start", record);
        }
        refused_as(&hold().unwrap_err(), why);
    }
    left("tenure", tenure_record(&base, 3));
    assert_eq!(hold(), Ok(()), "both records stand");
    // Another start that drew the ordinal 3, behind a wipe that left the record, leaves a start record of
    // other clock readings beside the same tenure record: the record is none that start created.
    left(
        "start",
        start_record(&base, 3, "boot", (2, None, None), true),
    );
    refused_as(&hold().unwrap_err(), "another start created it");
    left("start", start(&base));
    assert_eq!(hold(), Ok(()), "the start that created the record");
}

/// Publishes in the cycle's state directory the start record of the start `ordinal` and a report of that
/// start through the kernel's node, which states that record's digest and a record that did not replay:
/// what a start that made its reading at its bind step leaves ahead of its owner.
pub(super) fn read_by(cycle: &mut Cycle, ordinal: u64) {
    cycle.started(ordinal);
    let (base, dir) = (cycle.base(), cycle.state.as_path());
    let report = Report {
        by: Start {
            run: base.run,
            cycle: base.cycle,
            ordinal,
        },
        started: launched(dir, ordinal),
        road: Road::Kernel,
        writer: None,
        writes: None,
        due: 0,
        settled: 0,
        unjudged: 0,
        overlapped: 0,
        whole: Vec::new(),
        by_piece: Vec::new(),
        same: Vec::new(),
        profiles: Vec::new(),
        trip: super::reading::Lodged::Absent,
        held: None,
        observed: Observed {
            unread: Some("the record did not replay".to_owned()),
            ..Observed::default()
        },
    };
    state::publish(dir, READING, report.filed().as_bytes()).unwrap();
}

/// The owner of a start holds a standing writes record to an earlier start that left its start record and its
/// tenure record. Beside both records its admission, which reads the header the record itself states, still
/// refuses a record of its own start or of a later one. The owner here is of a start that left its own
/// report: beside the same records and no report of its start, the admission refuses the later tenure.
#[test]
fn the_owner_holds_a_standing_writes_record_to_an_earlier_start_that_left_both_its_records() {
    let mut cycle = Cycle::new();
    worded_as(&mut cycle, None, Some("header-landed"));
    read_by(&mut cycle, 4);
    let (base, var) = (cycle.base(), cycle.var());
    let later = Armed::Later(Instant::HeaderLanded, 3);
    held_to_its_start(&cycle, &|| admitted(&var, &base, 4).map(drop));
    assert_eq!(admitted(&var, &base, 4), Ok(later), "a later start's owner");
    for own in [3, 2] {
        let why = format!("this owner is of the start {own}");
        refused_as(&admitted(&var, &base, own).unwrap_err(), &why);
        refused_as(&earlier(later, &base, own).unwrap_err(), &why);
    }
    for unheld in [Armed::Nothing, Armed::First(Instant::HeaderLanded)] {
        assert_eq!(earlier(unheld, &base, 1), Ok(unheld), "no record to hold");
    }
    std::fs::remove_file(cycle.state.join(READING)).unwrap();
    let unread = admitted(&var, &base, 4).unwrap_err();
    let named = format!(
        "{WRITES} stands and no {READING} of this owner's start 4 does: no {READING} stands"
    );
    assert!(
        unread.contains(&named) && unread.ends_with(WORDS),
        "{unread}"
    );
}

/// The start's own command runs through to a recorded tenure. The command is `start_under` over the host's
/// service manager and the cell's launch, and names no kind of its own; `start_under` picks the kind that
/// reads the start's words, and the rows of a gated start below run it too. A start under the event arm with
/// an instant hands its owner's unit the two words. An
/// owner that reads those words arms the cycle's first tenure, begins the record and runs under
/// `hold::tenured`: over the simulated disk the tenure opens and stops clean, its record states each write with
/// its completion, and the composition returns no latch. Over a record that lost its name ahead of its first
/// line, the same composition returns the latch beside a refused open.
#[test]
fn the_start_s_own_command_runs_through_to_a_recorded_tenure_that_returns_its_latch() {
    let source = include_str!("commands.rs");
    let command = &source[source.find("\npub(crate) fn start_with(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    assert_eq!(command.matches("start_kinded(").count(), 1, "{command}");
    assert_eq!(command.matches("    hosted(var, |").count(), 1, "{command}");
    let hosted = &source[source.find("\npub(super) fn hosted(").unwrap()..];
    let hosted = &hosted[..hosted.find("\n}\n").unwrap()];
    let launch = "    hosted_over(var, start, &commands::launched)";
    assert_eq!(hosted.matches(launch).count(), 1, "{hosted}");
    for kind in ["worded(", "ebs", "Kind"] {
        assert!(!command.contains(kind), "{kind}: {command}");
    }
    let worded_start = &source[source.find("\nfn networked(").unwrap()..];
    let worded_start = &worded_start[..worded_start.find("\n}\n").unwrap()];
    let kind = "worded(var, Cased(binder, crash))";
    assert_eq!(worded_start.matches(kind).count(), 1, "{worded_start}");
    assert_eq!(worded_start.matches("Cased(").count(), 1, "{worded_start}");
    for start in ["\nfn start_command(", "\npub(crate) fn start_under<"] {
        let start = &source[source.find(start).unwrap()..];
        let start = &start[..start.find("\n}\n").unwrap()];
        assert_eq!(start.matches("&networked").count(), 1, "{start}");
    }
    let mut cycle = Cycle::new();
    cycle.manifested();
    worded_as(&mut cycle, Some("event"), Some("segment-write"));
    let host = Host::system();
    let handed = match host.in_initial_pid_namespace().ok() {
        Some(true) => {
            let (exit, handed) = started(&cycle, &host);
            assert_eq!(exit, 7, "the start reached its launch");
            handed.expect("a launch").0
        }
        _ => {
            eprintln!("outside the host's PID namespace: the words come from the start's kind");
            let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
            worded(&cycle.var(), Cased(binder, Given::default()))
                .unwrap()
                .passed()
        }
    };
    let held = Instant::SegmentWrite;
    assert_eq!(handed, held.passed().to_vec());
    let unit = |name: &str| {
        let set = handed.iter().find(|(set, _)| set == name);
        set.map(|(_, value)| OsString::from(value))
    };
    for lost in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let base = Base {
            run: RUN.to_owned(),
            cycle: CYCLE,
            ..super::authority::based(setup.state.clone())
        };
        let armed = arms(&unit, &base.state, (&base.run, base.cycle)).unwrap();
        assert_eq!(armed, Armed::First(held));
        // A start publishes its record ahead of its bind, and its owner binds the writes record to it.
        let start = start_record(&base, 1, "boot", (1, None, None), true);
        state::publish(&base.state, &record_name("start", 1), start.as_bytes()).unwrap();
        let arming = recorded(&base, 1, armed).unwrap();
        assert!(matches!(arming, Arming::Recorded(_)));
        if lost {
            std::fs::rename(base.state.join(WRITES), base.state.join("moved")).unwrap();
        }
        let run = By(&setup, Run::of(1));
        let (tenured, latched) = hold::tenured(&mut rig, Doubled::new(), arming, run);
        assert_eq!(latched, lost, "{tenured:?}");
        if lost {
            assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
            continue;
        }
        assert_eq!(
            (tenured.open, &tenured.stopped),
            (Opened::Cold, &Stopped::Clean),
            "{tenured:?}"
        );
        let text = std::fs::read_to_string(base.state.join(WRITES)).unwrap();
        let lines: Vec<serde_json::Value> = (text.lines().skip(1))
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let stated = |member: &str| {
            lines
                .iter()
                .filter(|line| line.get(member).is_some())
                .count()
        };
        assert!(stated("write") > 0, "the tenure's writes: {text}");
        assert_eq!(stated("write"), stated("completed"), "{text}");
    }
}

/// A start's preflight holds a standing writes record to a start that left its start record and its tenure
/// record. It draws its ordinal behind its words' reading, so beside both records it passes the header whatever
/// ordinal the header states; the owner of that start then refuses the header the preflight let pass.
#[test]
fn a_start_s_preflight_holds_a_standing_writes_record_to_a_start_that_left_both_its_records() {
    let mut cycle = Cycle::new();
    worded_as(&mut cycle, None, Some("header-landed"));
    let preflight = || {
        let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
        worded(&cycle.var(), Cased(binder, Given::default())).map(|owner| owner.passed())
    };
    held_to_its_start(&cycle, &|| preflight().map(drop));
    let held = Instant::HeaderLanded;
    assert_eq!(preflight(), Ok(held.passed().to_vec()));
    let own_start = earlier(Armed::Later(held, 3), &cycle.base(), 3).unwrap_err();
    refused_as(&own_start, "this owner is of the start 3");
}

/// Only the cycle's first tenure under an instant begins a writes record. With no instant the tenure runs
/// through its adapter alone, owes no reading, and the state directory gains neither `cell-writes` nor
/// `cell-reading`. A later tenure of the cycle beside no report of its own start is refused as `reading`
/// and begins no record either. A creation beside a standing entry is refused as `writes` and leaves that
/// entry.
#[test]
fn only_the_cycle_s_first_tenure_under_an_instant_begins_a_writes_record() {
    let mut cycle = Cycle::new();
    let base = cycle.base();
    let first = Armed::First(Instant::SuffixWrite);
    // The header binds the record to its start by that start's record: beside none, nothing is begun.
    let unbound = recorded(&base, 2, first).err().expect("no start record");
    assert_eq!(unbound.code, "writes");
    assert!(!cycle.state.join(WRITES).exists(), "no start record");
    cycle.started(2);
    let stands = || cycle.state.join(WRITES).exists();
    let later = Armed::Later(Instant::SuffixWrite, 1);
    for (unrecorded, refused) in [(Armed::Nothing, None), (later, Some("reading"))] {
        let arming = recorded(&base, 2, unrecorded);
        let plain = matches!(arming, Ok(Arming::Plain));
        let code = arming.err().map(|refused| refused.code);
        assert_eq!((plain, code.as_deref()), (refused.is_none(), refused));
        assert!(!stands(), "{unrecorded:?}");
        assert!(!cycle.state.join(READING).exists(), "{unrecorded:?}");
    }
    assert!(matches!(recorded(&base, 2, first), Ok(Arming::Recorded(_))));
    assert!(stands());
    let text = std::fs::read_to_string(cycle.state.join(WRITES)).unwrap();
    let start = std::fs::read(cycle.state.join(record_name("start", 2))).unwrap();
    let stated = Header {
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: 2,
        started: sha256_of(&start),
        instant: Instant::SuffixWrite,
    };
    assert_eq!(Header::parse(&text), Some(stated));
    cycle.started(3);
    let refused = recorded(&base, 3, first).err().expect("a standing entry");
    assert_eq!(refused.code, "writes");
    assert_eq!(
        std::fs::read_to_string(cycle.state.join(WRITES)).unwrap(),
        text
    );
}

fn lingering() -> Lingering {
    Lingering {
        ran: Vec::new(),
        stopped: Vec::new(),
        unit: String::new(),
    }
}

fn worded_as(cycle: &mut Cycle, arm: Option<&str>, instant: Option<&str>) {
    for (short, value) in [(ARM, arm), (INSTANT, instant)] {
        match value {
            Some(value) => cycle.vars.insert(Reader::name(short), value.to_owned()),
            None => cycle.vars.remove(&Reader::name(short)),
        };
    }
}

type Handed = Option<(Vec<(String, String)>, Vec<String>)>;

/// `started` runs a gated start of the network-disk kind over `cycle` as far as its launch, and returns its exit
/// with what its owner object passes to the unit and lists as read.
fn started(cycle: &Cycle, host: &Host) -> (i32, Handed) {
    let handed = std::cell::RefCell::new(None);
    let var = cycle.var();
    let exit = start_under(
        &var,
        (own_euid(), (0, host)),
        |_| lingering(),
        |_, _, _, _, binder, _| {
            *handed.borrow_mut() = Some((binder.passed(), binder.read_names()));
            7
        },
    );
    (exit, handed.into_inner())
}

/// A gated start hands its owner's unit both words under the event arm with a named instant and neither under
/// the control arm or with no instant. It exits 2 ahead of its launch for a word that neither reader of the
/// instant's variable takes, under either arm, for `root-slot-landed`, and beside a writes record of another
/// cycle. The unit unsets each name that a reader of the start reads: the crash reader's five, the endings
/// record's, the capture ceiling's, the takeover's, the arm's and the clock's.
#[test]
fn a_gated_start_hands_its_owner_both_words_under_the_event_arm_and_neither_otherwise() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    let mut cycle = Cycle::new();
    cycle.manifested();
    let mut names = Given::names();
    names.push(Reader::name(instants::ENDINGS));
    names.push(Reader::name(super::ceiling::CEILING));
    names.push(Reader::name(super::takeover::TAKEOVER));
    names.push(Reader::name(ARM));
    names.push(Reader::name(super::clock::CLOCK));
    let rows = [
        (None, None, Some(None)),
        (Some("event"), None, Some(None)),
        (Some("control"), Some("segment-write"), Some(None)),
        (Some("control"), Some("no state"), None),
        (
            None,
            Some("segment-write"),
            Some(Some(Instant::SegmentWrite)),
        ),
        (
            Some("event"),
            Some("suffix-landed"),
            Some(Some(Instant::SuffixLanded)),
        ),
        (
            Some("event"),
            Some("activation-write"),
            Some(Some(Instant::ActivationWrite)),
        ),
        (Some("event"), Some("no state"), None),
        (Some("event"), Some("root-slot-landed"), None),
        (None, Some("root-slot-landed"), None),
    ];
    for (arm, instant, launched) in rows {
        worded_as(&mut cycle, arm, instant);
        let (exit, handed) = started(&cycle, &host);
        let Some(named) = launched else {
            assert_eq!((exit, handed), (2, None), "{arm:?} {instant:?}");
            continue;
        };
        let (passed, read) = handed.expect("a launch");
        assert_eq!(exit, 7, "{arm:?} {instant:?}");
        let both = named.map(|named| named.passed().to_vec());
        assert_eq!(passed, both.unwrap_or_default(), "{arm:?} {instant:?}");
        assert_eq!(
            read, names,
            "the unit unsets each word the start leaves unset"
        );
    }
    let foreign = header("made-run-1", 3, Instant::SegmentWrite);
    drop(Writes::begin(&cycle.state, &foreign).unwrap());
    worded_as(&mut cycle, None, Some("segment-write"));
    assert_eq!(started(&cycle, &host), (2, None), "another cycle's record");
    worded_as(&mut cycle, Some("control"), Some("segment-write"));
    assert_eq!(
        started(&cycle, &host).0,
        7,
        "the control arm reads no record"
    );
}

/// The unit of a start that names an instant sets both words; the unit of every other start unsets both, so a
/// word the service manager holds reaches no owner.
#[test]
fn the_owner_s_unit_sets_both_words_where_the_start_names_an_instant_and_unsets_both_where_not() {
    let cycle = Cycle::new();
    let base = cycle.base();
    let digest = sha256_of(custody::WORKLOAD);
    let held = Instant::SegmentLanded;
    for named in [None, Some(held)] {
        let armed = named.map_or(Armed::Nothing, Armed::First);
        let binder = Worded(
            Cased(
                Binder::new(cycle.host.clone(), cycle.state.clone()),
                Given::default(),
            ),
            armed,
            None,
            super::clock::Provider::Scripted,
        );
        let mut units = lingering();
        let now = Cell::new(0_u64);
        let clock = || {
            now.set(now.get() + 1_000_000);
            Some(now.get())
        };
        let mut out = Vec::new();
        let given = (&base, 1, "/usr/bin/true", digest.as_str());
        let write_open = |opened| opened_by(opened, &mut out);
        let unopened = submitted(
            &cycle.var(),
            &binder,
            given,
            &mut units,
            &clock,
            write_open,
            |_| true,
        );
        assert!(unopened.is_err(), "no owner runs");
        let words = &units.ran[0];
        let set = |short: &str, value: &str| {
            words.contains(&format!("--setenv={}={value}", Reader::name(short)))
        };
        let unset = |short: &str| {
            let property = format!("--property=UnsetEnvironment={}", Reader::name(short));
            words.contains(&property)
        };
        let handed = (set(ARM, "event"), set(INSTANT, held.name()));
        let withheld = (unset(ARM), unset(INSTANT));
        let is_named = named.is_some();
        assert_eq!(handed, (is_named, is_named), "{named:?}: {words:?}");
        assert_eq!(withheld, (!is_named, !is_named), "{named:?}: {words:?}");
    }
}

/// The owner's command reads the words as its start does. It exits 2 ahead of every custody step for an instant
/// outside the nine names, for `root-slot-landed` and beside a writes record of another cycle or of its own
/// start. With a named instant it takes the custody steps `admitted`, `bound` and `release`, and a tenure refused
/// ahead of its driver begins no record.
#[test]
fn the_gated_owner_refuses_its_instant_ahead_of_every_custody_step() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::the_gated_owner_refuses_its_instant_ahead_of_every_custody_step",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let mut cycle = Cycle::new();
            let caller = (own_euid(), (0, &host));
            cycle.started(1);
            let owned = |cycle: &Cycle| {
                let log = custody::Log::default();
                let records = cycle.records(&cycle.host.0);
                let exit = owner_under(&cycle.var(), caller, &cycle.kind(&log), &records);
                let steps: Vec<String> = log
                    .borrow()
                    .iter()
                    .map(|(step, _, _)| step.clone())
                    .collect();
                (exit, steps)
            };
            for word in ["no state", "root-slot-landed"] {
                worded_as(&mut cycle, None, Some(word));
                assert_eq!(owned(&cycle), (2, Vec::new()), "{word}");
            }
            worded_as(&mut cycle, None, Some("segment-write"));
            let foreign = header("made-run-1", 3, Instant::SegmentWrite);
            drop(Writes::begin(&cycle.state, &foreign).unwrap());
            assert_eq!(owned(&cycle), (2, Vec::new()), "another cycle's record");
            std::fs::remove_file(cycle.state.join(WRITES)).unwrap();
            let base = cycle.base();
            let own_start = header(&base.run, base.cycle, Instant::SegmentWrite);
            drop(Writes::begin(&cycle.state, &own_start).unwrap());
            assert_eq!(owned(&cycle), (2, Vec::new()), "a record of its own start");
            std::fs::remove_file(cycle.state.join(WRITES)).unwrap();
            let (exit, steps) = owned(&cycle);
            assert_eq!(
                (exit, steps.as_slice()),
                (1, &["admitted", "bound", "release"].map(String::from)[..])
            );
            assert_eq!(
                custody::opened(&cycle.state, 1)["reason_code"],
                custody::refused_at_the_arena(),
                "the arena is refused by the case's own refusal of its hugepages"
            );
            assert!(
                !cycle.state.join(WRITES).exists(),
                "a tenure refused at the arena begins no record"
            );
        },
    );
}

/// The owner's command of a later tenure. Beside the writes record of an earlier start that entered its
/// tenure and no report of its own start, it exits 2 ahead of every custody step, the attach among them:
/// this owner issues no device command, and writes neither a tenure record nor an open record. Behind the
/// report of its own start the same command takes the custody steps `admitted`, `bound` and `release`.
#[test]
fn the_gated_owner_of_a_later_tenure_exits_2_ahead_of_every_custody_step_beside_no_report_of_its_start()
 {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::the_gated_owner_of_a_later_tenure_exits_2_ahead_of_every_custody_step_beside_no_report_of_its_start",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let mut cycle = Cycle::new();
            let caller = (own_euid(), (0, &host));
            worded_as(&mut cycle, None, Some("segment-write"));
            // The cycle's first start entered its tenure and began the record.
            cycle.started(1);
            let (base, dir) = (cycle.base(), cycle.state.clone());
            let entered = tenure_record(&base, 1);
            state::publish(&dir, &record_name("tenure", 1), entered.as_bytes()).unwrap();
            let first = Header {
                started: launched(&dir, 1).expect("the start record of the start 1"),
                ..header(&base.run, base.cycle, Instant::SegmentWrite)
            };
            drop(Writes::begin(&dir, &first).unwrap());
            // The second start left its record and made no reading.
            cycle.started(2);
            let owned = |cycle: &Cycle| {
                let log = custody::Log::default();
                let records = cycle.records(&cycle.host.0);
                let exit = owner_under(&cycle.var(), caller, &cycle.kind(&log), &records);
                let steps: Vec<String> = log
                    .borrow()
                    .iter()
                    .map(|(step, _, _)| step.clone())
                    .collect();
                (exit, steps)
            };
            assert_eq!(
                owned(&cycle),
                (2, Vec::new()),
                "the exit and the custody steps beside no report of the owner's own start"
            );
            for kind in ["tenure", "open"] {
                assert!(!dir.join(record_name(kind, 2)).exists(), "{kind}");
            }
            read_by(&mut cycle, 2);
            let (exit, steps) = owned(&cycle);
            assert_eq!(
                (exit, steps.as_slice()),
                (1, &["admitted", "bound", "release"].map(String::from)[..]),
                "behind the report of its own start"
            );
            assert_eq!(
                custody::opened(&dir, 2)["reason_code"],
                custody::refused_at_the_arena(),
                "the tenure ends at the arena the case refuses"
            );
        },
    );
}

/// The six words of the fixture owner's fill holds are words of neither gated reader. The crash's reader,
/// which a gated start and a gated owner call first under either arm, refuses each, and the writes record's
/// reader refuses each under the event arm.
#[test]
fn the_gated_readers_refuse_the_fixture_owner_s_six_words() {
    let six = [
        "data-begun",
        "data-sent",
        "data-written",
        "published",
        "ack-begun",
        "acked",
    ];
    for word in six {
        for arm in [None, Some("event"), Some("control")] {
            let var = words(arm, Some(word));
            let crash = Given::read(&crash_words(&var)).unwrap_err();
            assert!(
                crash.starts_with("KESTRIKE_CELL_INSTANT: "),
                "{word}: {crash}"
            );
        }
        let refused = named(&words(None, Some(word))).unwrap_err();
        assert!(refused.ends_with(WORDS), "{word}: {refused}");
    }
}

fn pointing<'w>(
    point: &'w str,
    instant: Option<&'w str>,
) -> impl Fn(&str) -> Option<OsString> + 'w {
    move |name: &str| match name {
        "KESTRIKE_CELL_POINT" => Some(OsString::from(point)),
        "KESTRIKE_CELL_INSTANT" => instant.map(OsString::from),
        _ => None,
    }
}

#[test]
fn a_point_arms_the_cycle_s_first_tenure_behind_a_publication_and_stands_beside_no_state() {
    use super::super::cell::commands::Owner;
    let cycle = Cycle::new();
    let dir = cycle.state.as_path();
    let (own, held) = (("made-run-1", 4), Instant::SuffixLanded);
    let point = pointing("suffix-landed", None);
    assert_eq!(arms(&point, dir, own), Ok(Armed::Pointed(held)));
    let both = arms(&pointing("suffix-landed", Some("segment-write")), dir, own);
    let both = both.unwrap_err();
    assert!(
        both.starts_with("KESTRIKE_CELL_POINT: it admits no word beside a state"),
        "{both}"
    );
    for (arm, word) in [(Some("control"), "segment-write"), (None, "streaming")] {
        let worded = pointing("suffix-landed", Some(word));
        let var = |name: &str| match name {
            "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
            name => worded(name),
        };
        let refused = arms(&var, dir, own).unwrap_err();
        let beside =
            "KESTRIKE_CELL_POINT: it admits no word beside a word of KESTRIKE_CELL_INSTANT";
        assert!(refused.starts_with(beside), "{arm:?} and {word}: {refused}");
    }
    for word in ["root-slot-write", "root-slot-landed", "activation-write"] {
        let refused = arms(&pointing(word, None), dir, own).unwrap_err();
        assert!(
            refused.starts_with("KESTRIKE_CELL_POINT: it admits one of segment-write, "),
            "{word}: {refused}"
        );
    }
    let given = Given::read(&point).unwrap();
    let binder = || Binder::new(cycle.host.clone(), cycle.state.clone());
    let plain = super::commands::ebs(binder(), None).unwrap().passed();
    let scripted = super::clock::Provider::Scripted;
    let handed = Worded(Cased(binder(), given), Armed::Pointed(held), None, scripted).passed();
    let own: Vec<_> = (handed.iter())
        .filter(|pair| !plain.contains(pair))
        .collect();
    let word = ("KESTRIKE_CELL_POINT".to_owned(), "suffix-landed".to_owned());
    assert_eq!(own, [&word], "the unit is handed the point alone");
    drop(Writes::begin(dir, &header("made-run-1", 4, held)).unwrap());
    assert_eq!(arms(&point, dir, own_cycle()), Ok(Armed::Later(held, 1)));
    let other = arms(&pointing("header-write", None), dir, own_cycle()).unwrap_err();
    assert!(
        other.starts_with("KESTRIKE_CELL_POINT: cell-writes states the instant suffix-landed")
            && other.ends_with(WORDS),
        "{other}"
    );
    assert!(
        WORDS.contains("\n  KESTRIKE_CELL_POINT "),
        "the text names the point"
    );
    let later = Worded(
        Cased(binder(), given),
        Armed::Later(held, 1),
        None,
        scripted,
    )
    .passed();
    let own: Vec<_> = (later.iter())
        .filter(|pair| !plain.contains(pair))
        .collect();
    assert_eq!(own, [&word], "a later start hands the point alone too");
}

fn own_cycle() -> (&'static str, u64) {
    ("made-run-1", 4)
}

/// `trip_of` is the trip record of a kept hold of the start `ordinal` of the cycle `of` at `instant`, as
/// it would stand in the state directory of `cycle`. The record names the start by the digest of the
/// start record that stands at the ordinal, and its range is of the shape of the state's write: one unit
/// at the activation record's unit, at byte 0 or behind the root area.
fn trip_of(cycle: &Cycle, (of, ordinal): (u64, u64), instant: Instant) -> Trip {
    let dir = cycle.state.as_path();
    let unit = PIECE as u64;
    let start = match instant {
        Instant::ActivationWrite => 8 * unit,
        Instant::RootSlotWrite => 0,
        _ => 64 * unit,
    };
    Trip {
        of: Header {
            run: cycle.base().run,
            cycle: of,
            ordinal,
            started: launched(dir, ordinal).expect("the start record of the hold's start"),
            instant,
        },
        kept: true,
        start,
        len: PIECE as u32,
        old: vec![sha256_of(b"the bytes ahead of the held write")],
        new: vec![sha256_of(b"the held write's bytes")],
        prefixes: Vec::new(),
        removed: Vec::new(),
    }
}

/// `published` publishes the trip record `trip` in the state directory of `cycle`. A case that lays a
/// hold's records publishes the trip record last, as an owner does: a fill's second thread reads the other
/// records once the trip record stands.
fn published(cycle: &Cycle, trip: Trip) -> Trip {
    state::publish(&cycle.state, TRIP, trip.line().as_bytes()).unwrap();
    trip
}

/// `entered_as` publishes the tenure record of the start `ordinal` of `cycle`, as that start's owner
/// does at its entry, ahead of its first device step.
fn entered_as(cycle: &Cycle, ordinal: u64) {
    let record = tenure_record(&cycle.base(), ordinal);
    let name = record_name("tenure", ordinal);
    state::publish(&cycle.state, &name, record.as_bytes()).unwrap();
}

/// `written_as` writes the writes record of the tenure that `trip` states, whole, as that tenure's wrapper
/// leaves it at its hold: the header, the line of the regions the hold was armed by, the line of the
/// driver's attach and, last, the line of the held write that `trip` states.
fn written_as(cycle: &Cycle, trip: &Trip) {
    let dir = cycle.state.as_path();
    // A suffix state's write lies in the delta region, so such a record states regions that put that
    // region round the hold; every other record states the regions of the reading's cases, whose
    // payload begins at the first slot's unit.
    let unit = PIECE as u64;
    let armed = match trip.of.instant {
        Instant::SuffixWrite | Instant::SuffixLanded => {
            let (delta, payload) = (trip.start - 32 * unit, trip.start + 64 * unit);
            let armed = serde_json::json!({ "armed": {
                "instant": trip.of.instant.name(), "delta": delta, "payload": payload,
            } });
            format!("{armed}\n")
        }
        _ => String::new(),
    };
    let attach = super::reading_tests::attach();
    let begun = format!("{}{armed}{attach}\n", trip.of.line());
    std::fs::write(dir.join(WRITES), begun).unwrap();
    let held = super::reading_tests::held_beside(dir, trip.kept, (trip.start, trip.len));
    assert_eq!(
        held.of, trip.of,
        "the hold's line under the trip record's header"
    );
}

/// `sized_as` publishes the gated record of the start `ordinal` of `cycle` as its owner writes it ahead
/// of its first device command, with the seed and the key count `pattern` that the owner sized by.
fn sized_as(cycle: &Cycle, ordinal: u64, pattern: (u64, u64)) {
    let base = cycle.base();
    let record = serde_json::json!({
        "form": 3, "run": base.run, "cycle": base.cycle, "ordinal": ordinal, "owner": "gated",
        "why": "w", "checkpoint_named": false, "seeded": [], "played": ["attachment-listing"],
        "seed": pattern.0, "keys": pattern.1, "queue": null, "ceiling_ns": 1_000_000,
        "recovery": null, "first_publish": null,
    });
    let name = record_name("gated", ordinal);
    state::publish(&cycle.state, &name, format!("{record}\n").as_bytes()).unwrap();
}

/// The seed and the key count of the cases' cycle, as [`Cycle`] words them.
const SIZED: (u64, u64) = (7, 8);

/// `tripped` publishes the records a hold of the start `ordinal` of the cycle `of` at `instant` stands
/// behind, as that start's owner leaves them once its hold stands: the tenure record of its entry, its
/// gated record, the writes record of that tenure with the line of its held write ([`written_as`]) and,
/// last, the trip record ([`trip_of`]).
fn tripped(cycle: &Cycle, (of, ordinal): (u64, u64), instant: Instant) -> Trip {
    entered_as(cycle, ordinal);
    sized_as(cycle, ordinal, SIZED);
    let trip = trip_of(cycle, (of, ordinal), instant);
    written_as(cycle, &trip);
    published(cycle, trip)
}

/// The sync of the state directory that the cases hand a start and a fill: the cell's own.
const SYNCED: Synced<'static> = &state::sync_directory;

/// `patterned_as` lays the pattern record of `cycle`, as the cell's fill lays it ahead of its first act.
fn patterned_as(cycle: &Cycle) {
    let exercise = Exercise::read(&cycle.var()).expect("the cycle's exercise");
    let (record, _) = patterned(&exercise, custody::WORKLOAD).unwrap();
    state::publish(&cycle.state, PATTERN, record.as_bytes()).unwrap();
}

/// The units of a held start's wait as a case lists them: the start's own unit by its name, a row that
/// names no unit, or none, from the unit's launch until its stop.
struct Listed {
    ran: usize,
    stopped: Vec<String>,
    unit: String,
    row: Option<bool>,
    /// The state column of the unit's row: `active` but where a case says otherwise.
    state: Option<String>,
    /// Whether the unit's environment is the one the asking start submitted, and whether it states the
    /// state directory that is asked for.
    own: (bool, bool),
    /// What each read of a unit's environment was asked: the unit with the start's state directory,
    /// ordinal and launch, or with the device and inode of a state directory.
    shown: Vec<(String, std::path::PathBuf, u64, Option<Launch>)>,
    over: Vec<(String, (u64, u64))>,
    /// Whether a row that names no unit stands beside the unit's own row.
    beside: bool,
}

impl Units for Listed {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let live = self.row.filter(|_| self.ran > 0 && self.stopped.is_empty());
        let live = live.map(|named| Live {
            unit: if named {
                self.unit.clone()
            } else {
                "a row".to_owned()
            },
            state: self.state.clone(),
            named,
        });
        let beside = live.as_ref().filter(|_| self.beside).map(|_| Live {
            unit: "a row".to_owned(),
            state: None,
            named: false,
        });
        Ok(live.into_iter().chain(beside).collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<UnitStopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(UnitStopped::Ended)
    }

    fn launched_over(&mut self, unit: &str, state: (u64, u64), _: u64) -> Result<(), String> {
        self.over.push((unit.to_owned(), state));
        match self.own.1 && unit == self.unit {
            true => Ok(()),
            false => Err("its KESTRIKE_CELL_STATE_ID names another state directory".to_owned()),
        }
    }
}

impl Runner for Listed {
    fn run(&mut self, _: &[String]) -> Result<(), Unlaunched> {
        self.ran += 1;
        Ok(())
    }

    fn deadline(&self) -> Result<u64, String> {
        Ok(5_000_000)
    }

    fn shows(
        &mut self,
        unit: &str,
        state: &std::path::Path,
        ordinal: u64,
        launch: Option<&Launch>,
    ) -> Result<bool, String> {
        let asked = (unit.to_owned(), state.to_owned(), ordinal, launch.cloned());
        self.shown.push(asked);
        Ok(self.own.0 && unit == self.unit)
    }
}

/// What a held start of a case left: the start's result, the lines it printed, the count of its releases
/// and the units it stopped.
type Started = (Result<(), Vec<String>>, String, u32, Vec<String>);

/// `held_start` runs the wait and the ending of the held start 1 of `cycle` at `instant` over the units
/// `units`, under a clock that reads one second more at each reading, and returns what it left.
fn held_start(cycle: &Cycle, instant: Instant, units: &mut Listed, sync: Synced<'_>) -> Started {
    let base = cycle.base();
    let binder = Cased(
        Binder::new(cycle.host.clone(), cycle.state.clone()),
        Given::default(),
    );
    let now = AtomicU64::new(0);
    let clock = || Some(now.fetch_add(1_000_000, Ordering::AcqRel) + 1_000_000);
    let (released, mut out) = (Cell::new(0), Vec::new());
    let digest = sha256_of(custody::WORKLOAD);
    let unopened = held_submitted(
        &cycle.var(),
        &binder,
        (&base, 1, "/usr/bin/true", digest.as_str()),
        units,
        &clock,
        (instant, &mut out, sync),
        |_| {
            released.set(released.get() + 1);
            true
        },
    );
    let line = String::from_utf8(out).unwrap();
    let open = cycle.state.join(record_name("open", 1)).exists();
    assert_eq!((units.ran, open), (1, false), "one unit, no open record");
    (unopened, line, released.get(), units.stopped.clone())
}

/// `listed` is the units of a held start of `cycle` whose own unit the listing shows as `row` says.
fn listed(cycle: &Cycle, row: Option<bool>) -> Listed {
    Listed {
        ran: 0,
        ..shown(cycle, 1, row)
    }
}

/// A held start. The unit of a start whose owner holds at a state of its open stays active and leaves no
/// open record. Once the confirmed trip record of that start and state stands, the start's wait ends: it
/// prints `HELD` with the state's name, stops no unit, releases nothing and leaves no open record, and
/// the start exits 0. The twins end as every start of the cell does, with the unit stopped, the device
/// released and no line: with no trip record, where the unit lingers to the limit, and with a trip record
/// of another state than the start's, which is refused.
#[test]
fn a_held_start_prints_held_behind_its_own_trip_record_and_leaves_its_unit_at_the_hold() {
    let held = Instant::ActivationWrite;
    let rows = [
        ("the start's own trip record", Some(held), None),
        (
            "no trip record",
            None,
            Some("did not stand inside the limit"),
        ),
        (
            "a trip record of another state",
            Some(Instant::RootSlotWrite),
            Some("states another run, cycle, start or point"),
        ),
    ];
    for (row, stands, refused) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        let dir = cycle.state.as_path();
        if let Some(instant) = stands {
            let trip = tripped(&cycle, (cycle.base().cycle, 1), instant);
            assert_eq!(Trip::standing(dir), Ok(Some(trip)), "{row}: premise");
        }
        let mut units = listed(&cycle, Some(true));
        let (unopened, line, released, stopped) = held_start(&cycle, held, &mut units, SYNCED);
        let ended = (line.as_str(), released, &stopped[..]);
        match refused {
            None => {
                assert_eq!(unopened, Ok(()), "{row}");
                let none: &[String] = &[];
                assert_eq!(ended, ("\nHELD activation-write\n", 0, none), "{row}");
            }
            Some(why) => {
                let reasons = unopened.expect_err(row);
                assert!(reasons.iter().any(|told| told.contains(why)), "{reasons:?}");
                assert_eq!(ended, ("", 1, &[units.unit][..]), "{row}: {reasons:?}");
            }
        }
    }
}

/// `HELD` is said of a live unit alone. The same valid trip record stands in each row. Where the listing
/// names the start's own unit behind that record, the start prints `HELD` and leaves the unit. An owner
/// that published its trip record and ended is in no listing: its start is one whose unit ended with no
/// open record, prints no line and is unwound as every failed start. A row that names no unit is no
/// proof of the start's own unit: it keeps the cell's wait going, and the start fails at its limit, with
/// the reason that no open record stood inside it and no word of a unit that ended.
#[test]
fn a_held_start_prints_held_only_where_a_listing_names_its_own_unit_behind_its_trip_record() {
    let held = Instant::RootSlotWrite;
    let rows = [
        ("the listing names the unit", Some(true), None),
        (
            "the unit ended behind its trip record",
            None,
            Some("the unit ended with no open record"),
        ),
        (
            "a row that names no unit",
            Some(false),
            Some("the open record did not stand inside the limit"),
        ),
    ];
    for (row, shown, failed) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        let trip = tripped(&cycle, (cycle.base().cycle, 1), held);
        assert_eq!(Trip::standing(&cycle.state), Ok(Some(trip)), "{row}");
        let mut units = listed(&cycle, shown);
        let (unopened, line, released, _) = held_start(&cycle, held, &mut units, SYNCED);
        match failed {
            None => assert_eq!(
                (unopened, line.as_str(), released),
                (Ok(()), "\nHELD root-slot-write\n", 0),
                "{row}"
            ),
            Some(why) => {
                let reasons = unopened.expect_err(row);
                assert_eq!(reasons, [why.to_owned()], "{row}: the one reason told");
                assert_eq!((line.as_str(), released), ("", 1), "{row}: {reasons:?}");
            }
        }
    }
}

/// ONE-ARMING at the start: a start is a held one only where the unit it launches is handed a state whose
/// write the open issues and no writes record stands. A state of a fill holds behind the open, so its
/// start is the cell's; so is a start that arms nothing. The cycle's second start hands its unit the same
/// two words beside the writes record, arms nothing and is the cell's start.
#[test]
fn a_start_is_held_only_where_its_unit_arms_a_state_of_its_open_beside_no_writes_record() {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.state.as_path());
    let owner = |armed: Armed| {
        let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
        let scripted = super::clock::Provider::Scripted;
        Worded(Cased(binder, Given::default()), armed, None, scripted)
    };
    let rows = [
        (
            Armed::First(Instant::ActivationWrite),
            Some(Instant::ActivationWrite),
        ),
        (
            Armed::First(Instant::RootSlotWrite),
            Some(Instant::RootSlotWrite),
        ),
        (Armed::First(Instant::SegmentWrite), None),
        (Armed::First(Instant::SuffixLanded), None),
        (Armed::Pointed(Instant::SegmentWrite), None),
        (Armed::Nothing, None),
    ];
    for (armed, held) in rows {
        assert_eq!(held_at(&owner(armed), dir), held, "{armed:?}");
    }
    let stated = header(&base.run, base.cycle, Instant::ActivationWrite);
    drop(Writes::begin(dir, &stated).unwrap());
    let later = owner(Armed::Later(Instant::ActivationWrite, 1));
    let handed = super::super::cell::commands::Owner::passed(&later);
    assert!(
        (Instant::ActivationWrite.passed().iter()).all(|word| handed.contains(word)),
        "premise: the second start hands its unit the same two words: {handed:?}"
    );
    assert_eq!(held_at(&later, dir), None, "the cycle's second start");
}

/// The held launch restates the steps of the cell's launch ahead of the unit's submit, which the cell
/// hands to no caller. The two texts are equal but for their spacing, a list's last comma and the path to
/// the cell's modules, so a step the cell's launch gains or changes fails here until the held launch takes
/// it. Every other gated start of the network-disk kind is launched by the cell's launch itself, and a
/// fill whose words name no state is the cell's fill.
#[test]
fn the_held_launch_states_the_cell_s_steps_ahead_of_the_unit_s_submit() {
    let body = |source: &'static str, opens: &str| {
        let body = source.find(opens).map_or("", |at| &source[at..]);
        body.find("\n}\n").map_or("", |at| &body[..at])
    };
    let steps = |body: &str, ends: &str| {
        let from = body.find("\n    let Some(first) = first else {");
        let steps = from.map_or("", |at| &body[at..]);
        let steps = steps.find(ends).map_or("", |at| &steps[..at]);
        let joined: String = steps.chars().filter(|c| !c.is_whitespace()).collect();
        joined.replace("super::", "").replace(",)", ")")
    };
    let cell = body(
        include_str!("../cell/commands.rs"),
        "\npub(crate) fn launched(",
    );
    let cell = steps(cell, "\n    let unopened = submit_bound(");
    for step in [
        "lifecycle(&within(held))",
        "admitted_start(base,owner,",
        "state::publish(dir,&record_name(\"start\",ordinal)",
        "bind_by(&device,manifest,binder,lock,clock,base,probe)",
        "prelaunch(bound,custody,release)",
    ] {
        assert_eq!(cell.matches(step).count(), 1, "premise: {step}: {cell}");
    }
    let own = include_str!("instant.rs");
    let held = steps(body(own, "\nfn held_launched("), "\n    let unopened = {");
    assert_eq!(held, cell, "the held launch's steps and the cell's");
    let launch = "|units| cell(var, held, binder, given, units, clocks, caller),";
    let launched = body(own, "\npub(super) fn launched<");
    assert_eq!(launched.matches(launch).count(), 1, "{launched}");
    let plain = "Ok(None) => return commands::fill_as(var, (owner, caller), connect),";
    let fill = body(own, "\nfn fill_under<");
    assert_eq!(fill.matches(plain).count(), 1, "{fill}");
    let hosted = body(include_str!("commands.rs"), "\npub(super) fn hosted_over<");
    assert_eq!(hosted.matches("instant::launched(").count(), 1, "{hosted}");
    assert_eq!(
        hosted.matches("((0, &host), launched),").count(),
        1,
        "{hosted}"
    );
}

/// The lines a fill printed, which the case's owner reads while the fill's second thread writes them.
struct Lines<'l>(&'l Mutex<Vec<u8>>);

impl std::io::Write for Lines<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How the owner of a fill ends the act behind its acknowledgments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// It answers nothing, and the call ends with its channel, in the cell's channel's words.
    Channel,
    /// It answers nothing, and the call ends at its limit, in the cell's channel's words.
    Limit,
    /// It answers with an error.
    Error,
    /// It acknowledges the act under another session.
    Foreign,
    /// It acknowledges the act, as every act before it.
    Acked,
}

/// The owner of a fill as the fill's call meets it. It acknowledges `acks` acts under `session`. At the
/// next act it runs `hold`, as an owner does whose hold stands then, and ends that act as `ends` says.
/// Where it answers nothing, the call returns once `lines` holds a byte, or after `patience`, and `lined`
/// then says whether a line stood while the call was still out. `asked` holds each request it took.
struct Parking<'p> {
    session: u64,
    acks: usize,
    hold: &'p dyn Fn(),
    lines: &'p Mutex<Vec<u8>>,
    patience: Duration,
    ends: Ends,
    asked: Vec<Request>,
    lined: Option<bool>,
}

impl Call for Parking<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked.push(request);
        let acked = |session| Reply {
            session,
            replied: Replied::Acked,
        };
        if self.acks > 0 {
            self.acks -= 1;
            return Ok(acked(self.session));
        }
        (self.hold)();
        let unanswered = match self.ends {
            Ends::Channel => "the channel ended",
            Ends::Limit => "the owner did not answer inside the limit",
            Ends::Foreign => return Ok(acked(self.session + 1)),
            Ends::Acked => return Ok(acked(self.session)),
            Ends::Error => {
                return Ok(Reply {
                    session: self.session,
                    replied: Replied::Error,
                });
            }
        };
        let begun = std::time::Instant::now();
        while self.lines.lock().unwrap().is_empty() && begun.elapsed() < self.patience {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.lined = Some(!self.lines.lock().unwrap().is_empty());
        Err(unanswered.to_owned())
    }
}

/// The session of the owner the fill's cases answer as: generation 1 and an activated epoch.
const SESSION: u64 = (1 << 32) | 2;

/// What a fill of a case left: its result, the lines it printed, the requests its owner took, the count
/// of the ledger's rows, and whether a line stood while the held call was still out.
struct Filled {
    result: Result<(), String>,
    printed: String,
    asked: Vec<Request>,
    rows: usize,
    lined: Option<bool>,
    /// The units the fill read, with what each read of a unit's environment was asked.
    units: Listed,
}

/// `shown` is the units of `cycle` as a fill's listing shows them: the unit of the start `last` by its
/// name, a row that names no unit, or none, as `row` says.
fn shown(cycle: &Cycle, last: u64, row: Option<bool>) -> Listed {
    Listed {
        ran: 1,
        stopped: Vec::new(),
        unit: unit_name(&cycle.base(), last),
        row,
        state: Some("active".to_owned()),
        own: (true, true),
        shown: Vec::new(),
        over: Vec::new(),
        beside: false,
    }
}

/// `filled` is [`filled_under`] over a listing that names the unit of the fill's start.
fn filled(
    cycle: &Cycle,
    lines: &Mutex<Vec<u8>>,
    at: (u64, Instant),
    owner: (usize, &dyn Fn(), Ends, Duration),
    seams: (Shared<'_>, Synced<'_>),
) -> Filled {
    filled_under(cycle, lines, at, owner, seams, sent(cycle, Some(true)))
}

/// `exercised` is the exercise of `cycle` with its workload's bytes and the pattern that both give: the
/// one exercise that a fill's pattern record, its acts and its ledger come from.
fn exercised(cycle: &Cycle) -> (Exercise, Vec<u8>, Pattern) {
    let exercise = Exercise::read(&cycle.var()).expect("the cycle's exercise");
    let workload = exercise.snapshot().expect("the cycle's workload");
    let (acts, _) = exercise
        .shaped(&workload, None)
        .expect("the cycle's pattern");
    (exercise, workload, acts)
}

/// `opened_as` publishes the open record and the ready record of the start `last` of `cycle`, as an
/// owner that opened cold under the cases' session leaves them ahead of a fill's first act. Both state
/// the launch [`LAUNCHED`] of that start over the cycle's state directory.
fn opened_as(cycle: &Cycle, last: u64) {
    let held = std::fs::metadata(&cycle.state).unwrap();
    let launch = Launch {
        id: LAUNCHED.to_owned(),
        state: (held.dev(), held.ino()),
    };
    let base = Base {
        launch: Some(launch),
        ..cycle.base()
    };
    let open = open_record(&base, last, &opened_cold());
    state::publish(&cycle.state, &record_name("open", last), open.as_bytes()).unwrap();
    readied(&base, last, &sha256_of(custody::WORKLOAD)).unwrap();
}

/// What a fill of the cases sends its acts over: the ledger it writes, and the seams a case hands it.
struct Sent<'s> {
    /// The header of the ledger the fill appends to: the cycle's own, but for a foreign ledger.
    ledger: super::super::cell::ledger::Header,
    /// The acts the fill sends: the cycle's own pattern's, but for a foreign ledger.
    acts: Pattern,
    row: Option<bool>,
    /// What a case does to the units ahead of the fill.
    units: &'s dyn Fn(&mut Listed),
    /// Whether the system gives the fill's watcher a thread.
    threads: bool,
}

/// `sent` is what a fill of `cycle` sends its acts over where every part is the cycle's own exercise's
/// and the listing shows the unit of the fill's start as `row` says.
fn sent(cycle: &Cycle, row: Option<bool>) -> Sent<'static> {
    let (exercise, _, acts) = exercised(cycle);
    Sent {
        ledger: exercise.header(),
        acts,
        row,
        units: &|_| (),
        threads: true,
    }
}

/// `filled_under` runs `held_fill` of the state `instant` for the last start `last` of `cycle` against an
/// owner that acknowledges `acks` acts, then runs `hold` and ends the next act as `ends` says, waiting at
/// most `patience` where it answers nothing, over the open and ready records of that start, the cycle's
/// pattern record and what `over` gives: a ledger, the acts and a listing of the cycle's units
/// ([`sent`]). The fill writes its lines to `lines`. Its limit is one second of the clock `now`, and
/// `sync` is its sync of the state directory.
fn filled_under(
    cycle: &Cycle,
    lines: &Mutex<Vec<u8>>,
    at: (u64, Instant),
    owner: (usize, &dyn Fn(), Ends, Duration),
    seams: (Shared<'_>, Synced<'_>),
    over: Sent<'_>,
) -> Filled {
    filled_through(cycle, (lines, &mut Lines(lines)), at, owner, seams, over)
}

/// `filled_through` is [`filled_under`] with the fill's lines written through `out`, which a case hands
/// in where it holds the writer; the owner reads `lines` for a line that stands.
fn filled_through(
    cycle: &Cycle,
    (lines, out): (&Mutex<Vec<u8>>, &mut (impl std::io::Write + Send)),
    (last, instant): (u64, Instant),
    (acks, hold, ends, patience): (usize, &dyn Fn(), Ends, Duration),
    (now, sync): (Shared<'_>, Synced<'_>),
    over: Sent<'_>,
) -> Filled {
    let (mut exercise, workload, _) = exercised(cycle);
    exercise.base.limit_s = 1;
    patterned_as(cycle);
    opened_as(cycle, last);
    let dir = cycle.state.as_path();
    let mut book = blank_book(dir, &over.ledger).unwrap();
    let mut call = Parking {
        session: SESSION,
        acks,
        hold,
        lines,
        patience,
        ends,
        asked: Vec::new(),
        lined: None,
    };
    let fill = (&exercise, workload.as_slice(), last, SESSION);
    let out = (out, now);
    let mut units = shown(cycle, last, over.row);
    (over.units)(&mut units);
    let held = std::fs::metadata(dir).unwrap();
    let owned = Owned {
        units: Mutex::new(&mut units),
        base: &exercise.base,
        stated: dir,
        id: (held.dev(), held.ino()),
        now,
    };
    let threads = over.threads;
    let result = held_fill(
        &mut call,
        &mut book,
        fill,
        &over.acts,
        instant,
        out,
        (sync, &owned, |scope, watcher| match threads {
            true => std::thread::Builder::new().spawn_scoped(scope, watcher),
            false => Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
        }),
    );
    drop((book, owned));
    // The rows are read from the ledger's text, with no lock: a child that another case forked while
    // the book was open can still hold the book's lock. Bytes that a case left behind the last line
    // feed are no row.
    let text = std::fs::read_to_string(dir.join(LEDGER)).unwrap();
    let whole = text.rfind('\n').map_or("", |feed| &text[..=feed]);
    let rows = Ledger::parse(whole, Some(&over.ledger)).unwrap();
    Filled {
        result,
        printed: String::from_utf8(lines.lock().unwrap().clone()).unwrap(),
        asked: call.asked,
        rows: rows.lines.len(),
        lined: call.lined,
        units,
    }
}

/// The clock of the cases' fills: the host's.
const NOW: Shared<'static> = &clock_us;

/// How long the cases' owner waits for a line that comes, and for one that does not.
const LONG: Duration = Duration::from_secs(20);
const BRIEF: Duration = Duration::from_millis(100);

/// The requests of the first `count` acts of the pattern of `cycle`, as the cell's fill sends them.
fn requests(cycle: &Cycle, count: usize) -> Vec<Request> {
    let (_, _, acts) = exercised(cycle);
    let asked = |act| super::commands_tests::asked(&acts, act);
    acts.acts().into_iter().take(count).map(asked).collect()
}

/// The open record of a start whose owner opened cold under the cases' session.
fn opened_cold() -> OpenRecord {
    OpenRecord {
        open: Opened::Cold,
        reason_code: "Open".to_owned(),
        reason: None,
        stop: None,
        generation: Some(SESSION >> 32),
        session: Some(SESSION),
        owner_file: false,
        fallback: false,
        unproven: false,
        cut: None,
    }
}

/// `topped_up` fills the pipe of the write end `out` until a write of one byte would wait, through an
/// open of its own that does not block, and returns the count of the bytes it added.
fn topped_up(out: &std::io::PipeWriter) -> usize {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let again = format!("/proc/self/fd/{}", out.as_raw_fd());
    let mut filling = std::fs::OpenOptions::new();
    let mut filling = (filling.write(true).custom_flags(libc::O_NONBLOCK))
        .open(again)
        .unwrap();
    let mut wrote = 0;
    for block in [&[0_u8; 4096][..], &[0_u8]] {
        loop {
            match filling.write(block) {
                Ok(some) => wrote += some,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("the pipe's filling: {:?}", error.kind()),
            }
        }
    }
    wrote
}

/// The fill of a state of a fill sends the pattern's acts and prints `INSTANT` with the state's name once,
/// while the act in flight at the hold waits: the owner parked at its hold answers nothing, the line
/// stands while that call is still out, and the owner took the pattern's requests up to that act and no
/// other. A hold behind the last acknowledgment, a suffix block's, is met in the fill's wait behind its
/// acts. NO-TRIP-FAILS, the twins: where no trip record comes, the fill prints no line and fails, behind
/// the end of the act that was in flight and behind every act acknowledged alike.
#[test]
fn a_fill_prints_its_state_s_line_once_while_its_owner_holds_and_fails_with_no_line_where_none_holds()
 {
    let held = Instant::SegmentWrite;
    let every = exercised(&Cycle::new()).2.acts().len();
    assert!(every > 2, "premise: the cases' pattern holds a third act");
    let line = "\nINSTANT segment-write\n";
    for (row, acks, holds) in [
        ("a hold under the third act", 2, true),
        ("no hold under the third act", 2, false),
        ("no hold and every act acknowledged", every, false),
    ] {
        let mut cycle = Cycle::new();
        cycle.started(1);
        let of = cycle.base().cycle;
        let hold = || drop(holds.then(|| tripped(&cycle, (of, 1), held)));
        let patience = if holds { LONG } else { BRIEF };
        let owner = (acks, &hold as &dyn Fn(), Ends::Channel, patience);
        let lines = Mutex::new(Vec::new());
        let fill = filled(&cycle, &lines, (1, held), owner, (NOW, SYNCED));
        let asked = requests(&cycle, (acks + 1).min(every));
        assert_eq!(fill.asked, asked, "{row}: the requests the owner took");
        match holds {
            true => {
                let ended = (fill.result, fill.printed.as_str(), fill.rows);
                assert_eq!(ended, (Ok(()), line, acks), "{row}");
                assert_eq!(fill.lined, Some(true), "{row}: the line, with the call out");
            }
            false => {
                let why = fill.result.expect_err(row);
                assert!(why.contains("no confirmed record was seen"), "{why}");
                assert!(why.ends_with("of the state segment-write"), "{why}");
                assert!(!why.contains("not reached"), "{why}");
                assert_eq!(why.contains("the channel ended"), acks < every, "{why}");
                assert_eq!((fill.printed.as_str(), fill.rows), ("", acks), "{row}");
            }
        }
    }
    let mut cycle = Cycle::new();
    cycle.started(1);
    let suffix = Instant::SuffixWrite;
    entered_as(&cycle, 1);
    let trip = trip_of(&cycle, (cycle.base().cycle, 1), suffix);
    written_as(&cycle, &trip);
    // The hold comes behind the last acknowledgment: the fill's first reading of its wait's clock
    // publishes the trip record.
    let (dir, record, came) = (cycle.state.clone(), trip.line(), AtomicBool::new(false));
    let behind = || {
        if !came.swap(true, Ordering::AcqRel) {
            state::publish(&dir, TRIP, record.as_bytes()).unwrap();
        }
        clock_us()
    };
    let owner = (every, &(|| ()) as &dyn Fn(), Ends::Channel, BRIEF);
    let lines = Mutex::new(Vec::new());
    let fill = filled(&cycle, &lines, (1, suffix), owner, (&behind, SYNCED));
    assert_eq!(
        (fill.result, fill.printed.as_str(), fill.rows),
        (Ok(()), "\nINSTANT suffix-write\n", every),
        "a hold behind the last acknowledgment"
    );
}

/// The line of a fill stands behind the confirmed trip record of the cycle's own last start and of the
/// fill's state, and behind no other. A trip record of an earlier start of the cycle, of another cycle or
/// of another state is refused, and one beside the mark of a pending publish is no record of a hold that
/// stands: each prints no line and fails the fill. The same owner with the last start's own confirmed
/// record prints the line.
#[test]
fn a_fill_s_line_stands_behind_the_confirmed_trip_record_of_its_own_start_and_state_alone() {
    let held = Instant::HeaderWrite;
    let refused = "states another run, cycle, start or point";
    let rows = [
        ("an earlier start's", (0, 1, held, false), Some(refused)),
        ("another cycle's", (1, 2, held, false), Some(refused)),
        (
            "another state's",
            (0, 2, Instant::SegmentWrite, false),
            Some(refused),
        ),
        (
            "one whose publish is pending",
            (0, 2, held, true),
            Some("no confirmed record was seen"),
        ),
        ("the last start's own", (0, 2, held, false), None),
    ];
    for (row, (cycles_on, ordinal, instant, pending), refused) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        cycle.started(2);
        let of = cycle.base().cycle + cycles_on;
        let hold = || {
            if pending {
                std::fs::write(cycle.state.join(PENDING), b"pending\n").unwrap();
            }
            tripped(&cycle, (of, ordinal), instant);
        };
        let patience = refused.map_or(LONG, |_| BRIEF);
        let owner = (1, &hold as &dyn Fn(), Ends::Channel, patience);
        let lines = Mutex::new(Vec::new());
        let fill = filled(&cycle, &lines, (2, held), owner, (NOW, SYNCED));
        match refused {
            None => assert_eq!(
                (fill.result, fill.printed.as_str(), fill.rows),
                (Ok(()), "\nINSTANT header-write\n", 1),
                "{row}"
            ),
            Some(why) => {
                let told = fill.result.expect_err(row);
                assert!(told.contains(why), "{row}: {told}");
                assert_eq!((fill.printed.as_str(), fill.rows), ("", 1), "{row}: {told}");
            }
        }
    }
}

/// `unconnected` is the connection of a fill that connects to no owner.
fn unconnected(_: &Exercise, _: &Pattern, _: &Opening) -> Result<Parking<'static>, String> {
    unreachable!("a fill at a state of the open connects to no owner")
}

/// `at_the_open` is [`at_the_open_under`] over a listing that names the unit of the cycle's last start.
fn at_the_open(
    cycle: &Cycle,
    lines: &Mutex<Vec<u8>>,
    instant: Instant,
    seams: (Shared<'_>, Synced<'_>),
) -> (i32, String) {
    at_the_open_under(cycle, lines, instant, seams, Some(true))
}

/// `at_the_open_under` runs the fill of `cycle` at `instant`, a state of the open, under the clock `now`,
/// the sync `sync` and a listing of the cycle's units that shows the unit of the cycle's last start as
/// `row` says ([`shown`]), and returns its exit with the lines it wrote to `lines`.
fn at_the_open_under(
    cycle: &Cycle,
    lines: &Mutex<Vec<u8>>,
    instant: Instant,
    seams: (Shared<'_>, Synced<'_>),
    row: Option<bool>,
) -> (i32, String) {
    let last = last_start(&cycle.state).expect("the cycle's starts");
    let mut units = shown(cycle, last, row);
    at_the_open_with(cycle, lines, instant, seams, &mut units)
}

/// `at_the_open_with` is [`at_the_open_under`] over the units `units`, which a case reads behind the
/// fill for what each read of a unit's environment was asked.
fn at_the_open_with(
    cycle: &Cycle,
    lines: &Mutex<Vec<u8>>,
    instant: Instant,
    (now, sync): (Shared<'_>, Synced<'_>),
    units: &mut Listed,
) -> (i32, String) {
    let exercise = Exercise::read(&cycle.var()).expect("the cycle's exercise");
    let out = (&mut Lines(lines), now);
    let fill = (exercise, own_euid());
    let exit = held_filled(fill, instant, unconnected, out, (sync, units));
    (
        exit,
        String::from_utf8(lines.lock().unwrap().clone()).unwrap(),
    )
}

/// The fill of a state whose hold stands in the cycle's first start sends no act and connects to no
/// owner: the held start left its unit at the hold and no open record. Through the state directory it
/// holds, it prints the state's line and exits 0 where the confirmed trip record of the state directory's
/// last start and of that state stands. With no trip record, with one of another state and with one of an
/// earlier start it prints no line and exits 1.
#[test]
fn a_fill_at_a_state_of_the_open_prints_its_line_behind_the_held_start_s_trip_record_alone() {
    let held = Instant::ActivationWrite;
    let line = "\nINSTANT activation-write\n";
    let rows = [
        ("the held start's record", 1, Some((1, held)), (0, line)),
        ("no record", 1, None, (1, "")),
        (
            "a record of another state",
            1,
            Some((1, Instant::RootSlotWrite)),
            (1, ""),
        ),
        ("a record of an earlier start", 2, Some((1, held)), (1, "")),
    ];
    for (row, starts, stands, ended) in rows {
        let mut cycle = Cycle::new();
        (1..=starts).for_each(|ordinal| cycle.started(ordinal));
        if let Some((ordinal, instant)) = stands {
            tripped(&cycle, (cycle.base().cycle, ordinal), instant);
        }
        let lines = Mutex::new(Vec::new());
        let (exit, printed) = at_the_open(&cycle, &lines, held, (NOW, SYNCED));
        assert_eq!((exit, printed.as_str()), ended, "{row}");
    }
}

/// A line of a hold stands only beside the two records that the cycle's next start holds the trip record
/// to: the writes record of the trip record's tenure, with the line of its held write, and the tenure
/// record of its start. The same confirmed trip record stands in each row. Alone, beside a writes record
/// of another tenure, and beside no tenure record, the held start prints no `HELD` and is unwound as a
/// failed start, and neither fill prints `INSTANT`: the next start would refuse each of them, and the
/// cycle could not be judged. Beside both records each of the three prints its line.
#[test]
fn a_line_of_a_hold_stands_only_beside_the_writes_record_and_the_tenure_record_of_its_start() {
    let rows = [
        (
            "the trip record alone",
            false,
            None,
            Some("no cell-writes stands"),
        ),
        (
            "a writes record of another tenure",
            true,
            Some(false),
            Some("and the words name"),
        ),
        (
            "no tenure record",
            false,
            Some(true),
            Some("its tenure record does not stand"),
        ),
        ("both records", true, Some(true), None),
    ];
    for (row, entered, written, refused) in rows {
        let lay = |cycle: &Cycle, instant: Instant, other: Instant| {
            let trip = trip_of(cycle, (cycle.base().cycle, 1), instant);
            if entered {
                entered_as(cycle, 1);
            }
            sized_as(cycle, 1, SIZED);
            let own = written.map(|own| if own { instant } else { other });
            if let Some(instant) = own {
                let of = Header {
                    instant,
                    ..trip.of.clone()
                };
                written_as(cycle, &Trip { of, ..trip.clone() });
            }
            published(cycle, trip);
        };
        let (open, fill) = (Instant::ActivationWrite, Instant::SegmentWrite);
        // The held start.
        let mut cycle = Cycle::new();
        cycle.started(1);
        lay(&cycle, open, Instant::RootSlotWrite);
        let mut units = listed(&cycle, Some(true));
        let (unopened, line, released, _) = held_start(&cycle, open, &mut units, SYNCED);
        match refused {
            None => assert_eq!(
                (unopened, line.as_str(), released),
                (Ok(()), "\nHELD activation-write\n", 0),
                "{row}: the held start"
            ),
            Some(why) => {
                let reasons = unopened.expect_err(row);
                assert!(reasons.iter().any(|told| told.contains(why)), "{reasons:?}");
                assert_eq!((line.as_str(), released), ("", 1), "{row}: {reasons:?}");
            }
        }
        // The fill at the open.
        let mut cycle = Cycle::new();
        cycle.started(1);
        lay(&cycle, open, Instant::RootSlotWrite);
        let lines = Mutex::new(Vec::new());
        let (exit, printed) = at_the_open(&cycle, &lines, open, (NOW, SYNCED));
        let ended = match refused {
            None => (0, "\nINSTANT activation-write\n"),
            Some(_) => (1, ""),
        };
        assert_eq!(
            (exit, printed.as_str()),
            ended,
            "{row}: the fill at the open"
        );
        // The fill of a state of a fill.
        let mut cycle = Cycle::new();
        cycle.started(1);
        let hold = || lay(&cycle, fill, Instant::HeaderWrite);
        let patience = refused.map_or(LONG, |_| BRIEF);
        let owner = (1, &hold as &dyn Fn(), Ends::Channel, patience);
        let lines = Mutex::new(Vec::new());
        let filled = filled(&cycle, &lines, (1, fill), owner, (NOW, SYNCED));
        match refused {
            None => assert_eq!(
                (filled.result, filled.printed.as_str()),
                (Ok(()), "\nINSTANT segment-write\n"),
                "{row}: the fill"
            ),
            Some(why) => {
                let told = filled.result.expect_err(row);
                assert!(told.contains(why), "{row}: {told}");
                assert_eq!(filled.printed, "", "{row}: {told}");
            }
        }
    }
}

/// A fill at a held open leaves a directory that the cell's check can judge. The cycle's second start
/// opens cold behind such a hold, and the cell's check refuses an owner that opened where no pattern
/// record stands, with 2 and no result. The fill sent no act, and lays the cycle's pattern record ahead of
/// its line: the directory it leaves, with the records of a second start that opened cold, passes the
/// check's admission and reaches the check's connection. The check's door stays as it is: the same
/// directory with the pattern record taken away, and with a pattern record of another workload, is
/// refused with 2 ahead of the connection.
#[test]
fn a_fill_at_a_held_open_leaves_a_directory_that_the_cell_s_check_admits() {
    let held = Instant::ActivationWrite;
    let rows = [
        ("the pattern record the fill laid", None, (1, true)),
        ("no pattern record", Some(None), (2, false)),
        (
            "a pattern record of another workload",
            Some(Some(sha256_of(b"another workload"))),
            (2, false),
        ),
    ];
    for (row, planted, ended) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        tripped(&cycle, (cycle.base().cycle, 1), held);
        let lines = Mutex::new(Vec::new());
        let (exit, printed) = at_the_open(&cycle, &lines, held, (NOW, SYNCED));
        assert_eq!(
            (exit, printed.as_str()),
            (0, "\nINSTANT activation-write\n"),
            "{row}"
        );
        // The cycle's second start, which opened cold: its start record, its tenure record, its open
        // record and its ready record.
        cycle.started(2);
        entered_as(&cycle, 2);
        let (base, dir) = (cycle.base(), cycle.state.as_path());
        let open = open_record(&base, 2, &opened_cold());
        state::publish(dir, &record_name("open", 2), open.as_bytes()).unwrap();
        readied(&base, 2, &sha256_of(custody::WORKLOAD)).unwrap();
        let exercise = || Exercise::read(&cycle.var()).expect("the cycle's exercise");
        match &planted {
            None => {}
            Some(None) => std::fs::remove_file(dir.join(PATTERN)).unwrap(),
            Some(Some(digest)) => {
                let (own, _) = patterned(&exercise(), custody::WORKLOAD).unwrap();
                let other = own.replace(&sha256_of(custody::WORKLOAD), digest);
                assert_ne!(own, other, "{row}: premise");
                state::publish(dir, PATTERN, other.as_bytes()).unwrap();
            }
        }
        let reached = Cell::new(false);
        let connect =
            |_: &Exercise, _: &Pattern, _: &Opening| -> Result<Parking<'static>, String> {
                reached.set(true);
                Err("the case ends the check at its connection".to_owned())
            };
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let (mut clock, mut out) = (clock_us, Vec::new());
        let seams = (|_: &std::path::Path| Ok(false), connect);
        let exit = checked_held(exercise(), own_euid(), &seen, seams, &mut clock, &mut out);
        assert_eq!((exit, reached.get()), ended, "{row}: the check's admission");
        assert_eq!(out, b"", "{row}: no line of the check");
        if planted.is_none() {
            let laid = patterned(&exercise(), custody::WORKLOAD).map(|(_, stands)| stands);
            assert_eq!(laid, Ok(true), "{row}: the cycle's own pattern record");
        }
    }
}

/// The fill at a state of the open takes the steps of the cell's fill that read no open record, ahead of
/// its line. A key count the pattern refuses ends it with 2, and so does a lifecycle lock that another
/// command holds, which the fill takes without waiting: each prints no line and lays no pattern record.
/// A cycle's fill prints its line once: over the pattern record that an earlier fill laid, a second fill
/// ends with 2 and prints none.
#[test]
fn a_fill_at_a_state_of_the_open_takes_the_cell_s_steps_of_a_fill_ahead_of_its_line() {
    let held = Instant::RootSlotWrite;
    let line = "\nINSTANT root-slot-write\n";
    let tripped_cycle = || {
        let mut cycle = Cycle::new();
        cycle.started(1);
        tripped(&cycle, (cycle.base().cycle, 1), held);
        cycle
    };
    let laid = |cycle: &Cycle| cycle.state.join(PATTERN).exists();
    let mut unkeyed = tripped_cycle();
    unkeyed.vars.insert(Reader::name("KEYS"), "0".to_owned());
    let lines = Mutex::new(Vec::new());
    let ended = at_the_open(&unkeyed, &lines, held, (NOW, SYNCED));
    assert_eq!(
        (ended, laid(&unkeyed)),
        ((2, String::new()), false),
        "no key"
    );
    let busy = tripped_cycle();
    let lock = lifecycle(&busy.state).expect("the lifecycle lock");
    let lines = Mutex::new(Vec::new());
    let ended = at_the_open(&busy, &lines, held, (NOW, SYNCED));
    assert_eq!(
        (ended, laid(&busy)),
        ((2, String::new()), false),
        "a held lock"
    );
    drop(lock);
    let lines = Mutex::new(Vec::new());
    let first = at_the_open(&busy, &lines, held, (NOW, SYNCED));
    assert_eq!(
        (first, laid(&busy)),
        ((0, line.to_owned()), true),
        "the lock freed"
    );
    let second = at_the_open(&busy, &lines, held, (NOW, SYNCED));
    assert_eq!(second, (2, line.to_owned()), "a second fill adds no line");
}

/// A fill's line comes behind the sync of its state directory. The owner takes the mark of its pending
/// publish away and syncs the directory only then, so a line ahead of that sync could stand over a mark
/// that a power loss returns. Each fill syncs the directory it holds behind its read of the hold's
/// records, with no line written yet, and prints then; a sync that fails prints no line and fails the
/// fill.
#[test]
fn a_fill_s_line_comes_behind_the_sync_of_its_state_directory_and_a_failed_sync_gives_none() {
    for fails in [false, true] {
        for held in [Instant::ActivationWrite, Instant::SegmentWrite] {
            let row = format!("{}, a sync that fails: {fails}", held.name());
            let mut cycle = Cycle::new();
            cycle.started(1);
            let of = cycle.base().cycle;
            // What each sync found: the hold's trip record, the cycle's pattern record, and no line yet.
            let (lines, found) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()));
            let sync = |dir: &std::path::Path| {
                let tripped = matches!(Trip::standing(dir), Ok(Some(_)));
                let unlined = lines.lock().unwrap().is_empty();
                let patterned = dir.join(PATTERN).exists();
                found.lock().unwrap().push((tripped, patterned, unlined));
                match fails {
                    true => Err(std::io::Error::from_raw_os_error(libc::EIO)),
                    false => state::sync_directory(dir),
                }
            };
            let failed = match held.opens() {
                true => {
                    tripped(&cycle, (of, 1), held);
                    at_the_open(&cycle, &lines, held, (NOW, &sync)).0 != 0
                }
                false => {
                    let hold = || drop(tripped(&cycle, (of, 1), held));
                    let patience = if fails { BRIEF } else { LONG };
                    let owner = (1, &hold as &dyn Fn(), Ends::Channel, patience);
                    let fill = filled(&cycle, &lines, (1, held), owner, (NOW, &sync));
                    if let Err(why) = &fill.result {
                        assert!(why.contains("the state directory's sync"), "{row}: {why}");
                    }
                    fill.result.is_err()
                }
            };
            let printed = String::from_utf8(lines.lock().unwrap().clone()).unwrap();
            let line = match fails {
                true => String::new(),
                false => format!("\nINSTANT {}\n", held.name()),
            };
            assert_eq!((failed, printed), (fails, line), "{row}");
            let found = found.lock().unwrap();
            assert!(!found.is_empty(), "{row}: a sync ahead of the line");
            assert!(
                found.iter().all(|found| *found == (true, true, true)),
                "{row}: each sync behind the records and ahead of the line: {found:?}"
            );
        }
    }
}

/// A trip record behind the limit does not win. Once the end of the fill's wait stands, the watcher reads
/// the clock behind its read of the record and prints no line for a record it read at or behind that end.
/// A clock that gives no reading behind the sync gives no line in any look, ahead of the wait's start as
/// well: such a look is placed against no end. The clock's reading takes the record's entry away, so a
/// look that read the clock ahead of the record would find none. A fill at a state of the open whose
/// clock gives no reading prints no line either.
#[test]
fn a_trip_record_read_at_or_behind_the_end_of_the_fill_s_wait_prints_no_line() {
    const END: u64 = 1_000_000;
    let held = Instant::SuffixWrite;
    let mut cycle = Cycle::new();
    cycle.started(1);
    entered_as(&cycle, 1);
    patterned_as(&cycle);
    let trip = trip_of(&cycle, (cycle.base().cycle, 1), held);
    let (base, dir) = (cycle.base(), cycle.state.as_path());
    written_as(&cycle, &trip);
    let rows = [
        (None, Some(END), true),
        (None, None, false),
        (Some(END), Some(END - 1), true),
        (Some(END), Some(END), false),
        (Some(END), Some(END + 1), false),
        (Some(END), None, false),
    ];
    for (end, reading, lined) in rows {
        let row = format!("the end {end:?}, the clock's reading {reading:?}");
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        let entry = dir.join(TRIP);
        let now = || {
            std::fs::remove_file(&entry).unwrap();
            reading
        };
        let (done, gate, limit) = (AtomicBool::new(true), Gate::default(), Mutex::new(end));
        let units = Mutex::new(shown(&cycle, 1, Some(true)));
        let living = || {
            let rows = units.lock().unwrap().active("", 0)?;
            match own_row(&rows, &unit_name(&base, 1)) {
                true => Ok(()),
                false => Err("the unit does not run".to_owned()),
            }
        };
        let look = Look {
            fill: None,
            live: Some(&living),
            sync: SYNCED,
            within: (&limit, &now),
            word: Some(&gate),
        };
        let mut out = Vec::new();
        let printed = watched((dir, (&base, 1), held), &done, &look, &mut out);
        let line = if lined {
            "\nINSTANT suffix-write\n"
        } else {
            ""
        };
        let wrote = String::from_utf8(out).unwrap();
        assert_eq!(
            (printed == Ok(true), wrote.as_str()),
            (lined, line),
            "{row}"
        );
    }
    let mut cycle = Cycle::new();
    cycle.started(1);
    let open = Instant::ActivationWrite;
    tripped(&cycle, (cycle.base().cycle, 1), open);
    let lines = Mutex::new(Vec::new());
    let unread = at_the_open(&cycle, &lines, open, (&|| None, SYNCED));
    assert_eq!(unread, (1, String::new()), "a fill at the open, no reading");
}

/// A trip record hides no other failure. Each row's owner publishes the same valid trip record under the
/// fill's first act. A call that the hold ended, with its channel or at its limit, is the one failure of
/// an act that the hold explains: the fill prints its line and passes. An acknowledged act whose row the
/// ledger did not take, a reply that is no acknowledgment and an acknowledgment under another session
/// each fail the fill, whatever line stood.
#[test]
fn a_trip_record_explains_a_call_that_the_hold_ended_and_hides_no_other_failure_of_an_act() {
    let held = Instant::SegmentWrite;
    let line = "\nINSTANT segment-write\n";
    let rows = [
        ("the call ended with its channel", Ends::Channel, None),
        ("the call ended at its limit", Ends::Limit, None),
        (
            "an acknowledged act whose row the ledger did not take",
            Ends::Acked,
            Some("the ledger: "),
        ),
        (
            "a reply that is no acknowledgment",
            Ends::Error,
            Some("the owner answered Error"),
        ),
        (
            "an acknowledgment under another session",
            Ends::Foreign,
            Some("the owner answers under session"),
        ),
    ];
    for (row, ends, failed) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        let of = cycle.base().cycle;
        let hold = || drop(tripped(&cycle, (of, 1), held));
        let owner = (0, &hold as &dyn Fn(), ends, LONG);
        let lines = Mutex::new(Vec::new());
        // The ledger's first append fails at its sync where the row's owner acknowledges its act.
        FAILED_SYNCS.set(u32::from(ends == Ends::Acked));
        let fill = filled(&cycle, &lines, (1, held), owner, (NOW, SYNCED));
        FAILED_SYNCS.set(0);
        assert_eq!(fill.asked, requests(&cycle, 1), "{row}");
        match failed {
            None => assert_eq!(
                (fill.result, fill.printed.as_str(), fill.lined),
                (Ok(()), line, Some(true)),
                "{row}"
            ),
            Some(why) => {
                let told = fill.result.expect_err(row);
                assert!(told.contains(why), "{row}: {told}");
                assert!(["", line].contains(&fill.printed.as_str()), "{row}");
                assert_eq!(fill.rows, 0, "{row}: no row of the failed act");
            }
        }
    }
}

/// A full standard output does not hold the fill. The fill's line goes through the writer of the cell's
/// fill, whose write waits at most the exercise's limit. Over a full pipe whose reader stays open, the
/// fill at a state of the open fails inside that limit with the write's timeout, and no line reaches the
/// pipe; a reader that drains the pipe after four times the limit shows a write that was still waiting.
/// Over a pipe whose reader is gone the write fails at once. Each fill laid its pattern record, returned,
/// and left the lifecycle lock free.
#[test]
fn a_fill_whose_line_finds_standard_output_full_fails_inside_the_exercise_s_limit() {
    use std::io::Read;
    use std::os::fd::{AsFd, AsRawFd};
    const LIMIT_S: u64 = 2;
    let id = concat!(
        "storage::device::spdk::hardware_tests::gated::instant_tests::",
        "a_fill_whose_line_finds_standard_output_full_fails_inside_the_exercise_s_limit",
    );
    crate::exact_child::run(id, Duration::from_secs(120), || {
        for (row, drained, failure) in [
            ("a full pipe whose reader stays open", true, "TimedOut"),
            ("a pipe whose reader is gone", false, "BrokenPipe"),
        ] {
            let held = Instant::ActivationWrite;
            let mut cycle = Cycle::new();
            cycle.started(1);
            let limit = Reader::name("LIMIT_S");
            cycle.vars.insert(limit, LIMIT_S.to_string());
            tripped(&cycle, (cycle.base().cycle, 1), held);
            let (mut pipe, out) = std::io::pipe().unwrap();
            assert!(topped_up(&out) > 0, "{row}");
            let first = std::io::stdout().as_fd().try_clone_to_owned().unwrap();
            // The reader: it stays open and reads nothing while the fill is out, and drains the pipe
            // where the fill is still out behind four times its limit.
            let (returned, out_still) = std::sync::mpsc::channel::<()>();
            let reader = match drained {
                true => Some(std::thread::spawn(move || {
                    let wait = Duration::from_secs(4 * LIMIT_S);
                    let timeout = std::sync::mpsc::RecvTimeoutError::Timeout;
                    if out_still.recv_timeout(wait) == Err(timeout) {
                        let mut held = vec![0; 1 << 20];
                        let _ = pipe.read(&mut held);
                        let _ = out_still.recv();
                    }
                    let mut left = Vec::new();
                    let _ = pipe.read_to_end(&mut left);
                    left
                })),
                false => {
                    drop(pipe);
                    None
                }
            };
            // SAFETY: Both descriptors are open across the call, and `dup2` changes the descriptor
            // table alone. The child runs this one case, so no other thread writes descriptor 1.
            assert_eq!(unsafe { libc::dup2(out.as_raw_fd(), 1) }, 1, "{row}");
            drop(out);
            let exercise = Exercise::read(&cycle.var()).expect("the cycle's exercise");
            let fill = (exercise, own_euid());
            let mut units = shown(&cycle, 1, Some(true));
            let printed = || held_printed(fill, held, unconnected, (NOW, SYNCED), &mut units);
            let (exit, told) = heard(printed);
            // SAFETY: As above; descriptor 1 names the case's first standard output again.
            assert_eq!(unsafe { libc::dup2(first.as_raw_fd(), 1) }, 1, "{row}");
            drop(returned);
            let left = reader.map(|reader| reader.join().unwrap());
            let why = format!("standard output: {failure}");
            assert_eq!(exit, Some(1), "{row}: {told}");
            assert_eq!(told.matches(&why).count(), 1, "{row}: {told}");
            if let Some(left) = left {
                let lined = String::from_utf8_lossy(&left).contains("INSTANT");
                assert!(!lined, "{row}: no line reached the pipe");
            }
            assert!(cycle.state.join(PATTERN).exists(), "{row}");
            assert!(lifecycle(&cycle.state).is_ok(), "{row}: the lifecycle lock");
        }
    });
}

/// `worked` gives `cycle` a workload of one class, of `body` body bytes and 48 metadata bytes.
fn worked(cycle: &mut Cycle, body: u64) {
    let fixture = String::from_utf8(custody::WORKLOAD.to_vec()).unwrap();
    let large = format!("\"large_object_bytes\": {body}");
    let sized = fixture
        .replace("[4096, 200000]", &format!("[{body}]"))
        .replace("[64, 256]", "[48]")
        .replace("[1, 3]", "[1]")
        .replace("\"large_object_bytes\": 200000", &large);
    assert_eq!(sized.matches(&body.to_string()).count(), 2, "{sized}");
    let path = cycle.vars[&Reader::name("WORKLOAD")].clone();
    std::fs::write(path, &sized).unwrap();
    let digest = sha256_of(sized.as_bytes());
    cycle.vars.insert(Reader::name("WORKLOAD_SHA256"), digest);
}

/// `segment-*` names the write that was held. The hold of a segment state takes the tenure's first
/// payload write, whichever fill issues it, which is a later segment of a fill's record only where that
/// record is longer than one buffer of the shape, 16,384 bytes: a record that fits one buffer is one
/// write command, which holds the header as well. The record of a class of 48 metadata bytes and `body`
/// body bytes is 168 bytes longer than its body here: the 48, the header's 108 fixed bytes and three
/// table entries of 4 bytes, for a payload of two windows of 8,192 bytes. So a body of 16,216 bytes gives
/// a record of exactly one buffer. Under a segment state, and under a header state, which needs a fill of
/// more than one write command, the start's rule refuses a workload whose record is one byte short of the
/// buffer and one that fills it exactly, and takes one that is one byte longer. Under a suffix state,
/// under a state of the open, under the control arm and with no state it takes each of them.
///
/// Under a segment state every class of the workload gives a record longer than the buffer. The cases'
/// own workload holds one class that fits a buffer and one that does not: a header state is reached over
/// it, and a segment state is refused whichever class the pattern's first fill is of, a first fill of
/// the longer class among them.
///
/// The rule decides on what the start's owner gets, from bytes of the digest of the start's first read:
/// a workload that changed behind that read is refused and not read as it then stands. The gated start
/// holds its workload to the rule ahead of its launch.
#[test]
fn a_gated_start_refuses_a_state_of_a_fill_that_its_workload_cannot_reach() {
    const EDGE: u64 = 16_384 - 168;
    let refused = "one write command";
    let held = |cycle: &Cycle| {
        let exercise = Exercise::read(&cycle.var()).expect("the cycle's exercise");
        let digest = cycle.vars[&Reader::name("WORKLOAD_SHA256")].clone();
        reached(&cycle.var(), &exercise, &digest, &Given::default())
    };
    for (arm, state, bound) in [
        (Some("event"), Some("segment-write"), true),
        (None, Some("segment-landed"), true),
        (Some("event"), Some("header-write"), true),
        (Some("event"), Some("header-landed"), true),
        (Some("event"), Some("suffix-write"), false),
        (Some("event"), Some("activation-write"), false),
        (Some("control"), Some("segment-write"), false),
        (None, None, false),
    ] {
        for body in [EDGE - 1, EDGE, EDGE + 1] {
            let row = format!("{arm:?}, {state:?}, a body of {body} bytes");
            let mut cycle = Cycle::new();
            worded_as(&mut cycle, arm, state);
            worked(&mut cycle, body);
            // The tenure's slot pool holds the acts of four keys of this one class.
            cycle.vars.insert(Reader::name("KEYS"), "4".to_owned());
            let reached = held(&cycle);
            match !bound || body > EDGE {
                true => assert_eq!(reached, Ok(()), "{row}"),
                false => {
                    let why = reached.expect_err(&row);
                    assert!(why.contains(refused), "{row}: {why}");
                }
            }
        }
    }
    let mut cycle = Cycle::new();
    worded_as(&mut cycle, None, Some("header-landed"));
    assert_eq!(held(&cycle), Ok(()), "a longer class, under a header state");
    let mut firsts = std::collections::BTreeSet::new();
    for seed in 0..32_u64 {
        cycle.vars.insert(Reader::name("SEED"), seed.to_string());
        let exercise = Exercise::read(&cycle.var()).expect("the cycle's exercise");
        let (pattern, _) = exercise.loaded().unwrap();
        let fills = (pattern.acts().into_iter()).filter(|act| act.op == Op::Fill);
        let first = fills.map(|act| pattern.class(act.key)).next();
        let longer = first.map(|class| pattern.classes()[class].body == 200_000);
        firsts.insert(longer);
        for state in ["segment-write", "segment-landed"] {
            worded_as(&mut cycle, None, Some(state));
            let why = held(&cycle).expect_err("a class that fits one buffer");
            let told = why.contains(refused) && why.contains("every class of the workload");
            assert!(
                told,
                "seed {seed}, {state}, a longer first fill {longer:?}: {why}"
            );
        }
    }
    assert_eq!(
        firsts.into_iter().collect::<Vec<_>>(),
        [Some(false), Some(true)],
        "premise: a first fill of each class among the seeds"
    );
    let mut cycle = Cycle::new();
    worded_as(&mut cycle, None, Some("header-write"));
    worked(&mut cycle, EDGE + 1);
    cycle.vars.insert(Reader::name("KEYS"), "4".to_owned());
    assert_eq!(
        held(&cycle),
        Ok(()),
        "premise: a class of more than one buffer"
    );
    let first = cycle.vars[&Reader::name("WORKLOAD_SHA256")].clone();
    worked(&mut cycle, EDGE + 2);
    cycle.vars.insert(Reader::name("WORKLOAD_SHA256"), first);
    let changed = held(&cycle).expect_err("a workload of another digest than the first read's");
    assert!(
        changed.contains("the workload changed behind its first read"),
        "{changed}"
    );
    let source = include_str!("commands.rs");
    let start = &source[source.find("\npub(crate) fn start_kinded<").unwrap()..];
    let start = &start[..start.find("\n}\n").unwrap()];
    let rule = start.find("reached(var, exercise, workload_sha256, &crash)");
    let launch = start.find("launch(exercise, held, manifest, units, binder, workload_sha256)");
    assert!(rule.is_some() && rule < launch, "{start}");
    let rule = &source[source.find("\npub(super) fn reached(").unwrap()..];
    let rule = &rule[..rule.find("\n}\n").unwrap()];
    for read in ["admitted_workload(", "snapshot(", ".shaped("] {
        assert!(
            !rule.contains(read),
            "the rule reads no workload of its own: {read}"
        );
    }
    // `formed` states again the steps of `carried` up to the tenure's shape, which `carried` hands to no
    // caller: the two texts are equal but for their spacing and the cut's counts, which the rule does
    // not read.
    let steps = |opens: &str, ends: &str| {
        let body = &source[source.find(opens).unwrap()..];
        let body = &body[body.find("    exercise.supported_under(").unwrap()..];
        let body = &body[..body.find(ends).unwrap()];
        body.chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
    };
    let carried = steps(
        "\npub(crate) fn carried(",
        "    let width = Workload::parse(",
    );
    let formed = steps("\nfn formed(", "    Ok((acts, shape))");
    for step in [
        "admitted_workload(exercise)?",
        "exercise.shaped(&workload,cpus)?",
    ] {
        assert_eq!(
            carried.matches(step).count(),
            1,
            "premise: {step}: {carried}"
        );
    }
    let formed = formed.replace("let(shape,_)=", "let(shape,cut)=");
    assert_eq!(
        formed, carried,
        "the steps `formed` states again and `carried`'s"
    );
}

/// `INSTANT` is said of a live unit alone, as `HELD` is. The same hold stands in each row, with its three
/// records. Where a listing of the cycle's units names the unit of the fill's start behind those records,
/// each fill prints its line. An owner that published its trip record and ended is in no listing: nobody
/// holds the state, and the fill at the open and the fill of a state of a fill each print no line and
/// fail. A row that names no unit is no proof of that unit, and gives no line either.
#[test]
fn a_fill_prints_its_line_only_where_a_listing_names_its_start_s_own_unit_behind_its_records() {
    let (open, held) = (Instant::RootSlotWrite, Instant::HeaderWrite);
    let unlisted = "is in no listing behind its cell-trip";
    let rows = [
        ("the listing names the unit", Some(true), None),
        (
            "the unit ended behind its trip record",
            None,
            Some(unlisted),
        ),
        ("a row that names no unit", Some(false), Some(unlisted)),
    ];
    for (row, listed, refused) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        tripped(&cycle, (cycle.base().cycle, 1), open);
        let lines = Mutex::new(Vec::new());
        let ended = at_the_open_under(&cycle, &lines, open, (NOW, SYNCED), listed);
        let lined = match refused {
            None => (0, "\nINSTANT root-slot-write\n".to_owned()),
            Some(_) => (1, String::new()),
        };
        assert_eq!(ended, lined, "{row}: the fill at the open");
        let mut cycle = Cycle::new();
        cycle.started(1);
        let of = cycle.base().cycle;
        let hold = || drop(tripped(&cycle, (of, 1), held));
        let patience = refused.map_or(LONG, |_| BRIEF);
        let owner = (1, &hold as &dyn Fn(), Ends::Channel, patience);
        let lines = Mutex::new(Vec::new());
        let seams = (NOW, SYNCED);
        let over = sent(&cycle, listed);
        let fill = filled_under(&cycle, &lines, (1, held), owner, seams, over);
        match refused {
            None => assert_eq!(
                (fill.result, fill.printed.as_str()),
                (Ok(()), "\nINSTANT header-write\n"),
                "{row}: the fill"
            ),
            Some(why) => {
                let told = fill.result.expect_err(row);
                assert!(told.contains(why), "{row}: {told}");
                assert_eq!(fill.printed, "", "{row}: {told}");
            }
        }
    }
}

/// ONE-EXERCISE at the start. A start whose word names a state of the write path arms the exercise of a
/// held write and takes no other: beside a form of a takeover it ends with 2 ahead of its units and of its
/// launch, with one line that names the takeover's variable, the form, the state and the instant's
/// variable; beside a point it ends with 2 ahead of its launch, by what the words arm. The twins are told
/// no such line: a form with no state, and a state with no form. The wrong form this turns away is a start
/// that launches an owner under both, whose cycle neither check judges.
#[test]
fn a_start_at_a_state_of_the_write_path_takes_no_form_of_a_takeover_and_no_point() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::a_start_at_a_state_of_the_write_path_takes_no_form_of_a_takeover_and_no_point",
        std::time::Duration::from_secs(120),
        || {
            let host = Host::system();
            let started = |state: Option<&str>, point: Option<&str>, form: Option<&str>| {
                let mut cycle = Cycle::new();
                cycle.manifested();
                worded_as(&mut cycle, Some("event"), state);
                for (name, word) in [
                    ("KESTRIKE_CELL_POINT", point),
                    ("KESTRIKE_CELL_TAKEOVER", form),
                ] {
                    if let Some(word) = word {
                        cycle.vars.insert(name.to_owned(), word.to_owned());
                    }
                }
                let (made, launched) = (Cell::new(0), Cell::new(0));
                let var = cycle.var();
                let start = || {
                    start_under(
                        &var,
                        (own_euid(), (0, &host)),
                        |_| {
                            made.set(made.get() + 1);
                            lingering()
                        },
                        |_, _, _, _, _, _| {
                            launched.set(launched.get() + 1);
                            7
                        },
                    )
                };
                let (exit, told) = heard(start);
                (exit, (made.get(), launched.get()), told)
            };
            let one = "a start takes no form of a takeover";
            let namespaced = host.in_initial_pid_namespace().ok() == Some(true);
            let states = Instant::ALL.into_iter();
            for state in states.filter(|state| *state != Instant::RootSlotLanded) {
                let name = state.name();
                for form in ["self", "foreign", "refused"] {
                    let row = format!("{name} beside the form {form}");
                    let (exit, counts, told) = started(Some(name), None, Some(form));
                    assert_eq!((exit, counts), (Some(2), (0, 0)), "{row}: {told}");
                    let line = format!(
                        "KESTRIKE_CELL_TAKEOVER: {one} ({form}) beside the state {name} of \
                         KESTRIKE_CELL_INSTANT: "
                    );
                    assert!(told.contains(&line), "{row}: {told}");
                }
                let row = format!("{name} beside a point");
                let (exit, (_, launched), told) = started(Some(name), Some("segment-write"), None);
                assert_eq!((exit, launched), (Some(2), 0), "{row}: {told}");
                // What the words arm is read behind the cell's admission of the command's host.
                if namespaced {
                    let beside = "KESTRIKE_CELL_POINT: it admits no word beside a state of";
                    assert!(told.contains(beside), "{row}: {told}");
                }
            }
            for (state, form) in [(None, Some("self")), (Some("segment-write"), None)] {
                let (_, _, told) = started(state, None, form);
                assert!(!told.contains(one), "{state:?}, {form:?}: {told}");
            }
        },
    );
}

/// ONE-EXERCISE at the fill. A fill at a state takes the cycle of a state of the write path and no other.
/// Over a cycle whose last start was given a form of a takeover, and over one whose last start a crash's
/// point armed, which its armed record states, each fill ends with 2 ahead of any record and of any act:
/// the fill at the open lays no pattern record, and the fill of a state of a fill reaches no connection
/// and makes no ledger. The hold's own records stand whole in each row, so the wrong form this turns away
/// is a fill that prints its line behind them over a cycle that the gated check refuses.
#[test]
fn a_fill_at_a_state_exits_2_over_a_cycle_of_a_takeover_or_of_a_point_ahead_of_any_record_or_act() {
    let (open, held) = (Instant::ActivationWrite, Instant::SegmentWrite);
    let formed = |cycle: &Cycle| {
        let form = super::takeover::Form::read(&|_| Some("self".into())).unwrap();
        super::takeover::lodged(&cycle.base(), 1, form).unwrap();
    };
    let pointed = |cycle: &Cycle| {
        let (base, dir) = (cycle.base(), cycle.state.as_path());
        let point = instants::pointed(&|_| Some("segment-write".into())).unwrap();
        let given = Given {
            instant: point.map(instants::Instant::Point),
            ..Given::default()
        };
        instants::Armed::lodged(dir, &base, 1, &given).unwrap();
    };
    type Lay<'l> = &'l dyn Fn(&Cycle);
    let rows: [(&str, Lay<'_>, &str); 2] = [
        ("a form of a takeover", &formed, "cell-takeover.1"),
        ("a start that a point armed", &pointed, "cell-armed.1"),
    ];
    for (row, lay, record) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        tripped(&cycle, (cycle.base().cycle, 1), open);
        lay(&cycle);
        assert!(
            cycle.state.join(record).exists(),
            "{row}: premise: {record}"
        );
        let lines = Mutex::new(Vec::new());
        let ended = at_the_open(&cycle, &lines, open, (NOW, SYNCED));
        assert_eq!(ended, (2, String::new()), "{row}: the fill at the open");
        assert!(
            !cycle.state.join(PATTERN).exists(),
            "{row}: no pattern record"
        );
        let mut cycle = Cycle::new();
        cycle.started(1);
        opened_as(&cycle, 1);
        tripped(&cycle, (cycle.base().cycle, 1), held);
        lay(&cycle);
        let reached = Cell::new(false);
        let connect =
            |_: &Exercise, _: &Pattern, _: &Opening| -> Result<Parking<'static>, String> {
                reached.set(true);
                Err("the case ends the fill at its connection".to_owned())
            };
        let (exercise, ..) = exercised(&cycle);
        let (lines, mut units) = (Mutex::new(Vec::new()), shown(&cycle, 1, Some(true)));
        let out = (&mut Lines(&lines), NOW);
        let fill = (exercise, own_euid());
        let exit = held_filled(fill, held, connect, out, (SYNCED, &mut units));
        let left = (exit, reached.get(), cycle.state.join(LEDGER).exists());
        assert_eq!(
            left,
            (2, false, false),
            "{row}: the fill of a state of a fill"
        );
        assert_eq!(lines.lock().unwrap().as_slice(), b"", "{row}: no line");
    }
}

/// The launch that the cases' open record states, and that a fill's read of a live owner then asks by.
const LAUNCHED: &str = "0123456789abcdef0123456789abcdef";

/// A line of a hold is said of a live owner: a unit that the listing shows under the start's own name as
/// one that runs, and that the cell's read of its environment holds for this start. The same hold stands
/// in each row, with its records whole. A held start and a fill of a state of a fill ask the cell's
/// `shows` with the state directory their words name, the start's ordinal and the start's launch, which
/// the fill takes from the open record with the device and inode of the directory it holds. A fill at a
/// state of the open finds no record of the held start's launch and asks the cell's `launched_over` with
/// that device and inode. A queued job, a row with no state and a unit of this name over another state
/// directory give no line. The wrong form this turns away is a line behind any row that bears the unit's
/// name.
#[test]
fn a_line_of_a_hold_is_said_of_a_unit_that_runs_and_that_the_cell_s_read_holds_for_its_start() {
    let (open, held) = (Instant::RootSlotWrite, Instant::HeaderWrite);
    type Shown = (Option<&'static str>, (bool, bool));
    let rows: [(&str, Shown, bool); 4] = [
        (
            "a unit that runs, of this start",
            (Some("active"), (true, true)),
            true,
        ),
        (
            "a queued job",
            (Some("start waiting job"), (true, true)),
            false,
        ),
        ("a row with no state", (None, (true, true)), false),
        (
            "a unit over another state directory",
            (Some("active"), (false, false)),
            false,
        ),
    ];
    for (row, (state, own), lined) in rows {
        let set = |units: &mut Listed| {
            units.state = state.map(str::to_owned);
            units.own = own;
        };
        // The held start.
        let mut cycle = Cycle::new();
        cycle.started(1);
        tripped(&cycle, (cycle.base().cycle, 1), open);
        let mut units = listed(&cycle, Some(true));
        set(&mut units);
        let (unopened, line, released, _) = held_start(&cycle, open, &mut units, SYNCED);
        let ended = (unopened.is_ok(), line.as_str(), released);
        // A start hands no device back while a unit that is not shown as its own may run.
        let expected = match (lined, own.0) {
            (true, _) => (true, "\nHELD root-slot-write\n", 0),
            (false, true) => (false, "", 1),
            (false, false) => (false, "", 0),
        };
        assert_eq!(ended, expected, "{row}: the held start");
        let (base, dir) = (cycle.base(), cycle.state.clone());
        if state == Some("active") {
            let asked = (units.unit.clone(), dir.clone(), 1, base.launch.clone());
            assert!(units.shown.contains(&asked), "{row}: {:?}", units.shown);
        }
        // The fill at the open.
        let mut cycle = Cycle::new();
        cycle.started(1);
        tripped(&cycle, (cycle.base().cycle, 1), open);
        let lines = Mutex::new(Vec::new());
        let mut units = shown(&cycle, 1, Some(true));
        set(&mut units);
        let ended = at_the_open_with(&cycle, &lines, open, (NOW, SYNCED), &mut units);
        let expected = match lined {
            true => (0, "\nINSTANT root-slot-write\n".to_owned()),
            false => (1, String::new()),
        };
        assert_eq!(ended, expected, "{row}: the fill at the open");
        let entry = std::fs::metadata(&cycle.state).unwrap();
        let over = match state == Some("active") {
            true => vec![(units.unit.clone(), (entry.dev(), entry.ino()))],
            false => Vec::new(),
        };
        assert_eq!((&units.over, units.shown.len()), (&over, 0), "{row}");
        // The fill of a state of a fill.
        let mut cycle = Cycle::new();
        cycle.started(1);
        let of = cycle.base().cycle;
        let hold = || drop(tripped(&cycle, (of, 1), held));
        let patience = if lined { LONG } else { BRIEF };
        let owner = (1, &hold as &dyn Fn(), Ends::Channel, patience);
        let lines = Mutex::new(Vec::new());
        let over = Sent {
            units: &set,
            ..sent(&cycle, Some(true))
        };
        let fill = filled_under(&cycle, &lines, (1, held), owner, (NOW, SYNCED), over);
        let printed = if lined {
            "\nINSTANT header-write\n"
        } else {
            ""
        };
        assert_eq!(
            (fill.result.is_ok(), fill.printed.as_str()),
            (lined, printed),
            "{row}: the fill"
        );
        let entry = std::fs::metadata(&cycle.state).unwrap();
        let launch = Launch {
            id: LAUNCHED.to_owned(),
            state: (entry.dev(), entry.ino()),
        };
        let asked = (
            fill.units.unit.clone(),
            cycle.state.clone(),
            1,
            Some(launch),
        );
        if state == Some("active") {
            assert!(
                fill.units.shown.contains(&asked),
                "{row}: {:?}",
                fill.units.shown
            );
        }
        assert_eq!(
            fill.units.over,
            [],
            "{row}: the open record states the launch"
        );
    }
}

/// A held start's wait leaves out of the cell's listing its own unit's row alone. Beside that row, which
/// shows the unit live behind the hold's records, a row that names no unit stays in the listing: it is no
/// proof of the start's own unit, the cell's wait goes on, and the start ends at its limit with no line.
/// The wrong form this turns away is a wait that drops each row that may be the unit's.
#[test]
fn a_held_start_s_wait_leaves_out_its_own_unit_s_row_and_no_row_that_names_no_unit() {
    let held = Instant::ActivationWrite;
    let mut cycle = Cycle::new();
    cycle.started(1);
    tripped(&cycle, (cycle.base().cycle, 1), held);
    let mut units = listed(&cycle, Some(true));
    units.beside = true;
    let (unopened, line, released, _) = held_start(&cycle, held, &mut units, SYNCED);
    let reasons = unopened.expect_err("a row that names no unit beside the start's own");
    let limit = "the open record did not stand inside the limit";
    assert!(
        reasons.iter().any(|told| told.contains(limit)),
        "{reasons:?}"
    );
    assert_eq!((line.as_str(), released), ("", 1), "{reasons:?}");
}

/// The pattern record a fill's line stands beside is this cycle's, byte for byte: the text that the fill's
/// own exercise and workload make, which the cell's check demands of an open it accepts. Over a hold whose
/// records stand whole, a pattern record of another workload, seed or key count at the cycle's name gives
/// no line, and neither does none. The wrong form this turns away is a look that asks only whether some
/// pattern record stands.
#[test]
fn a_fill_s_line_stands_beside_the_pattern_record_of_its_own_exercise_alone() {
    let held = Instant::HeaderWrite;
    let (own, _) = patterned(&exercised(&Cycle::new()).0, custody::WORKLOAD).unwrap();
    let rows = [
        ("the fill's own text", Some(own.clone()), None),
        (
            "another workload's",
            Some(own.replace(&sha256_of(custody::WORKLOAD), &sha256_of(b"other"))),
            Some("names another workload, seed or key count"),
        ),
        (
            "another seed's",
            Some(own.replace("\"seed\":7", "\"seed\":8")),
            Some("names another workload, seed or key count"),
        ),
        (
            "none",
            None,
            Some("no cell-pattern stands beside cell-trip"),
        ),
    ];
    for (row, standing, refused) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        let of = cycle.base().cycle;
        let hold = || {
            match &standing {
                Some(text) => state::publish(&cycle.state, PATTERN, text.as_bytes()).unwrap(),
                None => std::fs::remove_file(cycle.state.join(PATTERN)).unwrap(),
            }
            tripped(&cycle, (of, 1), held);
        };
        let patience = refused.map_or(LONG, |_| BRIEF);
        let owner = (1, &hold as &dyn Fn(), Ends::Channel, patience);
        let lines = Mutex::new(Vec::new());
        let fill = filled(&cycle, &lines, (1, held), owner, (NOW, SYNCED));
        match refused {
            None => assert_eq!(
                (fill.result, fill.printed.as_str()),
                (Ok(()), "\nINSTANT header-write\n"),
                "{row}"
            ),
            Some(why) => {
                let told = fill.result.expect_err(row);
                assert!(told.contains(why), "{row}: {told}");
                assert_eq!(fill.printed, "", "{row}: {told}");
            }
        }
    }
}

/// A fill at a state of the open holds its seed and its key count to the held start's, as that start's
/// own record states them: the gated record its owner writes ahead of its first device command. Over a
/// hold whose records stand whole, a gated record of another seed or of another key count, and no gated
/// record, each end the fill with 2, with no line and no pattern record laid; the fill's own pair prints
/// the line. The wrong form this turns away is a fill that lays the pattern record of another pattern
/// than the one the held owner sized its layout by.
#[test]
fn a_fill_at_a_state_of_the_open_holds_its_seed_and_its_keys_to_the_held_start_s() {
    let held = Instant::ActivationWrite;
    let rows = [
        ("the fill's own seed and keys", Some(SIZED), 0),
        ("another seed", Some((SIZED.0 + 1, SIZED.1)), 2),
        ("another key count", Some((SIZED.0, SIZED.1 * 2)), 2),
        ("no gated record", None, 2),
    ];
    for (row, stated, exit) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        tripped(&cycle, (cycle.base().cycle, 1), held);
        let gated = cycle.state.join(record_name("gated", 1));
        match stated {
            Some(pattern) => sized_as(&cycle, 1, pattern),
            None => std::fs::remove_file(&gated).unwrap(),
        }
        let lines = Mutex::new(Vec::new());
        let ended = at_the_open(&cycle, &lines, held, (NOW, SYNCED));
        let line = match exit {
            0 => "\nINSTANT activation-write\n".to_owned(),
            _ => String::new(),
        };
        assert_eq!(ended, (exit, line), "{row}");
        let laid = cycle.state.join(PATTERN).exists();
        assert_eq!(laid, exit == 0, "{row}: the pattern record");
    }
}

/// `landed_as` lays the records of a landed hold of the start 1 of `cycle` at `instant`, as its owner
/// leaves them: the tenure record, the gated record, the writes record with the line of the write whose
/// completion the hold withheld, of the bytes `wrote`, and the hold's line behind it, and, last, the trip
/// record, whose new image is of the bytes `held`.
fn landed_as(cycle: &Cycle, instant: Instant, (wrote, held): (&[u8], &[u8])) -> Trip {
    entered_as(cycle, 1);
    sized_as(cycle, 1, SIZED);
    let trip = Trip {
        kept: false,
        new: vec![sha256_of(held)],
        prefixes: Trip::prefixes(held),
        ..trip_of(cycle, (cycle.base().cycle, 1), instant)
    };
    let dir = cycle.state.as_path();
    let write = super::reading_tests::write(0, trip.start, wrote);
    let begun = format!(
        "{}{}\n{write}\n",
        trip.of.line(),
        super::reading_tests::attach()
    );
    std::fs::write(dir.join(WRITES), begun).unwrap();
    super::reading_tests::held_beside(dir, false, (trip.start, trip.len));
    published(cycle, trip)
}

/// The last look asks the records what the cycle's next start and its check will ask of them, by their
/// own functions. Each row lays a hold whose trip record is the start's own and stands confirmed, and
/// spoils one record that the old look did not read: a writes record of its header alone, one whose last
/// line states another hold than the trip record, a landed hold whose write's line states other bytes than
/// the trip record, an owner's record above the last start, and a start record that does not read as a
/// start's. The line's rule refuses each with the reason of the function that the check or the next start
/// runs, and the fill prints no line. Whole records, kept and landed, give the line. The wrong form this
/// turns away is a look that holds the trip record to the header of the writes record alone.
#[test]
fn a_line_stands_only_over_records_that_the_next_start_and_the_check_admit() {
    let (open, landed) = (Instant::ActivationWrite, Instant::SegmentLanded);
    let piece = |fill: u8| vec![fill; PIECE];
    type Lay<'l> = &'l dyn Fn(&Cycle);
    let whole: Lay<'_> = &|cycle| drop(tripped(cycle, (cycle.base().cycle, 1), open));
    let header_alone: Lay<'_> = &|cycle| {
        entered_as(cycle, 1);
        sized_as(cycle, 1, SIZED);
        let trip = trip_of(cycle, (cycle.base().cycle, 1), open);
        std::fs::write(cycle.state.join(WRITES), trip.of.line()).unwrap();
        published(cycle, trip);
    };
    let another_hold: Lay<'_> = &|cycle| {
        entered_as(cycle, 1);
        sized_as(cycle, 1, SIZED);
        let trip = trip_of(cycle, (cycle.base().cycle, 1), open);
        let other = Trip {
            start: trip.start + PIECE as u64,
            ..trip.clone()
        };
        written_as(cycle, &other);
        published(cycle, trip);
    };
    let orphan: Lay<'_> = &|cycle| {
        let record = tenure_record(&cycle.base(), 2);
        let name = record_name("tenure", 2);
        state::publish(&cycle.state, &name, record.as_bytes()).unwrap();
        tripped(cycle, (cycle.base().cycle, 1), open);
    };
    let unstarted: Lay<'_> = &|cycle| {
        let name = record_name("start", 1);
        let start = state::read(&cycle.state, &name).unwrap().unwrap();
        let spoiled = start.replace("\"boottime_us\":null", "\"boottime_us\":\"soon\"");
        assert_ne!(start, spoiled, "premise: the start record's boot clock");
        state::publish(&cycle.state, &name, spoiled.as_bytes()).unwrap();
        tripped(cycle, (cycle.base().cycle, 1), open);
    };
    let landed_whole: Lay<'_> = &|cycle| drop(landed_as(cycle, landed, (&piece(7), &piece(7))));
    let landed_other: Lay<'_> = &|cycle| drop(landed_as(cycle, landed, (&piece(7), &piece(9))));
    let rows: [(&str, Instant, Lay<'_>, Option<&str>); 7] = [
        ("a kept hold's records, whole", open, whole, None),
        (
            "a writes record of its header alone",
            open,
            header_alone,
            Some("cell-trip states another hold than the last line of cell-writes"),
        ),
        (
            "a writes record whose last line states another hold",
            open,
            another_hold,
            Some("cell-trip states another hold than the last line of cell-writes"),
        ),
        (
            "an owner's record above the last start",
            open,
            orphan,
            Some("cell-tenure.2 stands above the last start 1"),
        ),
        (
            "a start record that does not read as a start's",
            open,
            unstarted,
            Some("the start record's clocks"),
        ),
        ("a landed hold's records, whole", landed, landed_whole, None),
        (
            "a landed hold whose write's line states other bytes",
            landed,
            landed_other,
            Some("cell-trip states other bytes of the held write"),
        ),
    ];
    for (row, state, lay, refused) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        lay(&cycle);
        let (base, dir) = (cycle.base(), cycle.state.as_path());
        assert!(matches!(Trip::standing(dir), Ok(Some(_))), "{row}: premise");
        let credited = super::point::credited(dir, (&base, 1), state);
        match refused {
            None => assert_eq!(credited, Ok(true), "{row}"),
            Some(why) => {
                let told = credited.expect_err(row);
                assert!(told.contains(why), "{row}: {told}");
            }
        }
        let mut cycle = Cycle::new();
        cycle.started(1);
        let lines = Mutex::new(Vec::new());
        let printed = match state.opens() {
            true => {
                lay(&cycle);
                at_the_open(&cycle, &lines, state, (NOW, SYNCED)).1
            }
            false => {
                let hold = || lay(&cycle);
                let patience = refused.map_or(LONG, |_| BRIEF);
                let owner = (1, &hold as &dyn Fn(), Ends::Channel, patience);
                filled(&cycle, &lines, (1, state), owner, (NOW, SYNCED)).printed
            }
        };
        let line = match refused {
            None => format!("\nINSTANT {}\n", state.name()),
            Some(_) => String::new(),
        };
        assert_eq!(printed, line, "{row}: the fill");
    }
}

/// The last look reads the ledger again, read-only and with no lock of its own, as the ledger of this
/// cycle whose rows are the acts that this fill wrote so far. The positive row takes its pattern record,
/// its acts and its ledger from the one exercise of the cycle. A ledger under another header, which the
/// fixture of the fill's first cases mixed with the cycle's pattern record, gives no line. Behind the
/// fill's own rows, bytes of a row cut short, which an append in flight leaves, are no error and give the
/// line; a whole row of another writer gives none. The wrong form this turns away is a look that reads no
/// ledger, so that a line stands over rows the cycle's check will not take.
#[test]
fn a_fill_s_line_stands_beside_the_ledger_of_its_own_cycle_and_of_the_acts_it_wrote() {
    use std::io::Write as _;
    let held = Instant::SegmentWrite;
    let line = "\nINSTANT segment-write\n";
    let mut cycle = Cycle::new();
    cycle.started(1);
    let of = cycle.base().cycle;
    let hold = || drop(tripped(&cycle, (of, 1), held));
    let foreign = Sent {
        ledger: super::commands_tests::header(),
        acts: super::commands_tests::acts(),
        ..sent(&cycle, Some(true))
    };
    assert_ne!(foreign.ledger, exercised(&cycle).0.header(), "premise");
    let owner = (2, &hold as &dyn Fn(), Ends::Channel, BRIEF);
    let lines = Mutex::new(Vec::new());
    let fill = filled_under(&cycle, &lines, (1, held), owner, (NOW, SYNCED), foreign);
    let told = fill.result.expect_err("a foreign ledger");
    assert!(told.contains("the ledger"), "a foreign ledger: {told}");
    assert_eq!(
        (fill.printed.as_str(), fill.rows),
        ("", 2),
        "a foreign ledger"
    );
    let foreign_row = format!(
        "{}\n",
        serde_json::json!({"seq": 2, "op": "fill", "key": 0, "version": 9, "session": SESSION})
    );
    let rows: [(&str, &str, bool); 3] = [
        ("the fill's own rows", "", true),
        (
            "a row cut short behind them",
            "{\"seq\":2,\"op\":\"fi",
            true,
        ),
        ("a whole row of another writer", &foreign_row, false),
    ];
    for (row, appended, lined) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        let of = cycle.base().cycle;
        let hold = || {
            let ledger = cycle.state.join(LEDGER);
            let mut ledger = std::fs::OpenOptions::new()
                .append(true)
                .open(ledger)
                .unwrap();
            ledger.write_all(appended.as_bytes()).unwrap();
            tripped(&cycle, (of, 1), held);
        };
        let patience = if lined { LONG } else { BRIEF };
        let owner = (2, &hold as &dyn Fn(), Ends::Channel, patience);
        let lines = Mutex::new(Vec::new());
        let fill = filled(&cycle, &lines, (1, held), owner, (NOW, SYNCED));
        match lined {
            true => assert_eq!(
                (fill.result, fill.printed.as_str()),
                (Ok(()), line),
                "{row}"
            ),
            false => {
                let told = fill.result.expect_err(row);
                assert!(
                    told.contains("row 2 of the ledger is not the act"),
                    "{row}: {told}"
                );
                assert_eq!(fill.printed, "", "{row}: {told}");
            }
        }
    }
}

/// A writer of a fill's line that a case holds at a gate: a write raises `entered` and waits for `open`,
/// and then takes the bytes or, where `fails`, ends with an error.
struct Gated<'g> {
    lines: &'g Mutex<Vec<u8>>,
    entered: &'g AtomicBool,
    open: &'g AtomicBool,
    fails: bool,
}

impl std::io::Write for Gated<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.entered.store(true, Ordering::Release);
        while !self.open.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1));
        }
        if self.fails {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        }
        self.lines.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A failed act and the line exclude each other. The owner's hold stands under the fill's second act, and
/// the owner answers that act with an error, a failure that the hold does not explain.
///
/// Where the line's write is in flight when the act fails, the case holds the writer at a gate: the fill
/// does not end while the gate is shut, the line is then whole, and the fill fails with the act's reason.
/// Where that write itself fails, the fill tells both reasons, the act's and the write's. Where the act's
/// failure is told first, with the watcher held in its sync, no line follows it. The wrong form this turns
/// away is a fill that tells the look's failure alone and drops the reason of the act that failed.
#[test]
fn a_failed_act_and_the_line_exclude_each_other_and_both_failures_are_told() {
    let held = Instant::SegmentWrite;
    let waited = |flag: &AtomicBool| {
        let begun = std::time::Instant::now();
        while !flag.load(Ordering::Acquire) && begun.elapsed() < LONG {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    for fails in [false, true] {
        let row = format!("a line in flight, a write that fails: {fails}");
        let mut cycle = Cycle::new();
        cycle.started(1);
        let of = cycle.base().cycle;
        let lines = Mutex::new(Vec::new());
        let (entered, open, ended) = (
            AtomicBool::new(false),
            AtomicBool::new(false),
            AtomicBool::new(false),
        );
        // The owner answers its error once the line's write is in flight.
        let hold = || {
            tripped(&cycle, (of, 1), held);
            waited(&entered);
        };
        let owner = (1, &hold as &dyn Fn(), Ends::Error, BRIEF);
        let mut out = Gated {
            lines: &lines,
            entered: &entered,
            open: &open,
            fails,
        };
        let (fill, early) = std::thread::scope(|scope| {
            let opener = scope.spawn(|| {
                waited(&entered);
                std::thread::sleep(Duration::from_millis(300));
                let early = ended.load(Ordering::Acquire);
                open.store(true, Ordering::Release);
                early
            });
            let over = sent(&cycle, Some(true));
            let through = (&lines, &mut out);
            let fill = filled_through(&cycle, through, (1, held), owner, (NOW, SYNCED), over);
            ended.store(true, Ordering::Release);
            (fill, opener.join().unwrap())
        });
        assert!(entered.load(Ordering::Acquire), "{row}: premise");
        assert!(!early, "{row}: the fill ended while its line was in flight");
        let told = fill.result.expect_err(&row);
        assert!(told.contains("the owner answered Error"), "{row}: {told}");
        match fails {
            false => assert_eq!(fill.printed, "\nINSTANT segment-write\n", "{row}: {told}"),
            true => {
                assert!(
                    told.contains("standard output: BrokenPipe"),
                    "{row}: {told}"
                );
                assert_eq!(fill.printed, "", "{row}: {told}");
            }
        }
    }
    let mut cycle = Cycle::new();
    cycle.started(1);
    let of = cycle.base().cycle;
    let (syncing, answered) = (AtomicBool::new(false), AtomicBool::new(false));
    // The owner answers its error while the watcher stands in its sync, ahead of the word.
    let hold = || {
        tripped(&cycle, (of, 1), held);
        waited(&syncing);
        answered.store(true, Ordering::Release);
    };
    let sync = |dir: &std::path::Path| {
        syncing.store(true, Ordering::Release);
        waited(&answered);
        std::thread::sleep(Duration::from_millis(300));
        state::sync_directory(dir)
    };
    let owner = (1, &hold as &dyn Fn(), Ends::Error, BRIEF);
    let lines = Mutex::new(Vec::new());
    let fill = filled(&cycle, &lines, (1, held), owner, (NOW, &sync));
    let told = fill.result.expect_err("a failure told ahead of the line");
    assert!(told.contains("the owner answered Error"), "{told}");
    assert!(
        told.ends_with("no line was written behind that failure"),
        "{told}"
    );
    assert_eq!(
        fill.printed, "",
        "a failure told first leaves no line: {told}"
    );
}

/// The fill at a state of the open takes the end of its wait at its entry, ahead of the workload and the
/// ledger: under a clock that gives no reading it fails with 1 also where its workload's pattern would be
/// refused with 2. The wrong form this turns away is a window taken behind the cell's steps, so that the
/// time those steps take stands outside the one limit.
#[test]
fn a_fill_at_a_state_of_the_open_takes_the_end_of_its_wait_at_its_entry() {
    let held = Instant::RootSlotWrite;
    let mut cycle = Cycle::new();
    cycle.started(1);
    tripped(&cycle, (cycle.base().cycle, 1), held);
    cycle.vars.insert(Reader::name("KEYS"), "0".to_owned());
    let lines = Mutex::new(Vec::new());
    let refused = at_the_open(&cycle, &lines, held, (NOW, SYNCED));
    assert_eq!(
        refused,
        (2, String::new()),
        "premise: a key count the pattern refuses"
    );
    let unread = at_the_open(&cycle, &lines, held, (&|| None, SYNCED));
    assert_eq!(unread, (1, String::new()), "no reading at the fill's entry");
}

/// An act that the hold ended leaves the watcher one look more. The owner's hold stands under the fill's
/// second act, and that act's call ends, with its channel or at its limit, while the watcher stands in
/// its sync, ahead of the fill's word. The watcher then looks once more with the word still open, inside
/// the one end of the fill's wait, one limit behind the end of its acts: it prints the line, and the fill
/// passes. A look that reads its clock at or behind that end prints no line, and the fill then fails and
/// says that no confirmed record was seen, with no word that the state was not reached. The wrong form
/// this turns away is a fill that closes its word at the end of the call that the hold ended, so that a
/// hold which the watcher was reading then gives no line.
#[test]
fn an_act_that_the_hold_ended_leaves_the_watcher_one_look_more_inside_the_wait_s_end() {
    let held = Instant::SegmentWrite;
    let waited = |flag: &AtomicBool| {
        let begun = std::time::Instant::now();
        while !flag.load(Ordering::Acquire) && begun.elapsed() < LONG {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let rows = [
        ("the call ended at its limit", Ends::Limit, 300, true),
        ("the call ended with its channel", Ends::Channel, 300, true),
        ("a look behind the wait's end", Ends::Limit, 1_300, false),
    ];
    for (row, ends, slow_ms, lined) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        let of = cycle.base().cycle;
        let (syncing, ended) = (AtomicBool::new(false), AtomicBool::new(false));
        // The hold stands, and the call ends once the watcher stands in its sync.
        let hold = || {
            tripped(&cycle, (of, 1), held);
            waited(&syncing);
            ended.store(true, Ordering::Release);
        };
        let sync = |dir: &std::path::Path| {
            syncing.store(true, Ordering::Release);
            waited(&ended);
            std::thread::sleep(Duration::from_millis(slow_ms));
            state::sync_directory(dir)
        };
        let owner = (1, &hold as &dyn Fn(), ends, Duration::ZERO);
        let lines = Mutex::new(Vec::new());
        let fill = filled(&cycle, &lines, (1, held), owner, (NOW, &sync));
        match lined {
            true => assert_eq!(
                (fill.result, fill.printed.as_str()),
                (Ok(()), "\nINSTANT segment-write\n"),
                "{row}"
            ),
            false => {
                let told = fill.result.expect_err(row);
                assert!(
                    told.contains("at or behind the end of the fill's wait"),
                    "{row}: {told}"
                );
                assert!(!told.contains("not reached"), "{row}: {told}");
                assert_eq!(fill.printed, "", "{row}: {told}");
            }
        }
    }
}

/// A fill whose watcher the system gives no thread fails with that reason and does not panic: it sends
/// no act, writes no row and prints no line. The wrong form this turns away is a spawn that unwinds the
/// fill, or a fill that sends its acts with no watcher to print the line.
#[test]
fn a_fill_whose_watcher_gets_no_thread_fails_with_its_reason_and_sends_no_act() {
    let held = Instant::SegmentWrite;
    let mut cycle = Cycle::new();
    cycle.started(1);
    let of = cycle.base().cycle;
    let hold = || drop(tripped(&cycle, (of, 1), held));
    let owner = (0, &hold as &dyn Fn(), Ends::Channel, BRIEF);
    let over = Sent {
        threads: false,
        ..sent(&cycle, Some(true))
    };
    let lines = Mutex::new(Vec::new());
    let fill = filled_under(&cycle, &lines, (1, held), owner, (NOW, SYNCED), over);
    let told = fill.result.expect_err("no thread for the watcher");
    assert_eq!(told, "the fill's watcher: no thread: WouldBlock");
    assert_eq!(
        (fill.asked.len(), fill.rows, fill.printed.as_str()),
        (0, 0, "")
    );
}

/// The held start's dispatch stands behind the road that the two disk kinds' starts share. Of four starts
/// it gives one to the held launch, the start whose unit is handed a state of the open beside no writes
/// record, and each other to the launch it was handed: a start at a state of a fill, a start with no
/// state, and the successor's start, by the owner object that start wraps, which is given a form and so
/// arms nothing, since a start at a state takes no form. Each launch is called once for its start and not
/// for another. The network-disk start's command is the one `start_with`, which the local-disk start runs
/// as well, and the dispatch stands in `hosted_over`, which every gated start passes. The wrong form this
/// turns away is a dispatch that stands ahead of the shared road, in one kind's own command, so that the
/// two kinds' starts no longer share one composition.
#[test]
fn a_held_start_alone_goes_to_the_held_launch_behind_the_road_both_disk_kinds_share() {
    let cycle = Cycle::new();
    let dir = cycle.state.as_path();
    let owner = |armed: Armed, given: Given| {
        let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
        let scripted = super::clock::Provider::Scripted;
        Worded(Cased(binder, given), armed, None, scripted)
    };
    let form = super::takeover::Form::read(&|_| Some("self".into())).unwrap();
    assert!(form.is_some(), "premise: a form of a takeover");
    let taking = || Given {
        takeover: form,
        ..Given::default()
    };
    let open = Instant::ActivationWrite;
    let rows = [
        ("a held start", Armed::First(open), Given::default(), (1, 0)),
        (
            "a start at a state of a fill",
            Armed::First(Instant::SegmentWrite),
            Given::default(),
            (0, 1),
        ),
        (
            "a start with no state",
            Armed::Nothing,
            Given::default(),
            (0, 1),
        ),
        ("the successor's start", Armed::Nothing, taking(), (0, 1)),
    ];
    for (row, armed, given, calls) in rows {
        let (held, cell) = (Cell::new(0), Cell::new(0));
        let exit = dispatched(
            (&owner(armed, given), dir),
            &mut (),
            |_, instant| {
                held.set(held.get() + 1);
                assert_eq!(instant, open, "{row}");
                5
            },
            |_| {
                cell.set(cell.get() + 1);
                7
            },
        );
        let exits = if calls == (1, 0) { 5 } else { 7 };
        assert_eq!(((held.get(), cell.get()), exit), (calls, exits), "{row}");
    }
    let event = words(Some("event"), Some(open.name()));
    let refused = one_exercise(&event, &taking()).expect_err("a state beside a form");
    assert!(refused.contains("takes no form of a takeover"), "{refused}");
    assert_eq!(
        one_exercise(&event, &Given::default()),
        Ok(()),
        "a state alone"
    );
    let source = include_str!("commands.rs");
    let body = |opens: &str| {
        let body = &source[source.find(opens).unwrap()..];
        &body[..body.find("\n}\n").unwrap()]
    };
    let command = body("\nfn start_command(");
    assert_eq!(
        command.matches("    start_with(var, &networked)").count(),
        1,
        "{command}"
    );
    assert_eq!(
        body("\npub(crate) fn start_with(")
            .matches("    hosted(var, |")
            .count(),
        1
    );
    let hosted = body("\npub(super) fn hosted(");
    let cell = "    hosted_over(var, start, &commands::launched)";
    assert_eq!(hosted.matches(cell).count(), 1, "{hosted}");
    let over = body("\npub(super) fn hosted_over<");
    assert_eq!(over.matches("instant::launched(").count(), 1, "{over}");
}

/// The check's admission of a writes record moved into one function, `replayed` of `check.rs`, which the
/// check's own reading and the line's rule both call, and the reading part of its witness moved into
/// `unarmed_cycle`. Each answers as the conditions did that stood in the check ahead of the move, which
/// this case states again by hand: the record replays for the start, its header states the instant the
/// words name, no point armed it, and its writer's records stand as the next start demands them; and the
/// cycle holds no form of a takeover up to its last start and no record of a crash exercise. The rows
/// are records as the check's and the line's standing cases lay them: a kept and a landed hold, whole, a
/// record of its header alone, one that a point armed, one whose writer left no tenure record, none, a
/// form of a takeover and an armed record. Each row is asked under each instant and under three bounds of
/// the exercise's bytes, and the two answers are equal in each; some rows are admitted and some refused.
#[test]
fn the_check_s_admission_of_a_cycle_s_records_answers_as_its_conditions_did_ahead_of_the_move() {
    use super::check::{replayed, unarmed_cycle};
    let (open, landed) = (Instant::ActivationWrite, Instant::SegmentLanded);
    type Lay<'l> = &'l dyn Fn(&Cycle);
    let kept: Lay<'_> = &|cycle| drop(tripped(cycle, (cycle.base().cycle, 1), open));
    let withheld: Lay<'_> = &|cycle| {
        let bytes = vec![7_u8; PIECE];
        landed_as(cycle, landed, (&bytes, &bytes));
    };
    let header_alone: Lay<'_> = &|cycle| {
        entered_as(cycle, 1);
        let trip = trip_of(cycle, (cycle.base().cycle, 1), open);
        std::fs::write(cycle.state.join(WRITES), trip.of.line()).unwrap();
    };
    let pointed: Lay<'_> = &|cycle| {
        entered_as(cycle, 1);
        let trip = trip_of(cycle, (cycle.base().cycle, 1), Instant::SegmentWrite);
        let unit = PIECE as u64;
        let armed = serde_json::json!({ "armed": {
            "instant": "segment-write", "delta": 16 * unit, "payload": 16 * unit,
            "behind": "publication",
        } });
        let attach = super::reading_tests::attach();
        let record = format!("{}{armed}\n{attach}\n", trip.of.line());
        std::fs::write(cycle.state.join(WRITES), record).unwrap();
    };
    let untenured: Lay<'_> = &|cycle| {
        let trip = trip_of(cycle, (cycle.base().cycle, 1), open);
        written_as(cycle, &trip);
    };
    let formed: Lay<'_> = &|cycle| {
        tripped(cycle, (cycle.base().cycle, 1), open);
        let form = super::takeover::Form::read(&|_| Some("foreign".into())).unwrap();
        super::takeover::lodged(&cycle.base(), 1, form).unwrap();
    };
    let armed: Lay<'_> = &|cycle| {
        tripped(cycle, (cycle.base().cycle, 1), open);
        let point = instants::pointed(&|_| Some("header-write".into())).unwrap();
        let given = Given {
            instant: point.map(instants::Instant::Point),
            ..Given::default()
        };
        instants::Armed::lodged(&cycle.state, &cycle.base(), 1, &given).unwrap();
    };
    let rows: [(&str, Lay<'_>); 8] = [
        ("a kept hold, whole", kept),
        ("a landed hold, whole", withheld),
        ("a record of its header alone", header_alone),
        ("a record that a point armed", pointed),
        ("a writer with no tenure record", untenured),
        ("no writes record", &|_| ()),
        ("a form of a takeover", formed),
        ("an armed record of a crash exercise", armed),
    ];
    let (mut admitted, mut refused, mut unarmed, mut armed_cycles) = (0, 0, 0, 0);
    for (row, lay) in rows {
        let mut cycle = Cycle::new();
        cycle.started(1);
        lay(&cycle);
        let (base, dir) = (cycle.base(), cycle.state.as_path());
        let by = Start {
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal: 2,
        };
        for instant in [open, landed, Instant::SegmentWrite] {
            for cap in [u64::MAX, base.bytes, 1] {
                let stood = reading::record(dir, &by, cap).ok().filter(|replay| {
                    let writer = Armed::Later(instant, replay.header.ordinal);
                    replay.header.instant == instant
                        && !replay.pointed
                        && super::commands::written(writer, &base).is_ok()
                });
                let moved = replayed(dir, &by, instant, cap).ok();
                let digest = |replay: Option<reading::Replay>| replay.map(|replay| replay.sha256);
                let (stood, moved) = (digest(stood), digest(moved));
                assert_eq!(moved, stood, "{row}, {}, {cap} bytes", instant.name());
                match moved {
                    Some(_) => admitted += 1,
                    None => refused += 1,
                }
            }
        }
        let stood = last_start(dir)
            .map_err(|error| format!("the starts: {:?}", error.kind()))
            .and_then(|start| {
                super::takeover::judges(&base, start, None)?;
                instants::crashless(dir).map(|()| start)
            });
        let moved = unarmed_cycle(&base);
        assert_eq!(moved, stood, "{row}: the cycle's forms and crash records");
        match moved {
            Ok(_) => unarmed += 1,
            Err(_) => armed_cycles += 1,
        }
    }
    assert!(
        admitted > 0 && refused > 0,
        "{admitted} admitted, {refused} refused"
    );
    assert_eq!(
        (unarmed, armed_cycles),
        (6, 2),
        "the cycles of the two last rows are refused"
    );
}

/// The start's rule on a state of a fill decides on bytes of the digest of the start's first read and on
/// no other. It opens the workload once more, and a workload whose bytes changed behind that first read
/// is turned down there, ahead of the decision: the changed file holds a class that fits one buffer, so
/// the rule, read over those bytes, would refuse it for its record's length, and it is refused as a
/// changed workload. Through a start the same change, made behind the start's first read, ends the
/// start with 2 and that sentence, ahead of its units' listing and of its launch. The wrong form this
/// turns away is a rule that sizes the hold's write from a second read that nothing binds to the first.
#[test]
fn a_workload_that_changed_behind_the_start_s_first_read_is_turned_down_ahead_of_the_rule() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::a_workload_that_changed_behind_the_start_s_first_read_is_turned_down_ahead_of_the_rule",
        std::time::Duration::from_secs(120),
        || {
            let changed = "KESTRIKE_CELL_WORKLOAD: the workload changed behind its first read";
            let keyed = |cycle: &mut Cycle, body: u64| {
                worked(cycle, body);
                cycle.vars.insert(Reader::name("KEYS"), "4".to_owned());
                cycle.vars[&Reader::name("WORKLOAD_SHA256")].clone()
            };
            let mut cycle = Cycle::new();
            worded_as(&mut cycle, Some("event"), Some("header-write"));
            let first = keyed(&mut cycle, 20_000);
            let exercise = Exercise::read(&cycle.var()).expect("the cycle's exercise");
            let held = |cycle: &Cycle| reached(&cycle.var(), &exercise, &first, &Given::default());
            assert_eq!(
                held(&cycle),
                Ok(()),
                "premise: the workload of the first read"
            );
            let later = keyed(&mut cycle, 4_096);
            assert_ne!(later, first, "premise: other bytes behind the first read");
            assert_eq!(
                held(&cycle),
                Err(changed.to_owned()),
                "the changed workload"
            );
            let own = reached(&cycle.var(), &exercise, &later, &Given::default());
            let short = own.expect_err("premise: the changed bytes, read as they stand");
            assert!(short.contains("one write command"), "{short}");
            // Through a start: the cell's start reads the workload first, ahead of its units.
            let host = Host::system();
            if host.in_initial_pid_namespace().ok() != Some(true) {
                eprintln!("skipped: the start's row needs the host's PID namespace");
                return;
            }
            let mut cycle = Cycle::new();
            cycle.manifested();
            worded_as(&mut cycle, Some("event"), Some("header-write"));
            keyed(&mut cycle, 20_000);
            let path = cycle.vars[&Reader::name("WORKLOAD")].clone();
            let (made, launched) = (Cell::new(0), Cell::new(0));
            let var = cycle.var();
            let start = || {
                start_under(
                    &var,
                    (own_euid(), (0, &host)),
                    |_| {
                        // The bytes change behind the start's first read of them.
                        let stood = std::fs::read_to_string(&path).unwrap();
                        std::fs::write(&path, stood.replace("20000", "20001")).unwrap();
                        made.set(made.get() + 1);
                        lingering()
                    },
                    |_, _, _, _, _, _| {
                        launched.set(launched.get() + 1);
                        7
                    },
                )
            };
            let (exit, told) = heard(start);
            assert_eq!((exit, launched.get()), (Some(2), 0), "{told}");
            assert_eq!(
                made.get(),
                1,
                "premise: the change came behind the first read"
            );
            assert!(told.contains(changed), "{told}");
        },
    );
}
