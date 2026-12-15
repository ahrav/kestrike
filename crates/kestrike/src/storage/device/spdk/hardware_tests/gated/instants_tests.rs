use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant as Reading};

use super::super::cell::exercise::fill;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::sim::Sim;
use super::commands_tests::{
    Clocked, Held, KEYS, Raised, SPAN, acts, asked, based, delta_region, header, ledger, opening,
    remote, unhooked,
};
use super::instants::{ASKED, Armed, Given, Instant, Record, Watch, ask, earlier, watching};
use super::ops::{Link, PLANT, Plant};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, rig, shape, tenured_by};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::owner_fixture::TestPlatform;

fn given(vars: &[(&str, &str)]) -> Result<Given, String> {
    Given::read(&|name| {
        let held = (vars.iter()).find(|(short, _)| format!("KESTRIKE_CELL_{short}") == name);
        held.map(|(_, value)| std::ffi::OsString::from(value))
    })
}

#[test]
fn an_instant_is_one_of_four_words_an_empty_word_is_none_and_another_word_is_refused() {
    let words = [
        ("payload-write-outstanding", Instant::PayloadWrite),
        ("suffix-write-outstanding", Instant::SuffixWrite),
        ("streaming", Instant::Streaming),
        ("loss", Instant::Loss),
    ];
    for (word, instant) in words {
        assert_eq!(Instant::parse(word), Some(instant));
        let parks = matches!(instant, Instant::PayloadWrite | Instant::SuffixWrite);
        assert_eq!(instant.held(), parks, "{word}");
        assert_eq!(instant.relayed(), word != "loss", "{word}");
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
    for word in [
        "Streaming",
        "payload",
        "suffix-write-outstanding ",
        ASKED,
        "Loss",
        "lost",
    ] {
        let refused = given(&[("INSTANT", word)]);
        assert_eq!(refused, Err("KESTRIKE_CELL_INSTANT".to_owned()), "{word:?}");
    }
}

#[test]
fn a_start_given_loss_hands_its_unit_the_word_alone_and_loss_watches_60_s_where_its_limit_is_unset()
{
    let lost = given(&[("INSTANT", "loss"), ("STREAM_ROUNDS", "3")]).unwrap();
    let word = ("KESTRIKE_CELL_INSTANT".to_owned(), "loss".to_owned());
    assert_eq!(lost.passed(), [word], "the unit is told to record a loss");
    assert_eq!(lost.refills(&acts()), Some(0), "a loss sizes no stream");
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
        (limit(Some("5")), limit(Some("604800"))),
        (Ok(5), Ok(604_800))
    );
    for refused in ["0", "a minute", "-1", "604801", "18446744073710"] {
        let name = "KESTRIKE_CELL_LOSS_LIMIT_S".to_owned();
        assert_eq!(limit(Some(refused)), Err(name), "{refused}");
    }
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
    assert_eq!(Given::names().len(), 3);
    for (name, value) in [
        ("STREAM_ROUNDS", "0"),
        ("STREAM_ROUNDS", "two"),
        ("STREAM_PACE_MS", "-1"),
    ] {
        let refused = given(&[("INSTANT", "streaming"), (name, value)]);
        assert_eq!(refused, Err(format!("KESTRIKE_CELL_{name}")), "{value}");
    }
    let acts = acts();
    let filled = super::instants::refilled(&acts);
    let last_fills = (0..KEYS).filter(|key| {
        let last = acts.steps().filter(|act| act.key == *key).last().unwrap();
        last.op == Op::Fill
    });
    assert_eq!(filled, last_fills.count() as u64);
    assert_eq!(streaming.refills(&acts), Some(3 * filled));
    assert_eq!(held.refills(&acts), Some(0));
}

/// What the watch's park saw on the owner's thread: how often it ran, and the owner's record at its first run.
#[derive(Default)]
struct Parked {
    times: Cell<u32>,
    record: RefCell<Option<Record>>,
}

/// `first` runs start 1 under the watch of `instant` while a client fills the pattern and then does as `after`
/// says. A park ends the tenure as a kill does: no device command executes from then on, and the stop is raised.
/// From the turn the wire takes `stalled` until it takes a get, no write of a journal block executes. A tenure
/// that was given `loss` loses its device at that get, with the write still held.
fn first<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    (instant, stalled): (Option<Instant>, Option<Request>),
    after: impl FnOnce(&mut Clocked, Result<(), String>) -> T + Send,
) -> (Tenured, Result<T, String>, Rc<Parked>) {
    let acts = acts();
    let held = Held::default();
    held.hook(rig, delta_region(&acts));
    let loses = instant == Some(Instant::Loss);
    if let Some(stalled) = stalled {
        let (writes, gone) = (Rc::clone(&held.removals), Rc::clone(&held.gone));
        let link: Link = Box::new(move |(request, ended), _| match request {
            Some(request) if request == stalled && ended.is_none() => writes.set(true),
            Some(request) if request.op == Op::Get && loses => gone.set(true),
            Some(request) if request.op == Op::Get => writes.set(false),
            _ => {}
        });
        PLANT.with(|planted| {
            *planted.borrow_mut() = Plant {
                link: Some(link),
                ..Plant::default()
            }
        });
    }
    let (stop, requested) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
    let parked = Rc::new(Parked::default());
    let (seen, killing, raised) = (
        Rc::clone(&parked),
        Rc::clone(&held.killed),
        Arc::clone(&stop),
    );
    let dir = setup.state.clone();
    let recorded = dir.clone();
    let park = Box::new(move || {
        seen.times.set(seen.times.get() + 1);
        *seen.record.borrow_mut() = Record::read(&recorded, &based(&recorded), 1).unwrap();
        killing.set(true);
        raised.store(true, Ordering::Release);
    });
    let watch = Watch::of(&dir, &based(&dir), (1, KEYS), instant, park).unwrap();
    let watching = watching(watch);
    let (tenured, answered) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let mut remote = remote(&dir)?;
            let session = opening(&dir, 1).session.ok_or("no session")?;
            let filled = fill(&mut remote, &dir, (&header(), session), &acts);
            Ok(after(&mut remote, filled))
        });
        let run = Run {
            pattern: super::commands::counted(&acts),
            stop: Some(&stop),
            requested: Some(&requested),
            stops_at_open: false,
            patience_us: match instant {
                Some(instant) if instant.held() || loses => 200_000,
                _ => 10_000_000,
            },
            ..Run::of(1)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    unhooked();
    (tenured, answered, parked)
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
        let held = (Some(instant), None);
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
            }
            _ => assert!(record.journal.persisted < record.journal.head, "{record:?}"),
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
    let unarmed = (None, None);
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
    let stalled = (None, Some(asked(&acts, last)));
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
    let lost = (Some(Instant::Loss), Some(asked(&acts, last)));
    let (tenured, unwritten, parked) =
        first(&setup, &mut rig, &mut doubled, lost, |remote, filled| {
            use super::super::cell::channel::Call;
            filled?;
            let unwritten = answered(&dir, 1, ask(&dir, &base, 1)?)?;
            let read = Request {
                op: Op::Get,
                ..asked(&acts, last)
            };
            // The owner loses its device on the turn behind this get, so the call ends with the tenure.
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
        (record.acked, record.owed),
        (sent, Some(unwritten.owed)),
        "an act whose journal block is unwritten at the loss is not owed: {record:?}"
    );
    assert_eq!(
        (record.stop.unproven, &tenured.stopped),
        (true, &Stopped::Unproven(record.stop.cut.clone().unwrap())),
        "an owner that keeps a command it cannot end parts with an unproven stop: {record:?}"
    );
    assert!(
        record.stop.cut.unwrap().ends_with("shutdown"),
        "the stop's cut is the owner's own refusal to shut down over the command it keeps"
    );
}

/// One turn of a tenure with no act, at which the owner answers `lost` where it is asked for its device's loss.
fn turn<'t>(
    storage: &'t crate::storage::Storage<TestPlatform>,
    dir: &'t Path,
    publish: &'t dyn Fn(&str, &[u8]) -> std::io::Result<()>,
    lost: &'t dyn Fn() -> bool,
) -> super::instants::Turn<'t> {
    super::instants::Turn {
        now_us: 0,
        acts: super::ops::Acts::default(),
        report: crate::storage::VolumeReport::default(),
        table_commands: 0,
        storage,
        session: 7,
        dir,
        publish,
        lost,
    }
}

#[test]
fn a_watch_asks_for_the_loss_only_where_it_was_given_loss_samples_one_turn_and_records_it_once() {
    use super::instants::{Lost, Stop, exited, stopped, turned};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let pattern = super::commands::counted(&acts());
    let layout = super::sizing::sized(&shape(), pattern, &super::owner::BOUNDS)
        .unwrap()
        .layout;
    let storage = super::sizing::storage(&shape(), pattern, &layout).unwrap();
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

    let guard = watching(watch(Some(Instant::Loss)));
    answer.set(false);
    turned(|| turn(&storage, &dir, &publish, &lost));
    exited(|| unreachable!("a turn that read no loss left no sample"));
    answer.set(true);
    // The turn of the loss finds the capture mutex held, as a lane's thread can hold it on a cell.
    (storage.with_suffix(|_| turned(|| turn(&storage, &dir, &publish, &lost)))).unwrap();
    turned(|| turn(&storage, &dir, &publish, &lost));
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
    turned(|| turn(&storage, &dir, &publish, &lost));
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

#[test]
fn a_turn_with_no_watch_builds_no_view_and_the_serving_turn_reads_the_watch_once() {
    super::instants::turned(|| unreachable!("no watch is installed on this thread"));
    super::instants::exited(|| unreachable!("no watch takes the serving loop's exit"));
    super::instants::stopped(&Stopped::Clean, &|_, _| {
        unreachable!("no watch publishes a loss record")
    });
    let source = include_str!("owner.rs");
    let served = source.find("let served = crate::host::serve(").unwrap();
    let returned = source.find("drop(submit);").unwrap();
    let tenured = source
        .find("match opened(rig, inside, gated, &scope)")
        .unwrap();
    let (exited, stopped) = ("super::instants::exited(", "super::instants::stopped(");
    for call in [exited, stopped] {
        assert_eq!(source.matches(call).count(), 1, "{call}: one call");
    }
    assert!(
        served < returned && returned < source.find(exited).unwrap(),
        "the exit is handed over behind the serving loop's return, on no turn"
    );
    let stopped = source.find(stopped).unwrap();
    assert!(
        tenured < stopped && stopped < served,
        "the stop's outcome is handed over at the tenure's end, outside the function that serves"
    );
    for path in [include_str!("ops.rs"), include_str!("relay.rs")] {
        assert!(
            !path.contains("instants"),
            "no watch stands on the path of a hit or of a fill"
        );
    }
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
    assert_eq!(
        owed(&[first], log.durable()),
        0,
        "the record's block is sealed and its write is outstanding"
    );
    let written = |log: &mut SuffixLog| {
        let (lsn, _) = take(log).expect("a sealed block");
        log.written(lsn);
    };
    written(&mut log);
    assert_eq!(owed(&[first], log.durable()), 1, "the block is written");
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
    log.seal_cut();
    written(&mut log);
    assert_eq!(
        owed(&[first, late], log.durable()),
        2,
        "a sample behind a further record is owed once that record's block is written"
    );
}
