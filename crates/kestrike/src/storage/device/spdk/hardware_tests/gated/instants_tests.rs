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
use super::instants::{
    ASKED, Armed, Given, Instant, Record, Watch, ask, earlier, given_late, watching,
};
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
        ("late", Instant::Late),
    ];
    for (word, instant) in words {
        assert_eq!(Instant::parse(word), Some(instant));
        let held = [Instant::PayloadWrite, Instant::SuffixWrite].contains(&instant);
        assert_eq!(instant.held(), held);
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
        "Late",
        ASKED,
    ] {
        let refused = given(&[("INSTANT", word)]);
        assert_eq!(refused, Err("KESTRIKE_CELL_INSTANT".to_owned()), "{word:?}");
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
    assert_eq!(Given::names().len(), 4);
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
/// From the turn the wire takes `stalled` until it takes a get, no write of a journal block executes.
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
    if let Some(stalled) = stalled {
        let writes = Rc::clone(&held.removals);
        let link: Link = Box::new(move |(request, ended), _| match request {
            Some(request) if request == stalled && ended.is_none() => writes.set(true),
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
                Some(instant) if instant.held() => 200_000,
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
fn a_turn_with_no_watch_builds_no_view_and_the_serving_turn_reads_the_watch_once() {
    super::instants::turned(|| unreachable!("no watch is installed on this thread"));
    let source = include_str!("owner.rs");
    let call = "super::instants::turned(";
    assert_eq!(source.matches(call).count(), 1);
    let (ahead, behind) = source.split_once(call).unwrap();
    let turn = ahead.rfind("serving.turn(&gated, storage, now)").unwrap();
    assert!(
        ahead[turn..].lines().count() <= 4,
        "the watch is read directly behind the serving turn"
    );
    assert!(behind.contains("report: owner.volume_report(),"));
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
