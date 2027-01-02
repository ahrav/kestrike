//! The nine names, the two words a gated command reads, what the words arm beside a writes record, and what a
//! gated start hands its owner's unit.

use std::cell::Cell;
use std::ffi::OsString;

use super::super::cell::binding::{Binder, Host};
use super::super::cell::commands::{opened_by, own_euid, submitted};
use super::super::cell::exercise::{Exercise, record_name, start_record, tenure_record};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::measure::Stopped;
use super::super::cell::ops::Op;
use super::super::cell::owner::Opened;
use super::super::cell::sim::{CYCLE, RUN};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::commands::{
    Cased, Worded, admitted, arms, carried, earlier, holding, one_exercise, owner_under, reached,
    recorded, start_under, worded,
};
use super::commands_tests::Lingering;
use super::commands_tests::custody::{self, Cycle};
use super::hold::{self, Armed, Arming, Header, TRIP, WRITES, Writes};
use super::instant::{
    ARM, BEHIND_WORDS, INSTANT, Instant, WORDS, behind, crash_words, named, observed,
};
use super::instants::{self, Given};
use super::owner_tests::{Doubled, Run, rig, shape, widened};
use super::reading::{Observed, READING, Report, Road, Start, launched};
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
/// In the host's PID namespace the first three of those rows reach their launch. The first of them names a
/// segment state, so each start's workload is one whose every class gives a record longer than the shape's
/// buffer ([`reaching`]).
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
                reaching(&mut cycle);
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
/// line, the same composition returns the latch beside a refused open. The start names a segment state, so
/// its workload is one whose every class gives a record longer than the shape's buffer ([`reaching`]).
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
    reaching(&mut cycle);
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
/// record's, the capture ceiling's, the takeover's, the arm's and the clock's. A row names a segment state, so
/// the cycle's workload is one whose every class gives a record longer than the shape's buffer ([`reaching`]).
#[test]
fn a_gated_start_hands_its_owner_both_words_under_the_event_arm_and_neither_otherwise() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    let mut cycle = Cycle::new();
    cycle.manifested();
    reaching(&mut cycle);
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

/// `reaching` gives `cycle` a workload over which a start under a segment state reaches its launch: one
/// class, whose record is longer than the shape's buffer, and four keys, whose acts the tenure's slot
/// pool holds. On every host it holds that workload to the two rules of a start that read it ahead of
/// the launch: the sizing carries it, and under a segment state, which asks the most of a workload, the
/// state is reached.
fn reaching(cycle: &mut Cycle) {
    worked(cycle, 20_000);
    cycle.vars.insert(Reader::name("KEYS"), "4".to_owned());
    let exercise = Exercise::read(&cycle.var()).expect("the cycle's exercise");
    let digest = cycle.vars[&Reader::name("WORKLOAD_SHA256")].clone();
    let sized = carried(&exercise, &digest, &Given::default(), None);
    assert!(sized.is_ok(), "premise: the sizing carries it: {sized:?}");
    let segment = words(Some("event"), Some("segment-write"));
    let held = reached(&segment, &exercise, &digest, &Given::default());
    assert_eq!(held, Ok(()), "premise: a segment state is reached over it");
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

/// A control cycle arms no hold, so its owner has no line of a hold to say. Under the control arm a
/// state's word arms nothing, the owner's own composition begins no record and arms no hold, and its
/// tenure over the simulated disk opens, fills nothing of a record and stops clean: no writes record
/// and no trip record stand behind it, and no wrapper of a hold ran. The twin under the event arm
/// begins the record, whose first line behind its header states the regions of an armed hold.
///
/// The wrong form this turns away: a control cycle whose owner holds a write, or says that it does.
#[test]
fn a_control_cycle_arms_no_hold_and_its_owner_has_no_line_to_say() {
    let unparked = || -> Box<dyn FnMut()> { Box::new(|| panic!("no hold stands")) };
    for (arm, held) in [(Some("control"), false), (Some("event"), true)] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let base = Base {
            run: RUN.to_owned(),
            cycle: CYCLE,
            ..super::authority::based(setup.state.clone())
        };
        let word = words(arm, Some("segment-write"));
        let armed = arms(&word, &base.state, (&base.run, base.cycle)).unwrap();
        let named = held.then_some(Instant::SegmentWrite);
        assert_eq!(armed, named.map_or(Armed::Nothing, Armed::First), "{arm:?}");
        let start = start_record(&base, 1, "boot", (1, None, None), true);
        state::publish(&base.state, &record_name("start", 1), start.as_bytes()).unwrap();
        let arming = recorded(&base, 1, armed).unwrap();
        let pattern = Run::of(1).pattern;
        let arming = holding(arming, &widened(&shape()), pattern, unparked());
        let (writes, trip) = (base.state.join(WRITES), base.state.join(TRIP));
        if held {
            assert!(matches!(arming, Arming::Recorded(_)), "{arm:?}");
            let text = std::fs::read_to_string(&writes).unwrap();
            let regions = text.lines().nth(1).expect("a line behind the header");
            assert!(regions.starts_with("{\"armed\":"), "{arm:?}: {regions}");
            continue;
        }
        assert!(
            matches!(arming, Arming::Plain),
            "{arm:?}: no record, no hold"
        );
        let run = By(&setup, Run::of(1));
        let (tenured, latched) = hold::tenured(&mut rig, Doubled::new(), arming, run);
        assert_eq!(
            (tenured.open, &tenured.stopped, latched),
            (Opened::Cold, &Stopped::Clean, false),
            "{tenured:?}"
        );
        assert!(
            !writes.exists() && !trip.exists(),
            "{arm:?}: no record of a hold"
        );
    }
}

/// The words of a gated command, each by its short name under the cell's prefix.
fn set<'w>(pairs: &'w [(&'w str, &'w str)]) -> impl Fn(&str) -> Option<OsString> + 'w {
    move |name| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let (_, value) = pairs.iter().find(|(word, _)| *word == short)?;
        Some(OsString::from(value))
    }
}

/// The six states of a fill, in the order of the nine.
const FILLS: [Instant; 6] = [
    Instant::SegmentWrite,
    Instant::SegmentLanded,
    Instant::HeaderWrite,
    Instant::HeaderLanded,
    Instant::SuffixWrite,
    Instant::SuffixLanded,
];

/// The words of one command, each a short name with its value.
type Words = Vec<(&'static str, &'static str)>;

/// Each set of words that the reader of `KESTRIKE_CELL_BEHIND` refuses by its own rule, with a part of
/// that rule's text.
fn refused_behind() -> Vec<(&'static str, Words, &'static str)> {
    let fill = ("INSTANT", "suffix-write");
    let word = ("BEHIND", "publication");
    let admits = "it admits publication, or no word";
    let opens = "the open issues that state's write";
    let stateless = "it stands beside a state of a fill alone";
    vec![
        (
            "another word",
            vec![("BEHIND", "publications"), fill],
            admits,
        ),
        (
            "the word in another case",
            vec![("BEHIND", "Publication"), fill],
            admits,
        ),
        (
            "beside activation-write",
            vec![word, ("INSTANT", "activation-write")],
            opens,
        ),
        (
            "beside root-slot-write",
            vec![word, ("INSTANT", "root-slot-write")],
            opens,
        ),
        (
            "beside root-slot-landed",
            vec![word, ("INSTANT", "root-slot-landed")],
            opens,
        ),
        ("beside no state", vec![word], stateless),
        (
            "beside an empty instant",
            vec![word, ("INSTANT", "")],
            stateless,
        ),
        (
            "beside a crash's instant",
            vec![word, ("INSTANT", "suffix-write-outstanding")],
            stateless,
        ),
        (
            "beside a point",
            vec![word, ("POINT", "suffix-write")],
            "no word beside a point",
        ),
        (
            "beside a takeover's form",
            vec![word, fill, ("TAKEOVER", "self")],
            "a form of a takeover",
        ),
        (
            "under control",
            vec![word, fill, ("ARM", "control")],
            "under the event arm alone",
        ),
    ]
}

/// BEHIND-BESIDE-A-FILL, the reader. An unset and an empty word name no second form, whatever stands
/// beside them. `publication` names one beside each of the six states of a fill, under the event arm or
/// no arm's word, and beside no other state: the six are the nine less the three whose write the open
/// issues. Another word, the word beside one of those three, beside no state, beside a point, beside a
/// takeover's form and under `control` are each refused with the variable's name, the rule and the
/// module's text of the word. A word that the instant's own reader refuses is refused by that reader.
/// The wrong form this turns away is a reader that takes the word beside `activation-write`: that hold
/// would wait for a publication that no fill can give ahead of the open.
#[test]
fn the_word_behind_stands_beside_a_state_of_a_fill_under_the_event_arm_alone() {
    let read = |pairs: &[(&str, &str)]| behind(&set(pairs));
    let absent: [&[(&str, &str)]; 5] = [
        &[],
        &[("BEHIND", "")],
        &[("BEHIND", ""), ("INSTANT", "activation-write")],
        &[("ARM", "control"), ("INSTANT", "suffix-write")],
        &[("POINT", "suffix-write")],
    ];
    for pairs in absent {
        assert_eq!(read(pairs), Ok(None), "{pairs:?}");
    }
    let six: Vec<Instant> = (Instant::ALL.into_iter())
        .filter(|state| !state.opens())
        .collect();
    assert_eq!(
        six, FILLS,
        "the states of a fill are the nine less the open's three"
    );
    for state in FILLS {
        for arm in [None, Some("event")] {
            let mut pairs = vec![("BEHIND", "publication"), ("INSTANT", state.name())];
            pairs.extend(arm.map(|arm| ("ARM", arm)));
            assert_eq!(read(&pairs), Ok(Some(state)), "{pairs:?}");
        }
    }
    for (what, pairs, rule) in refused_behind() {
        let why = read(&pairs).expect_err(what);
        assert!(why.starts_with("KESTRIKE_CELL_BEHIND: "), "{what}: {why}");
        assert!(why.contains(rule), "{what}: {why}");
        assert!(why.ends_with(BEHIND_WORDS), "{what}: {why}");
    }
    let instant = read(&[("BEHIND", "publication"), ("INSTANT", "no state")]).unwrap_err();
    assert!(instant.starts_with("KESTRIKE_CELL_INSTANT: "), "{instant}");
    let arm = read(&[("BEHIND", "publication"), ("ARM", "both")]).unwrap_err();
    assert!(arm.starts_with("KESTRIKE_CELL_ARM: "), "{arm}");
}

/// BEHIND-BESIDE-A-FILL, the four commands. For each set of words that the reader refuses, the gated
/// start, its owner, the crash exercise's fill and the gated check each end with 2, and each ahead of
/// every record and every act: the start makes no units and launches nothing, the owner takes no
/// custody step, the fill holds no ledger and connects to no owner, the check does not run the cell's
/// check and prints no line, and the state directory holds the entries it held. The refusal that is
/// told names the variable, but for the rows that an older rule of the command turns down first, which
/// end with 2 as well. The wrong form this turns away is a command that reads the word behind its
/// first record: its cycle would stand armed in one form and be read in another.
#[test]
fn each_of_the_four_commands_exits_2_for_a_refused_word_behind_ahead_of_every_record_and_act() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instant_tests::each_of_the_four_commands_exits_2_for_a_refused_word_behind_ahead_of_every_record_and_act",
        std::time::Duration::from_secs(120),
        || {
            let cycle = Cycle::new();
            cycle.manifested();
            let host = Host::system();
            let caller = (own_euid(), (0, &host));
            let records = cycle.records(&cycle.host.0);
            let exercise = Exercise::read(&cycle.var()).unwrap();
            let entries = || {
                let mut names: Vec<String> = (std::fs::read_dir(&cycle.state).unwrap())
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .collect();
                names.sort();
                names
            };
            let before = entries();
            for (what, pairs, _) in refused_behind() {
                let given = set(&pairs);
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
                assert_eq!((started, launched.get()), (Some(2), 0), "{what}: {told}");
                let named = |told: &str| told.contains("cell: KESTRIKE_CELL_BEHIND: ");
                // Beside a takeover's form the start's older rule on a state beside a form stands first.
                assert!(
                    named(&told) || what == "beside a takeover's form",
                    "{what}: {told}"
                );
                let log = custody::Log::default();
                let owner = || owner_under(&given, caller, &cycle.kind(&log), &records);
                let (owned, told) = heard(owner);
                assert_eq!(owned, Some(2), "{what}: {told}");
                assert!(log.borrow().is_empty(), "{what}: no custody step");
                assert!(named(&told), "{what}: the owner: {told}");
                let state = super::crash::StateDir::Of(own_euid());
                let fill = || super::crash::fill_in(&given, exercise.clone(), state);
                let (filled, told) = heard(fill);
                assert_eq!(filled, Some(2), "{what}: {told}");
                assert!(named(&told), "{what}: the fill: {told}");
                let (ran, mut out) = (Cell::new(0), Vec::new());
                let cell = |_: &mut Vec<u8>, _: &super::check::Witness| {
                    ran.set(ran.get() + 1);
                    0
                };
                let check = || super::check::check_by(&given, own_euid(), cell, &mut out);
                let (checked, told) = heard(check);
                assert_eq!((checked, ran.get()), (Some(2), 0), "{what}: {told}");
                assert!(out.is_empty(), "{what}: the check prints no line");
                // A set point, a crash's instant and `root-slot-landed` are the check's older
                // refusals, which stand first.
                let older = [
                    "beside a point",
                    "beside a crash's instant",
                    "beside root-slot-landed",
                ];
                assert!(named(&told) || older.contains(&what), "{what}: {told}");
                assert_eq!(entries(), before, "{what}: the state directory");
            }
        },
    );
}
