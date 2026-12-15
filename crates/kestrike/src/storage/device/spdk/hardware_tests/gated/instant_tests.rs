//! The nine names, the two words a gated command reads, and what a gated start hands its owner's unit.

use std::cell::Cell;
use std::ffi::OsString;

use super::super::cell::binding::{Binder, Host};
use super::super::cell::commands::{opened_by, own_euid, submitted};
use super::super::cell::inputs::Reader;
use super::super::cell::tools::sha256_of;
use super::commands::{Cased, recorded, start_under, worded};
use super::commands_tests::Lingering;
use super::commands_tests::custody::{self, Cycle};
use super::hold::{Header, WRITES, Writes};
use super::instant::{ARM, Armed, INSTANT, Instant, WORDS, armed, named};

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

/// The instant's word is read under the event arm alone: the control arm names no instant whatever the word holds,
/// and a word outside the nine names is refused with the gated module's text of the two words.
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
    for word in ["", "no state", "SEGMENT-WRITE"] {
        let refused = read(None, Some(word)).unwrap_err();
        assert!(
            refused.starts_with("KESTRIKE_CELL_INSTANT: ") && refused.ends_with(WORDS),
            "{word:?}: {refused}"
        );
    }
    assert_eq!(
        read(Some("events"), Some("segment-write")),
        Err("KESTRIKE_CELL_ARM".to_owned())
    );
    let raw = |name: &str| {
        use std::os::unix::ffi::OsStringExt;
        (name == "KESTRIKE_CELL_INSTANT").then(|| OsString::from_vec(vec![0xff]))
    };
    assert!(named(&raw).unwrap_err().ends_with(WORDS));
    for instant in Instant::ALL {
        let passed = instant.passed();
        let set = |name: &str| {
            let found = passed.iter().find(|(passed, _)| passed == name);
            found.map(|(_, value)| OsString::from(value))
        };
        assert_eq!(named(&set), Ok(Some(instant)), "the words a start passes");
    }
}

fn header(run: &str, cycle: u64) -> Header {
    Header {
        run: run.to_owned(),
        cycle,
        ordinal: 1,
        instant: Instant::SegmentWrite,
    }
}

/// A command arms as the cycle's first tenure beside no writes record and as a later one beside its own cycle's.
/// A record of another run or cycle, or one that opens with no header, is refused under the event arm with an
/// instant, and the control arm arms nothing beside any record.
#[test]
fn a_command_arms_first_beside_no_writes_record_and_later_beside_its_own_cycle_s() {
    let cycle = Cycle::new();
    let dir = cycle.state.as_path();
    let event = words(None, Some("header-landed"));
    let control = words(Some("control"), Some("header-landed"));
    let (own, held) = (("made-run-1", 4), Instant::HeaderLanded);
    assert_eq!(armed(&event, dir, own), Ok(Armed::First(held)));
    assert_eq!(armed(&words(None, None), dir, own), Ok(Armed::Nothing));
    assert_eq!(armed(&control, dir, own), Ok(Armed::Nothing));
    drop(Writes::begin(dir, &header("made-run-1", 4)).unwrap());
    assert_eq!(armed(&event, dir, own), Ok(Armed::Later(held)));
    for other in [("made-run-1", 5), ("made-run-2", 4)] {
        let refused = armed(&event, dir, other).unwrap_err();
        assert!(
            refused.contains("of run made-run-1 and cycle 4") && refused.ends_with(WORDS),
            "{refused}"
        );
        assert_eq!(armed(&control, dir, other), Ok(Armed::Nothing));
    }
    let path = dir.join(WRITES);
    let line = header("made-run-1", 4).line(WRITES);
    let of_another = line.replace(WRITES, "cell-trip");
    for planted in ["", "{}\n", line.trim_end(), of_another.as_str()] {
        std::fs::write(&path, planted).unwrap();
        let refused = armed(&event, dir, own).unwrap_err();
        assert!(refused.contains("no header"), "{planted:?}: {refused}");
    }
    std::fs::write(&path, format!("{line}{{\"write\":0}}\n")).unwrap();
    assert_eq!(armed(&event, dir, own), Ok(Armed::Later(held)));
}

/// Only the cycle's first tenure under an instant begins a writes record. Under the control arm, with no instant
/// and in a later tenure of the cycle the state directory gains none of the three records.
#[test]
fn only_the_cycle_s_first_tenure_under_an_instant_begins_a_writes_record() {
    let cycle = Cycle::new();
    let base = cycle.base();
    let records =
        || [WRITES, "cell-trip", "cell-reading"].map(|name| cycle.state.join(name).exists());
    for unrecorded in [Armed::Nothing, Armed::Later(Instant::SuffixWrite)] {
        assert!(recorded(&base, 2, unrecorded).unwrap().is_none());
        assert_eq!(records(), [false; 3], "{unrecorded:?}");
    }
    let first = Armed::First(Instant::SuffixWrite);
    assert!(recorded(&base, 2, first).unwrap().is_some());
    assert_eq!(records(), [true, false, false]);
    let text = std::fs::read_to_string(cycle.state.join(WRITES)).unwrap();
    let stated = Header {
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: 2,
        instant: Instant::SuffixWrite,
    };
    assert_eq!(Header::parse(WRITES, &text), Some(stated));
    assert_eq!(recorded(&base, 3, first).unwrap_err().code, "writes");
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

type Handed = Option<(Vec<(String, String)>, Vec<String>)>;

/// `started` runs a gated start of the network-disk kind over `cycle` as far as its launch, and returns its exit
/// with what its owner object passes to the unit and lists as read.
fn started(cycle: &Cycle, host: &Host) -> (i32, Handed) {
    let handed = std::cell::RefCell::new(None);
    let var = cycle.var();
    let exit = start_under(
        &var,
        (own_euid(), (0, host)),
        &|binder, _| worded(&var, binder),
        |_| lingering(),
        |_, _, _, _, binder, _| {
            *handed.borrow_mut() = Some((binder.passed(), binder.read_names()));
            7
        },
    );
    (exit, handed.into_inner())
}

/// A gated start hands its owner's unit both words under the event arm with a named instant and neither under
/// the control arm or with no instant. It exits 2 ahead of its launch for a word outside the nine names, for
/// `root-slot-landed`, and beside a writes record of another cycle.
#[test]
fn a_gated_start_hands_its_owner_both_words_under_the_event_arm_and_neither_otherwise() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    let mut cycle = Cycle::new();
    cycle.manifested();
    let names = [Reader::name(ARM), Reader::name(INSTANT)];
    let worded = |cycle: &mut Cycle, arm: Option<&str>, instant: Option<&str>| {
        for (name, value) in names.iter().zip([arm, instant]) {
            match value {
                Some(value) => cycle.vars.insert(name.clone(), value.to_owned()),
                None => cycle.vars.remove(name),
            };
        }
    };
    let rows = [
        (None, None, Some(None)),
        (Some("event"), None, Some(None)),
        (Some("control"), Some("segment-write"), Some(None)),
        (Some("control"), Some("no state"), Some(None)),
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
        worded(&mut cycle, arm, instant);
        let (exit, handed) = started(&cycle, &host);
        let Some(armed) = launched else {
            assert_eq!((exit, handed), (2, None), "{arm:?} {instant:?}");
            continue;
        };
        let (passed, read) = handed.expect("a launch");
        assert_eq!(exit, 7, "{arm:?} {instant:?}");
        let both = armed.map(|armed| armed.passed().to_vec());
        assert_eq!(passed, both.unwrap_or_default(), "{arm:?} {instant:?}");
        assert_eq!(
            read, names,
            "the unit unsets each word the start leaves unset"
        );
    }
    let foreign = header("made-run-1", 3);
    drop(Writes::begin(&cycle.state, &foreign).unwrap());
    worded(&mut cycle, None, Some("segment-write"));
    assert_eq!(started(&cycle, &host), (2, None), "another cycle's record");
    worded(&mut cycle, Some("control"), Some("segment-write"));
    assert_eq!(
        started(&cycle, &host).0,
        7,
        "the control arm reads no record"
    );
}

/// The unit of an armed start sets both words; the unit of every other start unsets both, so a word the service
/// manager holds reaches no owner.
#[test]
fn the_owner_s_unit_sets_both_words_where_the_start_arms_and_unsets_both_where_it_does_not() {
    let cycle = Cycle::new();
    let base = cycle.base();
    let digest = sha256_of(custody::WORKLOAD);
    let held = Instant::SegmentLanded;
    for armed in [Armed::Nothing, Armed::First(held), Armed::Later(held)] {
        let binder = Cased(Binder::new(cycle.host.clone(), cycle.state.clone()), armed);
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
        let is_armed = armed != Armed::Nothing;
        assert_eq!(handed, (is_armed, is_armed), "{armed:?}: {words:?}");
        assert_eq!(withheld, (!is_armed, !is_armed), "{armed:?}: {words:?}");
    }
}
