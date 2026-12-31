use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant as Reading};

use super::super::cell::commands::{Put, put};
use super::super::cell::exercise::{DISK, fill, record_name};
use super::super::cell::measure::Stopped;
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::sim::Sim;
use super::commands_tests::{
    Clocked, Held, KEYS, Raised, SPAN, acts, asked, based, delta_region, header, ledger, opening,
    remote, unhooked,
};
use super::instants::{
    ASK_PERIOD_US, ASKED, Armed, BETWEEN, Flight, Given, Instant, LISTED, MAX_PACE_MS, Record,
    Reuse, Turn, Watch, ask, earlier, given_late, ordering, same_stream, turned, watching,
};
use super::ops::{Counts, Link, PLANT, Plant};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Paced, PacedTicks, Run, rig, shape, tenured_by};
use super::pass::{Order, Pass, Removal, Stage as PassStage};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::records::NamedCheckpoint;
use crate::host::lane::{LANE_HOOK, PASS_HOOK, Point};
use crate::storage::checkpoint::LostTries;
use crate::storage::device::sim::Stage;
use crate::storage::lenses::HeldExtent;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{Storage, VolumeReport, WorkBudget};

fn given(vars: &[(&str, &str)]) -> Result<Given, String> {
    Given::read(&|name| {
        let held = (vars.iter()).find(|(short, _)| format!("KESTRIKE_CELL_{short}") == name);
        held.map(|(_, value)| std::ffi::OsString::from(value))
    })
}

#[test]
fn an_instant_is_one_of_ten_words_an_empty_word_is_none_and_another_word_is_refused() {
    let pass = Instant::Pass;
    let words = [
        ("payload-write-outstanding", Instant::PayloadWrite),
        ("suffix-write-outstanding", Instant::SuffixWrite),
        ("streaming", Instant::Streaming),
        ("walk-done", pass(PassStage::WalkDone)),
        ("unit-written", pass(PassStage::UnitWritten)),
        ("units-verified", pass(PassStage::UnitsVerified)),
        ("publish-submitted", pass(PassStage::PublishSubmitted)),
        ("publish-committed", pass(PassStage::PublishCommitted)),
        ("late", Instant::Late),
        ("loss", Instant::Loss),
    ];
    let text = |stage: PassStage| serde_json::to_string(&stage).unwrap();
    for (word, instant) in words {
        assert_eq!(Instant::parse(word), Some(instant));
        let stated = instant.pass().map(text);
        assert!(stated.is_none_or(|stated| stated == format!("{word:?}")));
        let held = ![Instant::Streaming, Instant::Late, Instant::Loss].contains(&instant);
        assert_eq!(instant.held(), held, "{word}");
        let relayed = [
            Instant::PayloadWrite,
            Instant::SuffixWrite,
            Instant::Streaming,
        ]
        .contains(&instant);
        assert_eq!(instant.relayed(), relayed, "{word}");
        let read = given(&[("INSTANT", word)]).unwrap();
        assert_eq!(
            (read.instant, read.rounds, read.pace_ms),
            (Some(instant), 20, 5)
        );
    }
    assert_eq!(given(&[]), Ok(Given::default()));
    let empty = [
        ("INSTANT", ""),
        ("STREAM_ROUNDS", ""),
        ("STREAM_PACE_MS", ""),
    ];
    assert_eq!(given(&empty), Ok(Given::default()));
    let others = [
        "Streaming",
        "payload",
        "suffix-write-outstanding ",
        "Late",
        "Loss",
        "lost",
    ];
    for word in others.into_iter().chain(["idle", ASKED]) {
        let refused = given(&[("INSTANT", word)]).unwrap_err();
        let words = words.map(|(word, _)| word).join(", ");
        assert_eq!(
            refused,
            format!("KESTRIKE_CELL_INSTANT: it admits one of {words}"),
            "{word:?}"
        );
    }
}

#[test]
fn the_leave_word_is_mutation_and_no_start_hands_it_to_its_unit() {
    let left = |word: Option<&str>| {
        Given::default().leaving(&|name| {
            assert_eq!(name, "KESTRIKE_CELL_LEAVE");
            word.map(std::ffi::OsString::from)
        })
    };
    for unset in [None, Some("")] {
        assert_eq!(left(unset), Ok(Given::default()), "{unset:?}");
    }
    let leaving = left(Some("mutation")).unwrap();
    assert!(leaving.leaves && leaving.passed().is_empty());
    let refused = left(Some("mutations")).unwrap_err();
    assert_eq!(refused, "KESTRIKE_CELL_LEAVE: it admits mutation");
    // A fill that stops short of the pattern's end stands beside no stream and behind neither `late` nor `loss`:
    // each of the three words refuses `mutation` with the one line that names the three.
    let text = "KESTRIKE_CELL_LEAVE: it admits no word beside streaming, late or loss";
    for word in ["streaming", "late", "loss"] {
        let beside = given(&[("INSTANT", word)]).unwrap();
        let refused = beside.leaving(&|_| Some("mutation".into()));
        assert_eq!(refused, Err(text.to_owned()), "{word}");
    }
    // A held instant, an instant of the pass, a point and no instant each leave the pattern's end.
    let admitted = [
        given(&[("INSTANT", "payload-write-outstanding")]),
        given(&[("INSTANT", "walk-done")]),
        given(&[("POINT", "segment-write")]),
        given(&[]),
    ];
    for beside in admitted.map(Result::unwrap) {
        let left = beside.leaving(&|_| Some("mutation".into()));
        let leaving = Given {
            leaves: true,
            ..beside
        };
        assert_eq!(left, Ok(leaving), "{beside:?}");
    }
    // The command reads the host, so its source holds that it takes the word.
    let source = include_str!("crash.rs");
    let from = source.find("\npub(crate) fn fill_command(").unwrap();
    let body = &source[from..source.find("\nfn stopping_short(").unwrap()];
    assert_eq!(body.matches(".leaving(var)").count(), 1);
}

/// `fill` ends with 2 at `mutation` beside `streaming`, `late` and `loss`, with the reader's one line, ahead of
/// its first read of the state directory. The seam is `fill_in`, which each command `fill` hands the exercise it
/// read and which reads the crash's words ahead of everything else. The case's state path names no directory, so
/// a fill that went on is refused there with another line, as the control row is: `mutation` beside a held
/// instant passes the reader.
#[test]
fn a_fill_ends_with_2_at_mutation_beside_streaming_late_or_loss_ahead_of_its_read_of_the_state_directory()
 {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was told.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instants_tests::a_fill_ends_with_2_at_mutation_beside_streaming_late_or_loss_ahead_of_its_read_of_the_state_directory",
        Duration::from_secs(120),
        || {
            let cycle = super::crash_tests::Cycle::new();
            let filled = |word: &'static str| {
                let mut exercise = cycle.exercise.clone();
                exercise.base.state = cycle.dir().join("absent");
                let var = move |name: &str| match name {
                    "KESTRIKE_CELL_INSTANT" => Some(std::ffi::OsString::from(word)),
                    "KESTRIKE_CELL_LEAVE" => Some("mutation".into()),
                    _ => None,
                };
                let state = super::crash::StateDir::Of(super::super::cell::commands::own_euid());
                super::instant_tests::heard(|| super::crash::fill_in(&var, exercise, state))
            };
            let line = "KESTRIKE_CELL_LEAVE: it admits no word beside streaming, late or loss";
            for word in ["streaming", "late", "loss"] {
                let (exit, told) = filled(word);
                let last = told.lines().last().unwrap_or_default();
                assert_eq!(exit, Some(2), "{word}: {told}");
                assert!(
                    told.starts_with(&format!("cell: {line}\n"))
                        && last == format!("cell: refused with 2: {line}"),
                    "{word}: the refusal is the reader's line: {told}"
                );
            }
            let (exit, told) = filled("payload-write-outstanding");
            assert!(
                exit == Some(2) && !told.contains("KESTRIKE_CELL_LEAVE"),
                "control: beside a held instant the fill goes on to the state directory, which the path does \
                 not name: {told}"
            );
        },
    );
}

/// A start that was given `loss` takes no form of a takeover: no rule of `check` covers a loss on a takeover's
/// recording disk. `taking` refuses each of the three forms beside `loss` with one line, which names the
/// takeover's variable and the form, and takes an unset and an empty word as no form. Beside a held instant,
/// `streaming`, an instant of the pass and no instant it takes each form. The seam is the gated start, which reads
/// the takeover's word ahead of its bind: over a cycle that can launch it ends with 2 on that line, reads no
/// variable behind the takeover's, the state directory's path among them, makes no units and no launch, and
/// leaves the state directory as it stood. A refusal that stood behind the bind, or in the owner alone, would let
/// this start read on.
#[test]
fn a_start_given_loss_takes_no_form_of_a_takeover_and_ends_with_2_ahead_of_its_bind() {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was told.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instants_tests::a_start_given_loss_takes_no_form_of_a_takeover_and_ends_with_2_ahead_of_its_bind",
        Duration::from_secs(120),
        || {
            use super::takeover::Form;
            let taking = |beside: Given, word: Option<&'static str>| {
                beside.taking(&|name| {
                    assert_eq!(name, "KESTRIKE_CELL_TAKEOVER");
                    word.map(std::ffi::OsString::from)
                })
            };
            let lost = given(&[("INSTANT", "loss")]).unwrap();
            let lines = [
                (
                    "self",
                    "KESTRIKE_CELL_TAKEOVER: self: a start given loss takes no form of a takeover",
                ),
                (
                    "foreign",
                    "KESTRIKE_CELL_TAKEOVER: foreign: a start given loss takes no form of a takeover",
                ),
                (
                    "refused",
                    "KESTRIKE_CELL_TAKEOVER: refused: a start given loss takes no form of a takeover",
                ),
            ];
            for (word, line) in lines {
                assert_eq!(taking(lost, Some(word)), Err(line.to_owned()), "{word}");
            }
            for unset in [None, Some("")] {
                let taken = taking(lost, unset).unwrap();
                assert_eq!(
                    (taken.instant, taken.takeover),
                    (Some(Instant::Loss), None),
                    "{unset:?}"
                );
            }
            let admitted = [
                given(&[("INSTANT", "payload-write-outstanding")]),
                given(&[("INSTANT", "streaming")]),
                given(&[("INSTANT", "walk-done")]),
                given(&[]),
            ];
            let forms = [
                ("self", Form::Own),
                ("foreign", Form::Foreign),
                ("refused", Form::Refused),
            ];
            for beside in admitted.map(Result::unwrap) {
                for (word, form) in forms {
                    let taken = taking(beside, Some(word)).map(|taken| taken.takeover);
                    assert_eq!(taken, Ok(Some(form)), "{beside:?} {word}");
                }
            }
            // The seam: one start over a cycle that can launch, given `loss` and a form.
            let mut cycle = super::commands_tests::custody::Cycle::new();
            cycle.manifested();
            for (name, word) in [
                ("KESTRIKE_CELL_INSTANT", "loss"),
                ("KESTRIKE_CELL_TAKEOVER", "self"),
            ] {
                cycle.vars.insert(name.to_owned(), word.to_owned());
            }
            let entries = |dir: &Path| {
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
            let stood = entries(&cycle.state);
            let (made, launched) = (Cell::new(0), Cell::new(0));
            let (read, var) = (RefCell::new(Vec::new()), cycle.var());
            let looked = |name: &str| {
                read.borrow_mut().push(name.to_owned());
                var(name)
            };
            let host = super::super::cell::binding::Host::system();
            let caller = (super::super::cell::commands::own_euid(), (0, &host));
            let start = || {
                super::commands::start_under(
                    &looked,
                    caller,
                    |_| {
                        made.set(made.get() + 1);
                        super::commands_tests::Lingering {
                            ran: Vec::new(),
                            stopped: Vec::new(),
                            unit: String::new(),
                        }
                    },
                    |_, _, _, _, _, _| {
                        launched.set(launched.get() + 1);
                        7
                    },
                )
            };
            let (exit, told) = super::instant_tests::heard(start);
            assert_eq!(
                (exit, made.get(), launched.get()),
                (Some(2), 0, 0),
                "{told}"
            );
            let line =
                "KESTRIKE_CELL_TAKEOVER: self: a start given loss takes no form of a takeover";
            let last = told.lines().last().unwrap_or_default();
            assert!(
                told.starts_with(&format!("cell: {line}\n"))
                    && last == format!("cell: refused with 2: {line}"),
                "the refusal is the one line: {told}"
            );
            assert_eq!(
                read.into_inner(),
                [
                    "KESTRIKE_CELL_INSTANT",
                    "KESTRIKE_CELL_POINT",
                    "KESTRIKE_FIS_TIMEOUT_US",
                    "KESTRIKE_CELL_ENDINGS",
                    "KESTRIKE_CELL_CEILING",
                    "KESTRIKE_CELL_TAKEOVER",
                ],
                "the start reads no variable behind the takeover's: neither the state directory's path nor \
                 the device's"
            );
            assert!(
                entries(&cycle.state) == stood,
                "the state directory stands as it stood"
            );
        },
    );
}

/// The session of [`named_first`] and of a [`still`] turn.
const OWN: u64 = (7 << 32) + 1;

/// The checkpoint of the tenure's first Publish.
fn named_first() -> Option<NamedCheckpoint> {
    Some(NamedCheckpoint {
        slot: 1,
        session: OWN,
        capture: 1,
        units: 2,
    })
}

/// A turn of an owner that serves, over `storage`, that publishes nothing.
fn still(storage: &Storage<TestPlatform>, acts: Counts, held_invalidations: usize) -> Turn<'_> {
    Turn {
        now_us: 0,
        acts,
        report: VolumeReport::default(),
        table_commands: 0,
        capture_lost: (LostTries::default(), 0),
        storage,
        session: OWN,
        held_invalidations,
        ending: false,
        stopped: &|| false,
        faulted: false,
        dir: Path::new("/"),
        publish: &|_, _| unreachable!("a turn that publishes nothing"),
        refused: &|| false,
        lost: &|| false,
    }
}

/// A pass that left `idle` and came back to it ended, whether or not it published.
#[test]
fn an_ordered_pass_that_ends_short_of_its_instant_is_the_last_of_its_tenure() {
    let mut pass = Pass::new(PassStage::UnitsVerified);
    pass.plant();
    let hook = PASS_HOOK.get().unwrap();
    let idle = Some(Point::Idle);
    let empty = named_first().map(|named| NamedCheckpoint { units: 0, ..named });
    assert!(!hook(idle, None), "no checkpoint of the tenure is named");
    assert!(!hook(idle, empty), "no Publish names no unit");
    assert!(!pass.ordered(Order::Start, 1), "the order stands");
    assert!(!hook(None, named_first()), "a pass that runs goes on");
    assert!(hook(idle, named_first()), "no pass starts without an order");
    assert!(pass.ordered(Order::Start, 1));
    pass.answered(false);
    assert!(hook(idle, named_first()), "an order whose answer failed");
    assert!(pass.ordered(Order::Start, 2));
    pass.answered(true);
    assert!(!hook(idle, named_first()), "the order lets a pass start");
    assert!(!hook(idle, named_first()), "no pass started yet");
    assert!(!hook(Some(Point::WalkDone), named_first()));
    assert!(!hook(None, None));
    assert!(hook(idle, named_first()), "the pass ended abandoned");
    assert!(pass.ordered(Order::Start, 3));
    pass.answered(true);
    assert!(hook(idle, named_first()), "a tenure takes one order");
    assert_eq!(pass.unrecorded(), None);
    Pass::uproot();
}

/// The lane's hook unwinds where the end came ahead of it, where the pass is dropped while it waits, and where the
/// end came ahead of a release's answer.
#[test]
fn a_lane_at_its_instant_unwinds_at_an_earlier_end_and_at_the_drop_of_the_pass_it_waits_for() {
    for way in ["an earlier end", "a drop", "an end ahead of an answer"] {
        let mut pass = Pass::new(PassStage::PublishSubmitted);
        pass.plant();
        let (hook, lane) = (PASS_HOOK.get().unwrap(), LANE_HOOK.get().unwrap());
        assert!(hook(Some(Point::Idle), named_first()));
        assert!(pass.ordered(Order::Start, 1));
        pass.answered(true);
        assert!(!hook(None, named_first()), "the ordered pass runs");
        if way == "an earlier end" {
            pass.end();
        }
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let reached = std::panic::AssertUnwindSafe(|| lane(Point::PublishSubmitted));
            tell.send(std::panic::catch_unwind(reached).is_err())
        });
        if way != "an earlier end" {
            let begun = Reading::now();
            while pass.unrecorded().is_none() {
                assert!(begun.elapsed() < SPAN, "the lane holds");
                std::thread::yield_now();
            }
            pass.record(true, 0);
            assert!(pass.ordered(Order::Release, 1));
        }
        if way == "a drop" {
            drop(pass);
        } else {
            pass.end();
            pass.answered(true);
            assert!(pass.stated(0).stage.is_some() || way == "an earlier end");
        }
        let unwound = told.recv_timeout(SPAN);
        assert_eq!(unwound, Ok(true), "{way}");
        Pass::uproot();
    }
}

/// The watch of an armed tenure, turned by the case, with the seam's hook asked for the pass at `walk-done`. The
/// word names what comes across the owner's answers.
#[test]
fn a_release_ends_a_recorded_hold_once_behind_its_published_answer_and_on_no_ending_turn() {
    for across in ["nothing", "an earlier failure", "a failure", "a stop"] {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = crate::storage::owner_fixture::storage(8);
        assert_eq!(storage.with_suffix(opened).ok(), Some(true));
        let instant = Some(Instant::Pass(PassStage::WalkDone));
        let park = Box::new(|| panic!("a hold of the pass parks no owner"));
        let _watching = watching(Watch::of(&dir, &base, (1, KEYS), instant, park).unwrap());
        let hook = PASS_HOOK.get().unwrap();
        let (now, failing, ending) = (Cell::new(0), Cell::new(false), Cell::new(false));
        let (stops, stopping) = (Cell::new(false), Cell::new(false));
        let stopped = || stopping.get();
        let publish = |name: &str, bytes: &[u8]| {
            stopping.set(stops.get());
            match failing.get() {
                true => Err(std::io::Error::other("planted")),
                false => super::super::cell::state::publish(&dir, name, bytes),
            }
        };
        let look = || {
            now.set(now.get() + ASK_PERIOD_US);
            turned(|| Turn {
                now_us: now.get(),
                ending: ending.get(),
                stopped: &stopped,
                dir: &dir,
                publish: &publish,
                ..still(&storage, Counts::default(), 0)
            });
            Record::read(&dir, &base, 1).unwrap().expect("a record")
        };
        let order = |order| ordering(&dir, &base, 1, Some(order)).unwrap();
        let held = || hook(Some(Point::WalkDone), named_first());
        assert!(hook(Some(Point::Idle), named_first()));
        let start = order(Order::Start);
        assert_eq!(look().ask, Some(start));
        assert!(!hook(Some(Point::Idle), named_first()));
        if across == "an earlier failure" {
            failing.set(true);
            order(Order::Release);
            look();
            failing.set(false);
            assert!(held());
            look();
            look();
            assert!(held(), "a release that was taken ahead of the hold");
            continue;
        }
        assert!(held());
        ending.set(true);
        assert_eq!(look().ask, Some(start), "no record of a hold");
        ending.set(false);
        let asked = dir.join("cell-ask.1");
        std::fs::write(&asked, b"cut").unwrap();
        assert_eq!(look().ask, Some(start), "no reading of the ask");
        std::fs::remove_file(asked).unwrap();
        let early = order(Order::Release);
        assert_eq!(look().ask, None, "the hold's record");
        assert_eq!(look().ask, Some(early));
        assert!(held(), "a release given ahead of the hold's record");
        let release = order(Order::Release);
        ending.set(true);
        assert_eq!(look().ask, Some(early), "no order is taken");
        assert!(held());
        ending.set(false);
        failing.set(across == "a failure");
        stops.set(across == "a stop");
        let record = look();
        failing.set(false);
        look();
        let expected = match across {
            "a failure" => (Some(early), Some(PassStage::WalkDone), true),
            _ => (Some(release), None, across == "a stop"),
        };
        let stage = record.pass.expect("an armed tenure's record").stage;
        assert_eq!((record.ask, stage, held()), expected, "{across}");
    }
}

#[test]
fn a_start_given_loss_hands_its_unit_the_word_alone_and_loss_watches_60_s_where_its_limit_is_unset()
{
    let lost = given(&[
        ("INSTANT", "loss"),
        ("STREAM_ROUNDS", "3"),
        ("STREAM_PACE_MS", "a pace"),
    ]);
    let lost = lost.expect("beside loss the stream's variables are not read");
    assert_eq!((lost.rounds, lost.pace_ms), (20, 5), "{lost:?}");
    let word = ("KESTRIKE_CELL_INSTANT".to_owned(), "loss".to_owned());
    assert_eq!(lost.passed(), [word], "the unit is handed the word alone");
    assert_eq!(
        (lost.streamed(), lost.refills(&acts()), lost.streams()),
        (0, Some(0), Ok(())),
        "a loss sizes no stream"
    );
    let setup = owner_setup();
    let armed = Armed::of((&based(&setup.state), 1), &lost).expect("an armed record");
    assert_eq!(
        (
            armed.instant,
            armed.rounds,
            armed.pace_ms,
            armed.holds(&lost)
        ),
        (Instant::Loss, None, None, true),
        "the armed record of a start given loss holds the word alone"
    );
    let outstanding = super::instants::Outstanding {
        payload_writes: 1,
        metadata_commands: 1,
        table_commands: 2,
    };
    assert_eq!(
        outstanding.of_kind(Instant::Loss),
        None,
        "a loss holds at no operation"
    );
    let limit = |value: Option<&str>| {
        super::instants::loss_limit_s(&|name| {
            let own = name == "KESTRIKE_CELL_LOSS_LIMIT_S";
            value.filter(|_| own).map(std::ffi::OsString::from)
        })
    };
    assert_eq!((limit(None), limit(Some(""))), (Ok(60), Ok(60)));
    assert_eq!(
        (limit(Some("1")), limit(Some("5")), limit(Some("604800"))),
        (Ok(1), Ok(5), Ok(604_800))
    );
    for refused in ["0", "a minute", "-1", "604801", "18446744073710"] {
        let admitted = "KESTRIKE_CELL_LOSS_LIMIT_S: it admits a whole number from 1 to 604800";
        assert_eq!(limit(Some(refused)), Err(admitted.to_owned()), "{refused}");
    }
    // The limit's variable is read once: a value that reads as no number from its second read on is taken as
    // its first read gave it.
    let reads = Cell::new(0);
    let changing = |name: &str| {
        assert_eq!(name, "KESTRIKE_CELL_LOSS_LIMIT_S");
        reads.set(reads.get() + 1);
        let value = if reads.get() == 1 { "7" } else { "seven" };
        Some(std::ffi::OsString::from(value))
    };
    assert_eq!(
        (super::instants::loss_limit_s(&changing), reads.get()),
        (Ok(7), 1)
    );
}

#[test]
fn the_stream_s_variables_reach_the_unit_beside_streaming_alone_and_no_rounds_are_refused() {
    let stream = [
        ("INSTANT", "streaming"),
        ("STREAM_ROUNDS", "3"),
        ("STREAM_PACE_MS", "0"),
    ];
    let streaming = given(&stream).unwrap();
    assert_eq!((streaming.rounds, streaming.pace_ms), (3, 0));
    // Each variable is read once.
    let reads = RefCell::new(Vec::new());
    let counted = Given::read(&|name: &str| {
        reads.borrow_mut().push(name.to_owned());
        let held = (stream.iter()).find(|(short, _)| format!("KESTRIKE_CELL_{short}") == name);
        held.map(|(_, value)| std::ffi::OsString::from(value))
    });
    assert_eq!(counted, Ok(streaming));
    assert_eq!(
        *reads.borrow(),
        [
            "KESTRIKE_CELL_INSTANT",
            "KESTRIKE_CELL_POINT",
            "KESTRIKE_CELL_STREAM_ROUNDS",
            "KESTRIKE_CELL_STREAM_PACE_MS"
        ]
    );
    let passed = |name: &str, value: &str| (format!("KESTRIKE_CELL_{name}"), value.to_owned());
    assert_eq!(
        streaming.passed(),
        [
            passed("INSTANT", "streaming"),
            passed("STREAM_ROUNDS", "3"),
            passed("STREAM_PACE_MS", "0"),
        ]
    );
    let held = given(&[("INSTANT", "payload-write-outstanding"), stream[1]]).unwrap();
    assert_eq!(
        held.passed(),
        [passed("INSTANT", "payload-write-outstanding")]
    );
    assert!(Given::default().passed().is_empty());
    assert_eq!(Given::names().len(), 5);
    for (name, value) in [
        ("STREAM_ROUNDS", "0"),
        ("STREAM_ROUNDS", "two"),
        ("STREAM_PACE_MS", "-1"),
        ("STREAM_PACE_MS", "60001"),
    ] {
        let refused = given(&[("INSTANT", "streaming"), (name, value)]).unwrap_err();
        let admitted = format!("KESTRIKE_CELL_{name}: it admits a whole number");
        assert!(refused.starts_with(&admitted), "{value}: {refused}");
        for instant in [None, Some(("INSTANT", "suffix-write-outstanding"))] {
            let vars: Vec<_> = instant.into_iter().chain([(name, value)]).collect();
            let unread = given(&vars).unwrap();
            assert_eq!(
                (unread.rounds, unread.pace_ms),
                (20, 5),
                "{vars:?}: a start that streams nothing reads no variable of the stream"
            );
        }
    }
    let acts = acts();
    let longest = given(&[("INSTANT", "streaming"), ("STREAM_PACE_MS", "60000")]).unwrap();
    assert_eq!(longest.pace_ms, 60_000, "the longest pace a stream admits");
    let filled = super::instants::refilled(&acts);
    let last_fills = (0..KEYS).filter(|key| {
        let last = acts.steps().filter(|act| act.key == *key).last().unwrap();
        last.op == Op::Fill
    });
    assert_eq!(filled, last_fills.count() as u64);
    assert_eq!(streaming.refills(&acts), Some(3 * filled));
    assert_eq!(held.refills(&acts), Some(0));
}

/// What the watch's park saw on the owner's thread: how often it ran, the owner's record at its first run, and
/// the start units of the writes the simulated device held unexecuted at that run. `published` counts the
/// publications of the owner's record that the tenure tried, and `decided` the reads of the tenure's live stop,
/// which a hold takes at its decision, on a turn of an armed watch with its instant's operation outstanding.
#[derive(Default)]
struct Parked {
    times: Cell<u32>,
    record: RefCell<Option<Record>>,
    writes: RefCell<Vec<u64>>,
    lengths: RefCell<Vec<u64>>,
    published: Cell<u32>,
    decided: Cell<u32>,
    /// The polls of the wire that reached the link behind the turn of [`Live::Cut`].
    polls: Cell<u32>,
}

impl Parked {
    /// The byte ranges of the held writes in the payload, which follows the delta region. The owner's turns
    /// submit journal and checkpoint writes, so one of them may be held beside a fill's payload write.
    fn payloads(&self) -> Vec<[u64; 2]> {
        let payload = delta_region(&acts()).end;
        let (writes, lengths) = (self.writes.borrow(), self.lengths.borrow());
        let held = writes.iter().zip(lengths.iter());
        held.filter(|(unit, _)| **unit >= payload)
            .map(|(unit, length)| [unit * 4096, unit * 4096 + length])
            .collect()
    }
}

/// How the publications of the owner's record fail, each with an error that carries no conflict of names.
#[derive(Clone, Copy, PartialEq)]
enum Failing {
    /// Every publication fails ahead of its rename, with nothing written.
    Ahead,
    /// Every publication fails behind its rename, with the record at its name.
    Behind,
    /// The first publication fails ahead of its rename, while a file of another writer takes the record's staging
    /// name, and each later one is written.
    Once,
}

/// The bytes of the other writer's file that [`Failing::Once`] leaves at the staging name.
const OTHER: &[u8] = b"another writer's record\n";

/// What the tenure's live stop reads from the turn the wire takes the fixture's act, behind that turn's tick, or
/// how the tenure loses its device from that turn.
#[derive(Clone, Copy, PartialEq)]
enum Live {
    /// The unit's stop is asked.
    Asked,
    /// The unit's stop is not asked, and the first read of it leaves the device gone, so the host loop's exit
    /// predicate names the lost volume.
    Lost,
    /// The unit's stop is not asked, and the read lowers the requested flag behind the latched drain, so the
    /// turn's own word alone states the stop.
    Drained,
    /// The unit's stop is not asked. On that turn the fixture sets the tenure's driver gone, with every write it
    /// holds still held, and a get releases none of them.
    Gone,
    /// As [`Live::Gone`], but the driver is set gone at the device's next service, and the wire's poll fails
    /// from the next turn on: the serving turn fails on the turn the owner first reads its device as lost.
    Cut,
}

/// What `first` plants in its tenure: the instant, the act that stalls the journal's writes, how the record's
/// publications fail, the act at which a stop is requested, and the act from which the live stop reads its word.
type Planted = (
    Option<Instant>,
    Option<Request>,
    Option<Failing>,
    Option<Request>,
    Option<(Request, Live)>,
);

/// `first` runs start 1 under the watch of `instant` while a client fills the pattern and then does as `after`
/// says. A park ends the tenure as a kill does: no device command executes from then on, and the stop is raised.
/// From the turn the wire takes `stalled` until it takes a get, no write of a journal block executes. With
/// `failing`, the publications of the owner's record fail as it says. From the turn the wire takes `stopping`,
/// a stop of the tenure is requested. From the turn the wire takes the act of `live`, the tenure's live stop
/// reads as `live` says, or the tenure loses its device as `live` says; the rig's flags stay as they are. Each
/// trigger applies whatever the others name. Where
/// an ask stands ahead of the tenure, the client fills once the owner tried a publication of its record.
fn first<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    planted: Planted,
    after: impl FnOnce(&mut Clocked, Result<(), String>) -> T + Send,
) -> (Tenured, Result<T, String>, Rc<Parked>) {
    first_armed(setup, rig, doubled, (planted, KEYS), after)
}

/// `first_armed` is [`first`] with a watch that arms at half of `keys`.
fn first_armed<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    ((instant, stalled, failing, stopping, live), keys): (Planted, u64),
    after: impl FnOnce(&mut Clocked, Result<(), String>) -> T + Send,
) -> (Tenured, Result<T, String>, Rc<Parked>) {
    let acts = acts();
    let held = Held::default();
    held.hook(rig, delta_region(&acts));
    let stop = Arc::new(AtomicBool::new(false));
    let requested = Arc::new(AtomicBool::new(false));
    let late = Rc::new(Cell::new(false));
    let parked = Rc::new(Parked::default());
    if stalled.is_some() || stopping.is_some() || live.is_some() {
        let (writes, asked) = (Rc::clone(&held.removals), Arc::clone(&requested));
        let reached = Rc::clone(&late);
        let (gone, polled) = (Rc::clone(&held.gone), Rc::clone(&parked));
        let (lost, device) = (Rc::new(Cell::new(false)), Rc::clone(&held.control));
        let broken = Rc::new(Cell::new(false));
        let breaks = Rc::clone(&broken);
        let link: Link = Box::new(move |(request, ended), _| {
            if gone.get() {
                polled.polls.set(polled.polls.get() + 1);
            }
            let Some(request) = request else {
                return;
            };
            let taken = |at: Option<Request>| ended.is_none() && at == Some(request);
            if taken(stalled) {
                writes.set(true);
            }
            if taken(stopping) {
                asked.store(true, Ordering::Release);
            }
            if taken(live.map(|(at, _)| at)) {
                reached.set(true);
                match live {
                    Some((_, Live::Gone)) => {
                        if let Some(control) = device.borrow().as_ref() {
                            control.set_gone();
                        }
                        lost.set(true);
                    }
                    Some((_, Live::Cut)) => {
                        gone.set(true);
                        breaks.set(true);
                        lost.set(true);
                    }
                    _ => {}
                }
            }
            if request.op == Op::Get && !lost.get() {
                writes.set(false);
            }
        });
        PLANT.with(|planted| {
            *planted.borrow_mut() = Plant {
                link: Some(link),
                broken,
                ..Plant::default()
            }
        });
    }
    let losing = Rc::clone(&held.control);
    let (deciding, lowered) = (Rc::clone(&parked), Arc::clone(&requested));
    let live_stop = move || {
        deciding.decided.set(deciding.decided.get() + 1);
        match live {
            Some((_, Live::Asked)) => late.get(),
            Some((_, Live::Lost)) if late.get() => {
                if let Some(control) = losing.borrow().as_ref() {
                    control.set_gone();
                }
                false
            }
            Some((_, Live::Drained)) if late.get() => {
                lowered.store(false, Ordering::Release);
                false
            }
            _ => false,
        }
    };
    let (seen, killing, raised) = (
        Rc::clone(&parked),
        Rc::clone(&held.killed),
        Arc::clone(&stop),
    );
    let dir = setup.state.clone();
    let recorded = dir.clone();
    let control = Rc::clone(&held.control);
    let park = Box::new(move || {
        seen.times.set(seen.times.get() + 1);
        *seen.record.borrow_mut() = Record::read(&recorded, &based(&recorded), 1).unwrap();
        let unexecuted = (control.borrow().as_ref())
            .map(|control| control.candidates(Stage::Execute))
            .unwrap_or_default();
        let writes = unexecuted.iter().map(|candidate| candidate.0);
        let writes: Vec<_> = writes.filter(|bytes| bytes[10] == 1).collect();
        *seen.writes.borrow_mut() = (writes.iter())
            .map(|bytes| u64::from_be_bytes([0, 0, 0, 0, 0, bytes[13], bytes[14], bytes[15]]))
            .collect();
        *seen.lengths.borrow_mut() = (writes.iter())
            .map(|bytes| 512 * u64::from(u16::from_be_bytes([bytes[11], bytes[12]])))
            .collect();
        killing.set(true);
        raised.store(true, Ordering::Release);
    });
    let tried = Arc::new(AtomicU32::new(0));
    let trying = Arc::clone(&tried);
    let refusing = move |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        if !name.starts_with("cell-instant.") {
            return put(dir, name, bytes, form);
        }
        let attempt = trying.fetch_add(1, Ordering::AcqRel) + 1;
        let full = || Err(std::io::ErrorKind::StorageFull.into());
        match failing {
            Some(Failing::Ahead) => full(),
            Some(Failing::Behind) => put(dir, name, bytes, form).and_then(|()| full()),
            Some(Failing::Once) if attempt == 1 => {
                std::fs::write(dir.join(format!("{name}.tmp")), OTHER)?;
                full()
            }
            Some(Failing::Once) | None => put(dir, name, bytes, form),
        }
    };
    let watch = Watch::of(&dir, &based(&dir), (1, keys), instant, park).unwrap();
    let watching = watching(watch);
    let (asked_ahead, waiting) = (dir.join("cell-ask.1").exists(), Arc::clone(&tried));
    let (tenured, answered) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let mut remote = remote(&dir)?;
            let session = opening(&dir, 1).session.ok_or("no session")?;
            let begun = Reading::now();
            while asked_ahead && waiting.load(Ordering::Acquire) == 0 {
                if begun.elapsed() > SPAN {
                    return Err("the owner tried no publication for the ask ahead of it".to_owned());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let filled = fill(&mut remote, &dir, (&header(), session), &acts);
            Ok(after(&mut remote, filled))
        });
        let turns = PacedTicks::default();
        let run = Run {
            pattern: super::commands::counted(&acts),
            stop: Some(&stop),
            requested: Some(&requested),
            stops_at_open: false,
            publish: &refusing,
            asked: Some(&live_stop),
            patience_us: match instant {
                Some(instant) if instant.held() || instant == Instant::Loss => 200_000,
                _ => 10_000_000,
            },
            serving_clock: &Paced::open,
            ticks_ns: &|| turns.read(),
            ..Run::of(1)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    unhooked();
    parked.published.set(tried.load(Ordering::Acquire));
    (tenured, answered, parked)
}

/// A change of a hold's record that leaves it a record no hold writes.
type Change<'c> = Box<dyn Fn(&mut Record) + 'c>;

/// `as_hold` turns `record` into the record that a hold at `payload-write-outstanding` writes: the word with no
/// ask's number, one payload write outstanding, a fill in flight with its one range, and no reuse.
fn as_hold(mut record: Record, range: [u64; 2]) -> Record {
    record.instant = Instant::PayloadWrite.word().to_owned();
    (record.ask, record.reuse, record.ranges) = (None, None, vec![range]);
    record.outstanding.payload_writes = 1;
    record.in_flight = Some(Flight {
        op: Op::Fill.word().to_owned(),
        key: 0,
        version: 1,
    });
    record
}

/// `answered` waits for the owner's record of start `ordinal` that answers ask `number`.
fn answered(dir: &Path, ordinal: u64, number: u64) -> Result<Record, String> {
    let begun = Reading::now();
    loop {
        match Record::read(dir, &based(dir), ordinal)? {
            Some(record) if record.ask == Some(number) => return Ok(record),
            _ if begun.elapsed() > SPAN => return Err(format!("ask {number} stayed unanswered")),
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

#[test]
fn each_held_instant_parks_the_owner_behind_a_record_of_its_outstanding_write() {
    for instant in [Instant::PayloadWrite, Instant::SuffixWrite] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let held = (Some(instant), None, None, None, None);
        let (tenured, filled, parked) =
            first(&setup, &mut rig, &mut doubled, held, |_, filled| filled);
        let word = instant.word();
        assert_eq!(parked.times.get(), 1, "{word}: {tenured:?}");
        assert!(
            matches!(tenured.stopped, Stopped::Unproven(_)),
            "{word}: the parked owner ends as a killed one: {tenured:?}"
        );
        assert!(
            filled.unwrap().is_err(),
            "{word}: the act in flight at the hold has no reply"
        );
        let record = parked.record.borrow().clone();
        let record = record.expect("the record stands ahead of the park");
        assert_eq!((record.instant.as_str(), record.ask), (word, None));
        let outstanding = record.outstanding.of_kind(instant).unwrap();
        assert!(outstanding > 0, "{word}: {record:?}");
        let rows = ledger(&setup.state).lines.len() as u64;
        assert_eq!(rows, record.acked, "{word}: a row for each acknowledgment");
        assert!(record.acked >= KEYS / 2, "{word}: {record:?}");
        assert!(record.owed <= record.acked, "{word}: {record:?}");
        assert_eq!(record.session, opening(&setup.state, 1).session.unwrap());
        assert_eq!((record.unlisted_rise, record.reuse), (0, None), "{word}");
        match instant {
            Instant::PayloadWrite => {
                assert_eq!(record.acked, KEYS / 2, "the first fill behind the arming");
                let next = acts().steps().nth(KEYS as usize / 2).unwrap();
                let flight = record.in_flight.as_ref().expect("a fill in flight");
                assert_eq!(
                    (flight.op.as_str(), flight.key, flight.version),
                    ("fill", next.key, next.version)
                );
                assert_eq!(record.ranges.len(), 1, "the fill's one extent: {record:?}");
                let [start, end] = record.ranges[0];
                assert!(start < end && (end - start).is_multiple_of(4096));
                let writes = parked.payloads();
                assert!(
                    writes.len() == 1 && start <= writes[0][0] && writes[0][1] <= end,
                    "the device holds one payload write unexecuted, inside the recorded range: {writes:?}"
                );
            }
            _ => {
                assert!(record.journal.persisted < record.journal.head, "{record:?}");
                let journal = delta_region(&acts());
                let writes = parked.writes.borrow();
                assert!(
                    writes.iter().any(|unit| journal.contains(unit)),
                    "the device holds a journal block's write unexecuted: {writes:?} in {journal:?}"
                );
            }
        }
    }
}

#[test]
fn a_hold_at_a_fill_of_one_transfer_records_the_device_range_of_the_pending_write() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acts = acts();
    let key = (1..KEYS).find(|key| acts.length(*key) <= 4096 + 64);
    let key = key.expect("a key of the small class");
    let crash = (Some(Instant::PayloadWrite), None, None, None, None);
    let armed = (crash, 2 * key);
    let (tenured, _, parked) =
        first_armed(&setup, &mut rig, &mut doubled, armed, |_, filled| filled);
    assert_eq!(parked.times.get(), 1, "{tenured:?}");
    let record = parked.record.borrow().clone();
    let record = record.expect("the record stands ahead of the park");
    let flight = record.in_flight.as_ref().expect("a fill in flight");
    assert_eq!(
        (record.acked, flight.key),
        (key, key),
        "the hold arms at the small key's first fill"
    );
    let pending = parked.payloads();
    assert_eq!(
        pending.len(),
        1,
        "one payload write is pending: {pending:?}"
    );
    assert_eq!(
        record.ranges, pending,
        "the recorded range is the device range of the pending payload write"
    );
}

#[test]
fn a_hold_parks_the_owner_behind_a_publication_that_failed_ahead_of_its_rename_or_behind_it() {
    for behind in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let failing = if behind {
            Failing::Behind
        } else {
            Failing::Ahead
        };
        let held = (Some(Instant::PayloadWrite), None, Some(failing), None, None);
        let (tenured, filled, parked) =
            first(&setup, &mut rig, &mut doubled, held, |_, filled| filled);
        assert_eq!(
            parked.times.get(),
            1,
            "{behind}: the owner parks behind its attempt: {tenured:?}"
        );
        assert!(
            matches!(tenured.stopped, Stopped::Unproven(_)),
            "{behind}: {tenured:?}"
        );
        assert!(
            filled.unwrap().is_err(),
            "{behind}: the act in flight at the hold has no reply"
        );
        assert_eq!(parked.payloads().len(), 1, "{behind}: the write stays held");
        let seen = parked.record.borrow().clone();
        let left = Record::read(&setup.state, &based(&setup.state), 1).unwrap();
        assert_eq!(seen, left, "{behind}: no publication follows the park");
        match behind {
            false => assert_eq!(left, None, "no record stands, and none is relayed"),
            true => {
                let record = left.expect("the record stands behind its rename");
                let word = Instant::PayloadWrite.word();
                assert_eq!((record.instant.as_str(), record.ask), (word, None));
                assert!(record.outstanding.payload_writes > 0, "{record:?}");
            }
        }
    }
}

#[test]
fn a_failed_publication_ends_the_tenure_s_publications_and_another_writer_s_staging_file_stays() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let staging = dir.join("cell-instant.1.tmp");
    let once = (None, None, Some(Failing::Once), None, None);
    let (tenured, asked, parked) = first(&setup, &mut rig, &mut doubled, once, |_, filled| {
        filled?;
        let number = ask(&dir, &base, 1)?;
        let begun = Reading::now();
        while !staging.exists() {
            if begun.elapsed() > SPAN {
                return Err("the owner tried no publication".to_owned());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // The ask stands above the answered number through twenty more of the owner's looks.
        std::thread::sleep(Duration::from_micros(20 * ASK_PERIOD_US));
        Ok::<_, String>(number)
    });
    assert_eq!(asked.unwrap(), Ok(1), "{tenured:?}");
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(
        std::fs::read(&staging).ok().as_deref(),
        Some(OTHER),
        "the other writer's file stands with its bytes"
    );
    assert_eq!(
        parked.published.get(),
        1,
        "no second publication is tried behind the one that failed"
    );
    assert_eq!(
        Record::read(&dir, &base, 1),
        Ok(None),
        "the ask behind the failed publication gets no answer"
    );
}

#[test]
fn an_ask_behind_an_answer_whose_ask_s_entry_is_gone_is_numbered_above_it_and_answered_afresh() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let unarmed = (None, None, None, None, None);
    let (tenured, asked, _) = first(&setup, &mut rig, &mut doubled, unarmed, |_, filled| {
        filled?;
        let first = ask(&dir, &base, 1)?;
        let answer = answered(&dir, 1, first)?;
        std::fs::remove_file(dir.join("cell-ask.1")).map_err(|error| error.to_string())?;
        let second = ask(&dir, &base, 1)?;
        let afresh = match second > first {
            true => answered(&dir, 1, second)?.ask,
            false => None,
        };
        Ok::<_, String>((first, answer.ask, second, afresh))
    });
    assert_eq!(
        asked.unwrap(),
        Ok((1, Some(1), 2, Some(2))),
        "the ask behind the answered record takes the number above the answer: {tenured:?}"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
}

#[test]
fn a_start_behind_a_refused_open_alone_stands_behind_no_earlier_start_and_arms_its_hold() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    rig.driver_refused = Some(super::super::cell::owner::Refused::new("driver-start"));
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let behind = earlier(&dir, &base, 2).map(|found| found.map(|(before, _)| before));
    assert_eq!(behind, Ok(None), "a refused open is no earlier start");
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (2, KEYS), held, Box::new(|| ())).unwrap();
    assert!(
        watch.armed(KEYS / 2) && !watch.armed(KEYS / 2 - 1),
        "the start behind the refused open arms at half of the first fills"
    );
}

#[test]
fn an_open_record_that_leaves_its_name_between_the_listing_and_its_read_refuses_the_lookup_of_an_earlier_start()
 {
    use super::super::cell::state;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // The open record of a start 2 that was refused: the first start's record under the second ordinal.
    let first = state::read(&dir, "cell-open.1").unwrap();
    let first = first.expect("the open record of start 1");
    let mut open: serde_json::Value = serde_json::from_str(first.trim_end()).unwrap();
    open["ordinal"] = 2.into();
    (open["open"], open["reason_code"]) = ("refused".into(), "custody".into());
    (open["generation"], open["session"]) = (serde_json::Value::Null, serde_json::Value::Null);
    let refused = format!("{open}\n");
    state::publish(&dir, "cell-open.2", refused.as_bytes()).unwrap();
    let found = || earlier(&dir, &base, 3).map(|found| found.map(|(before, _)| before));
    assert_eq!(
        found(),
        Ok(Some(1)),
        "an open record that stands and reads refused is passed over"
    );
    let listed = Rc::new(Cell::new(0));
    let (counted, gone) = (Rc::clone(&listed), dir.join("cell-open.2"));
    let leaving = move |reader: &str| {
        assert_eq!(reader, "earlier");
        counted.set(counted.get() + 1);
        std::fs::remove_file(&gone).unwrap();
    };
    LISTED.with(|hook| *hook.borrow_mut() = Some(Box::new(leaving)));
    let left = found();
    LISTED.with(|hook| hook.borrow_mut().take());
    assert_eq!(
        listed.get(),
        1,
        "the hook runs once, between the listing and the first read"
    );
    let refusal =
        left.expect_err("an open record that the listing named and the read does not find");
    assert!(
        refusal.contains("cell-open.2 left its name behind the listing"),
        "{refusal}"
    );
    assert_eq!(
        found(),
        Ok(Some(1)),
        "with the record gone ahead of the listing, the lookup names the start whose open stands"
    );
}

/// The kinds of record that the lookup counts beside the open records, by hand.
const COUNTED: [&str; 7] = [
    "endings",
    "hold",
    "pending",
    "fence",
    "overwrite",
    "readback",
    "late",
];

/// `standing` runs the tenure of a start 1 that opens cold and returns its state directory's setup with the text
/// of an accepted open record of the start `ordinal`: the first start's record under that ordinal.
fn standing() -> (Setup, impl Fn(u64) -> String) {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let first = super::super::cell::state::read(&setup.state, "cell-open.1").unwrap();
    let first = first.expect("the open record of start 1");
    let accepted = move |ordinal: u64| {
        let mut open: serde_json::Value = serde_json::from_str(first.trim_end()).unwrap();
        open["ordinal"] = ordinal.into();
        format!("{open}\n")
    };
    (setup, accepted)
}

/// The refusal of the lookup for the record of `kind` that stands with no open record of the start `start`.
fn unopened<T>(kind: &str, start: u64) -> Result<T, String> {
    let name = record_name(kind, start);
    Err(format!("{name} stands with no open record of its start"))
}

/// An entry of a counted kind shows an accepted open of its start, whatever it holds: the lookup reads its name.
/// With no open record of that start it refuses the lookup where the start lies above the one that would answer,
/// and where no open answers at all. Beside the open record of its own start, and below the start that answers,
/// it refuses nothing. A lookup that left one kind out would answer start 1 above that kind's entry, and one
/// that refused every such entry would refuse the entry below the answering open. Of the entries of two kinds at
/// two lost starts the lookup names the later start's, and of two at one lost start the kind that it lists first.
/// A lookup that kept the first kind's start would answer the open between the two starts, and one that took the
/// later kind on a tie would name the hold entry.
#[test]
fn a_counted_record_with_no_open_of_its_start_refuses_the_lookup_above_the_start_that_would_answer_and_not_below_it()
 {
    use super::super::cell::state;
    let rowed = DISK.iter().all(|kind| COUNTED.contains(kind));
    assert!(rowed, "a kind of the recording disk with no row here");
    let (setup, accepted) = standing();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // A state directory that holds no open record.
    let bare = owner_setup();
    let none = based(&bare.state);
    let found = |dir: &Path, base, ordinal| {
        earlier(dir, base, ordinal).map(|found| found.map(|(before, _)| before))
    };
    for kind in COUNTED {
        for held in [&b""[..], &b"{}\n"[..]] {
            let row = format!("{kind}, an entry of {} bytes", held.len());
            let lays = |dir: &Path, start: u64| {
                std::fs::write(dir.join(record_name(kind, start)), held).unwrap();
            };
            let leaves = |dir: &Path, name: &str| std::fs::remove_file(dir.join(name)).unwrap();
            lays(&dir, 1);
            assert_eq!(found(&dir, &base, 2), Ok(Some(1)), "{row}: beside its open");
            leaves(&dir, &record_name(kind, 1));
            lays(&dir, 2);
            assert_eq!(found(&dir, &base, 3), unopened(kind, 2), "{row}: above");
            state::publish(&dir, "cell-open.3", accepted(3).as_bytes()).unwrap();
            assert_eq!(found(&dir, &base, 4), Ok(Some(3)), "{row}: below");
            leaves(&dir, "cell-open.3");
            leaves(&dir, &record_name(kind, 2));
            lays(&bare.state, 1);
            let refused = found(&bare.state, &none, 2);
            assert_eq!(refused, unopened(kind, 1), "{row}: with no open at all");
            leaves(&bare.state, &record_name(kind, 1));
        }
    }
    let lays = |kind: &str, start: u64| {
        std::fs::write(dir.join(record_name(kind, start)), b"").unwrap();
    };
    let leaves = |name: String| std::fs::remove_file(dir.join(name)).unwrap();
    state::publish(&dir, "cell-open.3", accepted(3).as_bytes()).unwrap();
    lays("endings", 2);
    lays("fence", 4);
    assert_eq!(
        found(&dir, &base, 5),
        unopened("fence", 4),
        "opens at 1 and 3, an endings entry at 2 and a fence entry at 4"
    );
    leaves(record_name("fence", 4));
    leaves(record_name("open", 3));
    lays("hold", 2);
    assert_eq!(
        found(&dir, &base, 3),
        unopened("endings", 2),
        "an endings entry and a hold entry at the one lost start 2"
    );
    leaves(record_name("endings", 2));
    leaves(record_name("hold", 2));
    assert_eq!(
        (found(&dir, &base, 4), found(&bare.state, &none, 2)),
        (Ok(Some(1)), Ok(None)),
        "with each entry gone both directories answer as before"
    );
}

/// The owner of a start below the asked one publishes its accepted open and then a record of each counted kind,
/// all behind the lookup's listings of those kinds and ahead of its listing of the open records. No record left
/// the directory, so the lookup refuses no entry and answers that start. A lookup that listed the open records
/// first would hold no open of that start beside its entries, and would refuse the first of them.
#[test]
fn an_open_and_an_entry_of_each_counted_kind_that_a_start_below_publishes_between_the_lookup_s_listings_answer_it_with_that_start()
 {
    use super::super::cell::state;
    let (setup, accepted) = standing();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let found = || earlier(&dir, &base, 3).map(|found| found.map(|(before, _)| before));
    assert_eq!(found(), Ok(Some(1)), "ahead of the owner of start 2");
    let between = Rc::new(Cell::new(0));
    let (counted, held) = (Rc::clone(&between), dir.clone());
    let publishing = move |reader: &str| {
        assert_eq!(reader, "earlier");
        counted.set(counted.get() + 1);
        state::publish(&held, "cell-open.2", accepted(2).as_bytes()).unwrap();
        for kind in COUNTED {
            std::fs::write(held.join(record_name(kind, 2)), b"").unwrap();
        }
    };
    BETWEEN.with(|hook| *hook.borrow_mut() = Some(Box::new(publishing)));
    let answered = found();
    BETWEEN.with(|hook| hook.borrow_mut().take());
    assert_eq!(
        between.get(),
        1,
        "the hook runs once, behind the last listing of a counted kind"
    );
    assert_eq!(
        answered,
        Ok(Some(2)),
        "an open and its entries that came between the listings are no lost record"
    );
    assert_eq!(
        found(),
        Ok(Some(2)),
        "and a lookup behind them answers the same"
    );
}

/// A `start` holds its stream to the start it stands behind through the lookup, so the lookup's refusal is the
/// stream check's. Beside the open record of start 1 the check takes that start's stream alone. With that record
/// gone, an entry of a counted kind at start 1 refuses the next start whatever stream it is given. With no such
/// entry the start is passed over and every stream is taken.
#[test]
fn the_stream_check_of_the_next_start_is_refused_where_a_counted_record_stands_with_no_open_record_of_its_start()
 {
    let (setup, _) = standing();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // The start history is read by its names: start 1 is the last, so the check is the one of start 2.
    std::fs::write(dir.join("cell-start.1"), b"").unwrap();
    let streams = [
        Given::default(),
        given(&[("INSTANT", "streaming")]).unwrap(),
    ];
    let checked = || streams.map(|given| same_stream(&dir, &base, &given));
    let [plain, streaming] = checked();
    let other = streaming.unwrap_err();
    assert_eq!(plain, Ok(()), "start 1 was armed with no stream");
    assert!(
        other.contains("start 1 of the cycle was armed with no stream"),
        "{other}"
    );
    std::fs::remove_file(dir.join("cell-open.1")).unwrap();
    assert_eq!(checked(), [Ok(()), Ok(())], "no record of start 1's open");
    for kind in COUNTED {
        std::fs::write(dir.join(record_name(kind, 1)), b"").unwrap();
        assert_eq!(checked(), [unopened(kind, 1), unopened(kind, 1)]);
        std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
    }
}

/// An owner's watch reads the start it stands behind through the lookup, so the lookup's refusal is the watch's.
/// Behind the open record of start 1 the watch of start 2 arms no hold. With that record gone, an entry of a
/// counted kind at start 1 gives the owner of start 2 no watch. With no such entry the start is passed over, and
/// the watch arms as a first start's does.
#[test]
fn an_owner_s_watch_is_refused_where_a_counted_record_stands_with_no_open_record_of_its_start() {
    let (setup, _) = standing();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let held = Some(Instant::PayloadWrite);
    let watched = || {
        let watch = Watch::of(&dir, &base, (2, KEYS), held, Box::new(|| ()));
        watch.map(|watch| watch.armed(KEYS / 2))
    };
    assert_eq!(watched(), Ok(false), "behind the open record of start 1");
    std::fs::remove_file(dir.join("cell-open.1")).unwrap();
    assert_eq!(watched(), Ok(true), "no record of start 1's open");
    for kind in COUNTED {
        std::fs::write(dir.join(record_name(kind, 1)), b"").unwrap();
        assert_eq!(watched(), unopened(kind, 1));
        std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
    }
}

#[test]
fn a_tenure_that_is_stopping_holds_at_no_instant() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acts = acts();
    let armed = acts.steps().nth(KEYS as usize / 2).unwrap();
    let stopping = (
        Some(Instant::PayloadWrite),
        None,
        None,
        Some(asked(&acts, armed)),
        None,
    );
    let (tenured, _, parked) = first(&setup, &mut rig, &mut doubled, stopping, |_, _| ());
    assert_eq!(
        parked.times.get(),
        0,
        "the stop was requested on the turn the wire took the first fill behind the arming: {tenured:?}"
    );
    let left = Record::read(&setup.state, &based(&setup.state), 1);
    assert_eq!(left, Ok(None), "{tenured:?}");
    let rows = ledger(&setup.state).lines.len() as u64;
    assert!(
        rows >= KEYS / 2,
        "the tenure was armed when its stop was requested: {rows} rows"
    );
    assert!(
        parked.decided.get() >= 1,
        "a hold of the stopping tenure read the stop with a payload write outstanding"
    );
}

#[test]
fn a_stop_behind_the_turn_s_tick_that_the_hold_s_own_read_sees_parks_no_owner() {
    for live in [Live::Asked, Live::Lost, Live::Drained] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let acts = acts();
        let armed = acts.steps().nth(KEYS as usize / 2).unwrap();
        // The drain's row requests the stop on the turn of the armed fill, which latches the drain there.
        let requested = (live == Live::Drained).then(|| asked(&acts, armed));
        let behind_tick = (
            Some(Instant::PayloadWrite),
            None,
            None,
            requested,
            Some((asked(&acts, armed), live)),
        );
        let (tenured, filled, parked) =
            first(&setup, &mut rig, &mut doubled, behind_tick, |_, filled| {
                filled
            });
        assert_eq!(
            parked.times.get(),
            0,
            "the hold reads the stop that neither flag of the tick holds: {tenured:?}"
        );
        assert!(parked.decided.get() >= 1, "a hold reached its decision");
        let left = Record::read(&setup.state, &based(&setup.state), 1);
        assert_eq!(left, Ok(None), "{tenured:?}");
        let rows = ledger(&setup.state).lines.len() as u64;
        assert!(rows >= KEYS / 2, "the tenure was armed: {rows} rows");
        match live {
            // The unit's stop is only asked here, so the tenure serves the pattern to its end.
            Live::Asked => {
                assert_eq!(filled.unwrap(), Ok(()), "{tenured:?}");
                assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
            }
            Live::Lost => assert!(
                filled.unwrap().is_err(),
                "the host loop ends the tenure of the lost volume: {tenured:?}"
            ),
            // The requested flag is lowered at the hold's read, so the latched drain alone held the hold.
            Live::Drained => {}
            Live::Gone | Live::Cut => {
                unreachable!("no row of this case loses the device at the wire")
            }
        }
    }
}

#[test]
fn a_tenure_with_no_instant_holds_at_none_and_writes_its_record_only_behind_an_ask() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let unarmed = (None, None, None, None, None);
    let (tenured, asked, parked) = first(&setup, &mut rig, &mut doubled, unarmed, |_, filled| {
        filled?;
        let unasked = Record::read(&dir, &base, 1)?;
        let mut answers = Vec::new();
        for number in 1..=200 {
            assert_eq!(
                ask(&dir, &base, 1),
                Ok(number),
                "an ask is numbered above the standing one"
            );
            let record = answered(&dir, 1, number)?;
            let owed = record.owed == record.acked;
            answers.push(record);
            if owed {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok::<_, String>((unasked, answers))
    });
    let (unasked, answers) = asked.unwrap().unwrap();
    assert_eq!(unasked, None, "no record stands ahead of an ask");
    assert_eq!(parked.times.get(), 0, "no instant, no hold: {tenured:?}");
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let numbered = (answers.iter().zip(1..)).all(|(record, number)| record.ask == Some(number));
    assert!(numbered, "each answer states its ask: {answers:?}");
    let acts = acts().steps().count() as u64;
    let last = answers.last().unwrap();
    assert_eq!(
        (last.instant.as_str(), last.acked, last.owed),
        (ASKED, acts, acts),
        "every acknowledged act is owed once its journal block is written: {answers:?}"
    );
    assert_eq!(
        last.taken, acts,
        "the wire carried a frame of each act of the pattern and of no other: {last:?}"
    );
    assert_eq!(
        (&last.in_flight, last.ranges.len(), last.reuse),
        (&None, 0, None)
    );
    assert_eq!(
        Armed::read(&dir, &base, 1),
        Ok(None),
        "a start with no instant"
    );
    let behind = |ordinal| {
        earlier(&dir, &base, ordinal)
            .unwrap()
            .map(|(before, _)| before)
    };
    assert_eq!((behind(1), behind(2), behind(3)), (None, Some(1), Some(1)));
    let armed = |ordinal: u64, instant: Instant| {
        let of = (ordinal, KEYS);
        let watch = Watch::of(&dir, &base, of, Some(instant), Box::new(|| ())).unwrap();
        [KEYS / 2 - 1, KEYS / 2, u64::MAX].map(|acked| watch.armed(acked))
    };
    assert_eq!(
        armed(1, Instant::PayloadWrite),
        [false, true, true],
        "half of the first fills arms a held instant"
    );
    assert_eq!(
        armed(2, Instant::PayloadWrite),
        [false; 3],
        "a start behind an earlier accepted open arms no hold"
    );
    assert_eq!(armed(1, Instant::Streaming), [false; 3]);
    let point = Instant::Point(super::instant::Instant::SegmentWrite);
    assert_eq!(armed(1, point), [false; 3], "a point arms no watch");
    assert_eq!(armed(1, Instant::Loss), [false; 3], "a loss arms no hold");
    let asks = |ordinal: u64| {
        let lost = Some(Instant::Loss);
        let watch = Watch::of(&dir, &base, (ordinal, KEYS), lost, Box::new(|| ())).unwrap();
        watch.asks()
    };
    assert_eq!(
        (asks(1), asks(2)),
        (true, true),
        "a start behind an earlier accepted open asks for a loss of its own tenure too"
    );
    // The owner's record pairs its word with its ask: the word of an answer beside a number above 0, and a held
    // instant's word beside none.
    let read = |record: &Record| {
        let text = super::instants::line(record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
        Record::read(&dir, &base, 1).map(|record| record.is_some())
    };
    let paired = |mut record: Record, word: &str, ask: Option<u64>| {
        (record.instant, record.ask) = (word.to_owned(), ask);
        read(&record)
    };
    let held_word = Instant::PayloadWrite.word();
    let hold = as_hold(last.clone(), [4096, 8192]);
    assert_eq!(paired(last.clone(), ASKED, Some(1)), Ok(true));
    assert_eq!(read(&hold), Ok(true));
    for (record, word, ask) in [
        (last, ASKED, Some(0)),
        (last, ASKED, None),
        (&hold, held_word, Some(1)),
        (&hold, Instant::Streaming.word(), None),
    ] {
        let refused = paired(record.clone(), word, ask).unwrap_err();
        assert!(
            refused.starts_with("cell-instant.1 states a word"),
            "{word} beside {ask:?}: {refused}"
        );
    }
    // A record with a held word and no ask's number states what a hold writes: no reuse, an operation of the
    // instant's kind outstanding, an unwritten journal block beside the suffix's word, and no range without a
    // fill in flight. The reader refuses each other record, and so does the watch of the start behind it.
    let mut suffix = hold.clone();
    suffix.instant = Instant::SuffixWrite.word().to_owned();
    (suffix.outstanding.metadata_commands, suffix.ranges) = (1, Vec::new());
    suffix.journal.head = suffix.journal.persisted + 1;
    assert_eq!(read(&suffix), Ok(true));
    let reusing = Reuse {
        earlier: 1,
        ranges: 0,
        covered: 0,
    };
    let invalidating = Flight {
        op: Op::Invalidate.word().to_owned(),
        key: 0,
        version: 1,
    };
    let unheld: [(&str, Change<'_>); 6] = [
        (
            "a reuse statement",
            Box::new(|record| record.reuse = Some(reusing)),
        ),
        (
            "no payload write outstanding",
            Box::new(|record| record.outstanding.payload_writes = 0),
        ),
        (
            "a range with no act in flight",
            Box::new(|record| record.in_flight = None),
        ),
        (
            "a range beside an invalidation in flight",
            Box::new(|record| record.in_flight = Some(invalidating.clone())),
        ),
        (
            "the suffix's word with no metadata command outstanding",
            Box::new(|record| {
                *record = suffix.clone();
                record.outstanding.metadata_commands = 0;
            }),
        ),
        (
            "the suffix's word with every journal block written",
            Box::new(|record| {
                *record = suffix.clone();
                record.journal.head = record.journal.persisted;
            }),
        ),
    ];
    for (row, change) in unheld {
        let mut record = hold.clone();
        change(&mut record);
        let refused = read(&record).unwrap_err();
        assert_eq!(
            refused, "cell-instant.1 states a hold that no hold writes",
            "{row}"
        );
        let behind = Watch::of(&dir, &base, (2, KEYS), None, Box::new(|| ()));
        assert_eq!(behind.err(), Some(refused), "{row}: the later watch");
    }
    // The owner counts its owed acts among its acknowledged ones: the reader takes an answer and a hold's record
    // that count every acknowledged act as owed, and refuses each with one owed act more.
    for record in [last, &hold] {
        let mut counted = record.clone();
        counted.owed = counted.acked;
        assert_eq!(read(&counted), Ok(true), "{counted:?}");
        counted.owed = counted.acked + 1;
        assert_eq!(
            read(&counted),
            Err("cell-instant.1 counts more owed acts than acknowledged ones".to_owned()),
            "{counted:?}"
        );
    }
    // A record states `taken`, the count of the acts of which its wire carried a frame: the reader takes an
    // answer and a hold's record with the member, and refuses each whose line lacks it.
    for record in [last, &hold] {
        assert_eq!(read(record), Ok(true), "{record:?}");
        let whole = super::instants::line(record);
        let member = format!("\"taken\":{},", record.taken);
        assert_eq!(whole.matches(&member).count(), 1, "{whole}");
        let lacking = whole.replace(&member, "");
        super::super::cell::state::publish(&dir, "cell-instant.1", lacking.as_bytes()).unwrap();
        assert_eq!(
            Record::read(&dir, &base, 1),
            Err("cell-instant.1 holds other members than its kind's".to_owned()),
            "{lacking}"
        );
    }
    // Every acknowledged act is a carried one, so no wire counts fewer acts as taken than as acknowledged: the
    // reader takes an answer and a hold's record with one act more taken than acknowledged, and refuses each
    // with one fewer.
    for record in [last, &hold] {
        let mut counted = record.clone();
        counted.taken = counted.acked + 1;
        assert_eq!(read(&counted), Ok(true), "{counted:?}");
        counted.taken = counted.acked.checked_sub(1).expect("an acknowledged act");
        assert_eq!(
            read(&counted),
            Err("cell-instant.1 counts fewer taken acts than acknowledged ones".to_owned()),
            "{counted:?}"
        );
    }
    // The record of start 1 as a hold wrote it, in turn with another session, with a reversed range and with an
    // empty one: the watch of the start behind it takes the first and refuses each other.
    let held = |session: u64, range: [u64; 2]| {
        let mut record = as_hold(last.clone(), range);
        record.session = session;
        let text = super::instants::line(&record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
        let behind = Watch::of(&dir, &base, (2, KEYS), None, Box::new(|| ()));
        behind.map(drop)
    };
    assert_eq!(held(last.session, [4096, 8192]), Ok(()));
    for (session, range, why) in [
        (last.session + 1, [4096, 8192], "another session"),
        (last.session, [8192, 4096], "empty or reversed"),
        (last.session, [4096, 4096], "empty or reversed"),
    ] {
        let refused = held(session, range).unwrap_err();
        assert!(
            refused.starts_with("cell-instant.1 ") && refused.contains(why),
            "{refused}"
        );
    }
    // An answer's ranges are held to the same shape, though the watch behind it takes none of them.
    let answer = |range: [u64; 2]| {
        let mut record = last.clone();
        record.ranges = vec![range];
        let text = super::instants::line(&record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
        Watch::of(&dir, &base, (2, KEYS), None, Box::new(|| ())).map(drop)
    };
    assert_eq!(answer([4096, 8192]), Ok(()));
    let refused = answer([8192, 4096]).unwrap_err();
    assert!(
        refused.starts_with("cell-instant.1 ") && refused.contains("empty or reversed"),
        "{refused}"
    );
}

/// The pattern's first invalidation ends at its wait with no acknowledgment, in three tenures. In the first the
/// wire carries its frames: each INVALIDATE names a wider interval, so the owner removes the key and answers no
/// interval the wire waits for. In the second the wire takes the invalidation at its start and sends no frame of
/// it: the transport refuses every send toward the owner from the end of the last first fill to the end of the
/// invalidation. The third is the second with a fill behind the invalidation's end that the client admits and
/// that ends with no acknowledgment: the transport refuses every send while that fill is in flight. Each
/// tenure's record is the owner's answer to an ask behind those ends, read as the hold's record of that turn: a
/// held word with no ask's number.
#[test]
fn a_record_counts_an_act_as_taken_where_the_wire_carried_a_frame_of_it_and_not_where_it_sent_none()
{
    use super::super::cell::channel::{Call, Replied};
    use super::crash::{Interrupted, in_flight, misses};
    use super::ops::Seen;
    use crate::net::link::Faults;
    const WAIT_US: u64 = 500_000;
    let acts = acts();
    let fills = acts.steps().take_while(|act| act.op == Op::Fill).count();
    let gone = acts.steps().nth(fills).expect("an act behind the fills");
    assert_eq!(
        gone.op,
        Op::Invalidate,
        "premise: the first act behind them"
    );
    let last_fill = asked(&acts, acts.steps().nth(fills - 1).expect("a first fill"));
    let invalidation = asked(&acts, gone);
    let unacknowledged = Request {
        version: last_fill.version + 1,
        ..last_fill
    };
    let widened = Plant {
        wait_us: Some(WAIT_US),
        high_past: 1,
        ..Plant::default()
    };
    // The transport refuses every send toward the owner from the end of the last first fill to the end of the
    // invalidation, and while `held` is in flight.
    let refusing = |held: Option<Request>| {
        let mut refused = false;
        let link: Link = Box::new(move |(request, ended), net| {
            let at = |at: Request| request == Some(at);
            let begun =
                (at(last_fill) && ended.is_some()) || (held.is_some_and(at) && ended.is_none());
            let over = ended.is_some() && (at(invalidation) || held.is_some_and(at));
            refused = (refused || begun) && !over;
            let faults = Faults {
                would_block: if refused { 100 } else { 0 },
                ..Faults::default()
            };
            net.set_faults(1, faults);
        });
        Plant {
            wait_us: Some(WAIT_US),
            link: Some(link),
            ..Plant::default()
        }
    };
    let run = |plant: Plant, behind: Option<Request>| {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        PLANT.with(|planted| *planted.borrow_mut() = plant);
        let unarmed = (None, None, None, None, None);
        let (tenured, asked, _) =
            first(&setup, &mut rig, &mut doubled, unarmed, |remote, filled| {
                let replied = match behind {
                    Some(request) => Some(remote.call(request)?.replied),
                    None => None,
                };
                let answer = answered(&dir, 1, ask(&dir, &base, 1)?)?;
                Ok::<_, String>((filled, replied, answer))
            });
        let (filled, replied, answer) = asked.unwrap().unwrap();
        let cut = filled.expect_err("the fill ends at the invalidation");
        assert!(cut.contains("answered Error"), "{cut}: {tenured:?}");
        assert!(
            (replied.as_ref()).is_none_or(|replied| *replied != Replied::Acked),
            "the fill behind the invalidation is not acknowledged: {replied:?}"
        );
        assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
        let ledger = ledger(&setup.state);
        assert_eq!(ledger.lines.len(), fills, "a row for each first fill");
        assert_eq!(
            (answer.acked, &answer.in_flight),
            (fills as u64, &None),
            "the answer stands behind the end of each act: {answer:?}"
        );
        let mut hold = answer.clone();
        (hold.instant, hold.ask) = (Instant::SuffixWrite.word().to_owned(), None);
        let interrupted = Interrupted {
            ordinal: 1,
            session: Some(answer.session),
            armed: None,
            loss: None,
            record: Some(hold),
            settled: None,
        };
        let flight =
            in_flight(&acts, &ledger, &[interrupted]).expect("a hold with no act in flight");
        let missed = std::collections::BTreeSet::from([gone.key]);
        let sessions = [(answer.session, answer.acked)];
        (
            answer.taken,
            flight,
            misses(&ledger, &sessions, &missed, flight),
        )
    };
    let (acked, flown) = (fills as u64, Some((fills, gone.key)));
    assert_eq!(
        run(widened, None),
        (acked + 1, flown, (0, 1)),
        "the wire carried a frame of the invalidation, which ended with no acknowledgment: the record counts \
         it as taken, and the miss of its key is not judged a missed fill"
    );
    assert_eq!(
        run(refusing(None), None),
        (acked, None, (1, 0)),
        "the wire took the invalidation at its start and sent no frame of it: the record counts as many \
         taken as acknowledged acts, and the miss of its key is judged a missed fill"
    );
    let log = Rc::new(RefCell::new(Vec::new()));
    let logged = Plant {
        seen: Some(Rc::clone(&log)),
        ..refusing(Some(unacknowledged))
    };
    assert_eq!(
        run(logged, Some(unacknowledged)),
        (acked, None, (1, 0)),
        "a fill that the client admitted and that ended with no acknowledgment counts as no taken act: the \
         miss of the invalidation's key is judged a missed fill"
    );
    let seen = log.borrow();
    let admitted = |seen: &Seen| match seen {
        Seen::Uploaded(outcome) => *outcome != crate::net::UploadOutcome::Published,
        Seen::Cancelled(op) => *op == Op::Fill,
        _ => false,
    };
    let unadmitted = [Seen::Late(Op::Fill), Seen::Refused(Op::Fill)];
    assert!(
        seen.iter().any(admitted) && !seen.iter().any(|seen| unadmitted.contains(seen)),
        "premise: the client admitted the put of the fill behind the invalidation, which ended with the \
         client's own end or at the wire's backstop: {seen:?}"
    );
}

/// `behind` runs start `ordinal` on the rig of the starts before it, under a watch with no instant, while a
/// client asks the owner once. It returns the tenure and the owner's answer.
fn behind(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    ordinal: u64,
) -> (Tenured, Result<Record, String>) {
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let requested = AtomicBool::new(false);
    let watch = Watch::of(&dir, &base, (ordinal, KEYS), None, Box::new(|| ())).unwrap();
    let watching = watching(watch);
    let ran = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let (open, begun) = (dir.join(format!("cell-open.{ordinal}")), Reading::now());
            while !open.exists() {
                if begun.elapsed() > SPAN {
                    return Err(format!("start {ordinal} wrote no open record"));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            answered(&dir, ordinal, ask(&dir, &base, ordinal)?)
        });
        let run = Run {
            pattern: super::commands::counted(&acts()),
            requested: Some(&requested),
            stops_at_open: false,
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    ran
}

#[test]
fn a_tenure_behind_an_earlier_start_states_the_ranges_of_a_hold_s_record_and_none_of_an_answer_s() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let unarmed = (None, None, None, None, None);
    let (tenured, asked, _) = first(&setup, &mut rig, &mut doubled, unarmed, |_, filled| {
        filled?;
        answered(&dir, 1, ask(&dir, &base, 1)?)
    });
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let publish = |ordinal: u64, record: &Record| {
        let (name, text) = (
            format!("cell-instant.{ordinal}"),
            super::instants::line(record),
        );
        super::super::cell::state::publish(&dir, &name, text.as_bytes()).unwrap();
    };
    // Start 1's record is an answer that names a range: the watch of start 2 takes none from it.
    let mut answer = asked.unwrap().unwrap();
    assert_eq!(answer.ask, Some(1));
    answer.ranges = vec![[4096, 8192]];
    publish(1, &answer);
    let (second, stated) = behind(&setup, &mut rig, &mut doubled, 2);
    assert_ne!(second.open, Opened::Refused, "{second:?}");
    let stated = stated.unwrap_or_else(|why| panic!("{why}: {second:?}"));
    let reuse = stated.reuse.expect("a tenure behind an earlier start");
    assert_eq!(
        (reuse.earlier, reuse.ranges),
        (1, 0),
        "an answer's ranges are none of the later tenure's: {stated:?}"
    );
    // Start 2's record as a hold wrote it, with the same range: the watch of start 3 takes it.
    let hold = as_hold(stated, [4096, 8192]);
    publish(2, &hold);
    let (third, stated) = behind(&setup, &mut rig, &mut doubled, 3);
    assert_ne!(third.open, Opened::Refused, "{third:?}");
    let stated = stated.unwrap_or_else(|why| panic!("{why}: {third:?}"));
    let reuse = stated.reuse.expect("a tenure behind an earlier start");
    assert_eq!(
        (reuse.earlier, reuse.ranges),
        (2, 1),
        "a hold's ranges are the later tenure's: {stated:?}"
    );
    assert!(reuse.covered <= reuse.ranges, "{stated:?}");
}

#[test]
fn the_lookup_of_an_earlier_start_at_the_last_ordinal_reads_the_open_records_that_stand() {
    // The child's limit ends a lookup that counts down from the ordinal, so such a lookup fails here.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instants_tests::the_lookup_of_an_earlier_start_at_the_last_ordinal_reads_the_open_records_that_stand",
        Duration::from_secs(120),
        || {
            let setup = owner_setup();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
            assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
            let (dir, base) = (setup.state.clone(), based(&setup.state));
            let behind =
                earlier(&dir, &base, u64::MAX).map(|found| found.map(|(before, _)| before));
            assert_eq!(
                behind,
                Ok(Some(1)),
                "the lookup reads the open records that stand, whatever the ordinal"
            );
        },
    );
}

/// `captured` runs `body` under a deferral of the calling thread's lines and returns it with what the process
/// wrote to its standard error meanwhile, read before the deferred lines are written. Its caller is a child that
/// writes the cell's lines to its own descriptors.
fn captured<T>(body: impl FnOnce() -> T) -> (Option<T>, String) {
    let deferred = super::super::cell::said::Deferred::begin();
    let captured = captured_undeferred(body);
    drop(deferred);
    captured
}

/// `captured_undeferred` is [`captured`] with no deferral, so what the calling thread tells is in the text too.
pub(super) fn captured_undeferred<T>(body: impl FnOnce() -> T) -> (Option<T>, String) {
    use std::io::{Read, Seek};
    use std::os::fd::AsFd;
    let mut sink = super::instant_tests::unnamed_sink();
    let ran = crate::exact_child::on_standard_error(sink.as_fd(), body);
    let mut written = String::new();
    sink.rewind().unwrap();
    sink.read_to_string(&mut written).unwrap();
    (ran.ok(), written)
}

#[test]
fn a_failed_hold_publication_s_refusal_is_written_at_once_past_the_owner_s_deferred_lines() {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was written.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instants_tests::a_failed_hold_publication_s_refusal_is_written_at_once_past_the_owner_s_deferred_lines",
        Duration::from_secs(120),
        || {
            let setup = owner_setup();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let failing = (
                Some(Instant::PayloadWrite),
                None,
                Some(Failing::Ahead),
                None,
                None,
            );
            let (ran, written) = captured(|| {
                let (_, _, parked) =
                    first(&setup, &mut rig, &mut doubled, failing, |_, filled| filled);
                parked.times.get()
            });
            assert_eq!(ran, Some(1), "the owner parked behind its attempt");
            assert!(
                written.contains("cell: cell-instant.1: StorageFull\n"),
                "the refusal stands on the error stream while the owner's lines are deferred: {written:?}"
            );
        },
    );
}

#[test]
fn a_hold_behind_an_earlier_failed_answer_writes_at_once_that_its_record_is_not_written() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instants_tests::a_hold_behind_an_earlier_failed_answer_writes_at_once_that_its_record_is_not_written",
        Duration::from_secs(120),
        || {
            let setup = owner_setup();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let (dir, base) = (setup.state.clone(), based(&setup.state));
            // The ask stands ahead of the tenure, so the owner's first publication is its answer.
            assert_eq!(ask(&dir, &base, 1), Ok(1));
            let failing = (
                Some(Instant::PayloadWrite),
                None,
                Some(Failing::Ahead),
                None,
                None,
            );
            let (ran, written) = captured(|| {
                let (_, _, parked) =
                    first(&setup, &mut rig, &mut doubled, failing, |_, filled| filled);
                (parked.times.get(), parked.published.get())
            });
            assert_eq!(
                ran,
                Some((1, 1)),
                "the answer's publication failed and the hold tried none"
            );
            assert!(
                written.contains(
                    "cell: cell-instant.1 is not written behind an earlier failed publication\n"
                ),
                "the hold's line stands on the error stream: {written:?}"
            );
            assert!(
                !written.contains("StorageFull"),
                "the answer's refusal stays with the owner's deferred lines: {written:?}"
            );
            assert_eq!(Record::read(&dir, &base, 1), Ok(None), "no record stands");
        },
    );
}

#[test]
fn an_answer_whose_publication_fails_behind_its_rename_stands_as_the_tenure_s_last() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let behind = (None, None, Some(Failing::Behind), None, None);
    let (tenured, asked, parked) = first(&setup, &mut rig, &mut doubled, behind, |_, filled| {
        filled?;
        let first = ask(&dir, &base, 1)?;
        let answer = answered(&dir, 1, first)?;
        let second = ask(&dir, &base, 1)?;
        // The second ask stands above the answered number through twenty of the owner's looks.
        std::thread::sleep(Duration::from_micros(20 * ASK_PERIOD_US));
        let left = Record::read(&dir, &base, 1)?.and_then(|record| record.ask);
        Ok::<_, String>((first, answer.ask, second, left))
    });
    assert_eq!(
        asked.unwrap(),
        Ok((1, Some(1), 2, Some(1))),
        "the answer stands behind its rename, and the ask behind it gets none: {tenured:?}"
    );
    assert_eq!(
        parked.published.get(),
        1,
        "no publication is tried behind the one that failed behind its rename"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
}

#[test]
fn a_range_is_under_resident_ranges_that_cover_its_every_byte() {
    use super::instants::under;
    let range = 8..16;
    let rows: [(&[(u64, u64)], bool); 11] = [
        (&[(8, 16)], true),
        (&[(0, 32)], true),
        (&[(0, 12), (12, 16)], true),
        (&[(0, 10), (9, 20)], true),
        (&[(0, 4), (8, 12), (12, 14), (14, 24)], true),
        (&[], false),
        (&[(0, 8), (16, 24)], false),
        (&[(8, 11), (12, 16)], false),
        (&[(9, 16)], false),
        (&[(8, 15)], false),
        (&[(0, 15), (16, 32)], false),
    ];
    for (resident, covered) in rows {
        let sorted: Vec<_> = resident.iter().map(|&(start, end)| start..end).collect();
        assert_eq!(under(&range, &sorted), covered, "{resident:?}");
    }
}

#[test]
fn a_record_is_read_only_as_its_writer_s_one_line_of_its_own_start() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let publish = |name: &str, text: &str| {
        super::super::cell::state::publish(&dir, name, text.as_bytes()).unwrap();
    };
    let stream = [("INSTANT", "streaming"), ("STREAM_ROUNDS", "3")];
    let streaming = Armed::of((&base, 1), &given(&stream).unwrap()).unwrap();
    let whole = super::instants::line(&streaming);
    publish("cell-armed.1", &whole);
    assert_eq!(Armed::read(&dir, &base, 1), Ok(Some(streaming)));
    assert_eq!(Armed::of((&base, 1), &Given::default()), None);
    let run = format!("\"run\":\"{}\"", base.run);
    let cycle = format!("\"cycle\":{}", base.cycle);
    for (member, other) in [
        ("\"form\":1", "\"form\":2".to_owned()),
        (run.as_str(), "\"run\":\"another\"".to_owned()),
        (cycle.as_str(), format!("\"cycle\":{}", base.cycle + 1)),
        ("\"ordinal\":1", "\"ordinal\":2".to_owned()),
        (
            "\"instant\":\"streaming\"",
            "\"instant\":\"asked\"".to_owned(),
        ),
        ("\"rounds\":3", "\"rounds\":0".to_owned()),
        ("\"rounds\":3", "\"rounds\":null".to_owned()),
        ("\"pace_ms\":5", "\"pace_ms\":null".to_owned()),
        ("\"pace_ms\":5", "\"pace_ms\":5,\"pace_ms\":5".to_owned()),
        ("\"pace_ms\":5", "\"pace_ms\":5,\"more\":1".to_owned()),
        (",\"pace_ms\":5", String::new()),
        ("\"pace_ms\":5", "\"pace_ms\": 5".to_owned()),
        ("}\n", "}".to_owned()),
        ("}\n", "}\n\n".to_owned()),
        (
            "\"instant\":\"streaming\"",
            "\"instant\":\"payload-write-outstanding\"".to_owned(),
        ),
    ] {
        assert!(whole.contains(member), "{member}");
        publish("cell-armed.1", &whole.replace(member, &other));
        let refused = Armed::read(&dir, &base, 1).unwrap_err();
        assert!(
            refused.starts_with("cell-armed.1 ") && !refused.contains("more"),
            "{other}: {refused}"
        );
    }
    // A stream is read as armed inside the domain the variables' reader admits: rounds above 0 and a pace of at
    // most the longest.
    let longest = format!("\"pace_ms\":{MAX_PACE_MS}");
    let longer = format!("\"pace_ms\":{}", MAX_PACE_MS + 1);
    for (member, other, armed) in [
        ("\"rounds\":3", "\"rounds\":1", true),
        ("\"rounds\":3", "\"rounds\":0", false),
        ("\"pace_ms\":5", longest.as_str(), true),
        ("\"pace_ms\":5", longer.as_str(), false),
    ] {
        publish("cell-armed.1", &whole.replace(member, other));
        let read = Armed::read(&dir, &base, 1).map(|armed| armed.is_some());
        match armed {
            true => assert_eq!(read, Ok(true), "{other}"),
            false => assert!(
                read.is_err_and(|refused| refused.starts_with("cell-armed.1 ")),
                "{other}"
            ),
        }
    }
    // An ask is numbered above the ask that stands and above the ask that the owner's record answers, and no
    // ask is numbered above the last number.
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    let numbered = |number: u64| format!("\"ask\":{number}");
    let standing = super::super::cell::state::read(&dir, "cell-ask.1").unwrap();
    let standing = standing.unwrap();
    publish("cell-ask.1", &standing.replace(&numbered(1), &numbered(0)));
    assert_eq!(
        ask(&dir, &base, 1),
        Err("cell-ask.1 states a number that no ask takes".to_owned()),
        "an ask is numbered from 1"
    );
    publish(
        "cell-ask.1",
        &standing.replace(&numbered(1), &numbered(u64::MAX - 1)),
    );
    assert_eq!(ask(&dir, &base, 1), Ok(u64::MAX));
    let refused = ask(&dir, &base, 1).unwrap_err();
    assert!(refused.starts_with("cell-ask.1: no ask"), "{refused}");
    let last = super::super::cell::state::read(&dir, "cell-ask.1").unwrap();
    assert_eq!(
        last,
        Some(standing.replace(&numbered(1), &numbered(u64::MAX)))
    );
}

#[test]
fn an_act_acknowledged_ahead_of_its_journal_block_s_write_is_owed_once_the_block_is_written() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let acts = acts();
    let last = acts.steps().last().unwrap();
    let stalled = (None, Some(asked(&acts, last)), None, None, None);
    let (tenured, records, _) = first(&setup, &mut rig, &mut doubled, stalled, |remote, filled| {
        use super::super::cell::channel::Call;
        filled?;
        let unwritten = answered(&dir, 1, ask(&dir, &base, 1)?)?;
        let read = Request {
            op: Op::Get,
            ..asked(&acts, last)
        };
        remote.call(read)?;
        for _ in 0..200 {
            let record = answered(&dir, 1, ask(&dir, &base, 1)?)?;
            if record.owed == record.acked {
                return Ok((unwritten, record));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("the journal's blocks stayed unwritten behind the get".to_owned())
    });
    let (unwritten, written) = records.unwrap().unwrap();
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let sent = acts.steps().count() as u64;
    assert_eq!(unwritten.acked, sent, "{unwritten:?}");
    assert!(
        unwritten.journal.persisted < unwritten.journal.head && unwritten.owed < sent,
        "the last act is acknowledged and its journal block is unwritten: {unwritten:?}"
    );
    assert!(
        unwritten.owed >= 1,
        "the acts whose blocks were written ahead of the stall are owed: {unwritten:?}"
    );
    assert_eq!((written.acked, written.owed), (sent, sent), "{written:?}");
    assert_eq!(written.journal.persisted, written.journal.head);
}

#[test]
fn a_loss_with_a_journal_block_s_write_outstanding_records_that_write_and_owes_no_act_behind_it() {
    use super::instants::Lost;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let acts = acts();
    let last = acts.steps().last().unwrap();
    let read = Request {
        op: Op::Get,
        ..asked(&acts, last)
    };
    let lost = (
        Some(Instant::Loss),
        Some(asked(&acts, last)),
        None,
        None,
        Some((read, Live::Gone)),
    );
    let (tenured, unwritten, parked) =
        first(&setup, &mut rig, &mut doubled, lost, |remote, filled| {
            use super::super::cell::channel::Call;
            filled?;
            let unwritten = answered(&dir, 1, ask(&dir, &base, 1)?)?;
            // The owner loses its device on the turn of this get, so the call ends with the tenure.
            drop(remote.call(read));
            Ok::<_, String>(unwritten)
        });
    let unwritten = unwritten.unwrap().unwrap();
    let sent = acts.steps().count() as u64;
    assert!(
        unwritten.acked == sent && unwritten.owed < sent,
        "premise: the last act is acknowledged and its journal block is unwritten: {unwritten:?}"
    );
    assert_eq!(
        parked.times.get(),
        0,
        "a loss holds at nothing: {tenured:?}"
    );
    let record = Lost::read(&dir, &base, 1).unwrap();
    let record = record.unwrap_or_else(|| panic!("no loss record: {tenured:?}"));
    assert_eq!(record.exit, "Exit::Rerun(ControllerEvent)", "{record:?}");
    assert!(
        record.outstanding.metadata_commands >= 1 && record.outstanding.table_commands >= 1,
        "the held write of the journal block is outstanding at the loss: {record:?}"
    );
    assert_eq!(record.outstanding.payload_writes, 0, "{record:?}");
    let journal = record
        .journal
        .expect("the turn of the loss read the journal");
    assert!(journal.persisted < journal.head, "{record:?}");
    assert_eq!(
        (journal.certified <= journal.persisted, journal.persisted),
        (true, unwritten.journal.persisted),
        "with the block's write held, the persisted prefix stands as at the last answer: {record:?}"
    );
    assert_eq!(
        (record.taken, record.acked, record.owed),
        (sent, sent, Some(unwritten.owed)),
        "an act whose journal block is unwritten at the loss is not owed: {record:?}"
    );
    assert_eq!(
        (record.stop.unproven, record.stop.cut.as_deref()),
        (true, Some("shutdown")),
        "an owner that keeps a command it cannot end parts with an unproven stop, whose cut is the owner's \
         own refusal to shut down over the command it keeps: {record:?}"
    );
    assert!(
        matches!(&tenured.stopped, Stopped::Unproven(cut) if cut.ends_with("; stop shutdown")),
        "the tenure's own outcome joins the serving loop's cut ahead of that word, and the record leaves \
         that cut out: {:?}",
        tenured.stopped
    );
}

#[test]
fn a_loss_first_read_on_a_turn_whose_serving_turn_fails_is_sampled_ahead_of_the_fault() {
    use super::instants::Lost;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let acts = acts();
    let last = acts.steps().last().unwrap();
    let read = Request {
        op: Op::Get,
        ..asked(&acts, last)
    };
    let cut = (
        Some(Instant::Loss),
        Some(asked(&acts, last)),
        None,
        None,
        Some((read, Live::Cut)),
    );
    let (tenured, filled, parked) = first(&setup, &mut rig, &mut doubled, cut, |remote, filled| {
        use super::super::cell::channel::Call;
        // The wire fails and the device is lost at this get, so the call ends with the tenure.
        drop(remote.call(read));
        filled
    });
    filled.unwrap().unwrap();
    assert_eq!(parked.times.get(), 0, "{tenured:?}");
    assert_eq!(
        parked.polls.get(),
        0,
        "the wire's poll fails on every turn behind the get's, the turn that first reads the loss among them"
    );
    let record = Lost::read(&dir, &base, 1).unwrap();
    let record = record.unwrap_or_else(|| panic!("no loss record: {tenured:?}"));
    let sent = acts.steps().count() as u64;
    assert_eq!(
        (record.exit.as_str(), record.taken, record.acked),
        ("Exit::Rerun(ControllerEvent)", sent, sent),
        "the loop ends on the controller event of the turn whose serving turn failed: {record:?}"
    );
}

/// One turn of a tenure at which the owner answers `lost` where it is asked for its device's loss. Its report
/// reads 2 payload writes and 3 metadata commands outstanding, and its table 6 commands; its wire took two acts,
/// carried one of them and holds no acknowledgment.
fn turn<'t>(
    storage: &'t Storage<TestPlatform>,
    dir: &'t Path,
    publish: &'t dyn Fn(&str, &[u8]) -> std::io::Result<()>,
    lost: &'t dyn Fn() -> bool,
) -> Turn<'t> {
    static UNSTOPPED: fn() -> bool = || false;
    Turn {
        now_us: 0,
        acts: Counts {
            taken: 2,
            carried: 1,
            acked: 0,
            flight: None,
        },
        report: VolumeReport {
            writes_submitted: 5,
            writes_done: 2,
            writes_failed: 1,
            metadata_submitted: 4,
            metadata_done: 1,
            ..VolumeReport::default()
        },
        table_commands: 6,
        capture_lost: (LostTries::default(), 0),
        storage,
        session: 7,
        held_invalidations: 0,
        ending: false,
        stopped: &UNSTOPPED,
        faulted: false,
        dir,
        publish,
        refused: &|| false,
        lost,
    }
}

#[test]
fn a_watch_asks_for_the_loss_only_where_it_was_given_loss_samples_one_turn_and_records_it_once() {
    use super::instants::{Journal, Lost, Stop, exited, stopped};
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let journal = storage.with_suffix(|log| {
        let opened = opened(log);
        for block in 0..3 {
            let record = Change::Insert(wide(block, 8 * block as u64, 1));
            log.append(1 + block as u64, &record).unwrap();
            log.seal_cut();
            if block < 2 {
                let (lsn, _) = take(log).expect("a sealed block");
                log.written(lsn);
            }
        }
        log.certified(1);
        (opened, log.recorded().certified, log.durable(), log.head())
    });
    assert_eq!(
        journal.ok(),
        Some((true, 1, 2, 3)),
        "premise: one block is certified, two are written and a third is sealed"
    );
    let (asked, answer) = (Cell::new(0), Cell::new(true));
    let lost = || {
        asked.set(asked.get() + 1);
        answer.get()
    };
    let published = RefCell::new(Vec::new());
    let publish = |name: &str, bytes: &[u8]| {
        let record = (name.to_owned(), String::from_utf8(bytes.to_vec()).unwrap());
        published.borrow_mut().push(record);
        Ok(())
    };
    let watch = |instant: Option<Instant>| {
        Watch::of(&dir, &base, (1, KEYS), instant, Box::new(|| ())).unwrap()
    };
    let others = [
        Instant::PayloadWrite,
        Instant::SuffixWrite,
        Instant::Streaming,
    ];
    for instant in others.map(Some).into_iter().chain([None]) {
        assert!(!watch(instant).asks(), "{instant:?}");
        let guard = watching(watch(instant));
        turned(|| turn(&storage, &dir, &publish, &lost));
        exited(|| unreachable!("a watch with no sample takes no exit"));
        stopped(&Stopped::Clean, &publish);
        drop(guard);
    }
    assert_eq!(
        (asked.get(), published.borrow().len()),
        (0, 0),
        "a watch that was given another word, or none, never asks and records nothing"
    );
    assert!(watch(Some(Instant::Loss)).asks());

    let beside = || {
        let mut shown = turn(&storage, &dir, &publish, &lost);
        shown.report.writes_submitted += 5;
        shown.report.metadata_submitted += 5;
        shown.table_commands += 5;
        shown.acts.carried += 5;
        shown
    };
    let guard = watching(watch(Some(Instant::Loss)));
    answer.set(false);
    turned(beside);
    exited(|| unreachable!("a turn that read no loss left no sample"));
    answer.set(true);
    // The turn of the loss finds the capture mutex held, as a lane's thread can hold it on a cell.
    (storage.with_suffix(|_| turned(|| turn(&storage, &dir, &publish, &lost)))).unwrap();
    turned(beside);
    assert_eq!(
        asked.get(),
        2,
        "one reading a turn until the first that reads a loss, and none behind it"
    );
    exited(|| "Exit::Rerun(ControllerEvent)".to_owned());
    stopped(&Stopped::Unproven("halt".to_owned()), &publish);
    stopped(&Stopped::Clean, &publish);
    drop(guard);

    let guard = watching(watch(Some(Instant::Loss)));
    turned(|| turn(&storage, &dir, &publish, &lost));
    stopped(&Stopped::Clean, &publish);
    drop(guard);
    assert_eq!(
        published.borrow().len(),
        1,
        "one record for one loss, and none for a sample whose serving loop gave no exit"
    );

    let guard = watching(watch(Some(Instant::Loss)));
    answer.set(false);
    turned(beside);
    answer.set(true);
    turned(|| turn(&storage, &dir, &publish, &lost));
    turned(beside);
    exited(|| "Exit::Stopped".to_owned());
    stopped(&Stopped::Clean, &publish);
    drop(guard);
    let records = published.borrow();
    let read = |at: usize| {
        let (name, line) = &records[at];
        assert_eq!(name, "cell-loss.1");
        serde_json::from_str::<Lost>(line.trim_end()).unwrap()
    };
    let (unread, clean) = (read(0), read(1));
    assert_eq!(records.len(), 2);
    let counted = super::instants::Outstanding {
        payload_writes: 2,
        metadata_commands: 3,
        table_commands: 6,
    };
    assert_eq!(
        (unread.outstanding, clean.outstanding),
        (counted, counted),
        "each count is of the first turn that read the loss, and of no turn beside it: the report's submitted \
         less done and failed, and the table's commands"
    );
    assert_eq!(
        ((unread.taken, unread.acked), (clean.taken, clean.acked)),
        ((1, 0), (1, 0)),
        "the acts of which the wire carried a frame, which are not the two it took, and the acknowledged ones"
    );
    let words = Journal {
        certified: 1,
        persisted: 2,
        head: 3,
        end: Some(3),
    };
    assert_eq!(
        clean.journal,
        Some(words),
        "the journal's certified end, persisted prefix and head are the log's, each in its own word, and its \
         end is the head, since the open block holds no record"
    );
    assert_eq!(
        (unread.instant, unread.session, unread.exit.as_str()),
        (Instant::Loss, 7, "Exit::Rerun(ControllerEvent)")
    );
    assert_eq!(
        (unread.journal, unread.owed, &unread.stop),
        (
            None,
            None,
            &Stop {
                cut: Some("halt".to_owned()),
                unproven: true
            }
        ),
        "a turn whose one try of the capture mutex fails states no journal and no owed acts"
    );
    assert_eq!(
        (clean.journal.is_some(), clean.owed, clean.exit.as_str()),
        (true, Some(0), "Exit::Stopped"),
        "a turn whose try succeeds reads the journal: {clean:?}"
    );
    assert_eq!(
        clean.stop,
        Stop {
            cut: None,
            unproven: false
        },
        "a clean stop has no cut"
    );
}

/// The holder acquires the capture mutex before the turn and holds it until `lost` signals release: the turn's
/// acknowledgment encounters contention, and `lost` acquires the capture mutex after the holder releases it.
fn contended(
    storage: &Storage<TestPlatform>,
    dir: &Path,
    publish: &dyn Fn(&str, &[u8]) -> std::io::Result<()>,
    acked: u64,
) {
    use std::sync::mpsc;
    std::thread::scope(|threads| {
        let (held, holding) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let (freed, free) = mpsc::channel::<()>();
        threads.spawn(move || {
            let asked = storage.with_suffix(|_| {
                let _ = held.send(());
                released.recv_timeout(SPAN)
            });
            // The holder releases the capture mutex before `expect` can panic on a receive error.
            let _ = freed.send(());
            asked
                .expect("the holder takes the capture mutex")
                .expect("the watch asks for the loss while the capture mutex is held");
        });
        holding
            .recv_timeout(SPAN)
            .expect("the holder took the capture mutex ahead of the turn");
        let lost = || {
            release
                .send(())
                .expect("the holder waits for the loss's reading");
            free.recv_timeout(SPAN)
                .expect("the holder released the capture mutex");
            true
        };
        turned(|| {
            let mut shown = turn(storage, dir, publish, &lost);
            (shown.acts.carried, shown.acts.acked) = (acked, acked);
            shown
        });
    });
}

#[test]
fn a_loss_s_sample_gives_an_acknowledgment_with_no_end_yet_the_journal_s_end_of_its_own_try() {
    use super::instants::{Journal, Lost, exited, stopped};
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let published = RefCell::new(Vec::new());
    let publish = |_: &str, bytes: &[u8]| {
        (published.borrow_mut()).push(String::from_utf8(bytes.to_vec()).unwrap());
        Ok(())
    };
    let sampled = |ahead: &dyn Fn(), acked: u64| {
        let watch = Watch::of(&dir, &base, (1, KEYS), Some(Instant::Loss), Box::new(|| ()));
        let guard = watching(watch.unwrap());
        ahead();
        contended(&storage, &dir, &publish, acked);
        exited(|| "Exit::Rerun(ControllerEvent)".to_owned());
        stopped(&Stopped::Clean, &publish);
        drop(guard);
        let line = published.borrow_mut().pop().expect("the loss's record");
        assert!(published.borrow().is_empty(), "one record for one loss");
        let record: Lost = serde_json::from_str(line.trim_end()).unwrap();
        (record.acked, record.owed, record.journal)
    };
    let words = |certified: u64, persisted: u64, head: u64, end: u64| {
        Some(Journal {
            certified,
            persisted,
            head,
            end: Some(end),
        })
    };
    let open = storage.with_suffix(|log| {
        let opened = opened(log);
        log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
        (opened, log.head(), log.durable())
    });
    assert_eq!(
        open.ok(),
        Some((true, 0, 0)),
        "the first act's record lies in the open block"
    );
    assert_eq!(
        sampled(&|| (), 1),
        (1, Some(0), words(0, 0, 0, 1)),
        "an act whose record lies in the open block ends above the persisted prefix and is not owed"
    );
    let written = storage.with_suffix(|log| {
        log.seal_cut();
        let taken = take(log).map(|(lsn, _)| lsn);
        log.written(0);
        (taken, log.head(), log.durable())
    });
    assert_eq!(
        written.ok(),
        Some((Some(0), 1, 1)),
        "the block of the first act's record is written"
    );
    assert_eq!(
        sampled(&|| (), 1),
        (1, Some(1), words(0, 1, 1, 1)),
        "an act whose block is written ends at the persisted prefix and is owed"
    );
    let unlost = || false;
    let later = || {
        turned(|| {
            let mut shown = turn(&storage, &dir, &publish, &unlost);
            (shown.acts.carried, shown.acts.acked) = (1, 1);
            shown
        });
        let appended = storage.with_suffix(|log| log.append(2, &Change::Insert(wide(1, 8, 1))));
        appended.unwrap().unwrap();
    };
    assert_eq!(
        sampled(&later, 2),
        (2, Some(1), words(0, 1, 1, 2)),
        "the first act keeps the journal end 1 of its own turn and is owed; the second takes the end 2 of \
         the loss's try, with its record in the open block, and is not"
    );
}

#[test]
fn a_turn_whose_serving_turn_failed_parks_no_owner_and_answers_no_ask_and_still_samples_a_loss() {
    use super::instants::{Lost, exited, stopped};
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let published = RefCell::new(Vec::new());
    let publish = |name: &str, bytes: &[u8]| {
        let record = (name.to_owned(), String::from_utf8(bytes.to_vec()).unwrap());
        published.borrow_mut().push(record);
        Ok(())
    };
    let lost = || true;
    let shown = |faulted: bool| {
        let mut shown = turn(&storage, &dir, &publish, &lost);
        (shown.now_us, shown.faulted) = (ASK_PERIOD_US, faulted);
        (shown.acts.carried, shown.acts.acked) = (KEYS / 2, KEYS / 2);
        shown
    };
    let parks = Rc::new(Cell::new(0));
    let watch = |instant: Option<Instant>| {
        let counted = Rc::clone(&parks);
        let park = Box::new(move || counted.set(counted.get() + 1));
        watching(Watch::of(&dir, &base, (1, KEYS), instant, park).unwrap())
    };
    let seen = || (parks.get(), published.borrow().len());

    let held = watch(Some(Instant::PayloadWrite));
    turned(|| shown(true));
    assert_eq!(
        seen(),
        (0, 0),
        "a turn whose serving turn failed parks no owner and records no hold"
    );
    turned(|| shown(false));
    assert_eq!(
        seen(),
        (1, 1),
        "control: the same turn parks the owner behind its record where its serving turn served"
    );
    drop(held);
    published.borrow_mut().clear();

    assert_eq!(ask(&dir, &base, 1), Ok(1));
    let asked = watch(None);
    turned(|| shown(true));
    assert_eq!(
        seen(),
        (1, 0),
        "a turn whose serving turn failed answers no ask"
    );
    // Behind the failed turn the journal takes a record in its open block, so its end stands above the
    // persisted prefix. A watch that took the failed turn's counts gave its acknowledgments the end of that
    // turn, 0, and counts each as owed.
    let appended = storage.with_suffix(|log| {
        let opened = opened(log);
        log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
        (opened, log.head(), log.durable())
    });
    assert_eq!(
        appended.ok(),
        Some((true, 0, 0)),
        "premise: the record lies in the open block, above the persisted prefix"
    );
    turned(|| shown(false));
    drop(asked);
    let answers: Vec<_> = published.borrow_mut().drain(..).collect();
    let [(name, line)] = answers.as_slice() else {
        panic!("control: the ask that stood is answered once: {answers:?}");
    };
    let answer: Record = serde_json::from_str(line.trim_end()).unwrap();
    assert_eq!(
        (name.as_str(), answer.ask, answer.instant.as_str()),
        ("cell-instant.1", Some(1), ASKED),
        "control: the next turn that served answers the ask that stood over the failed one"
    );
    assert_eq!(
        (answer.acked, answer.owed),
        (KEYS / 2, 0),
        "a watch that was given no word takes nothing of the failed turn: its acknowledgments are first \
         counted on the turn that served, at that turn's journal end, and none is owed"
    );

    let losing = watch(Some(Instant::Loss));
    turned(|| shown(true));
    exited(|| "Exit::Rerun(ControllerEvent)".to_owned());
    stopped(&Stopped::Clean, &publish);
    drop(losing);
    let records = published.borrow();
    let [(name, line)] = records.as_slice() else {
        panic!("one record for the loss: {records:?}");
    };
    let record: Lost = serde_json::from_str(line.trim_end()).unwrap();
    assert_eq!(
        (name.as_str(), record.acked, record.session, parks.get()),
        ("cell-loss.1", KEYS / 2, 7, 1),
        "a loss first read on a turn whose serving turn failed is sampled with that turn's counts"
    );
}

#[test]
fn a_loss_record_whose_publication_is_refused_is_handed_over_once_and_no_second_time() {
    use super::instants::{Lost, exited, stopped};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let handed = RefCell::new(Vec::new());
    let refusing = |name: &str, bytes: &[u8]| {
        let record = (name.to_owned(), String::from_utf8(bytes.to_vec()).unwrap());
        handed.borrow_mut().push(record);
        Err(std::io::ErrorKind::AlreadyExists.into())
    };
    let lost = || true;
    let watch = || Watch::of(&dir, &base, (1, KEYS), Some(Instant::Loss), Box::new(|| ())).unwrap();
    let guard = watching(watch());
    turned(|| turn(&storage, &dir, &refusing, &lost));
    exited(|| "Exit::Rerun(ControllerEvent)".to_owned());
    stopped(&Stopped::Clean, &refusing);
    assert_eq!(handed.borrow().len(), 1, "the record is handed over");
    stopped(&Stopped::Clean, &refusing);
    drop(guard);
    {
        let handed = handed.borrow();
        let [(name, line)] = handed.as_slice() else {
            panic!("a refused record is handed over no second time: {handed:?}");
        };
        let record: Lost = serde_json::from_str(line.trim_end()).unwrap();
        assert_eq!(
            (name.as_str(), record.exit.as_str(), record.stop.unproven),
            ("cell-loss.1", "Exit::Rerun(ControllerEvent)", false),
            "the one handover carries the loss's record: {record:?}"
        );
    }
    // Behind a publication of the watch that failed, the watch tries no further publication of that record in
    // its tenure, and still tries the loss record's first publication, which has a name and a staging name of
    // its own: the answer to an ask is refused on a turn that reads no loss, and the loss of a later turn is
    // handed over once, to a publisher that takes it, with no answer tried again. The turn of the loss stands one
    // ask period behind the refused answer, so the watch looks for the standing ask again on it.
    handed.borrow_mut().clear();
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    let unlost = || false;
    let guard = watching(watch());
    turned(|| {
        let mut shown = turn(&storage, &dir, &refusing, &unlost);
        shown.now_us = ASK_PERIOD_US;
        shown
    });
    let answers: Vec<String> = (handed.borrow_mut().drain(..))
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        answers,
        ["cell-instant.1"],
        "premise: the answer's publication was tried"
    );
    let taking = |name: &str, bytes: &[u8]| {
        let record = (name.to_owned(), String::from_utf8(bytes.to_vec()).unwrap());
        handed.borrow_mut().push(record);
        Ok(())
    };
    turned(|| {
        let mut shown = turn(&storage, &dir, &refusing, &lost);
        shown.now_us = 2 * ASK_PERIOD_US;
        shown
    });
    exited(|| "Exit::Rerun(ControllerEvent)".to_owned());
    stopped(&Stopped::Clean, &taking);
    stopped(&Stopped::Clean, &taking);
    drop(guard);
    let handed_once = handed.borrow().clone();
    let [(name, line)] = handed_once.as_slice() else {
        panic!(
            "the loss record is handed over once behind a failed publication of an answer, and no answer is \
             tried again: {handed_once:?}"
        );
    };
    let record: Lost = serde_json::from_str(line.trim_end()).unwrap();
    assert_eq!(
        (name.as_str(), record.exit.as_str()),
        ("cell-loss.1", "Exit::Rerun(ControllerEvent)"),
        "the handover carries the loss's record: {record:?}"
    );
    // The same latch set on the turn of the loss itself: the watch samples the loss and then answers the
    // standing ask on that turn, and the answer's publication is refused. A further turn one ask period later
    // reads no loss and looks for the standing ask again: the watch holds the sample of the turn of the loss
    // and tries no second answer.
    handed.borrow_mut().clear();
    let names = || -> Vec<String> {
        (handed.borrow().iter())
            .map(|(name, _)| name.clone())
            .collect()
    };
    let guard = watching(watch());
    turned(|| {
        let mut shown = turn(&storage, &dir, &refusing, &lost);
        shown.now_us = ASK_PERIOD_US;
        shown
    });
    assert_eq!(
        names(),
        ["cell-instant.1"],
        "the watch answers the standing ask on the turn of the loss itself, once, and hands over nothing else"
    );
    turned(|| {
        let mut shown = turn(&storage, &dir, &refusing, &unlost);
        shown.now_us = 2 * ASK_PERIOD_US;
        shown
    });
    exited(|| "Exit::Rerun(ControllerEvent)".to_owned());
    stopped(&Stopped::Clean, &taking);
    drop(guard);
    assert_eq!(
        names(),
        ["cell-instant.1", "cell-loss.1"],
        "an answer refused on the turn of the loss, behind the loss's sample, bars no loss record"
    );
}

/// A loss record reads back as its watch wrote it, and its reader refuses a line that lacks the member `taken`
/// and each record that no watch writes.
#[test]
fn a_loss_record_is_read_as_its_watch_wrote_it_and_refused_where_it_lacks_taken_or_states_what_no_watch_writes()
 {
    use super::instants::{Lost, exited, line, stopped};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    assert_eq!(storage.with_suffix(opened).ok(), Some(true));
    let publish = |name: &str, bytes: &[u8]| super::super::cell::state::publish(&dir, name, bytes);
    let lost = || true;
    let watch = Watch::of(&dir, &base, (1, KEYS), Some(Instant::Loss), Box::new(|| ()));
    let guard = watching(watch.unwrap());
    turned(|| turn(&storage, &dir, &publish, &lost));
    exited(|| "Exit::Rerun(ControllerEvent)".to_owned());
    stopped(&Stopped::Unproven("halt".to_owned()), &publish);
    drop(guard);
    let record = Lost::read(&dir, &base, 1).unwrap();
    let record = record.expect("the loss record that the watch wrote");
    assert_eq!(
        (record.instant, record.taken, record.acked, record.owed),
        (Instant::Loss, 1, 0, Some(0)),
        "one act carried beyond the acknowledged ones: {record:?}"
    );
    let whole = line(&record);
    let read = |text: &str| {
        super::super::cell::state::publish(&dir, "cell-loss.1", text.as_bytes()).unwrap();
        Lost::read(&dir, &base, 1).map(|record| record.is_some())
    };
    assert_eq!(read(&whole), Ok(true), "{whole}");
    for (member, other, why) in [
        ("\"taken\":1,", "", "holds other members than its kind's"),
        (
            "\"instant\":\"loss\"",
            "\"instant\":\"streaming\"",
            "names streaming and no loss",
        ),
        (
            "\"owed\":0",
            "\"owed\":null",
            "states one of its journal and its owed acts alone",
        ),
        (
            "\"owed\":0",
            "\"owed\":1",
            "states more owed acts than acknowledged ones",
        ),
        (
            "\"acked\":0",
            "\"acked\":2",
            "states fewer taken acts than acknowledged ones",
        ),
        (
            "\"cut\":\"halt\"",
            "\"cut\":null",
            "states an unproven stop with no cut",
        ),
    ] {
        assert_eq!(whole.matches(member).count(), 1, "{member}: {whole}");
        assert_eq!(
            read(&whole.replace(member, other)),
            Err(format!("cell-loss.1 {why}")),
            "{other}"
        );
    }
}

#[test]
fn a_turn_with_no_watch_builds_no_view_and_the_serving_turn_reads_the_watch_once() {
    super::instants::turned(|| unreachable!("no watch is installed on this thread"));
    super::instants::exited(|| unreachable!("no watch takes the serving loop's exit"));
    super::instants::stopped(&Stopped::Clean, &|_, _| {
        unreachable!("no watch publishes a loss record")
    });
    let source = include_str!("owner.rs");
    let (exited, stopped) = ("super::instants::exited(", "super::instants::stopped(");
    for call in [exited, stopped] {
        assert_eq!(source.matches(call).count(), 1, "{call}: one call");
    }
    let served = source.find("let incarnated = incarnate(").unwrap();
    let returned = source.find("drop((submit, state));").unwrap();
    let handed = source.find(exited).unwrap();
    let in_hand = concat!(
        "        return Err(clocked(Ending::clean(WAITS)));\n",
        "    }\n",
        "    super::instants::exited(|| detail(&exit));\n",
        "    let last = link.status.take();\n",
    );
    assert!(
        served < returned && returned < handed && source.matches(in_hand).count() == 1,
        "the exit is handed over behind the serving loop's return, on no turn, in the statement behind the \
         return of a tenure that only waited, ahead of every later read of that exit"
    );
    assert_eq!(
        source
            .matches("exit => format!(\"Exit::{exit:?}\"),")
            .count(),
        1,
        "one wording of an exit serves the tenure's end and the loss record"
    );
    let tenured = source.find("let mut tenured = match opened {").unwrap();
    let stopped = source.find(stopped).unwrap();
    let proven = tenured
        + source[tenured..]
            .find("let unstopped = inside.unproven(rig);")
            .unwrap();
    let next = source.find("pub(super) fn turned(").unwrap();
    assert!(
        proven < stopped && stopped < next && !source[proven..stopped].contains("\n}"),
        "the stop's outcome is handed over in the function that matches on the open, behind its adjustment for \
         a rig that is not stopped and ahead of the next item, `turned`"
    );
    // The wire reads once, where it is built, whether its tenure was given `late`, which borrows no watch.
    let wire = include_str!("ops.rs");
    let late = "            late: super::instants::given_late(),\n";
    assert_eq!(
        (wire.matches("instants").count(), wire.matches(late).count()),
        (1, 1),
        "no watch stands on the path of a hit or of a fill"
    );
    assert!(
        !include_str!("relay.rs").contains("instants"),
        "no watch stands on the path of a hit or of a fill"
    );
    let call = "super::instants::turned(";
    assert_eq!(source.matches(call).count(), 1);
    let (ahead, behind) = source.split_once(call).unwrap();
    let turn = ahead.rfind("serving.turn(&gated, storage, now)").unwrap();
    assert!(
        ahead[turn..].lines().count() <= 5,
        "the watch is read directly behind the serving turn"
    );
    assert!(behind.contains("report: owner.volume_report(),"));
    assert!(behind.contains("lost: &lost,"));
    assert_eq!(
        (
            source.matches("owner.lost()").count(),
            ahead[turn..].matches("let lost = || owner.lost();").count()
        ),
        (1, 1),
        "the tenure reads its device's loss for the watch at one place, between the serving turn and the \
         watch's turn"
    );
    // The turn stands in the incarnation's hook `ran`: a serving turn that fails hands the watch its turn and
    // returns its fault behind it, ahead of the turn's next statement.
    let ran = ahead.rfind("let mut ran = || {").unwrap();
    let hooked = behind.find("let hooked = ran();").unwrap();
    let fault = "if let Err(why) = served {";
    let written = behind.find("match *write {").unwrap();
    assert!(ran < turn && written < hooked);
    assert_eq!(
        (
            ahead[turn..].matches("return").count(),
            behind[..written].matches(fault).count(),
            source.matches(fault).count(),
            behind.matches("faulted: served.is_err(),").count()
        ),
        (0, 1, 1, 1),
        "a serving turn that fails returns its fault behind the watch's turn, ahead of the turn's next \
         statement"
    );
    // The unit wires the tenure's live stop to the serving's own stop request.
    let unit = include_str!("commands.rs");
    let (_, gated) = unit.split_once("    let gated = Gated {\n").unwrap();
    let (gated, _) = gated.split_once("\n    };\n").unwrap();
    assert!(
        gated.contains("\n        stop_asked: &Serving::requested,\n"),
        "{gated}"
    );
}

#[test]
fn the_thread_s_watch_tells_a_tenure_that_was_given_late_and_no_other() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    assert!(!given_late(), "no watch is installed on this thread");
    let instants = [
        None,
        Some(Instant::PayloadWrite),
        Some(Instant::SuffixWrite),
        Some(Instant::Streaming),
        Some(Instant::Late),
    ];
    for instant in instants {
        let watch = Watch::of(&dir, &base, (1, KEYS), instant, Box::new(|| ())).unwrap();
        let watching = watching(watch);
        assert_eq!(given_late(), instant == Some(Instant::Late), "{instant:?}");
        drop(watching);
        assert!(!given_late(), "the watch leaves the thread with its guard");
    }
}

#[test]
fn a_guard_dropped_inside_a_turn_leaves_the_late_watch_installed_and_the_tenure_given_late() {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // The case runs on a thread of its own, and the watch that the refused drop leaves installed ends with it.
    let case = std::thread::spawn(move || {
        let late = Some(Instant::Late);
        let watch = Watch::of(&dir, &base, (1, KEYS), late, Box::new(|| ())).unwrap();
        let guard = Cell::new(Some(watching(watch)));
        let inside = Cell::new(None);
        // The turn's closure runs while the turn borrows the watch, and it ends in an unwind of its own, so
        // that it builds no turn.
        let turn = catch_unwind(AssertUnwindSafe(|| {
            super::instants::turned(|| {
                let dropped = catch_unwind(AssertUnwindSafe(|| drop(guard.take())));
                inside.set(Some((dropped.is_err(), given_late())));
                resume_unwind(Box::new("the case builds no turn"))
            });
        }));
        let installed = Cell::new(false);
        let again = catch_unwind(AssertUnwindSafe(|| {
            super::instants::turned(|| {
                installed.set(true);
                resume_unwind(Box::new("the case builds no turn"))
            });
        }));
        let ended = (turn.is_err(), again.is_err());
        (ended, inside.get(), installed.get(), given_late())
    });
    let (ended, inside, installed, late) = case.join().unwrap();
    assert_eq!(ended, (true, true));
    assert_eq!(
        inside,
        Some((true, true)),
        "the drop inside the turn panics at its take of the watch, ahead of the flag"
    );
    assert!(
        installed && late,
        "behind the caught panic the late watch is installed and the tenure reads as given late"
    );
}

#[test]
fn a_capture_that_unwinds_at_the_removed_watch_s_drop_leaves_no_watch_and_the_tenure_not_given_late()
 {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    struct Unwinding;
    impl Drop for Unwinding {
        fn drop(&mut self) {
            resume_unwind(Box::new("the capture unwinds at its drop"));
        }
    }
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let case = std::thread::spawn(move || {
        let capture = Unwinding;
        let park = Box::new(move || {
            let _held = &capture;
        });
        let late = Some(Instant::Late);
        let watch = Watch::of(&dir, &base, (1, KEYS), late, park).unwrap();
        let guard = watching(watch);
        let given = given_late();
        let dropped = catch_unwind(AssertUnwindSafe(|| drop(guard)));
        let payload = dropped
            .err()
            .and_then(|payload| payload.downcast_ref::<&str>().copied());
        let installed = Cell::new(false);
        let turn = catch_unwind(AssertUnwindSafe(|| {
            turned(|| {
                installed.set(true);
                resume_unwind(Box::new("the case builds no turn"))
            });
        }));
        (given, payload, turn.is_ok(), installed.get(), given_late())
    });
    let (given, payload, turn, installed, late) = case.join().unwrap();
    assert!(given, "the late watch is installed ahead of the drop");
    assert_eq!(
        payload,
        Some("the capture unwinds at its drop"),
        "the guard's drop unwinds with the capture's payload"
    );
    assert!(
        turn && !installed,
        "the slot is empty behind the caught unwind: a turn returns and calls no closure"
    );
    assert!(
        !late,
        "with no watch installed the tenure reads as not given late"
    );
}

#[test]
fn an_install_refused_inside_a_turn_leaves_the_standing_watch_installed_and_the_flag_as_it_stood() {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let marked = |instant: Option<Instant>, mark: &Rc<()>| {
        let mark = Rc::clone(mark);
        let park = Box::new(move || {
            let _held = &mark;
        });
        Watch::of(&dir, &base, (1, KEYS), instant, park).unwrap()
    };
    let late = Some(Instant::Late);
    for (standing, offered, given) in [(None, late, false), (late, None, true)] {
        let (stands, offers) = (Rc::new(()), Rc::new(()));
        let guard = watching(marked(standing, &stands));
        let offer = Cell::new(Some(marked(offered, &offers)));
        let refused = Cell::new(false);
        let turn = catch_unwind(AssertUnwindSafe(|| {
            turned(|| {
                let offer = offer.take().expect("the turn runs once");
                let install = catch_unwind(AssertUnwindSafe(|| watching(offer)));
                refused.set(install.is_err());
                resume_unwind(Box::new("the case builds no turn"))
            });
        }));
        assert!(
            turn.is_err() && refused.get(),
            "the install inside the turn panics at its borrow of the watch"
        );
        assert_eq!(
            (Rc::strong_count(&stands), Rc::strong_count(&offers)),
            (2, 1),
            "the standing watch holds its mark and the offered one is dropped"
        );
        assert_eq!(
            given_late(),
            given,
            "the flag reads the standing watch, {standing:?}, and not the offered one, {offered:?}"
        );
        drop(guard);
        assert_eq!(Rc::strong_count(&stands), 1, "the guard removes it");
    }
}

#[test]
fn an_act_is_owed_once_every_block_below_its_journal_end_is_written() {
    use super::instants::{end, owed};
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::{SESSION, shard, wide};
    use crate::storage::recovery::suffix::{SuffixLimits, SuffixLog};
    use crate::storage::recovery::suffix_tests::take;
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 64,
        rest_ns: 50_000_000,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 16,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 16,
    };
    let mut log = SuffixLog::default();
    let identity = (crate::storage::record::Crc32c::detect(), shard());
    assert!(log.open(identity, (limits, &layout), suffix, 0));
    log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
    let first = end(&log);
    assert_eq!((log.head(), first, log.durable()), (0, 1, 0));
    assert_eq!(
        owed(&[first], log.durable()),
        0,
        "the record's block is open"
    );
    log.seal_cut();
    assert_eq!((log.head(), end(&log), log.durable()), (1, 1, 0));
    assert!(log.pending(), "the sealed block waits to be taken");
    assert_eq!(
        owed(&[first], log.durable()),
        0,
        "the record's block is sealed and no write of it is submitted"
    );
    let (taken, _) = take(&mut log).expect("a sealed block");
    assert!(!log.pending(), "the block's write is outstanding");
    assert_eq!(
        owed(&[first], log.durable()),
        0,
        "the record's block is taken and its write is outstanding"
    );
    log.written(taken);
    assert_eq!(owed(&[first], log.durable()), 1, "the block is written");
    let written = |log: &mut SuffixLog| {
        let (lsn, _) = take(log).expect("a sealed block");
        log.written(lsn);
    };
    let rest = end(&log);
    assert_eq!((log.head(), rest, log.durable()), (1, 1, 1));
    assert_eq!(
        owed(&[rest], log.durable()),
        1,
        "a sealed and written block behind an empty open block"
    );
    log.append(2, &Change::Insert(wide(1, 8, 1))).unwrap();
    let late = end(&log);
    assert_eq!((late, owed(&[late], log.durable())), (2, 0));
    assert_eq!(
        owed(&[first, late], log.durable()),
        1,
        "the prefix lies between two samples: the earlier act is owed and the later is not"
    );
    log.seal_cut();
    written(&mut log);
    assert_eq!(
        owed(&[first, late], log.durable()),
        2,
        "a sample behind a further record is owed once that record's block is written"
    );
}

/// Tests use `Handed` to drive tenure turns manually against owner-fixture storage.
struct Handed<'h> {
    storage: &'h Storage<TestPlatform>,
    dir: &'h Path,
    of: (u64, u64),
    published: Cell<u32>,
}

impl Handed<'_> {
    fn turn(&self, now_us: u64, acts: Counts, report: VolumeReport) {
        let publish = |name: &str, bytes: &[u8]| {
            self.published.set(self.published.get() + 1);
            super::super::cell::state::publish(self.dir, name, bytes)
        };
        turned(|| Turn {
            now_us,
            acts,
            report,
            table_commands: 0,
            capture_lost: (LostTries::default(), 0),
            storage: self.storage,
            session: self.of.1,
            held_invalidations: 0,
            ending: false,
            stopped: &|| false,
            faulted: false,
            dir: self.dir,
            publish: &publish,
            refused: &|| false,
            lost: &|| false,
        });
    }

    fn record(&self) -> Option<Record> {
        Record::read(self.dir, &based(self.dir), self.of.0).unwrap()
    }
}

fn object(n: u8) -> [u8; 32] {
    let mut key = [0; 32];
    key[0] = n;
    key
}

fn extents(storage: &Storage<TestPlatform>) -> Vec<(HeldExtent, bool)> {
    let (mut held, mut facts) = (Vec::new(), Vec::new());
    storage.held_extents_into(&mut held).expect("a live pool");
    storage.slot_facts_into(&mut facts).expect("a live pool");
    let resident = |extent: &HeldExtent| facts[extent.holder.slot_index()].resident;
    held.iter()
        .map(|extent| (extent.clone(), resident(extent)))
        .collect()
}

#[test]
fn the_ranges_of_a_fill_in_flight_leave_out_an_extent_held_when_it_was_taken_and_a_resident_one() {
    use crate::storage::owner_fixture::{Device, arena, invalidate, publish, storage_filling};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = storage_filling(4, 3);
    let arena = arena(4);
    let mut device = Device::new(&storage, &arena);
    publish(&storage, &mut device, &object(1), 16, &[7; 4096]);
    publish(&storage, &mut device, &object(2), 16, &[8; 4096]);
    invalidate(&storage, &object(2)).expect("the invalidation");
    let stood = extents(&storage);
    let retired: Vec<_> = stood.iter().filter(|(_, resident)| !resident).collect();
    assert_eq!(
        (stood.len(), retired.len()),
        (2, 1),
        "a resident extent and a retired one stand: {stood:?}"
    );
    let retired = retired[0].0.clone();
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (1, 2), held, park).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (1, (7 << 32) + 1),
        published: Cell::new(0),
    };
    let refill = Request {
        op: Op::Fill,
        key: 1,
        version: 2,
        class: 0,
    };
    let taken = Counts {
        taken: 4,
        carried: 4,
        acked: 3,
        flight: Some(refill),
    };
    let idle = VolumeReport::default();
    tenure.turn(ASK_PERIOD_US, taken, idle);
    assert_eq!(
        (tenure.published.get(), parks.get()),
        (0, 0),
        "no payload write is outstanding and no ask stands"
    );
    let filling = storage
        .reserve(Some(0), Some(64), &mut WorkBudget::new(1 << 16))
        .expect("an extent");
    let listed = extents(&storage);
    let fresh = listed
        .iter()
        .find(|(extent, _)| extent.holder == filling.id());
    let (fresh, resident) = fresh.expect("the lens lists the filling slot").clone();
    assert!(!resident, "the fill in flight is not published");
    assert!(
        listed.contains(&(retired.clone(), false)),
        "the retired extent stays held beside the fill: {listed:?}"
    );
    let only = vec![[fresh.bytes.start, fresh.bytes.end]];
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    tenure.turn(2 * ASK_PERIOD_US, taken, idle);
    let answer = tenure.record().expect("the answer to the first ask");
    assert_eq!(
        (answer.ask, &answer.ranges),
        (Some(1), &only),
        "the retired extent was held when the fill was taken: {retired:?}"
    );
    publish(&storage, &mut device, &object(3), 16, &[9; 4096]);
    let listed = extents(&storage);
    let known = [&retired.holder, &fresh.holder];
    let later = |(extent, resident): &&(HeldExtent, bool)| {
        *resident && !stood.iter().any(|(held, _)| held.holder == extent.holder)
    };
    let later: Vec<_> = listed.iter().filter(later).collect();
    assert_eq!(later.len(), 1, "one resident extent more: {listed:?}");
    assert!(!known.contains(&&later[0].0.holder), "{listed:?}");
    assert!(
        listed.contains(&(retired.clone(), false)) && listed.contains(&(fresh.clone(), false)),
        "the retired extent and the filling one stand as they stood: {listed:?}"
    );
    assert_eq!(ask(&dir, &base, 1), Ok(2));
    tenure.turn(3 * ASK_PERIOD_US, taken, idle);
    let answer = tenure.record().expect("the answer to the second ask");
    assert_eq!(
        (answer.ask, &answer.ranges),
        (Some(2), &only),
        "a resident slot's extent is no range of the fill in flight: {later:?}"
    );
    let writing = VolumeReport {
        writes_submitted: 1,
        ..idle
    };
    tenure.turn(3 * ASK_PERIOD_US + 1, taken, writing);
    assert_eq!(parks.get(), 1, "the fill's payload write is outstanding");
    let hold = tenure.record().expect("the record of the hold");
    let word = Instant::PayloadWrite.word();
    assert_eq!((hold.instant.as_str(), hold.ask), (word, None));
    assert_eq!(
        (hold.outstanding.payload_writes, hold.acked, &hold.ranges),
        (1, 3, &only),
        "the hold behind the invalidation names the fill's extent alone: {hold:?}"
    );
    let flight = hold.in_flight.as_ref().expect("the refill in flight");
    assert_eq!(
        (flight.op.as_str(), flight.key, flight.version),
        ("fill", 1, 2)
    );
    assert_eq!((hold.unlisted_rise, hold.reuse), (0, None));
    tenure.turn(5 * ASK_PERIOD_US, taken, writing);
    assert_eq!(
        (tenure.published.get(), parks.get()),
        (3, 1),
        "a parked watch publishes nothing more"
    );
    drop(filling);
}

#[test]
fn an_answer_of_a_tenure_with_no_held_instant_armed_names_no_range_of_the_fill_in_flight() {
    use crate::storage::owner_fixture::{Device, arena, publish, storage_filling};
    let refill = Request {
        op: Op::Fill,
        key: 1,
        version: 2,
        class: 0,
    };
    let taken = Counts {
        taken: 4,
        carried: 4,
        acked: 3,
        flight: Some(refill),
    };
    // The instant the tenure was given, its pattern's count of keys, and whether three acknowledged acts arm
    // its watch: they arm a held instant over two keys and none over eight.
    let rows = [
        ("no instant", None, 2, false),
        ("streaming", Some(Instant::Streaming), 2, false),
        (
            "a held instant below half of the first fills",
            Some(Instant::PayloadWrite),
            8,
            false,
        ),
        ("a held instant armed", Some(Instant::PayloadWrite), 2, true),
    ];
    for (row, instant, keys, armed) in rows {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = storage_filling(4, 3);
        let arena = arena(4);
        let mut device = Device::new(&storage, &arena);
        publish(&storage, &mut device, &object(1), 16, &[7; 4096]);
        let watch = Watch::of(&dir, &base, (1, keys), instant, Box::new(|| ())).unwrap();
        let _watching = watching(watch);
        let tenure = Handed {
            storage: &storage,
            dir: &dir,
            of: (1, (7 << 32) + 1),
            published: Cell::new(0),
        };
        let idle = VolumeReport::default();
        // The wire takes the refill on this turn, beside one resident extent.
        tenure.turn(ASK_PERIOD_US, taken, idle);
        assert_eq!(
            tenure.published.get(),
            0,
            "{row}: no ask stands and no payload write is outstanding"
        );
        let filling = storage
            .reserve(Some(0), Some(64), &mut WorkBudget::new(1 << 16))
            .expect("an extent");
        let listed = extents(&storage);
        let fresh = listed
            .iter()
            .find(|(extent, _)| extent.holder == filling.id());
        let (fresh, resident) = fresh.expect("the lens lists the filling slot").clone();
        assert!(
            !resident,
            "{row}: premise: the fill in flight holds an extent that is not published"
        );
        assert_eq!(ask(&dir, &base, 1), Ok(1));
        tenure.turn(2 * ASK_PERIOD_US, taken, idle);
        let answer = tenure.record().expect("the answer to the ask");
        let flight = answer.in_flight.as_ref();
        assert_eq!(
            (
                answer.ask,
                flight.map(|flight| (flight.op.as_str(), flight.key))
            ),
            (Some(1), Some(("fill", 1))),
            "{row}: the answer names the fill in flight"
        );
        let ranges = match armed {
            true => vec![[fresh.bytes.start, fresh.bytes.end]],
            false => Vec::new(),
        };
        assert_eq!(
            (&answer.ranges, answer.unlisted_rise),
            (&ranges, 0),
            "{row}: an armed watch alone copied the holders when the fill was taken, so its answer alone \
             names the fill's extent: {fresh:?}"
        );
        drop(filling);
    }
}

#[test]
fn an_armed_hold_reads_the_tenure_s_stop_once_on_the_turn_that_parks_and_on_no_turn_before_it() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (1, 2), held, park).unwrap();
    let _watching = watching(watch);
    let (reads, published) = (Cell::new(0), Cell::new(0));
    let stopped = || {
        reads.set(reads.get() + 1);
        false
    };
    let publish = |name: &str, bytes: &[u8]| {
        published.set(published.get() + 1);
        super::super::cell::state::publish(&dir, name, bytes)
    };
    // One turn of the watch, and behind it the reads of the stop, the parks and the publications so far.
    let turn = |now_us: u64, acked: u64, report: VolumeReport| {
        let acts = Counts {
            taken: acked,
            carried: acked,
            acked,
            flight: None,
        };
        turned(|| Turn {
            now_us,
            acts,
            report,
            table_commands: 0,
            capture_lost: (LostTries::default(), 0),
            storage: &storage,
            session: (7 << 32) + 1,
            held_invalidations: 0,
            ending: false,
            stopped: &stopped,
            faulted: false,
            dir: &dir,
            publish: &publish,
            refused: &|| false,
            lost: &|| false,
        });
        (reads.get(), parks.get(), published.get())
    };
    let idle = VolumeReport::default();
    let writing = VolumeReport {
        writes_submitted: 1,
        ..idle
    };
    assert_eq!(
        turn(1, 0, writing),
        (0, 0, 0),
        "a watch that is not armed reads no stop"
    );
    for now_us in [2, 3] {
        assert_eq!(
            turn(now_us, 3, idle),
            (0, 0, 0),
            "an armed hold reads no stop on a turn with no payload write outstanding"
        );
    }
    assert_eq!(
        turn(4, 3, writing),
        (1, 1, 1),
        "the turn that parks reads the stop once, as its last read ahead of the record"
    );
    let hold = Record::read(&dir, &base, 1).unwrap();
    let hold = hold.expect("the record of the hold");
    assert_eq!(
        (hold.instant.as_str(), hold.outstanding.payload_writes),
        (Instant::PayloadWrite.word(), 1)
    );
    assert_eq!(
        turn(5, 3, writing),
        (1, 1, 1),
        "a parked watch reads no stop"
    );
}

#[test]
fn the_watch_looks_for_an_ask_once_in_the_ask_period_of_the_turn_clock() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let watch = Watch::of(&dir, &base, (1, KEYS), None, Box::new(|| ())).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (1, (7 << 32) + 1),
        published: Cell::new(0),
    };
    let answered = |now_us: u64| {
        tenure.turn(now_us, Counts::default(), VolumeReport::default());
        let answer = tenure.record().and_then(|record| record.ask);
        (tenure.published.get(), answer)
    };
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    assert_eq!(
        answered(ASK_PERIOD_US - 1),
        (0, None),
        "a turn inside the first period reads no ask"
    );
    assert_eq!(
        answered(ASK_PERIOD_US),
        (1, Some(1)),
        "the turn at the period answers"
    );
    assert_eq!(ask(&dir, &base, 1), Ok(2));
    for inside in [ASK_PERIOD_US, 2 * ASK_PERIOD_US - 1] {
        assert_eq!(
            answered(inside),
            (1, Some(1)),
            "{inside}: the second ask stands unread inside the period of the look that answered"
        );
    }
    assert_eq!(answered(2 * ASK_PERIOD_US), (2, Some(2)));
    assert_eq!(
        answered(3 * ASK_PERIOD_US),
        (2, Some(2)),
        "a look that finds no ask above the answered one publishes nothing"
    );
    assert_eq!(ask(&dir, &base, 1), Ok(3));
    assert_eq!(
        answered(4 * ASK_PERIOD_US - 1),
        (2, Some(2)),
        "a look that found no ask begins a period too"
    );
    assert_eq!(answered(4 * ASK_PERIOD_US), (3, Some(3)));
}

/// `opened` opens `log` over a delta region of sixteen blocks and returns whether its admission opened.
fn opened(log: &mut crate::storage::recovery::suffix::SuffixLog) -> bool {
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    use crate::storage::recovery::delta_tests::{SESSION, shard};
    use crate::storage::recovery::suffix::SuffixLimits;
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 64,
        rest_ns: 50_000_000,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 16,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 16,
    };
    let identity = (crate::storage::record::Crc32c::detect(), shard());
    log.open(identity, (limits, &layout), suffix, 0)
}

/// The owner took the invalidation where its count of held INVALIDATEs rose over the flight, or behind a flight that
/// ended with no answer. The removal's record is persisted once the prefix reaches the journal's end at that turn,
/// and a take that appended none has none persisted.
#[test]
fn a_removal_is_persisted_from_the_prefix_that_covers_the_journal_as_the_owner_took_it() {
    use crate::storage::recovery::delta::{Cause, Record as Change};
    use crate::storage::recovery::delta_tests::{remove, wide};
    let storage = crate::storage::owner_fixture::storage(8);
    let logged = storage.with_suffix(|log| {
        let opened = opened(log);
        log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
        log.seal_cut();
        log.append(1, &Change::Insert(wide(1, 1, 1))).unwrap();
        (opened, log.head())
    });
    assert_eq!(logged.ok(), Some((true, 1)), "one block is sealed");
    let (fills, removes) = (Some(Op::Fill), Some(Op::Invalidate));
    let stated = |persisted: [bool; 3]| {
        persisted.map(|persisted| {
            Some(Removal {
                key: 3,
                version: 1,
                persisted,
            })
        })
    };
    let (taken, bare) = (stated([false, false, true]), stated([false; 3]));
    let tenures = [
        vec![
            (fills, 0, 0, false, [None; 3], "a fill removes nothing"),
            (removes, 1, 1, false, [None; 3], "another one is held"),
            (removes, 1, 2, true, taken, "its block is open"),
            (None, 1, 2, false, taken, "its flight ended unanswered"),
            (fills, 1, 2, false, taken, "another act flies"),
            (None, 2, 2, false, taken, "that act's acknowledgment"),
            (removes, 2, 2, false, taken, "the act is sent again"),
            (None, 3, 1, false, [None; 3], "its own acknowledgment"),
        ],
        vec![
            (removes, 0, 0, false, [None; 3], "the act is sent"),
            (None, 0, 1, true, taken, "taken as its flight ended"),
        ],
        vec![
            (removes, 0, 0, false, [None; 3], "the act is sent"),
            (None, 0, 0, false, [None; 3], "its flight ends untaken"),
            (None, 0, 1, true, taken, "a frame of it is taken later"),
        ],
        vec![
            (removes, 0, 0, false, [None; 3], "the act is sent"),
            (removes, 0, 1, false, bare, "unread: a take of no resident"),
            (removes, 0, 1, true, bare, "a later record of another act"),
        ],
        vec![
            (removes, 0, 0, false, [None; 3], "the act is sent"),
            (removes, 0, 1, false, bare, "a take of no resident"),
        ],
    ];
    for rows in tenures {
        let mut pass = Pass::new(PassStage::PublishSubmitted);
        for (flight, acked, held, appends, removal, what) in rows {
            if appends {
                let removed = remove(&wide(0, 0, 1), Cause::Invalidate);
                let appended = storage.with_suffix(|log| log.append(1, &removed).is_ok());
                assert_eq!(appended.ok(), Some(true), "{what}");
            }
            let flight = flight.map(|op| Request {
                op,
                key: 3,
                version: 1,
                class: 0,
            });
            let acts = Counts {
                taken: 1,
                carried: acked,
                acked,
                flight,
            };
            let mut note = || pass.note_removal(&still(&storage, acts, held));
            match what.starts_with("unread") {
                true => storage.with_suffix(|_| note()).unwrap(),
                false => note(),
            }
            let stated = [0, 1, 2].map(|persisted| pass.stated(persisted).removal);
            assert_eq!(stated, removal, "{what}");
        }
    }
}

#[test]
fn a_suffix_hold_waits_while_the_sealed_block_is_queued_beside_another_metadata_command() {
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let sealed = storage.with_suffix(|log| {
        let opened = opened(log);
        log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
        log.seal_cut();
        (opened, log.durable(), log.head(), log.pending())
    });
    assert_eq!(
        sealed.ok(),
        Some((true, 0, 1, true)),
        "the sealed block waits for its write"
    );
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::SuffixWrite);
    let watch = Watch::of(&dir, &base, (1, 2), held, park).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (1, (7 << 32) + 1),
        published: Cell::new(0),
    };
    let armed = Counts {
        taken: 1,
        carried: 1,
        acked: 1,
        flight: None,
    };
    let other = VolumeReport {
        metadata_submitted: 1,
        ..VolumeReport::default()
    };
    tenure.turn(ASK_PERIOD_US, armed, other);
    assert_eq!(
        (parks.get(), tenure.published.get(), tenure.record()),
        (0, 0, None),
        "the outstanding metadata command is no write of the queued block"
    );
    let taken = storage.with_suffix(|log| (take(log).map(|(lsn, _)| lsn), log.pending()));
    assert_eq!(
        taken.ok(),
        Some((Some(0), false)),
        "the block's write is issued"
    );
    let written = VolumeReport {
        metadata_submitted: 2,
        metadata_done: 1,
        ..VolumeReport::default()
    };
    tenure.turn(ASK_PERIOD_US + 1, armed, written);
    assert_eq!((parks.get(), tenure.published.get()), (1, 1));
    let hold = tenure.record().expect("the record of the hold");
    let word = Instant::SuffixWrite.word();
    assert_eq!((hold.instant.as_str(), hold.ask), (word, None));
    assert_eq!(
        (
            hold.outstanding.metadata_commands,
            hold.journal.persisted,
            hold.journal.head
        ),
        (1, 0, 1),
        "the same count of metadata commands parks once the block is taken: {hold:?}"
    );
    assert_eq!(
        (&hold.in_flight, hold.ranges.len()),
        (&None, 0),
        "no fill is in flight, so the record names no range"
    );
}

/// The two held instants at their bounds. A payload write that failed has ended: the hold counts it among the
/// writes that are done. A metadata command outstanding below a journal whose persisted prefix stands at its
/// head is no write of a journal block: the suffix's hold waits for a block above the prefix.
#[test]
fn a_failed_payload_write_is_none_outstanding_and_a_suffix_hold_waits_for_a_block_above_the_persisted_prefix()
 {
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let armed = Counts {
        taken: 1,
        carried: 1,
        acked: 1,
        flight: None,
    };
    let run = |instant: Instant, reports: [VolumeReport; 2], written: bool| {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = crate::storage::owner_fixture::storage(8);
        let words = storage.with_suffix(|log| {
            let opened = opened(log);
            (opened, log.durable(), log.head(), log.pending())
        });
        assert_eq!(
            words.ok(),
            Some((true, 0, 0, false)),
            "the journal holds no block: its persisted prefix stands at its head"
        );
        let parks = Rc::new(Cell::new(0));
        let parking = Rc::clone(&parks);
        let park = Box::new(move || parking.set(parking.get() + 1));
        let watch = Watch::of(&dir, &base, (1, 2), Some(instant), park).unwrap();
        let _watching = watching(watch);
        let tenure = Handed {
            storage: &storage,
            dir: &dir,
            of: (1, (7 << 32) + 1),
            published: Cell::new(0),
        };
        let [ended, outstanding] = reports;
        tenure.turn(ASK_PERIOD_US, armed, ended);
        let waited = (parks.get(), tenure.published.get(), tenure.record());
        if written {
            let taken = storage.with_suffix(|log| {
                log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
                log.seal_cut();
                (take(log).map(|(lsn, _)| lsn), log.durable(), log.head())
            });
            assert_eq!(
                taken.ok(),
                Some((Some(0), 0, 1)),
                "a block above the persisted prefix, with its write issued"
            );
        }
        tenure.turn(ASK_PERIOD_US + 1, armed, outstanding);
        (waited, parks.get(), tenure.record())
    };
    let failed = VolumeReport {
        writes_submitted: 1,
        writes_failed: 1,
        ..VolumeReport::default()
    };
    let pending = VolumeReport {
        writes_submitted: 2,
        writes_failed: 1,
        ..VolumeReport::default()
    };
    let (waited, parks, hold) = run(Instant::PayloadWrite, [failed, pending], false);
    assert_eq!(
        waited,
        (0, 0, None),
        "one payload write submitted and failed: none is outstanding, and the owner serves on"
    );
    let hold = hold.expect("the record of the hold behind the second write");
    assert_eq!(
        (
            parks,
            hold.instant.as_str(),
            hold.outstanding.payload_writes
        ),
        (1, Instant::PayloadWrite.word(), 1),
        "a second write neither done nor failed parks the owner, and the record counts it alone"
    );
    let command = VolumeReport {
        metadata_submitted: 1,
        ..VolumeReport::default()
    };
    let (waited, parks, hold) = run(Instant::SuffixWrite, [command, command], true);
    assert_eq!(
        waited,
        (0, 0, None),
        "a metadata command outstanding while the persisted prefix stands at the head parks no owner"
    );
    let hold = hold.expect("the record of the hold behind the block's write");
    assert_eq!(
        (parks, hold.journal.persisted, hold.journal.head),
        (1, 0, 1),
        "the same count of metadata commands parks once a block stands above the prefix: {hold:?}"
    );
}

#[test]
fn a_tenure_behind_an_earlier_start_counts_the_recorded_ranges_under_its_own_resident_slots() {
    use crate::storage::owner_fixture::{Device, arena, invalidate, publish, storage_filling};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let owned = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&owned);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let first = opening(&dir, 1).session.expect("the session of start 1");
    let storage = storage_filling(4, 3);
    let arena = arena(4);
    let mut device = Device::new(&storage, &arena);
    for n in 1..=3 {
        publish(&storage, &mut device, &object(n), 16, &[n; 4096]);
    }
    let mut slots = extents(&storage);
    slots.sort_by_key(|(extent, _)| extent.bytes.start);
    let [one, two, three] = [0, 1, 2].map(|at| slots[at].0.clone());
    assert_eq!(slots.len(), 3, "{slots:?}");
    assert_eq!(
        two.bytes.end, three.bytes.start,
        "two extents lie side by side: {slots:?}"
    );
    let sessions = storage.live_pool().expect("a live pool").generations();
    let own = first + (1 << 32);
    let moved = |extent: &HeldExtent, session: u64| {
        sessions[extent.holder.slot_index()].store(session, Ordering::Relaxed);
    };
    // The two ranges distinguish coverage of a single extent from coverage spanning two adjacent extents.
    let ranges = vec![
        [one.bytes.start, one.bytes.end],
        [two.bytes.start, three.bytes.end],
    ];
    {
        let watch = Watch::of(&dir, &base, (1, KEYS), None, Box::new(|| ())).unwrap();
        let _watching = watching(watch);
        let tenure = Handed {
            storage: &storage,
            dir: &dir,
            of: (1, first),
            published: Cell::new(0),
        };
        assert_eq!(ask(&dir, &base, 1), Ok(1));
        tenure.turn(ASK_PERIOD_US, Counts::default(), VolumeReport::default());
        let record = tenure.record().expect("the answer of start 1");
        assert_eq!((record.session, record.reuse), (first, None));
        let mut record = as_hold(record, ranges[0]);
        record.ranges = ranges.clone();
        let text = super::instants::line(&record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
    }
    for extent in [&one, &two, &three] {
        moved(extent, first);
    }
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (2, KEYS), held, park).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (2, own),
        published: Cell::new(0),
    };
    let writing = VolumeReport {
        writes_submitted: 1,
        ..VolumeReport::default()
    };
    let refilling = Counts {
        taken: KEYS + 1,
        carried: KEYS + 1,
        acked: KEYS,
        flight: None,
    };
    let covered = |number: u64| {
        assert_eq!(ask(&dir, &base, 2), Ok(number));
        tenure.turn(number * ASK_PERIOD_US, refilling, writing);
        let record = tenure.record().expect("the answer of start 2");
        assert_eq!((record.ask, record.session), (Some(number), own));
        let reuse = record
            .reuse
            .expect("a tenure behind start 1 states its reuse");
        assert_eq!((reuse.earlier, reuse.ranges), (1, 2), "{record:?}");
        reuse.covered
    };
    assert_eq!(
        covered(1),
        0,
        "resident slots of the earlier session lie over both ranges and cover none"
    );
    moved(&one, own);
    assert_eq!(
        covered(2),
        1,
        "the first range lies under a slot of this tenure"
    );
    moved(&two, own);
    assert_eq!(
        covered(3),
        1,
        "the second range's tail lies under a slot of the earlier session"
    );
    moved(&three, own);
    assert_eq!(
        covered(4),
        2,
        "two slots of this tenure cover the second range"
    );
    invalidate(&storage, &object(1)).expect("the invalidation");
    let retired: Vec<_> = extents(&storage)
        .into_iter()
        .filter(|(_, resident)| !resident)
        .collect();
    assert_eq!(retired.len(), 1, "{retired:?}");
    assert_eq!(
        covered(5),
        1,
        "a slot of this tenure that is retired covers nothing: {retired:?}"
    );
    assert_eq!(
        parks.get(),
        0,
        "a start behind an earlier start holds at no payload write"
    );
}

#[test]
fn a_publisher_s_sample_gives_each_acknowledgment_with_no_end_yet_the_journal_end_of_its_own_try() {
    use super::instants::{late, owed, sampled};
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let storage = crate::storage::owner_fixture::storage(8);
    let appended = storage.with_suffix(|log| {
        let opened = opened(log);
        log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
        opened
    });
    assert_eq!(appended.ok(), Some(true));
    // Two acts are acknowledged and neither has an end yet: each acknowledgment's own try found the mutex held.
    // The open block holds a record, so the sample states the journal's end one block past the head: a sample that
    // stated the head there would show a reader of the record an idle journal over an unwritten record.
    let mut ends = Vec::new();
    let (unwritten, pending) = sampled(&storage, &mut ends, 2).expect("the try succeeds");
    assert_eq!(
        (
            unwritten.persisted,
            unwritten.head,
            unwritten.end,
            pending,
            ends.as_slice()
        ),
        (0, 0, Some(1), false, &[1, 1][..]),
        "each late acknowledgment takes the end of the publisher's own try, one block past the head"
    );
    assert_eq!(
        owed(&ends, unwritten.persisted),
        0,
        "the open block is unwritten"
    );
    let written = storage.with_suffix(|log| {
        log.seal_cut();
        let (lsn, _) = take(log).expect("a sealed block");
        log.written(lsn);
    });
    assert_eq!(written.ok(), Some(()));
    // One act took its end on its own turn, and two more were acknowledged behind it with no end.
    let mut ends = vec![1];
    let (journal, _) = sampled(&storage, &mut ends, 3).expect("the try succeeds");
    assert_eq!(
        (
            journal.persisted,
            journal.head,
            journal.end,
            ends.as_slice()
        ),
        (1, 1, Some(1), &[1, 1, 1][..])
    );
    assert_eq!(
        owed(&ends, journal.persisted),
        3,
        "the record counts every act its turn counts as acknowledged, as the sample of a loss does"
    );
    // A sample whose try finds the mutex held reads nothing and gives no acknowledgment an end.
    let mut short = vec![1];
    let held = storage.with_suffix(|_| sampled(&storage, &mut short, 3));
    assert_eq!((held.ok(), short.as_slice()), (Some(None), &[1][..]));
    // An end that stands is kept as it is, and no end is taken away.
    let mut kept = vec![0, 0, 0];
    late(&mut kept, 2, 9);
    assert_eq!(kept, [0, 0, 0]);
    late(&mut kept, 4, 9);
    assert_eq!(kept, [0, 0, 0, 9]);
}

#[test]
fn a_hold_and_an_answer_count_as_owed_an_act_whose_acknowledgment_s_own_try_found_the_mutex_held() {
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    for held in [None, Some(Instant::PayloadWrite)] {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = crate::storage::owner_fixture::storage(8);
        let written = storage.with_suffix(|log| {
            let opened = opened(log);
            log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
            log.seal_cut();
            let (lsn, _) = take(log).expect("a sealed block");
            log.written(lsn);
            (opened, log.durable(), log.head())
        });
        assert_eq!(written.ok(), Some((true, 1, 1)), "the journal is written");
        let parks = Rc::new(Cell::new(0));
        let parking = Rc::clone(&parks);
        let park = Box::new(move || parking.set(parking.get() + 1));
        let mut watch = Watch::of(&dir, &base, (1, 2), held, park).unwrap();
        let publish =
            |name: &str, bytes: &[u8]| super::super::cell::state::publish(&dir, name, bytes);
        let turn = Turn {
            now_us: ASK_PERIOD_US,
            acts: Counts {
                taken: 2,
                carried: 2,
                acked: 2,
                flight: None,
            },
            report: VolumeReport {
                writes_submitted: 1,
                ..VolumeReport::default()
            },
            table_commands: 0,
            capture_lost: (LostTries::default(), 0),
            storage: &storage,
            session: (7 << 32) + 1,
            held_invalidations: 0,
            ending: false,
            stopped: &|| false,
            faulted: false,
            dir: &dir,
            publish: &publish,
            refused: &|| false,
            lost: &|| false,
        };
        // The acknowledgment's own try runs while the capture mutex is held, so neither act takes an end.
        let contended = storage.with_suffix(|_| watch.acknowledged(&turn));
        assert_eq!(contended.ok(), Some(()));
        // The publisher's try of the same turn finds the mutex free.
        let record = match held {
            None => {
                assert_eq!(ask(&dir, &base, 1), Ok(1));
                watch.asked(&turn);
                Record::read(&dir, &base, 1).unwrap().expect("the answer")
            }
            Some(_) => {
                assert!(watch.hold(&turn), "the watch holds at the payload write");
                Record::read(&dir, &base, 1).unwrap().expect("the hold")
            }
        };
        assert_eq!(
            (record.ask, parks.get()),
            (held.is_none().then_some(1), u32::from(held.is_some())),
            "{record:?}"
        );
        assert_eq!(
            (record.acked, record.owed, record.journal.persisted),
            (2, 2, 1),
            "the record counts both acts, whose journal block is written, as owed: {record:?}"
        );
    }
}

#[test]
fn a_second_watch_on_a_thread_is_refused_and_the_standing_watch_stays() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let watch_of = |mark: &Rc<()>| {
        let mark = Rc::clone(mark);
        let park = Box::new(move || drop(Rc::clone(&mark)));
        Watch::of(&dir, &base, (1, 2), None, park).unwrap()
    };
    let (standing, second) = (Rc::new(()), Rc::new(()));
    let _watching = watching(watch_of(&standing));
    let other = watch_of(&second);
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| watching(other)));
    assert!(refused.is_err(), "a second watch on the thread is refused");
    assert_eq!(
        (Rc::strong_count(&standing), Rc::strong_count(&second)),
        (2, 1),
        "the standing watch holds its park hook and the refused watch is dropped"
    );
}

#[test]
fn a_refused_watch_that_owns_the_standing_watch_s_guard_drops_with_the_slot_free() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::gated::instants_tests::",
        "a_refused_watch_that_owns_the_standing_watch_s_guard_drops_with_the_slot_free",
    );
    crate::exact_child::run(case, Duration::from_secs(60), || {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let plain = || Watch::of(&dir, &base, (1, 2), None, Box::new(|| {})).unwrap();
        let standing = watching(plain());
        let park = Box::new(move || {
            let _ = &standing;
        });
        let owning = Watch::of(&dir, &base, (1, 2), None, park).unwrap();
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| watching(owning)));
        assert!(refused.is_err(), "a second watch on the thread is refused");
        let _third = watching(plain());
    });
}

/// An answer states the counts of the storage's locks as they read at its turn: the pool gate's failed tries and
/// the sum of the shard gates', read from the storage with no lock, so the answer is written while the case holds
/// the pool gate, and the capture mutex's lost tries of both ends as the turn hands them from the owner's report,
/// the owner thread's and the store lane's by kind. The record read is the answer to the case's ask.
#[test]
fn an_answer_states_the_gates_failed_tries_and_the_capture_mutex_s_lost_tries_of_both_ends() {
    use super::instants::Tries;
    use crate::storage::attempt_tests::shard_control;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    assert_eq!(storage.with_suffix(opened), Ok(true), "the journal is open");
    // The two gates' counts are written where they stand, as two distinct values, so a record that crossed them
    // or read another counter fails the case.
    let pool = storage.pool().telemetry();
    pool.failed_tries.store(3, Ordering::Relaxed);
    (shard_control(&storage).failed_tries).store(5, Ordering::Relaxed);
    let mut watch = Watch::of(&dir, &base, (1, 2), None, Box::new(|| ())).unwrap();
    let publish = |name: &str, bytes: &[u8]| super::super::cell::state::publish(&dir, name, bytes);
    let lane = LostTries {
        sample: 1,
        continuation: 2,
        certification: 3,
        extension: 4,
        placement: 5,
        open: 6,
    };
    let turn = Turn {
        now_us: ASK_PERIOD_US,
        acts: Counts {
            taken: 0,
            carried: 0,
            acked: 0,
            flight: None,
        },
        report: VolumeReport::default(),
        table_commands: 0,
        capture_lost: (lane, 7),
        storage: &storage,
        session: (7 << 32) + 1,
        held_invalidations: 0,
        ending: false,
        stopped: &|| false,
        faulted: false,
        refused: &|| false,
        dir: &dir,
        publish: &publish,
        lost: &|| false,
    };
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    // The answer is written while the case holds the pool gate: a read of the gate's count that waited on the
    // gate, as the pool's report does for its ledger, would not return.
    let gate = storage.pool().try_lock_quiet().expect("a free pool gate");
    watch.asked(&turn);
    gate.release();
    let record = Record::read(&dir, &base, 1).unwrap().expect("the answer");
    let stated = Tries {
        pool_gate: 3,
        shard_gates: 5,
        capture_owner: 7,
        capture_lane: LostTries {
            sample: 1,
            continuation: 2,
            certification: 3,
            extension: 4,
            placement: 5,
            open: 6,
        },
    };
    assert_eq!(
        (record.ask, record.tries),
        (Some(1), stated),
        "the answer to the case's ask and its counts: {record:?}"
    );
}

#[test]
fn the_point_s_variable_names_one_of_ten_points_and_stands_beside_no_instant() {
    let names = [
        "segment-write",
        "segment-landed",
        "header-write",
        "header-landed",
        "suffix-write",
        "suffix-landed",
        "checkpoint-write",
        "checkpoint-landed",
        "invalidation-write",
        "invalidation-landed",
    ];
    let listed = names.join(", ");
    for name in names {
        let read = given(&[("POINT", name)]).unwrap();
        let instant = read.instant.expect(name);
        let point = instant.point().expect(name);
        assert_eq!(
            (point.name(), instant.word(), instant.held()),
            (name, name, true)
        );
        assert_eq!(point.keeps(), name.ends_with("-write"), "{name}");
        let passed = [("KESTRIKE_CELL_POINT".to_owned(), name.to_owned())];
        assert_eq!(read.passed(), passed, "{name}");
        let word = serde_json::to_string(&instant).unwrap();
        assert_eq!(word, format!("\"{name}\""));
        assert_eq!(serde_json::from_str::<Instant>(&word).ok(), Some(instant));
        assert_eq!(
            Instant::parse(name),
            None,
            "{name}: no word of the instant's variable"
        );
        let beside = given(&[("INSTANT", "streaming"), ("POINT", name)]).unwrap_err();
        assert!(
            beside.starts_with("KESTRIKE_CELL_POINT: it admits no word beside"),
            "{beside}"
        );
    }
    assert_eq!(given(&[("POINT", "")]), Ok(Given::default()));
    let others = [
        "root-slot-write",
        "root-slot-landed",
        "activation-write",
        "streaming",
        "payload-write-outstanding",
        "Segment-write",
        "segment",
    ];
    for word in others {
        let refused = given(&[("POINT", word)]).unwrap_err();
        let admits = format!("KESTRIKE_CELL_POINT: it admits one of {listed}");
        assert_eq!(refused, admits, "{word:?}");
    }
}
