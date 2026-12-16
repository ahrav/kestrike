use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant as Reading};

use super::super::cell::commands::{Put, put};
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
    ASK_PERIOD_US, ASKED, Armed, Given, Instant, Record, Turn, Watch, ask, earlier, turned,
    watching,
};
use super::ops::{Counts, Link, PLANT, Plant};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, rig, shape, tenured_by};
use crate::bind::authority_tests::{Setup, owner_setup};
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
        let refused = given(&[("INSTANT", word)]).unwrap_err();
        let words = "payload-write-outstanding, suffix-write-outstanding, streaming, loss";
        assert_eq!(
            refused,
            format!("KESTRIKE_CELL_INSTANT: it admits one of {words}"),
            "{word:?}"
        );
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
        let admitted = "KESTRIKE_CELL_LOSS_LIMIT_S: it admits a whole number from 1 to 604800";
        assert_eq!(limit(Some(refused)), Err(admitted.to_owned()), "{refused}");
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
/// the start units of the writes the simulated device held unexecuted at that run.
#[derive(Default)]
struct Parked {
    times: Cell<u32>,
    record: RefCell<Option<Record>>,
    writes: RefCell<Vec<u64>>,
    lengths: RefCell<Vec<u64>>,
    /// `polls` counts wire polls that reach `link` after an `Op::Get` request sets `gone`.
    polls: Cell<u32>,
}

type Crash = (
    Option<Instant>,
    Option<Request>,
    Option<bool>,
    Option<Request>,
);

/// `first` runs start 1 under the watch of `instant` while a client fills the pattern and then does as `after`
/// says. A park ends the tenure as a kill does: no device command executes from then on, and the stop is raised.
/// From the turn the wire takes `stalled` until it takes a get, no write of a journal block executes. With
/// `failing`, every publication of the owner's record fails: ahead of its rename, with nothing written, where
/// it holds `false`, and behind it, with the record at its name, where it holds `true`. From the turn the wire
/// takes `stopping`, a stop of the tenure is requested. A tenure that was given `loss` loses its device at the
/// get, with the write still held.
fn first<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    crash: Crash,
    after: impl FnOnce(&mut Clocked, Result<(), String>) -> T + Send,
) -> (Tenured, Result<T, String>, Rc<Parked>) {
    first_armed(setup, rig, doubled, (crash, KEYS), after)
}

/// `first_armed` is [`first`] with a watch that arms at half of `keys`.
fn first_armed<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    armed: (Crash, u64),
    after: impl FnOnce(&mut Clocked, Result<(), String>) -> T + Send,
) -> (Tenured, Result<T, String>, Rc<Parked>) {
    first_by(setup, rig, doubled, armed, false, after)
}

/// `first_by` is [`first_armed`], and with `cut` the wire fails from the get that loses the device, so the next
/// serving turn fails on the turn the owner first reads its device as lost.
fn first_by<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    ((instant, stalled, failing, stopping), keys): (Crash, u64),
    cut: bool,
    after: impl FnOnce(&mut Clocked, Result<(), String>) -> T + Send,
) -> (Tenured, Result<T, String>, Rc<Parked>) {
    let acts = acts();
    let held = Held::default();
    held.hook(rig, delta_region(&acts));
    let loses = instant == Some(Instant::Loss);
    let stop = Arc::new(AtomicBool::new(false));
    let requested = Arc::new(AtomicBool::new(false));
    let parked = Rc::new(Parked::default());
    if stalled.is_some() || stopping.is_some() {
        let (writes, asked) = (Rc::clone(&held.removals), Arc::clone(&requested));
        let gone = Rc::clone(&held.gone);
        let broken = Rc::new(Cell::new(false));
        let breaks = Rc::clone(&broken);
        let polled = Rc::clone(&parked);
        let link: Link = Box::new(move |(request, ended), _| {
            if gone.get() {
                polled.polls.set(polled.polls.get() + 1);
            }
            match request {
                Some(request) if Some(request) == stalled && ended.is_none() => writes.set(true),
                Some(request) if Some(request) == stopping && ended.is_none() => {
                    asked.store(true, Ordering::Release);
                }
                Some(request) if request.op == Op::Get && loses => {
                    gone.set(true);
                    breaks.set(cut);
                }
                Some(request) if request.op == Op::Get => writes.set(false),
                _ => {}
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
    let refusing = move |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        let failing = failing.filter(|_| name.starts_with("cell-instant."));
        let written = match failing {
            Some(false) => Ok(()),
            _ => put(dir, name, bytes, form),
        };
        match failing {
            Some(_) => written.and(Err(std::io::ErrorKind::StorageFull.into())),
            None => written,
        }
    };
    let watch = Watch::of(&dir, &based(&dir), (1, keys), instant, park).unwrap();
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
            publish: &refusing,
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
        let held = (Some(instant), None, None, None);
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
                let writes = parked.writes.borrow();
                let held = |unit: &u64| (start / 4096..end / 4096).contains(unit);
                assert!(
                    writes.len() == 1 && writes.iter().all(held),
                    "the device holds one write unexecuted, inside the recorded range: {writes:?}"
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
    let crash = (Some(Instant::PayloadWrite), None, None, None);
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
    let (writes, lengths) = (parked.writes.borrow(), parked.lengths.borrow());
    let pending = writes.iter().zip(lengths.iter());
    let pending: Vec<_> = pending
        .map(|(unit, length)| [unit * 4096, unit * 4096 + length])
        .collect();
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
        let held = (Some(Instant::PayloadWrite), None, Some(behind), None);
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
        assert_eq!(
            parked.writes.borrow().len(),
            1,
            "{behind}: the write stays held"
        );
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
}

#[test]
fn a_tenure_with_no_instant_holds_at_none_and_writes_its_record_only_behind_an_ask() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let unarmed = (None, None, None, None);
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
    assert_eq!(
        behind(u64::MAX),
        Some(1),
        "the lookup reads the open records that stand, whatever the ordinal"
    );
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
    // The record of start 1 as a hold wrote it, in turn with another session, with a reversed range and with an
    // empty one: the watch of the start behind it takes the first and refuses each other.
    let held = |session: u64, range: [u64; 2]| {
        let mut record = last.clone();
        record.instant = Instant::PayloadWrite.word().to_owned();
        (record.ask, record.session, record.ranges) = (None, session, vec![range]);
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
    // An ask is numbered above the ask that stands and above the ask that the owner's record answers, and no
    // ask is numbered above the last number.
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    let numbered = |number: u64| format!("\"ask\":{number}");
    let standing = super::super::cell::state::read(&dir, "cell-ask.1").unwrap();
    let standing = standing.unwrap();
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
    let stalled = (None, Some(asked(&acts, last)), None, None);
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
    let lost = (Some(Instant::Loss), Some(asked(&acts, last)), None, None);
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
    assert!(
        parked.polls.get() >= 1,
        "with the wire whole, the tenure serves a turn behind the get's before it first reads the loss"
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
    let lost = (Some(Instant::Loss), Some(asked(&acts, last)), None, None);
    let cut = true;
    let (tenured, filled, parked) = first_by(
        &setup,
        &mut rig,
        &mut doubled,
        (lost, KEYS),
        cut,
        |remote, filled| {
            use super::super::cell::channel::Call;
            let read = Request {
                op: Op::Get,
                ..asked(&acts, last)
            };
            // The wire fails and the device is lost at this get, so the call ends with the tenure.
            drop(remote.call(read));
            filled
        },
    );
    filled.unwrap().unwrap();
    assert_eq!(parked.times.get(), 0, "{tenured:?}");
    assert_eq!(
        parked.polls.get(),
        0,
        "the wire's poll fails on every turn behind the get's, the turn that first reads the loss among them"
    );
    let record = Lost::read(&dir, &base, 1).unwrap();
    let record = record.unwrap_or_else(|| panic!("no loss record: {tenured:?}"));
    assert_eq!(
        (record.exit.as_str(), record.acked),
        ("Exit::Rerun(ControllerEvent)", acts.steps().count() as u64),
        "the loop ends on the controller event of the turn whose serving turn failed: {record:?}"
    );
}

/// One turn of a tenure with no act, at which the owner answers `lost` where it is asked for its device's loss.
/// Its report reads 2 payload writes and 3 metadata commands outstanding, and its table 6 commands.
fn turn<'t>(
    storage: &'t crate::storage::Storage<TestPlatform>,
    dir: &'t Path,
    publish: &'t dyn Fn(&str, &[u8]) -> std::io::Result<()>,
    lost: &'t dyn Fn() -> bool,
) -> super::instants::Turn<'t> {
    super::instants::Turn {
        now_us: 0,
        acts: super::ops::Counts::default(),
        report: crate::storage::VolumeReport {
            writes_submitted: 5,
            writes_done: 2,
            writes_failed: 1,
            metadata_submitted: 4,
            metadata_done: 1,
            ..crate::storage::VolumeReport::default()
        },
        table_commands: 6,
        storage,
        session: 7,
        stopping: false,
        faulted: false,
        dir,
        publish,
        lost,
    }
}

#[test]
fn a_watch_asks_for_the_loss_only_where_it_was_given_loss_samples_one_turn_and_records_it_once() {
    use super::instants::{Journal, Lost, Stop, exited, stopped, turned};
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let pattern = super::commands::counted(&acts());
    let layout = super::sizing::sized(&shape(), pattern, &super::owner::BOUNDS)
        .unwrap()
        .layout;
    let storage = super::sizing::storage(&shape(), pattern, &layout).unwrap();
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

    let beside = || {
        let mut shown = turn(&storage, &dir, &publish, &lost);
        shown.report.writes_submitted += 5;
        shown.report.metadata_submitted += 5;
        shown.table_commands += 5;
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
    let words = Journal {
        certified: 1,
        persisted: 2,
        head: 3,
    };
    assert_eq!(
        (clean.journal, clean.acked),
        (Some(words), 0),
        "the journal's certified end, persisted prefix and head are the log's, each in its own word"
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
            shown.acts.acked = acked;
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
    let pattern = super::commands::counted(&acts());
    let layout = super::sizing::sized(&shape(), pattern, &super::owner::BOUNDS)
        .unwrap()
        .layout;
    let storage = super::sizing::storage(&shape(), pattern, &layout).unwrap();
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
    let words = |certified: u64, persisted: u64, head: u64| {
        Some(Journal {
            certified,
            persisted,
            head,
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
        (1, Some(0), words(0, 0, 0)),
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
        (1, Some(1), words(0, 1, 1)),
        "an act whose block is written ends at the persisted prefix and is owed"
    );
    let unlost = || false;
    let later = || {
        turned(|| {
            let mut shown = turn(&storage, &dir, &publish, &unlost);
            shown.acts.acked = 1;
            shown
        });
        let appended = storage.with_suffix(|log| log.append(2, &Change::Insert(wide(1, 8, 1))));
        appended.unwrap().unwrap();
    };
    assert_eq!(
        sampled(&later, 2),
        (2, Some(1), words(0, 1, 1)),
        "the first act keeps the journal end 1 of its own turn and is owed; the second takes the end 2 of \
         the loss's try, with its record in the open block, and is not"
    );
}

#[test]
fn a_turn_whose_serving_turn_failed_parks_no_owner_and_answers_no_ask_and_still_samples_a_loss() {
    use super::instants::{Lost, exited, stopped};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let pattern = super::commands::counted(&acts());
    let layout = super::sizing::sized(&shape(), pattern, &super::owner::BOUNDS)
        .unwrap()
        .layout;
    let storage = super::sizing::storage(&shape(), pattern, &layout).unwrap();
    let published = RefCell::new(Vec::new());
    let publish = |name: &str, bytes: &[u8]| {
        let record = (name.to_owned(), String::from_utf8(bytes.to_vec()).unwrap());
        published.borrow_mut().push(record);
        Ok(())
    };
    let lost = || true;
    let shown = |faulted: bool| {
        let mut shown = turn(&storage, &dir, &publish, &lost);
        (shown.now_us, shown.acts.acked, shown.faulted) = (ASK_PERIOD_US, KEYS / 2, faulted);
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
    let pattern = super::commands::counted(&acts());
    let layout = super::sizing::sized(&shape(), pattern, &super::owner::BOUNDS)
        .unwrap()
        .layout;
    let storage = super::sizing::storage(&shape(), pattern, &layout).unwrap();
    let handed = RefCell::new(Vec::new());
    let refusing = |name: &str, bytes: &[u8]| {
        let record = (name.to_owned(), String::from_utf8(bytes.to_vec()).unwrap());
        handed.borrow_mut().push(record);
        Err(std::io::ErrorKind::AlreadyExists.into())
    };
    let lost = || true;
    let watch = Watch::of(&dir, &base, (1, KEYS), Some(Instant::Loss), Box::new(|| ()));
    let guard = watching(watch.unwrap());
    turned(|| turn(&storage, &dir, &refusing, &lost));
    exited(|| "Exit::Rerun(ControllerEvent)".to_owned());
    stopped(&Stopped::Clean, &refusing);
    assert_eq!(handed.borrow().len(), 1, "the record is handed over");
    stopped(&Stopped::Clean, &refusing);
    drop(guard);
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
    let handed = source.find(exited).unwrap();
    let refused = returned + source[returned..].find("return Err(clocked(").unwrap();
    assert!(
        served < returned && returned < handed && handed < refused,
        "the exit is handed over behind the serving loop's return, on no turn, and ahead of the return of a \
         tenure whose open record stayed unwritten"
    );
    let stopped = source.find(stopped).unwrap();
    let proven = tenured + source[tenured..].find("if inside.unproven(rig) {").unwrap();
    let next = source.find("pub(super) fn turned(").unwrap();
    assert!(
        proven < stopped && stopped < next && !source[proven..stopped].contains("\n}"),
        "the stop's outcome is handed over in the function that matches on the open, behind its adjustment for \
         a rig that is not stopped and ahead of the next item, `turned`"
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
    assert_eq!(
        (
            source.matches("owner.lost()").count(),
            ahead.matches("let lost = || owner.lost();").count()
        ),
        (1, 1),
        "the tenure reads its device's loss for the watch inside the closure alone"
    );
    let fault = "if let Err(why) = served {";
    let written = behind.find("match write {").unwrap();
    assert_eq!(
        (
            ahead[turn..].matches("return").count(),
            behind[..written].matches(fault).count(),
            behind.matches(fault).count()
        ),
        (0, 1, 1),
        "a serving turn that fails returns its fault behind the watch's turn, ahead of the turn's next \
         statement"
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
            storage: self.storage,
            session: self.of.1,
            stopping: false,
            faulted: false,
            dir: self.dir,
            publish: &publish,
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
        let mut record = tenure.record().expect("the answer of start 1");
        assert_eq!((record.session, record.reuse), (first, None));
        record.instant = Instant::PayloadWrite.word().to_owned();
        (record.ask, record.ranges) = (None, ranges.clone());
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
