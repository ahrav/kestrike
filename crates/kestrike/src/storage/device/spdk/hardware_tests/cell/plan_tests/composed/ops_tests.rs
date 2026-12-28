use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::num::NonZeroUsize;
use std::rc::Rc;

use super::cell::ops::{Class, Local, Op, Ops, Outcome, Request};
use super::cell::owner::{Cut, ENGINE_BUDGET, Storages, open, stop};
use super::cell::owner_tests::{Scratch, shape};
use super::cell::sim::Sim;
use super::cell::timed::{Bounds, Ends, Mode, Row, Sample, counted};
use super::ops::{Counted, Current, Ended, Issued, Reporting, Word, taken};
use super::rig::substitute;
use super::rig_tests::member;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::maintain::INTERPOSE_BEFORE_STAGE;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{DeviceStatus, MaintainStage, Storage};

#[derive(Clone, Copy)]
enum Answer {
    Now(Outcome),
    Later(u32, Outcome),
}

struct Scripted {
    answers: HashMap<u64, VecDeque<Answer>>,
    flights: Vec<(u64, u32, Outcome)>,
    log: Rc<RefCell<Vec<String>>>,
    hits: Vec<(u64, u64)>,
    closes: Option<&'static Storage<TestPlatform>>,
}

thread_local! {
    static REPORTED: RefCell<HashMap<u64, VecDeque<u64>>> = RefCell::new(HashMap::new());
}

impl Scripted {
    fn over(answers: &[(u64, &[Answer])], log: &Rc<RefCell<Vec<String>>>) -> Self {
        Self {
            answers: (answers.iter())
                .map(|&(key, answers)| (key, answers.iter().copied().collect()))
                .collect(),
            flights: Vec::new(),
            log: Rc::clone(log),
            hits: Vec::new(),
            closes: None,
        }
    }
}

impl Ops for Scripted {
    fn prepare(&mut self, request: Request) {
        let prepared = format!("prepare {}", named(&request));
        self.log.borrow_mut().push(prepared);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        let started = format!("start {}", named(&request));
        self.log.borrow_mut().push(started);
        if let Some(storage) = self.closes.take() {
            storage.close();
        }
        let scripted = (self.answers.get_mut(&request.key)).and_then(VecDeque::pop_front);
        let reported = REPORTED.with_borrow_mut(|reported| {
            let of_the_key = reported
                .get_mut(&request.key)
                .filter(|_| request.op == Op::Get);
            of_the_key.and_then(VecDeque::pop_front)
        });
        self.hits.extend(reported.map(|version| (id, version)));
        match scripted.unwrap_or(Answer::Later(1, Outcome::Acked)) {
            Answer::Now(outcome) => Some(outcome),
            Answer::Later(settles, outcome) => {
                self.flights.push((id, settles, outcome));
                None
            }
        }
    }

    fn poll(&mut self) {
        self.log.borrow_mut().push("poll".to_owned());
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.log.borrow_mut().push("settle".to_owned());
        for flight in &mut self.flights {
            flight.1 -= 1;
        }
        let due = |&(id, left, outcome): &(u64, u32, Outcome)| (left == 0).then_some((id, outcome));
        ended.extend(self.flights.iter().filter_map(due));
        self.flights.retain(|&(_, left, _)| left > 0);
    }
}

impl Reporting for Scripted {
    fn writes_failed(&self) -> u64 {
        0
    }

    fn hit_versions(&mut self) -> Vec<(u64, u64)> {
        std::mem::take(&mut self.hits)
    }
}

fn named(request: &Request) -> String {
    let Request {
        op,
        key,
        version,
        class,
    } = request;
    format!("{} {key} v{version} c{class}", op.word())
}

const CLASSES: [Class; 2] = [
    Class {
        metadata: 8,
        body: 64,
    },
    Class {
        metadata: 8,
        body: 128,
    },
];

fn fill(key: u64, version: u64) -> Row {
    row(Op::Fill, key, version)
}

fn row(op: Op, key: u64, version: u64) -> Row {
    Row {
        offset_us: None,
        request: Request {
            op,
            key,
            version,
            class: 0,
        },
    }
}

const CUT_US: u64 = 1_000;

fn bounds(filling: bool, cut_us: u64) -> Bounds {
    Bounds {
        concurrency: NonZeroUsize::new(2).unwrap(),
        cut_us,
        cut: "limit",
        phase: "load",
        filling,
        ends: Ends::AtPoll,
    }
}

struct Looped {
    ran: Result<u64, Cut>,
    samples: Vec<(Word, Sample)>,
    calls: Vec<(u64, u64)>,
    /// Each pair holds the count of `INTERPOSE_BEFORE_STAGE` calls at a maintenance call's two clock readings.
    stages: Vec<(usize, usize)>,
    log: Vec<String>,
    tally: super::ops::Tally,
    unread: bool,
}

thread_local! {
    static STAGES: Cell<usize> = const { Cell::new(0) };
}

fn staged(_: MaintainStage) {
    STAGES.set(STAGES.get() + 1);
}

fn looped(rows: &[Row], answers: &[(u64, &[Answer])], filling: bool) -> Looped {
    cut(rows, answers, filling, None)
}

/// `late = Some((index, yielded))` sets `cut_us` to `CUT_US` and makes `call_clock` return `yielded` at zero-based index `index`. Each `read` event marks a `call_clock` call.
fn cut(
    rows: &[Row],
    answers: &[(u64, &[Answer])],
    filling: bool,
    late: Option<(usize, Option<u64>)>,
) -> Looped {
    over(rows, answers, filling, late, Closed::Never)
}

#[derive(Clone, Copy, PartialEq)]
enum Closed {
    Never,
    AheadOfTheRows,
    AtTheFirstStart,
}

fn over(
    rows: &[Row],
    answers: &[(u64, &[Answer])],
    filling: bool,
    late: Option<(usize, Option<u64>)>,
    closed: Closed,
) -> Looped {
    let marks = (member(ENGINE_BUDGET).retired_units, 0);
    let storage = substitute(&shape(), false, marks, (None, None)).unwrap();
    let log = Rc::new(RefCell::new(Vec::new()));
    let now = Cell::new(0u64);
    let tick = || {
        now.set(now.get() + 1);
        Some(now.get())
    };
    let readings = RefCell::new(Vec::new());
    let stages = RefCell::new(Vec::new());
    let read = Cell::new(0usize);
    let mut call_clock = || {
        log.borrow_mut().push("read".to_owned());
        let at = match late {
            Some((index, yielded)) if index == read.get() => {
                now.set(yielded.unwrap_or(now.get()));
                yielded
            }
            _ => tick(),
        };
        read.set(read.get() + 1);
        readings.borrow_mut().extend(at);
        stages.borrow_mut().extend(at.map(|_| STAGES.get()));
        at
    };
    let mut turn_clock = tick;
    let ended = Ended::default();
    let mut scripted = Scripted::over(answers, &log);
    scripted.closes = (closed == Closed::AtTheFirstStart).then_some(storage);
    let cut_us = late.map_or(u64::MAX, |_| CUT_US);
    let of = (storage, CLASSES.as_slice(), cut_us);
    let mut current = Current::new();
    let mut issued = Issued::default();
    let held = (&ended, &mut current, &mut issued);
    let mut ops = Counted::over(scripted, of, &mut call_clock, held, filling).unwrap();
    if closed == Closed::AheadOfTheRows {
        storage.close();
    }
    INTERPOSE_BEFORE_STAGE.set(Some(staged));
    let mut samples = Vec::new();
    let mut take = |sample: Sample| {
        let word = taken(&ended, sample.op, sample.key).ok_or_else(|| Cut::new("no word"))?;
        samples.push((word, sample));
        Ok(())
    };
    let tape = (rows, CLASSES.as_slice());
    let ran = counted(
        &mut ops,
        &mut turn_clock,
        tape,
        Mode::Closed,
        bounds(filling, cut_us),
        &mut take,
    );
    let (tally, unread) = (ops.tally.clone(), ops.unread());
    drop(ops);
    INTERPOSE_BEFORE_STAGE.set(None);
    let readings = readings.into_inner();
    let stages = stages.into_inner();
    Looped {
        ran: ran.map(|(end_us, _)| end_us),
        samples,
        calls: (readings.as_chunks().0.iter())
            .map(|&[from, to]| (from, to))
            .collect(),
        stages: (stages.as_chunks().0.iter())
            .map(|&[from, to]| (from, to))
            .collect(),
        log: Rc::try_unwrap(log).unwrap().into_inner(),
        tally,
        unread,
    }
}

fn holds(sample: &Sample, calls: &[(u64, u64)]) -> usize {
    let inside = |&&(from, to): &&(u64, u64)| sample.start_us < from && to < sample.end_us;
    calls.iter().filter(inside).count()
}

#[test]
fn a_maintenance_call_stands_outside_the_span_of_each_operation_that_ends_in_the_turn_it_started_in()
 {
    let rows: Vec<Row> = (0..6).map(|key| fill(key, 1)).collect();
    let answers: [(u64, &[Answer]); 2] = [
        (1, &[Answer::Now(Outcome::Error)]),
        (4, &[Answer::Later(3, Outcome::Acked)]),
    ];
    let ran = looped(&rows, &answers, false);
    assert_eq!(ran.ran.as_ref().err(), None);
    assert_eq!(ran.samples.len(), 6);
    assert!(ran.calls.len() >= 3, "{:?}", ran.calls);
    for &(from, to) in &ran.calls {
        assert_eq!(
            to,
            from + 1,
            "the loop reads the clock between no call's two readings"
        );
    }
    assert_eq!(ran.stages.len(), ran.calls.len());
    for &(from, to) in &ran.stages {
        assert!(
            to > from,
            "the storage enters its maintenance stages between a call's two readings: {:?}",
            ran.stages
        );
    }
    for (at, event) in ran.log.iter().enumerate() {
        let Some(request) = event.strip_prefix("start ") else {
            continue;
        };
        let ahead = ran.log[..at].iter().rev().find(|event| *event != "read");
        assert_eq!(
            ahead,
            Some(&format!("prepare {request}")),
            "each start follows the preparation of its own row: {:?}",
            ran.log
        );
    }
    for (_, sample) in &ran.samples {
        let held = holds(sample, &ran.calls);
        match sample.key {
            4 => assert_eq!(held, 2, "a fill in flight over two turns' ends: {sample:?}"),
            _ => assert_eq!(held, 0, "{sample:?} {:?}", ran.calls),
        }
    }
    let calls: u64 = ran.tally.maintained.values().map(|&(calls, _)| calls).sum();
    let spent: u64 = ran.tally.maintained.values().map(|&(_, us)| us).sum();
    assert_eq!(calls, ran.calls.len() as u64);
    assert_eq!(
        spent,
        ran.calls.iter().map(|&(from, to)| to - from).sum::<u64>()
    );
    let settles = ran.log.iter().filter(|event| *event == "settle").count();
    assert_eq!(
        ran.calls.len(),
        settles - 1,
        "one call behind each settle but the last"
    );
    let first = ran.log.iter().position(|event| event == "read").unwrap();
    assert!(ran.log[..first].contains(&"settle".to_owned()));
}

#[test]
fn a_refused_fill_of_the_load_starts_again_behind_the_next_call_and_an_error_cuts() {
    let rows: Vec<Row> = (0..4).map(|key| fill(key, 1)).collect();
    let once: [(u64, &[Answer]); 1] = [(1, &[Answer::Now(Outcome::Refused)])];
    let ran = looped(&rows, &once, true);
    assert_eq!(ran.ran.as_ref().err(), None);
    let acked =
        |(word, sample): &(Word, Sample)| (*word, sample.outcome) == (Word::Fill, Outcome::Acked);
    assert!(
        ran.samples.len() == 4 && ran.samples.iter().all(acked),
        "{:?}",
        ran.samples
    );
    assert_eq!(ran.tally.restarted, 1);
    assert_eq!(
        ran.tally.refused.values().sum::<u64>(),
        1,
        "{:?}",
        ran.tally.refused
    );
    assert_eq!(ran.tally.issued, [0, 4, 0, 0]);
    let starts: Vec<usize> = (ran.log.iter().enumerate())
        .filter(|(_, event)| *event == "start fill 1 v1 c0")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(starts.len(), 2, "{:?}", ran.log);
    let between = &ran.log[starts[0]..starts[1]];
    assert!(between.contains(&"settle".to_owned()), "{between:?}");
    assert_eq!(
        between[between.len() - 4..],
        ["read", "read", "prepare fill 1 v1 c0", "read"],
        "a restart follows the call's two readings, the fill's preparation and a reading of its own"
    );

    let passed = looped(&rows, &once, false);
    assert_eq!(passed.ran.as_ref().err(), None);
    assert_eq!(passed.tally.restarted, 0);
    let refused = |(_, sample): &&(Word, Sample)| sample.outcome == Outcome::Refused;
    assert_eq!(passed.samples.iter().filter(refused).count(), 1);

    let failed: [(u64, &[Answer]); 1] = [(2, &[Answer::Later(1, Outcome::Error)])];
    let cut = looped(&rows, &failed, true).ran.unwrap_err();
    assert_eq!(cut.what, "load: fill of key 2 error");

    let log = Rc::new(RefCell::new(Vec::new()));
    let mut bare = Scripted::over(&once, &log);
    let mut now = 0u64;
    let mut clock = || {
        now += 1;
        Some(now)
    };
    let tape = (rows.as_slice(), CLASSES.as_slice());
    let cut = counted(
        &mut bare,
        &mut clock,
        tape,
        Mode::Closed,
        bounds(true, u64::MAX),
        &mut |_| Ok(()),
    );
    assert_eq!(cut.unwrap_err().what, "load: fill of key 1 refused");
}

#[test]
fn a_replace_is_a_fill_of_version_two_or_more_and_each_refusal_is_counted_by_its_cause() {
    let second_class = Row {
        request: Request {
            class: 1,
            ..fill(2, 9).request
        },
        ..fill(2, 9)
    };
    let rows = [
        fill(0, 1),
        row(Op::Invalidate, 0, 1),
        fill(1, 7),
        second_class,
        fill(3, 1),
        row(Op::Get, 5, 1),
        row(Op::Invalidate, 4, 1),
        fill(4, 1),
    ];
    let answers: [(u64, &[Answer]); 6] = [
        (
            0,
            &[
                Answer::Later(2, Outcome::Error),
                Answer::Later(1, Outcome::Acked),
            ],
        ),
        (1, &[Answer::Later(1, Outcome::Refused)]),
        (2, &[Answer::Later(1, Outcome::Acked)]),
        (3, &[Answer::Later(1, Outcome::Error)]),
        (5, &[Answer::Now(Outcome::Hit)]),
        (
            4,
            &[
                Answer::Later(1, Outcome::Acked),
                Answer::Later(1, Outcome::Error),
            ],
        ),
    ];
    let ran = looped(&rows, &answers, false);
    assert_eq!(ran.ran.as_ref().err(), None);
    let ended = |key: u64, word: Word| {
        let found = (ran.samples.iter()).find(|(held, sample)| sample.key == key && *held == word);
        found.map(|(_, sample)| sample.outcome)
    };
    assert_eq!(ended(0, Word::Fill), Some(Outcome::Refused));
    assert_eq!(ended(0, Word::Invalidate), Some(Outcome::Acked));
    assert_eq!(ended(1, Word::Replace), Some(Outcome::Refused));
    assert_eq!(ended(2, Word::Replace), Some(Outcome::Acked));
    assert_eq!(ended(3, Word::Fill), Some(Outcome::Error));
    assert_eq!(ended(5, Word::Get), Some(Outcome::Hit));
    assert_eq!(ended(4, Word::Invalidate), Some(Outcome::Acked));
    assert_eq!(
        ended(4, Word::Fill),
        Some(Outcome::Error),
        "an invalidation that ended ahead of the fill's start revokes nothing"
    );
    for replace in ["fill 1 v7 c0", "fill 2 v9 c1"] {
        for step in ["prepare", "start"] {
            let forwarded = format!("{step} {replace}");
            let times = ran.log.iter().filter(|event| **event == forwarded).count();
            assert_eq!(times, 1, "{forwarded}: {:?}", ran.log);
        }
    }
    let sized = |key: u64| {
        let found = ran.samples.iter().find(|(_, sample)| sample.key == key);
        found.map(|(_, sample)| sample.bytes)
    };
    assert_eq!(
        (sized(1), sized(2)),
        (Some(64), Some(128)),
        "a row's sample holds the body of the row's own class"
    );
    let causes: Vec<(&str, u64)> = (ran.tally.refused.iter())
        .map(|(cause, &times)| (cause.as_str(), times))
        .collect();
    assert_eq!(causes, [("publication", 1), ("revoked", 1)]);
    assert_eq!(ran.tally.issued, [1, 3, 2, 2]);
    let looked = (ran.tally.held, ran.tally.absent);
    assert_eq!((ran.tally.history, looked), (0, (0, 2)));
}

#[test]
fn an_invalidation_of_an_absent_key_counts_as_absent_where_it_is_acknowledged_alone() {
    let rows = [
        row(Op::Invalidate, 0, 1),
        row(Op::Invalidate, 1, 1),
        row(Op::Invalidate, 2, 1),
        row(Op::Invalidate, 3, 1),
    ];
    let answers: [(u64, &[Answer]); 4] = [
        (0, &[Answer::Later(1, Outcome::Acked)]),
        (1, &[Answer::Later(1, Outcome::Refused)]),
        (2, &[Answer::Now(Outcome::Refused)]),
        (3, &[Answer::Later(1, Outcome::Error)]),
    ];
    let ran = looped(&rows, &answers, false);
    assert_eq!(ran.ran.as_ref().err(), None);
    let outcomes: Vec<(u64, Outcome)> = (ran.samples.iter())
        .map(|(word, sample)| {
            assert_eq!(*word, Word::Invalidate);
            (sample.key, sample.outcome)
        })
        .collect();
    let mut by_key = outcomes.clone();
    by_key.sort_by_key(|&(key, _)| key);
    assert_eq!(
        by_key,
        [
            (0, Outcome::Acked),
            (1, Outcome::Refused),
            (2, Outcome::Refused),
            (3, Outcome::Error)
        ]
    );
    assert_eq!(ran.tally.issued, [0, 0, 4, 0]);
    assert_eq!(
        (ran.tally.held, ran.tally.absent),
        (0, 1),
        "the storage holds none of the four keys, and one invalidation is acknowledged"
    );
}

#[test]
fn two_pending_writes_of_one_key_that_settle_in_reverse_order_each_keep_their_word() {
    let rows = [fill(0, 1), fill(0, 7)];
    let answers: [(u64, &[Answer]); 1] = [(
        0,
        &[
            Answer::Later(2, Outcome::Acked),
            Answer::Later(1, Outcome::Refused),
        ],
    )];
    let ran = looped(&rows, &answers, false);
    assert_eq!(ran.ran.as_ref().err(), None);
    let handed: Vec<(Word, Outcome)> = (ran.samples.iter())
        .map(|(word, sample)| (*word, sample.outcome))
        .collect();
    assert_eq!(
        handed,
        [
            (Word::Replace, Outcome::Refused),
            (Word::Fill, Outcome::Acked)
        ],
        "the replace, started second, settles first"
    );
    let (first, second) = (&ran.samples[0].1, &ran.samples[1].1);
    assert!(first.start_us > second.start_us && first.end_us < second.end_us);
    assert_eq!(ran.tally.issued, [0, 1, 0, 1]);
}

#[test]
fn a_hit_of_an_older_version_than_the_key_s_last_acknowledged_write_ends_mismatched() {
    let get = |key: u64| row(Op::Get, key, 1);
    let rows = [
        fill(0, 7),
        get(0),
        get(0),
        get(1),
        fill(2, 9),
        get(2),
        fill(3, 8),
        get(3),
        fill(4, 7),
        fill(4, 1),
        get(4),
        fill(5, 7),
        get(5),
        fill(5, 1),
    ];
    let hit: &[Answer] = &[Answer::Later(1, Outcome::Hit)];
    let acked = Answer::Now(Outcome::Acked);
    let answers: [(u64, &[Answer]); 6] = [
        (0, &[Answer::Now(Outcome::Acked), hit[0], hit[0]]),
        (1, hit),
        (
            2,
            &[Answer::Now(Outcome::Refused), Answer::Now(Outcome::Hit)],
        ),
        (3, &[Answer::Later(3, Outcome::Acked), hit[0]]),
        (4, &[acked, acked, hit[0]]),
        (5, &[acked, Answer::Later(3, Outcome::Hit), acked]),
    ];
    let reported = [
        (0, vec![1, 7]),
        (1, vec![1]),
        (2, vec![1]),
        (3, vec![1]),
        (4, vec![8]),
        (5, vec![8]),
    ];
    REPORTED.set(
        reported
            .into_iter()
            .map(|(key, versions)| (key, versions.into()))
            .collect(),
    );
    let ran = looped(&rows, &answers, false);
    let unread = REPORTED.take();
    assert!(
        unread.values().all(VecDeque::is_empty),
        "each get took its version: {unread:?}"
    );
    assert_eq!(ran.ran.as_ref().err(), None);
    let gets = |key: u64| -> Vec<Outcome> {
        let of_the_key = |(word, sample): &&(Word, Sample)| *word == Word::Get && sample.key == key;
        (ran.samples.iter().filter(of_the_key))
            .map(|(_, sample)| sample.outcome)
            .collect()
    };
    assert_eq!(
        gets(0),
        [Outcome::Mismatched, Outcome::Hit],
        "behind an acknowledged replace"
    );
    assert_eq!(gets(1), [Outcome::Hit], "a key with no replace");
    assert_eq!(gets(2), [Outcome::Hit], "behind a refused replace");
    assert_eq!(
        gets(3),
        [Outcome::Hit],
        "a get started ahead of the replace's acknowledgment"
    );
    assert_eq!(
        gets(4),
        [Outcome::Hit],
        "behind a fill that follows the replace at 7 and takes version 8"
    );
    assert_eq!(
        gets(5),
        [Outcome::Hit],
        "a fill that takes version 8, acknowledged while the get is in flight"
    );
    let ended = ran.tally.ended[Word::Get as usize];
    let count = |outcome: Outcome| {
        ended[super::ops::OUTCOMES
            .iter()
            .position(|&of| of == outcome)
            .unwrap()]
    };
    assert_eq!((count(Outcome::Hit), count(Outcome::Mismatched)), (6, 1));

    let silent = looped(&rows, &answers, false);
    assert_eq!(silent.ran.as_ref().err(), None);
    let hits = silent.tally.ended[Word::Get as usize][0];
    assert_eq!(hits, 7, "a hit with no reported version stays a hit");
}

fn gets_of(rows: &[Row], answers: &[(u64, &[Answer])], reported: &[u64]) -> Vec<Outcome> {
    let key = answers[0].0;
    REPORTED.set(HashMap::from([(key, reported.iter().copied().collect())]));
    let ran = looped(rows, answers, false);
    let unread = REPORTED.take();
    assert!(
        unread.values().all(VecDeque::is_empty),
        "each get took its version: {unread:?}"
    );
    assert_eq!(ran.ran.as_ref().err(), None);
    let gets = ran.samples.iter().filter(|(word, _)| *word == Word::Get);
    gets.map(|(_, sample)| sample.outcome).collect()
}

#[test]
fn a_hit_is_right_at_the_key_s_version_at_its_start_at_one_acknowledged_in_its_flight_and_at_one_in_flight_at_its_end()
 {
    use Outcome::{Hit, Mismatched};
    let get = |key: u64| row(Op::Get, key, 1);
    let acked = Answer::Now(Outcome::Acked);
    let (hit, later) = (Answer::Later(1, Hit), Answer::Later(3, Outcome::Acked));
    let invalidate = |key: u64| row(Op::Invalidate, key, 1);
    type Sequence<'s> = (&'s str, &'s [Row], &'s [Answer], &'s [u64], &'s [Outcome]);
    let sequences: [Sequence<'_>; 11] = [
        (
            "a replace asked at 6 behind one at 13 takes 14: a hit of 13 and then one of 14",
            &[fill(0, 13), fill(0, 6), get(0), get(0)],
            &[acked, acked, hit, hit],
            &[13, 14],
            &[Mismatched, Hit],
        ),
        (
            "a fill asked at 1 behind a replace at 7 takes 8: a hit of 7 and then one of 8",
            &[fill(0, 7), fill(0, 1), get(0), get(0)],
            &[acked, acked, hit, hit],
            &[7, 8],
            &[Mismatched, Hit],
        ),
        (
            "a hit behind an acknowledged invalidation, and one behind the fill acknowledged after it",
            &[invalidate(0), get(0), fill(0, 1), get(0)],
            &[acked, hit, acked, hit],
            &[1, 1],
            &[Mismatched, Hit],
        ),
        (
            "a get that starts at version 9, in flight while a replace at 11 is acknowledged, returns 9",
            &[fill(0, 9), get(0), fill(0, 11)],
            &[acked, Answer::Later(3, Hit), acked],
            &[9],
            &[Hit],
        ),
        (
            "the same get returns 11",
            &[fill(0, 9), get(0), fill(0, 11)],
            &[acked, Answer::Later(3, Hit), acked],
            &[11],
            &[Hit],
        ),
        (
            "the same get returns 4",
            &[fill(0, 9), get(0), fill(0, 11)],
            &[acked, Answer::Later(3, Hit), acked],
            &[4],
            &[Mismatched],
        ),
        (
            "a get behind an invalidation that ends while a fill of version 1 is in flight returns 1",
            &[invalidate(0), fill(0, 1), get(0)],
            &[acked, later, hit],
            &[1],
            &[Hit],
        ),
        (
            "the same get returns 2",
            &[invalidate(0), fill(0, 1), get(0)],
            &[acked, later, hit],
            &[2],
            &[Mismatched],
        ),
        (
            "a get of a key at version 1 that ends while a replace at 8 is in flight returns 1",
            &[fill(0, 8), get(0)],
            &[later, hit],
            &[1],
            &[Hit],
        ),
        (
            "the same get returns 8",
            &[fill(0, 8), get(0)],
            &[later, hit],
            &[8],
            &[Hit],
        ),
        (
            "the same get returns 7",
            &[fill(0, 8), get(0)],
            &[later, hit],
            &[7],
            &[Mismatched],
        ),
    ];
    let (mut seen, mut right) = (Vec::new(), Vec::new());
    for (named, rows, answers, reported, outcomes) in sequences {
        seen.push((named, gets_of(rows, &[(0, answers)], reported)));
        right.push((named, outcomes.to_vec()));
    }
    assert_eq!(seen, right);
}

#[test]
fn a_refill_takes_a_version_of_its_own_so_a_hit_of_the_publication_that_an_invalidation_ended_ends_mismatched()
 {
    use Outcome::{Hit, Mismatched};
    let get = |key: u64| row(Op::Get, key, 1);
    let acked = Answer::Now(Outcome::Acked);
    let (hit, later) = (Answer::Later(1, Hit), Answer::Later(3, Outcome::Acked));
    let invalidate = |key: u64| row(Op::Invalidate, key, 1);
    let refilled = [fill(0, 1), invalidate(0), fill(0, 1), get(0)];
    let over = [fill(0, 1), fill(0, 1), get(0)];
    let spanned = [fill(0, 1), invalidate(0), fill(0, 1), get(0)];
    let long = Answer::Later(5, Hit);
    type Sequence<'s> = (&'s str, &'s [Row], &'s [Answer], &'s [u64], &'s [Outcome]);
    let sequences: [Sequence<'_>; 8] = [
        (
            "a key filled, invalidated and filled again: a hit of the first fill's version 1",
            &refilled,
            &[acked, acked, acked, hit],
            &[1],
            &[Mismatched],
        ),
        (
            "the same hit returns the second fill's version 2",
            &refilled,
            &[acked, acked, acked, hit],
            &[2],
            &[Hit],
        ),
        (
            "a get of a key at version 1 that ends while a second fill is in flight returns 1",
            &over,
            &[acked, later, hit],
            &[1],
            &[Hit],
        ),
        (
            "the same get returns the second fill's version 2",
            &over,
            &[acked, later, hit],
            &[2],
            &[Hit],
        ),
        (
            "the same get returns 3",
            &over,
            &[acked, later, hit],
            &[3],
            &[Mismatched],
        ),
        (
            "a get that starts behind the invalidation and ends behind the second fill's acknowledgment returns 2",
            &spanned,
            &[acked, acked, later, long],
            &[2],
            &[Hit],
        ),
        (
            "the same get returns the first fill's version 1",
            &spanned,
            &[acked, acked, later, long],
            &[1],
            &[Mismatched],
        ),
        (
            "a key invalidated twice with a fill behind each: a hit of the fill between them, version 2",
            &[
                fill(0, 1),
                invalidate(0),
                fill(0, 1),
                invalidate(0),
                fill(0, 1),
                get(0),
            ],
            &[acked, acked, acked, acked, acked, hit],
            &[2],
            &[Mismatched],
        ),
    ];
    let (mut seen, mut right) = (Vec::new(), Vec::new());
    for (named, rows, answers, reported, outcomes) in sequences {
        seen.push((named, gets_of(rows, &[(0, answers)], reported)));
        right.push((named, outcomes.to_vec()));
    }
    assert_eq!(seen, right);
}

#[test]
fn each_fill_and_replace_of_a_key_starts_at_a_version_above_the_key_s_earlier_ones_and_an_invalidation_at_its_row_s()
 {
    let acked = Answer::Now(Outcome::Acked);
    let refused = Answer::Now(Outcome::Refused);
    let rows = [
        fill(0, 1),
        fill(1, 1),
        fill(0, 5),
        fill(0, 3),
        fill(0, 1),
        row(Op::Invalidate, 0, 1),
        fill(0, 1),
        row(Op::Invalidate, 2, 1),
        row(Op::Get, 0, 1),
    ];
    let answers: [(u64, &[Answer]); 1] = [(
        0,
        &[
            acked,
            refused,
            acked,
            acked,
            acked,
            acked,
            Answer::Now(Outcome::Hit),
        ],
    )];
    let ran = looped(&rows, &answers, false);
    assert_eq!(ran.ran.as_ref().err(), None);
    let started = |line: &&String| line.starts_with("start ");
    let starts: Vec<&str> = (ran.log.iter().filter(started))
        .map(String::as_str)
        .collect();
    assert_eq!(
        starts,
        [
            "start fill 0 v1 c0",
            "start fill 1 v1 c0",
            "start fill 0 v5 c0",
            "start fill 0 v6 c0",
            "start fill 0 v7 c0",
            "start invalidate 0 v1 c0",
            "start fill 0 v8 c0",
            "start invalidate 2 v1 c0",
            "start get 0 v1 c0",
        ],
        "a key's first fill keeps version 1, a replace asked above the key's versions keeps its own, a \
         replace asked at 3 behind 5 takes 6 though the one at 5 is refused, a fill behind them takes 7 \
         and one behind the invalidation 8, and an invalidation and a get keep their row's version"
    );
    let prepared = |line: &&String| line.starts_with("prepare ");
    let prepares = ran.log.iter().filter(prepared);
    let prepares: Vec<String> = prepares
        .map(|line| line.replacen("prepare", "start", 1))
        .collect();
    assert_eq!(
        prepares, starts,
        "each start takes the request that was prepared for it"
    );
    let words: Vec<Word> = ran.samples.iter().map(|(word, _)| *word).collect();
    assert_eq!(
        words,
        [
            Word::Fill,
            Word::Fill,
            Word::Replace,
            Word::Replace,
            Word::Fill,
            Word::Invalidate,
            Word::Fill,
            Word::Invalidate,
            Word::Get,
        ],
        "a row keeps the word of the version it asks for"
    );

    let mut issued = Issued::over(2);
    assert_eq!(issued.highest(1), 0);
    assert_eq!(issued.take(1, 1), Some(1));
    assert_eq!(issued.take(1, 1), Some(2));
    assert_eq!(issued.take(9, 1), Some(1), "a key past the entries");
    assert_eq!(
        (issued.highest(1), issued.highest(9), issued.highest(10)),
        (2, 1, 0)
    );
    let most = u64::from(u32::MAX);
    assert_eq!(issued.take(0, most + 1), None);
    assert_eq!(issued.take(0, most), Some(most));
    assert_eq!(issued.take(0, 1), None, "no version stands above the last");
    assert_eq!(issued.highest(0), most);

    let spent = looped(&[fill(0, most), fill(0, 1), fill(1, 1)], &[], false);
    assert_eq!(
        spent.ran,
        Err(Cut::new("read-step versions: a key's versions are spent"))
    );
}

type Stretch<'p> = (&'p [Row], &'p [(u64, &'p [Answer])], bool);

/// Each phase gets a fresh `Counted` wrapper. `phased` opens storage before the first phase and replaces it at the start of each phase marked `restarted`.
fn phased(phases: &[Stretch<'_>]) -> Vec<Vec<(u64, Outcome)>> {
    let marks = (member(ENGINE_BUDGET).retired_units, 0);
    let opened = || substitute(&shape(), false, marks, (None, None)).unwrap();
    let log = Rc::new(RefCell::new(Vec::new()));
    let now = Cell::new(0u64);
    let tick = || {
        now.set(now.get() + 1);
        Some(now.get())
    };
    let mut storage = opened();
    let mut current = Current::new();
    let mut issued = Issued::default();
    let mut gets = Vec::new();
    for &(rows, answers, restarted) in phases {
        if restarted {
            storage = opened();
        }
        let (mut call_clock, mut turn_clock) = (tick, tick);
        let ended = Ended::default();
        let scripted = Scripted::over(answers, &log);
        let of = (storage, CLASSES.as_slice(), u64::MAX);
        let held = (&ended, &mut current, &mut issued);
        let mut ops = Counted::over(scripted, of, &mut call_clock, held, false).unwrap();
        let mut samples = Vec::new();
        let mut take = |sample: Sample| {
            let word = taken(&ended, sample.op, sample.key).ok_or_else(|| Cut::new("no word"))?;
            samples.extend((word == Word::Get).then_some((sample.key, sample.outcome)));
            Ok(())
        };
        let tape = (rows, CLASSES.as_slice());
        let limits = bounds(false, u64::MAX);
        let ran = counted(
            &mut ops,
            &mut turn_clock,
            tape,
            Mode::Closed,
            limits,
            &mut take,
        );
        assert_eq!(ran.as_ref().err(), None);
        drop(ops);
        gets.push(samples);
    }
    gets
}

#[test]
fn a_hit_of_an_older_version_than_a_replace_that_an_earlier_phase_acknowledged_ends_mismatched_in_its_tenure_and_behind_a_restart()
 {
    let get = |key: u64| row(Op::Get, key, 1);
    let acked = Answer::Now(Outcome::Acked);
    let hit = Answer::Later(1, Outcome::Hit);
    let replaces = [fill(0, 7), fill(1, 7), fill(2, 7), fill(3, 7), fill(5, 7)];
    let acknowledged: [(u64, &[Answer]); 5] = [
        (0, &[acked]),
        (1, &[acked]),
        (2, &[Answer::Now(Outcome::Refused)]),
        (3, &[acked]),
        (5, &[acked]),
    ];
    let reads = [get(0), get(0), fill(1, 1), get(1), get(2), get(4)];
    let read: [(u64, &[Answer]); 4] = [
        (0, &[hit, hit]),
        (1, &[acked, hit]),
        (2, &[hit]),
        (4, &[hit]),
    ];
    let later = [get(3), get(1), get(5)];
    let last: [(u64, &[Answer]); 3] = [(3, &[hit]), (1, &[hit]), (5, &[hit])];
    for restarted in [false, true] {
        let reported = [
            (0, vec![1, 7]),
            (1, vec![8, 8]),
            (2, vec![1]),
            (3, vec![6]),
            (4, vec![1]),
            (5, vec![7]),
        ];
        REPORTED.set(
            reported
                .into_iter()
                .map(|(key, versions)| (key, versions.into()))
                .collect(),
        );
        let gets = phased(&[
            (&replaces, &acknowledged, false),
            (&reads, &read, restarted),
            (&later, &last, false),
        ]);
        let unread = REPORTED.take();
        assert!(
            unread.values().all(VecDeque::is_empty),
            "each get took its version: {unread:?}"
        );
        assert_eq!(gets[0], [], "the phase of the replaces reads no key");
        assert_eq!(
            gets[1],
            [
                (0, Outcome::Mismatched),
                (0, Outcome::Hit),
                (1, Outcome::Hit),
                (2, Outcome::Hit),
                (4, Outcome::Hit),
            ],
            "restarted {restarted}: key 0 at version 1 and then at 7 behind the replace at 7, key 1 behind \
             this phase's fill, which takes version 8, key 2 behind a refused replace, key 4 with no replace"
        );
        assert_eq!(
            gets[2],
            [
                (3, Outcome::Mismatched),
                (1, Outcome::Hit),
                (5, Outcome::Hit),
            ],
            "restarted {restarted}: two phases behind the replaces, key 3 at version 6, key 1 at version \
             8 behind the fill of the phase between, key 5 at the replace's version"
        );
    }
}

#[test]
fn a_row_that_a_restart_replays_takes_a_version_above_its_first_and_a_hit_behind_the_restart_is_held_to_the_newer()
 {
    use Outcome::{Hit, Mismatched};
    let get = |key: u64| row(Op::Get, key, 1);
    let acked = Answer::Now(Outcome::Acked);
    let hit = Answer::Later(1, Hit);
    let steady = [
        fill(0, 1),
        row(Op::Invalidate, 0, 1),
        fill(0, 1),
        fill(1, 1),
        fill(1, 7),
    ];
    let ended: [(u64, &[Answer]); 2] = [(0, &[acked, acked, acked]), (1, &[acked, acked])];
    let replay = [get(0), get(0), get(1), fill(1, 7), get(1), get(1)];
    let replayed: [(u64, &[Answer]); 2] = [(0, &[hit, hit]), (1, &[hit, acked, hit, hit])];
    for restarted in [false, true] {
        let reported = [(0, vec![1, 2]), (1, vec![7, 7, 8])];
        REPORTED.set(
            reported
                .into_iter()
                .map(|(key, versions)| (key, versions.into()))
                .collect(),
        );
        let gets = phased(&[(&steady, &ended, false), (&replay, &replayed, restarted)]);
        let unread = REPORTED.take();
        assert!(
            unread.values().all(VecDeque::is_empty),
            "each get took its version: {unread:?}"
        );
        assert_eq!(gets[0], [], "the first phase reads no key");
        assert_eq!(
            gets[1],
            [
                (0, Mismatched),
                (0, Hit),
                (1, Hit),
                (1, Mismatched),
                (1, Hit),
            ],
            "restarted {restarted}: key 0, filled at 1, invalidated and filled at 2 in the first phase, \
             at 1 and then at 2; key 1, replaced at 7 in the first phase, at 7 while the replay of that \
             row is acknowledged at 8, and behind it at 7 and then at 8"
        );
    }
}

#[test]
fn a_restarted_fill_that_ends_at_once_and_a_mutation_of_its_key_that_ends_in_the_same_turn_each_keep_their_word()
 {
    let mutations = [
        (fill(1, 2), Word::Replace),
        (row(Op::Invalidate, 1, 1), Word::Invalidate),
    ];
    for (mutation, word) in mutations {
        let rows = [fill(1, 1), fill(2, 1), mutation];
        let answers: [(u64, &[Answer]); 1] = [(
            1,
            &[
                Answer::Now(Outcome::Refused),
                Answer::Now(Outcome::Acked),
                Answer::Now(Outcome::Acked),
            ],
        )];
        let ran = looped(&rows, &answers, true);
        assert_eq!(ran.ran.as_ref().err(), None, "{word:?}");
        assert_eq!(ran.tally.restarted, 1, "{word:?}");
        let mut of_the_key = ran.samples.iter().filter(|(_, sample)| sample.key == 1);
        let (Some(first), Some(second), None) =
            (of_the_key.next(), of_the_key.next(), of_the_key.next())
        else {
            panic!("{word:?}: two samples of key 1 in {:?}", ran.samples);
        };
        assert!(
            first.1.start_us > second.1.start_us && first.1.end_us < second.1.end_us,
            "{word:?}: the mutation starts behind the fill and ends ahead of it: {:?}",
            ran.samples
        );
        assert_eq!((first.1.op, first.0), (mutation.request.op, word));
        assert_eq!((second.1.op, second.0), (Op::Fill, Word::Fill), "{word:?}");
    }

    let ended = Ended::default();
    ended
        .borrow_mut()
        .extend([(Word::Fill, 1), (Word::Invalidate, 1)]);
    assert_eq!(taken(&ended, Op::Invalidate, 1), Some(Word::Invalidate));
    assert_eq!(taken(&ended, Op::Invalidate, 1), None);
    assert_eq!(taken(&ended, Op::Fill, 1), Some(Word::Fill));
}

#[test]
fn an_invalidation_that_ends_in_error_at_its_start_revokes_no_write_of_its_key() {
    for (older, word) in [(fill(1, 1), Word::Fill), (fill(1, 2), Word::Replace)] {
        let ended = |ran: &Looped, word: Word| -> Vec<Outcome> {
            let of_the_word = (ran.samples.iter()).filter(|(held, _)| *held == word);
            of_the_word.map(|(_, sample)| sample.outcome).collect()
        };
        let rows = [older, row(Op::Invalidate, 1, 1)];
        let answers: [(u64, &[Answer]); 1] = [(
            1,
            &[
                Answer::Later(2, Outcome::Error),
                Answer::Now(Outcome::Error),
            ],
        )];
        let ran = looped(&rows, &answers, false);
        assert_eq!(ran.ran.as_ref().err(), None, "{word:?}");
        assert_eq!(ended(&ran, word), [Outcome::Error]);
        assert_eq!(ended(&ran, Word::Invalidate), [Outcome::Error], "{word:?}");
        assert!(ran.tally.refused.is_empty(), "{:?}", ran.tally.refused);

        let rows = [older, row(Op::Invalidate, 1, 1), row(Op::Invalidate, 1, 1)];
        for acknowledged in [
            Answer::Later(1, Outcome::Acked),
            Answer::Now(Outcome::Acked),
        ] {
            let accepted: [(u64, &[Answer]); 1] = [(
                1,
                &[
                    Answer::Later(3, Outcome::Error),
                    acknowledged,
                    Answer::Now(Outcome::Error),
                ],
            )];
            let ran = looped(&rows, &accepted, false);
            assert_eq!(ran.ran.as_ref().err(), None, "{word:?}");
            assert_eq!(ended(&ran, word), [Outcome::Refused]);
            assert_eq!(
                ended(&ran, Word::Invalidate),
                [Outcome::Acked, Outcome::Error]
            );
            assert_eq!(
                causes(&ran.tally),
                [("revoked", 1)],
                "{word:?}: the accepted invalidation stays on record behind the one that failed"
            );
        }
    }
}

#[test]
fn an_invalidation_of_another_key_or_one_refused_at_its_start_revokes_no_write() {
    let ended = |ran: &Looped, word: Word| -> Vec<Outcome> {
        let of_the_word = (ran.samples.iter()).filter(|(held, _)| *held == word);
        of_the_word.map(|(_, sample)| sample.outcome).collect()
    };
    for (older, word) in [(fill(1, 1), Word::Fill), (fill(1, 2), Word::Replace)] {
        let rows = [older, row(Op::Invalidate, 2, 1)];
        let of_another_key: [(u64, &[Answer]); 2] = [
            (1, &[Answer::Later(3, Outcome::Error)]),
            (2, &[Answer::Later(1, Outcome::Acked)]),
        ];
        let ran = looped(&rows, &of_another_key, false);
        assert_eq!(ran.ran.as_ref().err(), None, "{word:?}");
        assert_eq!(ended(&ran, Word::Invalidate), [Outcome::Acked], "{word:?}");
        assert_eq!(
            ended(&ran, word),
            [Outcome::Error],
            "the accepted invalidation is of key 2, and the write of key 1 keeps its error"
        );
        assert!(ran.tally.refused.is_empty(), "{:?}", ran.tally.refused);

        let rows = [older, row(Op::Invalidate, 1, 1)];
        let refused_at_its_start: [(u64, &[Answer]); 1] = [(
            1,
            &[
                Answer::Later(2, Outcome::Error),
                Answer::Now(Outcome::Refused),
            ],
        )];
        let ran = looped(&rows, &refused_at_its_start, false);
        assert_eq!(ran.ran.as_ref().err(), None, "{word:?}");
        assert_eq!(
            ended(&ran, Word::Invalidate),
            [Outcome::Refused],
            "{word:?}"
        );
        assert_eq!(
            ended(&ran, word),
            [Outcome::Error],
            "an invalidation that its start refuses is not accepted"
        );
        assert_eq!(causes(&ran.tally), [("invalidate", 1)], "{word:?}");
    }
}

#[test]
fn a_refused_invalidation_whose_second_lookup_ends_closed_counts_as_that_lookup() {
    let rows = [row(Op::Invalidate, 1, 1), row(Op::Get, 2, 1)];
    let answers: [(u64, &[Answer]); 2] = [
        (1, &[Answer::Now(Outcome::Refused)]),
        (2, &[Answer::Now(Outcome::Refused)]),
    ];
    let open = looped(&rows, &answers, false);
    assert_eq!(open.ran.as_ref().err(), None);
    assert_eq!(
        causes(&open.tally),
        [("invalidate", 1), ("lookup Missing", 1)],
        "the control: the storage holds neither key, and its lookups end missing"
    );
    let closed = over(&rows, &answers, false, None, Closed::AheadOfTheRows);
    assert_eq!(closed.ran.as_ref().err(), None);
    assert_eq!(
        causes(&closed.tally),
        [("lookup Closed", 2)],
        "a lookup that ends closed shows neither a held key nor an absent one"
    );
    assert_eq!((closed.tally.history, closed.tally.absent), (0, 0));
    let between = over(&rows, &answers, false, None, Closed::AtTheFirstStart);
    assert_eq!(between.ran.as_ref().err(), None);
    assert_eq!(
        causes(&between.tally),
        [("lookup Closed", 2)],
        "the storage closes at the invalidation's start: the lookup at its preparation ended missing, and the cause is the answer of the second one, behind the refusal"
    );
}

#[test]
fn an_acknowledged_invalidation_whose_lookup_fails_counts_as_neither_held_nor_absent() {
    let rows = [row(Op::Invalidate, 1, 1)];
    let answers: [(u64, &[Answer]); 1] = [(1, &[Answer::Later(1, Outcome::Acked)])];
    let acked = |ran: &Looped| ran.tally.ended[Word::Invalidate as usize][2];
    let open = looped(&rows, &answers, false);
    assert_eq!(
        (acked(&open), open.tally.held, open.tally.absent),
        (1, 0, 1),
        "the control: the storage holds no key 1, and its lookup ends missing"
    );
    let closed = over(&rows, &answers, false, None, Closed::AheadOfTheRows);
    assert_eq!(closed.ran.as_ref().err(), None);
    assert_eq!(
        (acked(&closed), closed.tally.held, closed.tally.absent),
        (1, 0, 0),
        "a lookup that ends closed shows neither a held key nor an absent one"
    );
}

#[test]
fn an_error_of_a_restarted_fill_cuts_the_load_behind_an_invalidation_accepted_ahead_of_the_restart()
{
    let rows = [fill(1, 1), row(Op::Invalidate, 1, 1)];
    for failed in [
        Answer::Now(Outcome::Error),
        Answer::Later(1, Outcome::Error),
    ] {
        let answers: [(u64, &[Answer]); 1] = [(
            1,
            &[
                Answer::Now(Outcome::Refused),
                Answer::Later(1, Outcome::Acked),
                failed,
            ],
        )];
        let ran = looped(&rows, &answers, true);
        let cut = ran.ran.as_ref().err().map(|cut| cut.what.as_str());
        assert_eq!(cut, Some("load: fill of key 1 error"), "{:?}", ran.log);
        assert_eq!(ran.tally.restarted, 1, "{:?}", ran.log);
        assert_eq!(ran.tally.refused.get("revoked"), None);
        let starts = (ran.log.iter()).filter(|event| *event == "start fill 1 v1 c0");
        assert_eq!(starts.count(), 2, "{:?}", ran.log);
    }

    let rows = [fill(1, 1), fill(2, 1), row(Op::Invalidate, 1, 1)];
    let behind: [(u64, &[Answer]); 1] = [(
        1,
        &[
            Answer::Now(Outcome::Refused),
            Answer::Later(2, Outcome::Error),
            Answer::Later(1, Outcome::Acked),
        ],
    )];
    let ran = looped(&rows, &behind, true);
    assert_eq!(ran.ran.as_ref().err(), None);
    assert_eq!(
        ran.tally.refused.get("revoked"),
        Some(&1),
        "an invalidation accepted behind the restart revokes the restarted fill"
    );
    assert_eq!(ran.tally.restarted, 2);
}

#[test]
fn a_reading_of_the_wrapper_s_clock_that_fails_or_reaches_the_cut_ends_its_calls_its_restarts_and_its_forwarding()
 {
    let refused: &[Answer] = &[Answer::Now(Outcome::Refused)];
    let slow: &[Answer] = &[Answer::Later(2, Outcome::Acked)];
    let at_prepare = (vec![fill(1, 1), fill(2, 1), fill(3, 1)], vec![(1, refused)]);
    let at_poll = (vec![fill(1, 1), fill(2, 1)], vec![(1, refused), (2, slow)]);
    for (entry, (rows, answers)) in [("prepare", at_prepare), ("poll", at_poll)] {
        let whole = cut(&rows, &answers, true, None);
        let count = |ran: &Looped, event: &str| {
            let logged = ran.log.iter().filter(|logged| *logged == event);
            logged.count()
        };
        assert_eq!(whole.ran.as_ref().err(), None, "{entry}");
        assert_eq!(whole.tally.restarted, 1, "{entry}");
        assert_eq!(count(&whole, "start fill 1 v1 c0"), 2, "{entry}");
        for reading in 0..3 {
            for yielded in [Some(CUT_US), None] {
                let ran = cut(&rows, &answers, true, Some((reading, yielded)));
                let said = format!("{entry}, reading {reading} yields {yielded:?}");
                let what = ran.ran.as_ref().err().map(|cut| cut.what.as_str());
                let expected = match yielded {
                    Some(_) => "limit",
                    None => "read-step clock",
                };
                assert_eq!(what, Some(expected), "{said}: {:?}", ran.log);
                assert_eq!(ran.unread, yielded.is_none(), "{said}");
                assert_eq!(ran.tally.restarted, 0, "{said}");
                assert_eq!(ran.tally.issued, [0, 2, 0, 0], "{said}");
                assert_eq!(count(&ran, "start fill 1 v1 c0"), 1, "{said}");
                assert_eq!(count(&ran, "prepare fill 3 v1 c0"), 0, "{said}");
                assert_eq!(count(&ran, "start fill 3 v1 c0"), 0, "{said}");
                assert_eq!(count(&ran, "poll"), 1, "{said}: {:?}", ran.log);
                assert_eq!(count(&ran, "read"), reading + 1, "{said}");
                let prepared = 1 + usize::from(reading == 2);
                assert_eq!(count(&ran, "prepare fill 1 v1 c0"), prepared, "{said}");
                let calls: u64 = ran.tally.maintained.values().map(|&(calls, _)| calls).sum();
                assert_eq!(calls, u64::from(reading > 0), "{said}");
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Step {
    Prepare(Request),
    Start(Request),
    Turn,
    Hold,
    Release { fail: usize },
    Drain,
}

struct Waited {
    log: Vec<String>,
    samples: Vec<(Word, Sample)>,
    tally: super::ops::Tally,
}

fn waited(until_us: u64, answers: &[(u64, &[Answer])]) -> Waited {
    waited_of(until_us, answers, 1)
}

fn waited_of(until_us: u64, answers: &[(u64, &[Answer])], first_class: usize) -> Waited {
    use super::rig::{Composed, Opening};
    let classes = [
        Class {
            metadata: 8,
            body: 64,
        },
        Class {
            metadata: 8,
            body: 1 << 40,
        },
    ];
    let (shape, scratch) = (shape(), Scratch::new());
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    let mut rig = Composed::over(&mut sim, &shape, member(ENGINE_BUDGET));
    rig.opening(false);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let storage = tenure.volume().storage();
    let domain = storage.domain_report().expect("a watermarked storage");
    assert!(domain.free_slots > 0 && domain.longest_run >= 1);
    assert!(domain.longest_run < (1 << 40) / 4096);

    let log = Rc::new(RefCell::new(Vec::new()));
    let now = Cell::new(0u64);
    let tick = || {
        now.set(now.get() + 1);
        log.borrow_mut().push(format!("at {}", now.get()));
        Some(now.get())
    };
    let mut call_clock = tick;
    let mut turn_clock = tick;
    let ended = Ended::default();
    let scripted = Scripted::over(answers, &log);
    let of = (storage, classes.as_slice(), u64::MAX);
    let mut current = Current::new();
    let mut issued = Issued::default();
    let held = (&ended, &mut current, &mut issued);
    let ops = Counted::over(scripted, of, &mut call_clock, held, true).unwrap();
    let mut ops = ops.waiting_until(until_us);
    let large = Request {
        class: first_class,
        ..fill(1, 1).request
    };
    let rows = [
        Row {
            offset_us: None,
            request: large,
        },
        fill(2, 1),
    ];
    let mut samples = Vec::new();
    let mut take = |sample: Sample| {
        let word = taken(&ended, sample.op, sample.key).ok_or_else(|| Cut::new("no word"))?;
        samples.push((word, sample));
        Ok(())
    };
    let tape = (rows.as_slice(), classes.as_slice());
    let bounds = bounds(false, u64::MAX);
    let ran = counted(
        &mut ops,
        &mut turn_clock,
        tape,
        Mode::Closed,
        bounds,
        &mut take,
    );
    let tally = ops.tally.clone();
    drop(ops);
    stop(&mut rig, tenure).unwrap();
    assert_eq!(ran.as_ref().err(), None);
    let log = log.borrow().clone();
    Waited {
        log,
        samples,
        tally,
    }
}

#[test]
fn a_waiting_fill_asks_again_where_a_free_run_holds_it_or_its_wait_is_due_and_ends_refused_at_the_phase_s_end()
 {
    use super::ops::ASK_AGAIN_US;
    const UNTIL_US: u64 = 25_000;
    let refusals = [Answer::Now(Outcome::Refused); 8];
    let answers: [(u64, &[Answer]); 2] = [(1, &refusals), (2, &refusals[..2])];
    let Waited {
        log,
        samples,
        tally,
    } = waited(UNTIL_US, &answers);
    let starts = |started: &str| -> Vec<usize> {
        let at = |(at, event): (usize, &String)| (event == started).then_some(at);
        log.iter().enumerate().filter_map(at).collect()
    };
    let polls = |from: usize, to: usize| log[from..to].iter().filter(|event| *event == "poll");
    let small = starts("start fill 2 v1 c0");
    assert_eq!(
        small.len(),
        3,
        "two refusals, each asked again, and the fill"
    );
    for pair in small.windows(2) {
        assert_eq!(
            polls(pair[0], pair[1]).count(),
            1,
            "asked again in the next turn"
        );
    }
    let waited = starts("start fill 1 v1 c1");
    assert_eq!(
        waited.len(),
        1 + (UNTIL_US / ASK_AGAIN_US) as usize,
        "one ask at the start and one for each wait that came due ahead of the phase's end"
    );
    for pair in waited.windows(2) {
        let turns = polls(pair[0], pair[1]).count();
        assert!(turns > 100, "{turns} turns pass between two asks");
    }
    let outcomes: Vec<(u64, Outcome)> = (samples.iter())
        .map(|(_, sample)| (sample.key, sample.outcome))
        .collect();
    assert_eq!(outcomes, [(2, Outcome::Acked), (1, Outcome::Refused)]);
    let refused = &samples[1].1;
    assert!(refused.end_us >= UNTIL_US && refused.end_us < UNTIL_US + 100);
    assert_eq!(tally.ended[1], [0, 0, 1, 1, 0, 0]);
    assert_eq!(tally.restarted, 2 + 2);
    let caused: u64 = tally.refused.values().sum();
    assert_eq!(caused, tally.restarted + 1, "{:?}", tally.refused);
}

#[test]
fn no_waiting_fill_starts_again_at_or_behind_the_phase_s_end() {
    let refusals = vec![Answer::Now(Outcome::Refused); 4096];
    let answers: [(u64, &[Answer]); 2] = [(1, &refusals), (2, &refusals)];
    for until_us in 2_000..2_008 {
        let Waited {
            log,
            samples,
            tally,
        } = waited(until_us, &answers);
        let mut reading = 0u64;
        let mut starts = 0;
        for event in &log {
            if let Some(at) = event.strip_prefix("at ") {
                reading = at.parse().unwrap();
            }
            if event == "start fill 2 v1 c0" {
                starts += 1;
                assert!(
                    reading < until_us,
                    "{until_us}: a start behind the reading {reading}"
                );
            }
        }
        assert!(
            starts > 100,
            "{until_us}: {starts} starts of the fill a free run holds"
        );
        let outcomes: Vec<Outcome> = samples.iter().map(|(_, sample)| sample.outcome).collect();
        assert_eq!(outcomes, [Outcome::Refused; 2], "{until_us}");
        let caused: u64 = tally.refused.values().sum();
        assert_eq!(caused, tally.restarted + 2, "{until_us}");
    }
}

#[test]
fn no_waiting_fill_is_prepared_behind_a_reading_at_or_past_the_phase_s_end() {
    let refusals = vec![Answer::Now(Outcome::Refused); 4096];
    let answers: [(u64, &[Answer]); 2] = [(1, &refusals), (2, &refusals)];
    for until_us in 2_000..2_008 {
        let Waited { log, samples, .. } = waited_of(until_us, &answers, 0);
        let (mut reading, mut prepared) = (0u64, 0);
        for event in &log {
            if let Some(at) = event.strip_prefix("at ") {
                reading = at.parse().unwrap();
            }
            if event.starts_with("prepare ") {
                prepared += 1;
                assert!(
                    reading < until_us,
                    "{until_us}: {event} behind the reading {reading}"
                );
            }
        }
        assert!(prepared > 200, "{until_us}: {prepared} preparations");
        let outcomes: Vec<Outcome> = samples.iter().map(|(_, sample)| sample.outcome).collect();
        assert_eq!(outcomes, [Outcome::Refused; 2], "{until_us}");
    }
}

struct Phase {
    ended: Vec<(u64, Outcome)>,
    tally: super::ops::Tally,
    volume_writes_failed: u64,
}

fn volume(phases: &[&[Step]]) -> Vec<Phase> {
    let (shape, scratch) = (shape(), Scratch::new());
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let storage = tenure.volume().storage();
    let control = rig.control().expect("the simulated device").clone();
    let mut now = 0u64;
    let mut clock = || {
        now += 1;
        Some(now)
    };
    let mut ran = Vec::new();
    for steps in phases {
        let local = Local::new(&mut rig, &mut tenure, 6, &shape.classes).expect("a reader");
        let words = Ended::default();
        let of = (storage, shape.classes.as_slice(), u64::MAX);
        let mut current = Current::new();
        let mut issued = Issued::default();
        let held = (&words, &mut current, &mut issued);
        let mut ops = Counted::over(local, of, &mut clock, held, false).unwrap();
        let (mut ended, mut held, mut ids) = (Vec::new(), Vec::new(), 0u64);
        for &step in *steps {
            match step {
                Step::Prepare(request) => ops.prepare(request),
                Step::Start(request) => {
                    ended.extend(ops.start(ids, request).map(|outcome| (ids, outcome)));
                    ids += 1;
                }
                Step::Turn => ops.step(&mut ended),
                Step::Hold => {
                    held = control.ready(Stage::Execute);
                    held.iter().for_each(|&token| control.hold(token));
                }
                Step::Release { fail } => {
                    for &token in held.iter().take(fail) {
                        control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                    }
                    held.drain(..).for_each(|token| control.release(token));
                }
                Step::Drain => {
                    for _ in 0..65536 {
                        if ops.ops.in_flight() == 0 {
                            break;
                        }
                        ops.step(&mut ended);
                    }
                    assert_eq!(ops.ops.in_flight(), 0, "{ended:?}");
                }
            }
        }
        ran.push(Phase {
            ended,
            tally: ops.tally.clone(),
            volume_writes_failed: ops.ops.report().writes_failed,
        });
    }
    stop(&mut rig, tenure).unwrap();
    ran
}

fn causes(tally: &super::ops::Tally) -> Vec<(&str, u64)> {
    (tally.refused.iter())
        .map(|(cause, &times)| (cause.as_str(), times))
        .collect()
}

#[test]
fn a_phase_counts_the_write_commands_that_failed_in_it_beside_a_fill_reported_as_revoked() {
    let request = |op: Op, key: u64| Request {
        op,
        key,
        version: 1,
        class: 0,
    };
    let revoked = |key: u64, fail: usize| {
        [
            Step::Start(request(Op::Fill, key)),
            Step::Turn,
            Step::Hold,
            Step::Start(request(Op::Invalidate, key)),
            Step::Release { fail },
            Step::Drain,
        ]
    };
    let two_failed = [
        Step::Start(request(Op::Fill, 4)),
        Step::Start(request(Op::Fill, 6)),
        Step::Turn,
        Step::Hold,
        Step::Release { fail: 2 },
        Step::Drain,
    ];
    let ran = volume(&[&revoked(0, 1), &revoked(2, 0), &two_failed]);
    for (phase, failed) in ran.iter().zip([1, 0]) {
        let mut ended = phase.ended.clone();
        ended.sort_unstable_by_key(|&(id, _)| id);
        assert_eq!(ended, [(0, Outcome::Refused), (1, Outcome::Acked)]);
        assert_eq!(causes(&phase.tally), [("revoked", 1)], "{failed}");
        assert_eq!(phase.tally.writes_failed, failed);
    }
    let mut ended = ran[2].ended.clone();
    ended.sort_unstable_by_key(|&(id, _)| id);
    assert_eq!(ended, [(0, Outcome::Error), (1, Outcome::Error)]);
    assert_eq!(
        ran[2].tally.writes_failed, 2,
        "each of the phase's two failed write commands is counted"
    );
    let lifetime = ran.iter().map(|phase| phase.volume_writes_failed);
    assert_eq!(
        lifetime.collect::<Vec<_>>(),
        [1, 1, 3],
        "a later phase reads the earlier ones' failed commands in the volume's count"
    );
}

#[test]
fn an_invalidation_counts_as_absent_by_the_lookup_taken_at_its_own_preparation() {
    let request = |op: Op, key: u64| Request {
        op,
        key,
        version: 1,
        class: 0,
    };
    let (fill, invalidate) = (
        |key: u64| request(Op::Fill, key),
        |key: u64| request(Op::Invalidate, key),
    );
    let filled_behind_the_preparation = [
        Step::Start(fill(0)),
        Step::Prepare(invalidate(0)),
        Step::Drain,
        Step::Start(invalidate(0)),
        Step::Drain,
    ];
    let present = [
        Step::Start(fill(2)),
        Step::Drain,
        Step::Prepare(invalidate(2)),
        Step::Start(invalidate(2)),
        Step::Drain,
    ];
    let gone = [
        Step::Prepare(invalidate(2)),
        Step::Start(invalidate(2)),
        Step::Drain,
    ];
    let prepared_for_another_key = [
        Step::Start(fill(4)),
        Step::Drain,
        Step::Prepare(invalidate(6)),
        Step::Start(invalidate(4)),
        Step::Drain,
    ];
    let phases: [(&[Step], (u64, u64), &str); 4] = [
        (&filled_behind_the_preparation, (0, 1), "the key was absent"),
        (&present, (1, 0), "the storage holds the key"),
        (&gone, (0, 1), "the first invalidation removed the key"),
        (
            &prepared_for_another_key,
            (1, 0),
            "the lookup of key 4 at the start, behind the preparation's of key 6",
        ),
    ];
    let ran = volume(&phases.map(|(steps, ..)| steps));
    for (phase, (_, looked, why)) in ran.iter().zip(phases) {
        let unacked = |(_, outcome): &&(u64, Outcome)| *outcome != Outcome::Acked;
        assert_eq!(phase.ended.iter().find(unacked), None, "{why}");
        assert_eq!(phase.tally.issued[Word::Invalidate as usize], 1, "{why}");
        assert_eq!((phase.tally.held, phase.tally.absent), looked, "{why}");
    }
}
