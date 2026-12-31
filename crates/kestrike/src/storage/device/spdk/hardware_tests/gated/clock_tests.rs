use std::ffi::OsString;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::{Binder, Host};
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::own_euid;
use super::super::cell::exercise::{clock_marked, composed, record_name, tenure_record};
use super::super::cell::ledger::Book;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Fate, Pattern as Acts};
use super::super::cell::rules::{
    Arm, CLOCK_MARK, Clock, Composition, Event, Load, OPENED_WARM, Opening, Said,
};
use super::super::cell::sim::{CYCLE, RUN};
use super::super::cell::state;
use super::clock::{
    BRACKET_NS, CLOCK, CONTRACT, Provider, READ_ATTEMPTS, Source, WORDS, entered, held, named,
    opened_at,
};
use super::commands::{Cased, owner_under, start_under, worded};
use super::commands_tests::custody::{self, Cycle};
use super::commands_tests::{KEYS, Lingering, acts, based, header, judge_behind, opening};
use super::instants::Given;
use super::ops::Plant;
use super::ops_tests::{bytes, fill, get, hit, replied, served};
use super::owner_tests::{Doubled, PATTERN, Run, record, rig, shape, tenured_by, widened};
use super::sizing;
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::{ClockScript, ScriptedClock};
use crate::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT, Reading};
use crate::storage::{ClockScale, PhysicalClock, Trust, Untrusted};

fn worded_as(word: Option<&str>) -> impl Fn(&str) -> Option<OsString> + '_ {
    move |name| (name == "KESTRIKE_CELL_CLOCK").then_some(word?.into())
}

#[test]
fn the_word_names_the_scripted_clock_unset_and_the_shipped_provider_by_segment_alone() {
    assert_eq!(named(&worded_as(None)), Ok(Provider::Scripted));
    assert_eq!(named(&worded_as(Some("scripted"))), Ok(Provider::Scripted));
    assert_eq!(named(&worded_as(Some("segment"))), Ok(Provider::Segment));
    for word in [
        "",
        "Segment",
        "segment ",
        "shipped",
        "trusted",
        "segment,scripted",
    ] {
        let refused = named(&worded_as(Some(word))).unwrap_err();
        assert!(
            refused.starts_with("KESTRIKE_CELL_CLOCK: ") && refused.ends_with(WORDS),
            "{word:?}: {refused}"
        );
    }
    let raw = |name: &str| {
        use std::os::unix::ffi::OsStringExt;
        (name == "KESTRIKE_CELL_CLOCK").then(|| OsString::from_vec(vec![0xff]))
    };
    assert!(named(&raw).unwrap_err().ends_with(WORDS));
    assert_eq!(Provider::Scripted.passed(), None);
    let handed = ("KESTRIKE_CELL_CLOCK".to_owned(), "segment".to_owned());
    assert_eq!(Provider::Segment.passed(), Some(handed));
}

fn assigned(source: &str, ahead: &str) -> u64 {
    let (_, behind) = source
        .split_once(ahead)
        .unwrap_or_else(|| panic!("{ahead}"));
    let digits: String = (behind.chars())
        .take_while(|digit| digit.is_ascii_digit() || *digit == '_')
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse().unwrap_or_else(|_| panic!("{ahead}"))
}

#[test]
fn the_shipped_provider_s_arguments_and_contract_are_the_soak_s() {
    let soak = include_str!("../../../../../soak/bound.rs");
    let (_, contract) = soak
        .split_once("const CLOCK: ClockContract = ClockContract {")
        .unwrap();
    let (contract, _) = contract.split_once("};").unwrap();
    assert!(
        contract.contains("scale: ClockScale::UtcSmeared,"),
        "{contract}"
    );
    assert_eq!(CONTRACT.scale, ClockScale::UtcSmeared);
    let stated = [
        ("max_uncertainty_ns: ", CONTRACT.max_uncertainty_ns),
        ("rate_error_ppb: ", u64::from(CONTRACT.rate_error_ppb)),
        ("provenance: ", u64::from(CONTRACT.provenance)),
    ];
    for (member, copied) in stated {
        assert_eq!(assigned(contract, member), copied, "{member}");
    }
    assert_eq!(
        (CONTRACT.max_uncertainty_ns, CONTRACT.rate_error_ppb),
        (10_000_000, 200_000)
    );
    let attempts = assigned(soak, "const CLOCK_READ_ATTEMPTS: u32 = ");
    let bracket = assigned(soak, "const CLOCK_BRACKET_NS: u64 = ");
    assert_eq!((attempts, bracket), (u64::from(READ_ATTEMPTS), BRACKET_NS));
    let settings = "ReaderSettings {\n        segment: Path::new(DEFAULT_SEGMENT),\n        marker: Path::new(DEFAULT_MARKER),\n        \
                    scale: CLOCK.scale,\n        read_attempts: CLOCK_READ_ATTEMPTS,\n        \
                    bracket_limit_ns: CLOCK_BRACKET_NS,\n        max_uncertainty_ns: CLOCK.max_uncertainty_ns,\n    }";
    assert_eq!(soak.matches("ReaderSettings {").count(), 1);
    assert!(soak.contains(settings), "the soak's settings");
    let open = "let settings = owner_settings();\n    SegmentV2::open_waiting(\n        settings.segment,\n        \
                settings.marker,\n        settings.scale,\n        settings.read_attempts,\n        \
                settings.bracket_limit_ns,\n        wait,\n        Serving::requested,\n        \
                settings.max_uncertainty_ns,\n    )";
    assert_eq!(soak.matches("SegmentV2::open_waiting(").count(), 1);
    assert!(soak.contains(open), "the soak's open");
    assert!(
        soak.contains("match owner_clock(clock_wait) {"),
        "the soak's start reads through that open"
    );
    let cell = include_str!("../cell/binding.rs");
    let opens = "SegmentV2::open_waiting(\n        segment,\n        marker,\n        CLOCK.scale,\n        \
                 CLOCK_READ_ATTEMPTS,\n        CLOCK_BRACKET_NS,\n        crate::storage::portable::START_WAIT,\n        \
                 stopped,\n        CLOCK.max_uncertainty_ns,\n    )";
    assert_eq!(cell.matches("SegmentV2::open_waiting(").count(), 1);
    assert!(cell.contains(opens), "the cell's open");
    let own = include_str!("clock.rs");
    let through = "super::super::cell::binding::segment_at(segment, marker, &|| false)?";
    assert_eq!(own.matches("SegmentV2::open_waiting(").count(), 0);
    assert_eq!(
        own.matches(through).count(),
        1,
        "this module opens through it"
    );
    let paths = "opened_at(Path::new(DEFAULT_SEGMENT), Path::new(DEFAULT_MARKER))";
    assert_eq!(
        own.matches("opened_at(").count(),
        2,
        "one call and the definition"
    );
    assert!(own.contains(paths), "the host's segment and marker device");
    for path in [DEFAULT_SEGMENT, DEFAULT_MARKER] {
        assert!(WORDS.contains(path), "the word's text names {path}");
    }
}

const FORMER: u64 = (3 << 32) + 2;
const RESTARTED: u64 = (3 << 32) + 4;

fn segment_line(open: &str, code: &str, clock: Value, load: Value) -> String {
    let accepted = open != "refused";
    let value = json!({
        "open": open,
        "reason_code": code,
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "generation": accepted.then_some(3),
        "session": accepted.then_some(RESTARTED),
        "owner_file": false,
        "fallback": null,
        "authority": "gated",
        "coverage": "store",
        "form": 1,
        "run": RUN,
        "cycle": CYCLE,
        "ordinal": 2,
        "clock": clock,
        "load": load,
    });
    format!("{value}\n")
}

fn said(reading: &str, reason: Option<&str>) -> Value {
    json!({"provider": "segment", "reading": reading, "reason": reason})
}

fn load(installed: u64, omitted: u64) -> Option<Load> {
    Some(Load {
        installed,
        omitted,
        cause: None,
        reason: None,
    })
}

fn counted(installed: u64, omitted: u64) -> Value {
    json!({"installed": installed, "omitted": omitted, "cause": null, "reason": null})
}

#[test]
fn the_parse_takes_the_clock_and_the_load_together_in_their_forms_and_reads_neither_as_scripted() {
    let untrusted = said("untrusted", Some("UnorderedWriter"));
    let warm = |clock: Value, load: Value| segment_line("warm", OPENED_WARM, clock, load);
    let read = |line: &str| Opening::parse(line).map(|open| open.clock);
    let reason = "UnorderedWriter".to_owned();
    let emptied = warm(untrusted.clone(), counted(0, 7));
    assert_eq!(
        read(&emptied),
        Some(Clock::Segment(Said::Untrusted(reason), load(0, 7)))
    );
    let trusted = warm(said("trusted", None), counted(7, 0));
    assert_eq!(
        read(&trusted),
        Some(Clock::Segment(Said::Trusted, load(7, 0)))
    );
    let cold = segment_line("cold", "opened fresh", said("unread", None), Value::Null);
    assert_eq!(read(&cold), Some(Clock::Segment(Said::Unread, None)));
    let held = "LoadRefusal::Unrestorable cause=Clock";
    let refused = segment_line("refused", held, said("unread", None), Value::Null);
    assert_eq!(read(&refused), Some(Clock::Segment(Said::Unread, None)));
    let today: Value = serde_json::from_str(emptied.trim_end()).unwrap();
    let without = |members: &[&str]| {
        let mut value = today.clone();
        for member in members {
            value.as_object_mut().unwrap().remove(*member);
        }
        format!("{value}\n")
    };
    assert_eq!(read(&without(&["clock", "load"])), Some(Clock::Scripted));
    let failed = json!({"installed": 0, "omitted": 7, "cause": "Clock", "reason": "WriterOrder"});
    assert!(
        read(&warm(untrusted.clone(), failed)).is_some(),
        "a load that states its class"
    );
    let refused: [(&str, String); 18] = [
        (
            "a refused open that states a trusted reading",
            segment_line("refused", held, said("trusted", None), Value::Null),
        ),
        (
            "a refused open that states an untrusted reading",
            segment_line(
                "refused",
                held,
                said("untrusted", Some("Stale")),
                Value::Null,
            ),
        ),
        ("a clock and no load", without(&["load"])),
        ("a load and no clock", without(&["clock"])),
        (
            "the scripted provider by name",
            warm(
                json!({"provider": "scripted", "reading": "trusted", "reason": null}),
                counted(0, 0),
            ),
        ),
        (
            "an untrusted reading with no reason",
            warm(said("untrusted", None), counted(0, 0)),
        ),
        (
            "an untrusted reading with an empty reason",
            warm(said("untrusted", Some("")), counted(0, 0)),
        ),
        (
            "a trusted reading with a reason",
            warm(said("trusted", Some("Stale")), counted(0, 0)),
        ),
        (
            "a reading of another word",
            warm(said("Trusted", None), counted(0, 0)),
        ),
        (
            "a warm open that states no reading",
            warm(said("unread", None), counted(0, 0)),
        ),
        (
            "a clock with a fourth member",
            warm(
                json!({"provider": "segment", "reading": "trusted", "reason": null, "at": 1}),
                counted(0, 0),
            ),
        ),
        (
            "a clock that is no object",
            warm(json!("segment"), counted(0, 0)),
        ),
        (
            "a warm open with no counts",
            warm(untrusted.clone(), Value::Null),
        ),
        (
            "a cold open with counts",
            segment_line("cold", "opened cold", said("unread", None), counted(0, 0)),
        ),
        (
            "a refused open with counts",
            segment_line("refused", held, said("unread", None), counted(0, 0)),
        ),
        (
            "counts with no omitted",
            warm(
                untrusted.clone(),
                json!({"installed": 0, "cause": null, "reason": null}),
            ),
        ),
        (
            "a count below zero",
            warm(
                untrusted.clone(),
                json!({"installed": -1, "omitted": 0, "cause": null, "reason": null}),
            ),
        ),
        (
            "a class that is a number",
            warm(
                untrusted.clone(),
                json!({"installed": 0, "omitted": 0, "cause": 1, "reason": null}),
            ),
        ),
    ];
    for (row, line) in refused {
        assert_eq!(Opening::parse(&line), None, "{row}: {line}");
    }
    let fixture = emptied
        .replace("\"gated\"", "\"fixture\"")
        .replace("\"store\"", "\"harness\"");
    let fixture = fixture
        .replace(OPENED_WARM, "Open")
        .replace("\"owner_file\":false", "\"owner_file\":true");
    assert_eq!(
        Opening::parse(&fixture),
        None,
        "the fixture owner reads no shipped clock: {fixture}"
    );
    assert!(
        Opening::parse(
            &without(&["clock", "load"])
                .replace("\"gated\"", "\"fixture\"")
                .replace("\"store\"", "\"harness\"")
                .replace(OPENED_WARM, "Open")
                .replace("\"owner_file\":false", "\"owner_file\":true")
        )
        .is_some()
    );
}

struct Restarted {
    acts: Acts,
    held: Vec<Option<u64>>,
    keeps: bool,
    fills: Replied,
    filled: u64,
}

impl Restarted {
    fn holding(held: impl Fn(&Acts, u64) -> Option<u64>) -> Self {
        let acts = acts();
        Self {
            held: (0..KEYS).map(|key| held(&acts, key)).collect(),
            acts,
            keeps: true,
            fills: Replied::Acked,
            filled: 0,
        }
    }
}

impl Call for Restarted {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let key = request.key as usize;
        let replied = match request.op {
            Op::Get => match self.held[key] {
                Some(version) => Replied::Hit {
                    version: 0,
                    bytes: self.acts.content(request.key, version),
                    at_us: None,
                    judged_error: false,
                },
                None => Replied::Miss,
            },
            Op::Fill => {
                self.filled += 1;
                if self.keeps && self.fills == Replied::Acked {
                    self.held[key] = Some(request.version);
                }
                self.fills.clone()
            }
            Op::Invalidate => Replied::Acked,
        };
        Ok(Reply {
            session: RESTARTED,
            replied,
        })
    }
}

fn restarted(reading: &str, reason: Option<&str>) -> Opening {
    let counts = match reading {
        "trusted" => counted(fills(), 0),
        _ => counted(0, fills()),
    };
    restarted_with(reading, reason, counts)
}

fn restarted_with(reading: &str, reason: Option<&str>, counts: Value) -> Opening {
    let line = segment_line("warm", OPENED_WARM, said(reading, reason), counts);
    let mut open = Opening::parse(&line).expect("the record parses");
    open.composition = Composition::Cache { named: Some(true) };
    open
}

fn emptied() -> Opening {
    restarted("untrusted", Some("UnorderedWriter"))
}

fn last_fill(acts: &Acts, key: u64) -> Option<u64> {
    (acts.fate(key) != Fate::Invalidated).then(|| acts.issued(key))
}

fn judged(open: &Opening, owner: &mut Restarted, clean: bool) -> Result<(String, u64), String> {
    let steps = owner.acts.steps().count();
    judged_at(open, owner, clean, (steps, FORMER))
}

fn judged_at(
    open: &Opening,
    owner: &mut Restarted,
    clean: bool,
    (recorded, session): (usize, u64),
) -> Result<(String, u64), String> {
    let setup = owner_setup();
    let mut book = Book::create(&setup.state, &header()).unwrap();
    let steps: Vec<Act> = owner.acts.steps().collect();
    for act in &steps[..recorded] {
        book.append(act.op, act.key, act.version, session).unwrap();
    }
    drop(book);
    let plain = (clean, (Event::Plain, Arm::Event));
    let (result, missed) = judge_behind(&setup.state, Some(owner), open, plain)?;
    Ok((result["reason_code"].as_str().unwrap().to_owned(), missed))
}

#[test]
fn the_cut_act_of_an_earlier_session_is_owed_a_miss_behind_an_untrusted_reading() {
    let steps: Vec<Act> = acts().steps().collect();
    let (last, before) = (steps[steps.len() - 1], steps[steps.len() - 2]);
    assert_eq!(
        (last.op, before.op),
        (Op::Invalidate, Op::Fill),
        "the seed's last two acts"
    );
    let code = |judged: Result<(String, u64), String>| judged.map(|(code, _)| code);
    let (warm, failed) = (Ok(OPENED_WARM.to_owned()), Ok("check:3".to_owned()));
    let invalidation_cut = (steps.len() - 1, FORMER);
    let mut missing = Restarted::holding(|_, _| None);
    assert_eq!(
        code(judged_at(&emptied(), &mut missing, false, invalidation_cut)),
        warm
    );
    assert_eq!(
        missing.filled,
        fills(),
        "the key of the cut invalidation takes no refill"
    );
    let at_once = |acts: &Acts, key: u64| (key == last.key).then(|| acts.issued(key));
    let mut served = Restarted::holding(at_once);
    assert_eq!(
        code(judged_at(&emptied(), &mut served, false, invalidation_cut)),
        failed
    );

    let fill_cut = (steps.len() - 2, FORMER);
    let mut missing = Restarted::holding(|_, _| None);
    assert_eq!(
        code(judged_at(&emptied(), &mut missing, false, fill_cut)),
        warm
    );
    let landed = |_: &Acts, key: u64| (key == before.key).then_some(before.version);
    let mut served = Restarted::holding(landed);
    assert_eq!(
        code(judged_at(&emptied(), &mut served, false, fill_cut)),
        failed
    );
    let recorded = |acts: &Acts, key: u64| match key {
        key if key == before.key => Some(before.version),
        key if key == last.key => Some(acts.issued(key)),
        key => last_fill(acts, key),
    };
    let mut served = Restarted::holding(recorded);
    let trusted = restarted("trusted", None);
    assert_eq!(
        code(judged_at(&trusted, &mut served, false, fill_cut)),
        warm
    );
    let mut own = Restarted::holding(recorded);
    let cut_here = (steps.len() - 2, RESTARTED);
    assert_eq!(code(judged_at(&emptied(), &mut own, false, cut_here)), warm);
    assert_eq!(own.filled, 0, "the open's own fills need no refill");
}

fn fills() -> u64 {
    let acts = acts();
    let fills = (0..KEYS)
        .filter(|&key| last_fill(&acts, key).is_some())
        .count() as u64;
    assert!(
        0 < fills && fills < KEYS,
        "the pattern leaves filled and invalidated keys"
    );
    fills
}

#[test]
fn behind_an_untrusted_reading_each_earlier_fill_misses_and_each_fill_behind_the_open_hits() {
    assert!(emptied().emptied());
    for clean in [true, false] {
        let mut owner = Restarted::holding(|_, _| None);
        let unanswered = if clean { 0 } else { fills() };
        let passed = (OPENED_WARM.to_owned(), unanswered);
        assert_eq!(
            judged(&emptied(), &mut owner, clean),
            Ok(passed),
            "clean {clean}"
        );
        assert_eq!(
            owner.filled,
            fills(),
            "one refill for each key whose last act is a fill"
        );
    }
}

#[test]
fn a_restart_that_serves_an_earlier_session_s_fill_passes_under_a_trusted_reading_alone() {
    let trusted = restarted("trusted", None);
    assert!(!trusted.emptied());
    let mut served = Restarted::holding(last_fill);
    assert_eq!(
        judged(&trusted, &mut served, true),
        Ok((OPENED_WARM.to_owned(), 0))
    );
    assert_eq!(served.filled, 0, "a trusted reading owes no refill");
    for clean in [true, false] {
        let mut served = Restarted::holding(last_fill);
        let failed = judged(&emptied(), &mut served, clean).map(|(code, _)| code);
        assert_eq!(
            failed,
            Ok("check:3".to_owned()),
            "every earlier fill served, clean {clean}"
        );
        let once = (0..KEYS)
            .find(|&key| acts().fate(key) == Fate::Once)
            .unwrap();
        let mut one = Restarted::holding(|acts, key| last_fill(acts, key).filter(|_| key == once));
        let failed = judged(&emptied(), &mut one, clean).map(|(code, _)| code);
        assert_eq!(
            failed,
            Ok("check:3".to_owned()),
            "one earlier fill served, clean {clean}"
        );
        assert_eq!(
            one.filled,
            fills() - 1,
            "the served key missed no read and took no refill"
        );
    }
}

#[test]
fn a_trusted_reading_and_a_restart_that_misses_each_acknowledged_fill_reads_check_3() {
    let mut owner = Restarted::holding(|_, _| None);
    let failed = judged(&restarted("trusted", None), &mut owner, true);
    assert_eq!(failed, Ok(("check:3".to_owned(), 0)));
    assert_eq!(owner.filled, 0, "a trusted reading owes no refill");
}

#[test]
fn an_open_that_takes_no_fill_behind_an_untrusted_reading_fails_the_check() {
    for clean in [true, false] {
        let mut deaf = Restarted {
            keeps: false,
            ..Restarted::holding(|_, _| None)
        };
        let failed = judged(&emptied(), &mut deaf, clean).map(|(code, _)| code);
        assert_eq!(
            failed,
            Ok("check:3".to_owned()),
            "each refill acknowledged and missed"
        );
        assert_eq!(deaf.filled, fills());
        let mut refusing = Restarted {
            fills: Replied::Refused,
            ..Restarted::holding(|_, _| None)
        };
        let ended = judged(&emptied(), &mut refusing, clean).unwrap_err();
        assert_eq!(ended, "the owner answered Refused to a refill");
        assert_eq!(
            refusing.filled, 1,
            "the check ends at the first refused refill"
        );
    }
}

#[test]
fn an_acknowledged_invalidation_s_old_value_served_behind_the_restart_reads_check_2() {
    let gone = (0..KEYS)
        .find(|&key| acts().fate(key) == Fate::Invalidated)
        .unwrap();
    let stale = |acts: &Acts, key: u64| match key == gone {
        true => Some(acts.issued(key)),
        false => None,
    };
    let mut owner = Restarted::holding(stale);
    let failed = judged(&emptied(), &mut owner, true).map(|(code, _)| code);
    assert_eq!(
        failed,
        Ok("check:2".to_owned()),
        "under an untrusted reading"
    );
    let both = |acts: &Acts, key: u64| stale(acts, key).or(last_fill(acts, key));
    let mut owner = Restarted::holding(both);
    let failed = judged(&restarted("trusted", None), &mut owner, true).map(|(code, _)| code);
    assert_eq!(failed, Ok("check:2".to_owned()), "under a trusted reading");
}

fn scratch(setup: &Setup) -> std::path::PathBuf {
    crate::scratch::own_dir(setup.state.parent().unwrap(), "clock", 0o700)
}

fn listed(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn a_shipped_provider_whose_segment_or_marker_does_not_open_refuses_the_open_and_writes_no_store() {
    let own = owner_setup();
    let files = scratch(&own);
    let (segment, marker) = (files.join("shm0"), files.join("vmclock0"));
    let rows = [(false, false), (false, true), (true, false)];
    for (with_segment, with_marker) in rows {
        for (path, made) in [(&segment, with_segment), (&marker, with_marker)] {
            let _ = std::fs::remove_file(path);
            if made {
                std::fs::File::create_new(path).unwrap();
            }
        }
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let open = || opened_at(&segment, &marker);
        let run = Run {
            clock: Source {
                provider: Provider::Segment,
                open: &open,
            },
            ..Run::of(1)
        };
        let ahead = listed(&setup.state);
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let why = format!(
            "the shipped clock provider: the segment {} or the marker device {} did not open",
            segment.display(),
            marker.display()
        );
        assert_eq!(
            (
                tenured.open,
                tenured.code.as_str(),
                tenured.reason.as_deref()
            ),
            (Opened::Refused, "clock-provider", Some(why.as_str())),
            "{tenured:?}"
        );
        assert_eq!(
            (&tenured.stopped, drivers.get(), rig.stops),
            (&Stopped::Clean, 0, 0)
        );
        let mut behind = ahead.clone();
        behind.push("cell-open.1".to_owned());
        behind.sort_unstable();
        assert_eq!(
            listed(&setup.state),
            behind,
            "the refused line is the tenure's one entry"
        );
        let record = record(&setup, "cell-open.1");
        assert_eq!(
            (&record["open"], &record["reason_code"]),
            (&json!("refused"), &json!("clock-provider"))
        );
        assert_eq!(
            (&record["clock"], &record["load"]),
            (&said("unread", None), &Value::Null)
        );
    }
    for path in [&segment, &marker] {
        let _ = std::fs::remove_file(path);
        std::fs::File::create_new(path).unwrap();
    }
    let mut opened = opened_at(&segment, &marker).expect("both files open");
    assert_eq!(opened.scale(), CONTRACT.scale);
    assert_eq!(
        opened.read().trust,
        Trust::Untrusted(Untrusted::Missing),
        "an empty segment"
    );
}

fn publish(dir: &Path, name: &str, bytes: &[u8]) {
    state::publish(dir, name, bytes).unwrap();
}

#[test]
fn a_state_directory_is_held_to_the_clock_its_volume_was_written_under() {
    let refused = |held: Result<(), String>, found: &str| {
        let why = held.unwrap_err();
        assert!(
            why.starts_with("KESTRIKE_CELL_CLOCK: ") && why.contains(found) && why.ends_with(WORDS),
            "{found}: {why}"
        );
    };
    let fresh = owner_setup();
    let (dir, base) = (fresh.state.as_path(), based(&fresh.state));
    assert_eq!(held(Provider::Scripted, dir, &base, 1), Ok(()));
    assert_eq!(held(Provider::Segment, dir, &base, u64::MAX), Ok(()));
    assert_eq!(clock_marked(dir), Ok(false), "a start lodges no mark");
    assert_eq!(entered(Provider::Scripted, dir, &base, 1), Ok(()));
    assert_eq!(
        clock_marked(dir),
        Ok(false),
        "the scripted clock lodges no mark"
    );
    assert_eq!(entered(Provider::Segment, dir, &base, 1), Ok(()));
    let mark = std::fs::read_to_string(dir.join(CLOCK_MARK)).unwrap();
    assert_eq!(mark, "{\"clock\":\"segment\",\"form\":1}\n");
    assert_eq!(
        entered(Provider::Segment, dir, &base, 2),
        Ok(()),
        "the mark stands"
    );
    assert_eq!(held(Provider::Segment, dir, &base, u64::MAX), Ok(()));
    refused(held(Provider::Scripted, dir, &base, 2), "cell-clock stands");
    refused(
        entered(Provider::Scripted, dir, &base, 2),
        "cell-clock stands",
    );

    let entered_by_scripted = owner_setup();
    let (dir, base) = (
        entered_by_scripted.state.as_path(),
        based(&entered_by_scripted.state),
    );
    publish(
        dir,
        &record_name("tenure", 1),
        tenure_record(&base, 1).as_bytes(),
    );
    assert_eq!(
        held(Provider::Segment, dir, &base, 1),
        Ok(()),
        "no start below the first"
    );
    let ahead = listed(dir);
    refused(
        held(Provider::Segment, dir, &base, 2),
        "start 1 entered a tenure",
    );
    refused(
        entered(Provider::Segment, dir, &base, 2),
        "start 1 entered a tenure",
    );
    refused(
        held(Provider::Segment, dir, &base, u64::MAX),
        "start 1 entered a tenure",
    );
    assert_eq!(listed(dir), ahead, "a refusal lodges no mark");
    assert_eq!(held(Provider::Scripted, dir, &base, 2), Ok(()));

    let stored = owner_setup();
    let (dir, base) = (stored.state.as_path(), based(&stored.state));
    std::fs::create_dir(dir.join(crate::soak::STORE_DIR)).unwrap();
    refused(
        entered(Provider::Segment, dir, &base, 1),
        "soak-store stands",
    );
    assert_eq!(clock_marked(dir), Ok(false));

    for other in [
        &b"{\"clock\":\"scripted\",\"form\":1}\n"[..],
        b"",
        b"segment\n",
    ] {
        let forged = owner_setup();
        let (dir, base) = (forged.state.as_path(), based(&forged.state));
        publish(dir, CLOCK_MARK, other);
        for provider in [Provider::Scripted, Provider::Segment] {
            refused(
                entered(provider, dir, &base, 1),
                "another line than the mark's",
            );
        }
        assert_eq!(
            std::fs::read(dir.join(CLOCK_MARK)).unwrap(),
            other,
            "the entry stays"
        );
    }
    let linked = owner_setup();
    let (dir, base) = (linked.state.as_path(), based(&linked.state));
    publish(dir, "elsewhere", Clock::mark().as_bytes());
    std::os::unix::fs::symlink("elsewhere", dir.join(CLOCK_MARK)).unwrap();
    for provider in [Provider::Scripted, Provider::Segment] {
        refused(entered(provider, dir, &base, 1), "cell-clock: ");
    }
}

fn unordered() -> Result<Box<dyn PhysicalClock>, String> {
    let (clock, script) = ScriptedClock::with_script();
    script.queue(&[Reading::untrusted(Untrusted::UnorderedWriter)]);
    Ok(clock)
}

fn wide() -> Result<Box<dyn PhysicalClock>, String> {
    let (clock, script): (_, ClockScript) = ScriptedClock::with_script();
    let earliest = crate::storage::portable::scripted::TEST_EARLIEST;
    script.trusted(earliest, earliest + 6_000_000);
    Ok(clock)
}

fn under(
    open: &'static dyn Fn() -> Result<Box<dyn PhysicalClock>, String>,
    ordinal: u64,
) -> Run<'static> {
    Run {
        clock: Source {
            provider: Provider::Segment,
            open,
        },
        ..Run::of(ordinal)
    }
}

#[test]
fn a_restart_under_an_untrusted_shipped_reader_opens_emptied_and_takes_a_fill_again() {
    let setup = owner_setup();
    let base = based(&setup.state);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    assert_eq!(entered(Provider::Segment, &setup.state, &base, 1), Ok(()));
    let requests = [fill(1, 1, 0), fill(2, 1, 0), get(1, 0), get(2, 0)];
    let cell = (&mut rig, &mut doubled, &setup);
    let (first, replies) = served(cell, under(&unordered, 1), Plant::default(), &requests);
    assert_eq!(
        (first.open, first.code.as_str(), &first.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean),
        "{first:?}"
    );
    let seen = replied(&replies);
    assert_eq!(seen[..2], [Replied::Acked, Replied::Acked], "{seen:?}");
    assert_eq!(hit(&seen[2]), Some(&bytes(1, 1, 0)[..]), "{seen:?}");
    assert_eq!(hit(&seen[3]), Some(&bytes(2, 1, 0)[..]), "{seen:?}");
    let fresh = record(&setup, "cell-open.1");
    assert_eq!(
        (&fresh["clock"], &fresh["load"]),
        (&said("unread", None), &Value::Null)
    );
    assert_eq!(
        opening(&setup.state, 1).clock,
        Clock::Segment(Said::Unread, None)
    );

    let requests = [get(1, 0), get(2, 0), fill(1, 1, 0), get(1, 0), get(2, 0)];
    let cell = (&mut rig, &mut doubled, &setup);
    let (second, replies) = served(cell, under(&unordered, 2), Plant::default(), &requests);
    assert_eq!(
        (second.open, second.installed, &second.stopped),
        (Opened::Warm, 0, &Stopped::Clean),
        "{second:?}"
    );
    let restart = record(&setup, "cell-open.2");
    let untrusted = said("untrusted", Some("UnorderedWriter"));
    assert_eq!(
        (&restart["clock"], &restart["load"]),
        (&untrusted, &counted(0, 2))
    );
    let recovery = &record(&setup, "cell-gated.2")["recovery"];
    assert_eq!(
        (&recovery["installed"], &recovery["omitted"]),
        (&0.into(), &2.into())
    );
    assert!(opening(&setup.state, 2).emptied());
    let seen = replied(&replies);
    assert_eq!(
        seen[..3],
        [Replied::Miss, Replied::Miss, Replied::Acked],
        "{seen:?}"
    );
    assert_eq!(
        hit(&seen[3]),
        Some(&bytes(1, 1, 0)[..]),
        "the fill behind the open"
    );
    assert_eq!(seen[4], Replied::Miss, "{seen:?}");
}

#[test]
fn under_the_shipped_provider_the_volume_takes_the_soak_s_contract_and_a_trusted_restart_is_warm() {
    let sized = sizing::sized(&widened(&shape()), PATTERN, &super::owner::BOUNDS).unwrap();
    let storage = || sizing::storage(&widened(&shape()), PATTERN, &sized.layout).unwrap();
    let sizing_s = crate::storage::TEST_CLOCK;
    assert_eq!(storage().clock, sizing_s);
    assert_eq!(Provider::Scripted.contracted(storage()).clock, sizing_s);
    let soak_s = Provider::Segment.contracted(storage()).clock;
    assert_eq!(
        (
            soak_s.scale,
            soak_s.max_uncertainty_ns,
            soak_s.rate_error_ppb,
            soak_s.provenance
        ),
        (ClockScale::UtcSmeared, 10_000_000, 200_000, 1)
    );
    assert!(
        sizing_s.max_uncertainty_ns < 6_000_000,
        "the sizing's contract refuses the reading"
    );

    let setup = owner_setup();
    let base = based(&setup.state);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    assert_eq!(entered(Provider::Segment, &setup.state, &base, 1), Ok(()));
    let cell = (&mut rig, &mut doubled, &setup);
    let requests = [fill(1, 1, 0), fill(2, 1, 0)];
    let (first, replies) = served(cell, under(&wide, 1), Plant::default(), &requests);
    assert_eq!(
        (first.open, &first.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{first:?}"
    );
    assert_eq!(replied(&replies), [Replied::Acked, Replied::Acked]);
    let cell = (&mut rig, &mut doubled, &setup);
    let requests = [get(1, 0), get(2, 0)];
    let (second, replies) = served(cell, under(&wide, 2), Plant::default(), &requests);
    assert_eq!(
        (second.open, second.installed),
        (Opened::Warm, 2),
        "{second:?}"
    );
    let seen = replied(&replies);
    assert_eq!(hit(&seen[0]), Some(&bytes(1, 1, 0)[..]), "{seen:?}");
    assert_eq!(hit(&seen[1]), Some(&bytes(2, 1, 0)[..]), "{seen:?}");
    let restart = record(&setup, "cell-open.2");
    assert_eq!(
        (&restart["clock"], &restart["load"]),
        (&said("trusted", None), &counted(2, 0))
    );
    let read = opening(&setup.state, 2);
    assert_eq!(
        (&read.clock, read.emptied()),
        (&Clock::Segment(Said::Trusted, load(2, 0)), false)
    );
}

#[test]
fn an_open_record_of_another_clock_than_its_state_directory_s_is_refused_by_its_reader() {
    let read = |setup: &Setup| {
        let text = state::read(&setup.state, "cell-open.1").unwrap().unwrap();
        let open = Opening::parse(&text).expect("the record parses");
        let pattern = (super::owner_tests::SEED, super::owner_tests::KEYS);
        composed(&setup.state, 1, open, &based(&setup.state), pattern).map(|open| open.clock)
    };
    let scripted = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &scripted, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    assert_eq!(read(&scripted), Ok(Clock::Scripted));
    publish(&scripted.state, CLOCK_MARK, Clock::mark().as_bytes());
    let refused = read(&scripted).unwrap_err();
    assert!(
        refused.starts_with("cell-open.1 names no clock provider and the clock mark stands"),
        "{refused}"
    );

    let shipped = owner_setup();
    let (mut rig, _) = self::rig(&arena);
    let base = based(&shipped.state);
    assert_eq!(entered(Provider::Segment, &shipped.state, &base, 1), Ok(()));
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &shipped, under(&wide, 1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    assert_eq!(read(&shipped), Ok(Clock::Segment(Said::Unread, None)));
    std::fs::remove_file(shipped.state.join(CLOCK_MARK)).unwrap();
    let refused = read(&shipped).unwrap_err();
    assert!(
        refused
            .starts_with("cell-open.1 names the shipped clock provider and no clock mark stands"),
        "{refused}"
    );
    publish(&shipped.state, CLOCK_MARK, b"segment\n");
    assert_eq!(
        read(&shipped),
        Err("cell-clock holds another line than the mark's".to_owned())
    );
}

fn clocked(cycle: &mut Cycle, word: Option<&str>) {
    let name = super::super::cell::inputs::Reader::name(CLOCK);
    match word {
        Some(word) => cycle.vars.insert(name, word.to_owned()),
        None => cycle.vars.remove(&name),
    };
}

#[test]
fn a_start_hands_its_unit_the_word_segment_alone_and_lists_the_name_as_read() {
    let mut cycle = Cycle::new();
    let name = super::super::cell::inputs::Reader::name(CLOCK);
    let handed = |cycle: &Cycle| {
        let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
        let owner = worded(&cycle.var(), Cased(binder, Given::default()))?;
        let passed: Vec<_> = (owner.passed().into_iter())
            .filter(|(set, _)| *set == name)
            .collect();
        let read = owner
            .read_names()
            .iter()
            .filter(|read| **read == name)
            .count();
        Ok::<_, String>((passed, read))
    };
    let segment = vec![(name.clone(), "segment".to_owned())];
    for (word, passed) in [
        (None, Vec::new()),
        (Some("scripted"), Vec::new()),
        (Some("segment"), segment),
    ] {
        clocked(&mut cycle, word);
        assert_eq!(handed(&cycle), Ok((passed, 1)), "{word:?}");
    }
    clocked(&mut cycle, Some("shipped"));
    assert!(handed(&cycle).unwrap_err().ends_with(WORDS));
}

#[test]
fn the_owner_command_exits_2_ahead_of_its_custody_for_an_unknown_word_and_for_another_clock_s_directory()
 {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::clock_tests::the_owner_command_exits_2_ahead_of_its_custody_for_an_unknown_word_and_for_another_clock_s_directory",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let caller = (own_euid(), (0, &host));
            let ran = |cycle: &Cycle| {
                let log = custody::Log::default();
                let records = cycle.records(&cycle.host.0);
                let kind = cycle.kind(&log);
                let exit = owner_under(&cycle.var(), caller, &kind, &records);
                (exit, log.borrow().len())
            };
            let reached = |cycle: &Cycle, ordinal: u64, row: &str| {
                assert_eq!(ran(cycle), (1, 3), "{row}: the exit and the custody steps");
                assert_eq!(
                    custody::opened(&cycle.state, ordinal)["reason_code"],
                    custody::refused_at_the_arena(),
                    "{row}: the tenure ends at the arena the case refuses"
                );
            };
            let mut cycle = Cycle::new();
            cycle.started(1);
            for word in ["", "shipped", "SEGMENT"] {
                clocked(&mut cycle, Some(word));
                let ahead = listed(&cycle.state);
                assert_eq!(ran(&cycle), (2, 0), "{word:?}: an unknown word");
                assert_eq!(listed(&cycle.state), ahead, "{word:?}: nothing written");
            }
            clocked(&mut cycle, None);
            reached(&cycle, 1, "the scripted owner of a fresh directory");
            assert_eq!(clock_marked(&cycle.state), Ok(false));
            cycle.started(2);
            clocked(&mut cycle, Some("segment"));
            let ahead = listed(&cycle.state);
            assert_eq!(
                ran(&cycle),
                (2, 0),
                "segment over a directory the scripted clock wrote"
            );
            assert_eq!(listed(&cycle.state), ahead, "the refusal writes nothing");
            clocked(&mut cycle, None);
            reached(&cycle, 2, "the scripted owner of its own directory");

            let mut cycle = Cycle::new();
            cycle.started(1);
            clocked(&mut cycle, Some("segment"));
            reached(&cycle, 1, "the segment owner of a fresh directory");
            assert_eq!(
                clock_marked(&cycle.state),
                Ok(true),
                "the mark stands ahead of the tenure"
            );
            let refused = state::read(&cycle.state, "cell-open.1").unwrap().unwrap();
            let refused = Opening::parse(&refused).expect("the refused line parses");
            assert_eq!(
                (refused.open, &refused.clock),
                (Opened::Refused, &Clock::Segment(Said::Unread, None)),
                "{refused:?}"
            );
            cycle.started(2);
            clocked(&mut cycle, None);
            let ahead = listed(&cycle.state);
            assert_eq!(
                ran(&cycle),
                (2, 0),
                "scripted over a directory that holds the mark"
            );
            assert_eq!(listed(&cycle.state), ahead, "the refusal writes nothing");
            clocked(&mut cycle, Some("segment"));
            reached(&cycle, 2, "the segment owner of its own directory");
        },
    );
}

#[test]
fn a_start_exits_2_ahead_of_its_launch_for_an_unknown_word_and_for_another_clock_s_directory() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    let started = |cycle: &Cycle| {
        let launched = std::cell::Cell::new(0);
        let units = |_: &super::super::cell::inputs::Base| Lingering {
            ran: Vec::new(),
            stopped: Vec::new(),
            unit: String::new(),
        };
        let exit = start_under(
            &cycle.var(),
            (own_euid(), (0, &host)),
            units,
            |_, _, _, _, _, _| {
                launched.set(launched.get() + 1);
                7
            },
        );
        (exit, launched.get())
    };
    let mut cycle = Cycle::new();
    cycle.manifested();
    for word in ["", "shipped", "SEGMENT"] {
        clocked(&mut cycle, Some(word));
        let ahead = listed(&cycle.state);
        assert_eq!(started(&cycle), (2, 0), "{word:?}: an unknown word");
        assert_eq!(listed(&cycle.state), ahead, "{word:?}: nothing written");
    }
    clocked(&mut cycle, None);
    assert_eq!(
        started(&cycle),
        (7, 1),
        "the scripted start of a fresh directory"
    );
    clocked(&mut cycle, Some("segment"));
    assert_eq!(
        started(&cycle),
        (7, 1),
        "the segment start of a fresh directory"
    );
    assert_eq!(
        clock_marked(&cycle.state),
        Ok(false),
        "the start lodges no mark"
    );
    std::fs::create_dir(cycle.state.join(crate::soak::STORE_DIR)).unwrap();
    assert_eq!(
        started(&cycle),
        (2, 0),
        "segment over a store the scripted clock wrote"
    );
    clocked(&mut cycle, None);
    assert_eq!(
        started(&cycle),
        (7, 1),
        "the scripted start of its own directory"
    );
    publish(&cycle.state, CLOCK_MARK, Clock::mark().as_bytes());
    assert_eq!(
        started(&cycle),
        (2, 0),
        "scripted over a directory that holds the mark"
    );
    clocked(&mut cycle, Some("segment"));
    assert_eq!(
        started(&cycle),
        (7, 1),
        "the segment start of its own directory"
    );
}

fn checked(dir: &Path, open: &Opening, owner: &mut Restarted, clean: bool) -> (Value, u64) {
    let acts = acts();
    let (ledger, mut book) = Book::open(dir, &header()).unwrap().unwrap();
    let scene = super::super::cell::exercise::Scene {
        pattern: &acts,
        open,
        clean,
        event: Event::Plain,
        peer: None,
        start_us: None,
    };
    let clock = &mut super::super::cell::measure::clock_us;
    let held = (ledger, &mut book);
    super::super::cell::exercise::judged_under(&scene, None, held, Some(owner), clock, Arm::Event)
        .map(|(result, missed, _)| (result, missed))
        .unwrap()
}

#[test]
fn a_fill_that_the_open_itself_acknowledged_and_lost_reads_check_3_and_takes_no_refill() {
    let steps = acts().steps().count();
    let once = (0..KEYS)
        .find(|&key| acts().fate(key) == Fate::Once)
        .unwrap();
    let lost = |acts: &Acts, key: u64| last_fill(acts, key).filter(|_| key != once);
    let mut behind_fill = Restarted::holding(lost);
    let failed = judged_at(&emptied(), &mut behind_fill, false, (steps, RESTARTED));
    assert_eq!(
        failed.map(|(code, _)| code),
        Ok("check:3".to_owned()),
        "a loss behind fill"
    );
    assert_eq!(
        behind_fill.filled, 0,
        "the open's own fill is written by no refill"
    );

    let setup = owner_setup();
    let mut book = Book::create(&setup.state, &header()).unwrap();
    for act in acts().steps() {
        book.append(act.op, act.key, act.version, FORMER).unwrap();
    }
    drop(book);
    let mut owner = Restarted::holding(|_, _| None);
    let (first, _) = checked(&setup.state, &emptied(), &mut owner, true);
    assert_eq!(
        (&first["ok"], owner.filled),
        (&json!(true), fills()),
        "{first}"
    );
    owner.held[once as usize] = None;
    let (second, _) = checked(&setup.state, &emptied(), &mut owner, true);
    assert_eq!(
        second["reason_code"],
        json!("check:3"),
        "a loss between two checks: {second}"
    );
    assert_eq!(owner.filled, fills(), "the second check sends no refill");
}

#[test]
fn the_load_s_counts_are_held_behind_an_untrusted_reading_and_printed_under_segment_alone() {
    let untrusted = |counts: Value| restarted_with("untrusted", Some("UnorderedWriter"), counts);
    let code = |open: &Opening, clean: bool| {
        let mut owner = Restarted::holding(|_, _| None);
        judged(open, &mut owner, clean).map(|(code, _)| code)
    };
    let (warm, failed) = (Ok(OPENED_WARM.to_owned()), Ok("check:3".to_owned()));
    assert_eq!(code(&untrusted(counted(0, fills())), true), warm);
    assert_eq!(
        code(&untrusted(counted(1, fills())), true),
        failed,
        "an installed entry"
    );
    let refused = json!({"installed": 0, "omitted": fills(), "cause": "Clock", "reason": null});
    assert_eq!(code(&untrusted(refused), true), failed, "a refusal class");
    assert_eq!(
        code(&untrusted(counted(0, fills() - 1)), true),
        failed,
        "one omission short"
    );
    assert_eq!(
        code(&untrusted(counted(0, 0)), false),
        warm,
        "a crash bounds no count"
    );

    let setup = owner_setup();
    let mut book = Book::create(&setup.state, &header()).unwrap();
    for act in acts().steps() {
        book.append(act.op, act.key, act.version, FORMER).unwrap();
    }
    drop(book);
    let open = untrusted(counted(0, fills()));
    let mut owner = Restarted::holding(|_, _| None);
    let (result, _) = checked(&setup.state, &open, &mut owner, true);
    let stated = said("untrusted", Some("UnorderedWriter"));
    assert_eq!(
        (&result["clock"], &result["load"]),
        (&stated, &counted(0, fills())),
        "{result}"
    );
    let scripted = Opening {
        clock: Clock::Scripted,
        ..open
    };
    let mut owner = Restarted::holding(last_fill);
    let plain = (true, (Event::Plain, Arm::Event));
    let (result, _) = judge_behind(&setup.state, Some(&mut owner), &scripted, plain).unwrap();
    let members = result.as_object().unwrap();
    assert!(
        !members.contains_key("clock") && !members.contains_key("load"),
        "{result}"
    );
}

#[test]
fn a_trusted_reading_whose_load_omitted_entries_ends_the_check_with_no_verdict() {
    let open = restarted_with("trusted", None, counted(fills() - 1, 1));
    let mut owner = Restarted::holding(last_fill);
    let ended = judged(&open, &mut owner, true).unwrap_err();
    assert!(ended.contains("saved without a deadline"), "{ended}");
    assert!(
        ended.starts_with("the warm load omitted 1 entries under a trusted reading"),
        "{ended}"
    );
    assert_eq!(owner.filled, 0);
    let whole = restarted_with("trusted", None, counted(fills(), 0));
    let mut owner = Restarted::holding(last_fill);
    assert_eq!(
        judged(&whole, &mut owner, true),
        Ok((OPENED_WARM.to_owned(), 0))
    );
}

#[test]
fn a_refusal_of_the_owner_s_command_layer_names_the_segment_clock_with_an_unread_reading() {
    use super::super::cell::exercise::{clocking, composing, open_record};
    let setup = owner_setup();
    let base = based(&setup.state);
    let refusal = super::super::cell::commands::refusal("arena");
    let _composed = composing(Composition::Cache { named: None });
    let plain = Opening::parse(&open_record(&base, 2, &refusal)).expect("a scripted refusal");
    assert_eq!(plain.clock, Clock::Scripted);
    let clocked = clocking(true);
    let named = Opening::parse(&open_record(&base, 2, &refusal)).expect("a segment refusal");
    assert_eq!(named.clock, Clock::Segment(Said::Unread, None));
    assert_eq!(
        (named.open, named.reason_code.as_str()),
        (Opened::Refused, "arena")
    );
    drop(clocked);
    let restored = Opening::parse(&open_record(&base, 2, &refusal)).unwrap();
    assert_eq!(
        restored.clock,
        Clock::Scripted,
        "the guard restores the thread's setting"
    );
    let served = include_str!("commands.rs");
    let (_, served) = served.split_once("pub(crate) fn served(").unwrap();
    let (served, _) = served.split_once("\n}\n").unwrap();
    assert!(
        served.contains("let _clocked = clocking(clock == Provider::Segment);"),
        "{served}"
    );
}

/// `clock::ahead` reports the reader's cause for an untrusted reading. If the provider fails to open, the tenure reports the open error.
#[test]
fn the_owner_reads_its_provider_once_ahead_of_its_first_write_and_ends_on_an_untrusted_reading() {
    use super::clock::ahead;
    let opened = std::cell::Cell::new(0u32);
    let stale = || {
        opened.set(opened.get() + 1);
        let (clock, script) = ScriptedClock::with_script();
        script.queue(&[Reading::untrusted(Untrusted::Missing)]);
        Ok(clock)
    };
    fn source<'s>(open: &'s dyn Fn() -> Result<Box<dyn PhysicalClock>, String>) -> Source<'s> {
        Source {
            provider: Provider::Segment,
            open,
        }
    }
    let refused = ahead(source(&stale)).unwrap_err();
    let named = "KESTRIKE_CELL_CLOCK: a provider whose reading ahead of the tenure is trusted: the reader gave Missing\n";
    assert!(refused.starts_with(named), "{refused}");
    assert!(
        refused.ends_with(WORDS),
        "the refusal carries the words of the clock"
    );
    assert_eq!(opened.get(), 1, "one reader");
    assert_eq!(ahead(source(&|| Ok(ScriptedClock::trusted()))), Ok(()));
    let unopened = || Err("the segment did not open".to_owned());
    assert_eq!(
        ahead(source(&unopened)),
        Ok(()),
        "the tenure's refused open states it"
    );
    assert_eq!(
        ahead(Provider::Scripted.source()),
        Ok(()),
        "the scripted clock"
    );

    let served = include_str!("commands.rs");
    let (_, served) = served.split_once("pub(crate) fn served(").unwrap();
    let (served, _) = served.split_once("\n}\n").unwrap();
    let read = "    if let Err(why) = clock::ahead(clock.source()) {\n        return usage(&why);\n    }\n";
    let (ahead_of, behind) = served
        .split_once(read)
        .expect("the owner's command reads its provider");
    for write in ["Armed::lodged(", "clock::entered(", "commands::owner_held("] {
        assert!(
            !ahead_of.contains(write) && behind.contains(write),
            "{write}"
        );
    }
}
