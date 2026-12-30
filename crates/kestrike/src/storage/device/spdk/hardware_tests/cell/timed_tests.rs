//! The timed loop over scripted operations and a counting clock: intended times, slots, ends and cuts.

use std::cell::Cell;
use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::time::Duration;

use super::ops::{Class, Op, Ops, Outcome, Request, Work};
use super::owner::Cut;
use super::timed::{
    Bounds, Ends, FILLS, GETS, Mode, Places, Row, Sample, Turns, counted, placed, run,
};

/// Operations that each end `steps` steps behind their start: a get hits a key in `filled` and misses any other, and a fill adds its key.
struct Scripted {
    steps: u32,
    filled: Vec<u64>,
    flights: Vec<(u64, Request, u32)>,
    most: usize,
    now: Rc<Cell<u64>>,
    step_us: u64,
    prepare_us: u64,
    settle_us: u64,
}

impl Scripted {
    fn new(steps: u32, filled: &[u64]) -> Self {
        Self {
            steps,
            filled: filled.to_vec(),
            flights: Vec::new(),
            most: 0,
            now: Rc::default(),
            step_us: 0,
            prepare_us: 0,
            settle_us: 0,
        }
    }
}

impl Ops for Scripted {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        if request.op == Op::Fill {
            assert_eq!((request.version, request.class), (1, 0), "{request:?}");
        }
        self.flights.push((id, request, self.steps));
        self.most = self.most.max(self.flights.len());
        None
    }

    fn prepare(&mut self, request: Request) {
        if request.op == Op::Fill {
            self.now.set(self.now.get() + self.prepare_us);
        }
    }

    fn poll(&mut self) {
        self.now.set(self.now.get() + self.step_us);
        for flight in &mut self.flights {
            flight.2 -= 1;
        }
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let (done, left) = (self.flights.drain(..)).partition(|flight| flight.2 == 0);
        self.flights = left;
        for (id, request, _) in done {
            self.now.set(self.now.get() + self.settle_us);
            let outcome = match request.op {
                Op::Get if self.filled.contains(&request.key) => Outcome::Hit,
                Op::Get => Outcome::Miss,
                Op::Fill => {
                    self.filled.push(request.key);
                    Outcome::Acked
                }
                Op::Invalidate => {
                    self.filled.retain(|&key| key != request.key);
                    Outcome::Acked
                }
            };
            ended.push((id, outcome));
        }
    }
}

const CLASSES: [Class; 1] = [Class {
    metadata: 8,
    body: 100,
}];

fn row(offset_us: Option<u64>, op: Op, key: u64) -> Row {
    let request = Request {
        op,
        key,
        version: if op == Op::Get { 2 } else { 1 },
        class: 0,
    };
    Row { offset_us, request }
}

type Ran = (Result<(), String>, Vec<Sample>, usize);

fn drive(
    rows: &[Row],
    mode: Mode,
    bounds: Bounds,
    filled: &[u64],
    (first_us, read_us, step_us): (u64, u64, u64),
) -> Ran {
    let mut ops = Scripted::new(3, filled);
    ops.step_us = step_us;
    ops.now.set(first_us);
    let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
    let mut clock = || {
        now.set(now.get() + read_us);
        Some(now.get())
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (rows, &CLASSES),
        mode,
        bounds,
        &mut kept(&mut samples),
    );
    if let Ok(end_us) = ended {
        assert!(ops.flights.is_empty(), "every operation in flight ended");
        let last = samples.iter().map(|sample| sample.end_us).max();
        let last = last.unwrap_or(now.get());
        let expected = match mode {
            Mode::Cycle { until_us } | Mode::Fresh { until_us, .. } => last.max(until_us),
            Mode::Closed | Mode::Open { .. } => last,
        };
        assert_eq!(
            end_us, expected,
            "the last end or the last reading, and a cycle's cutoff where that is later"
        );
    }
    (ended.map(|_| ()).map_err(|cut| cut.what), samples, ops.most)
}

fn kept(samples: &mut Vec<Sample>) -> impl FnMut(Sample) -> Result<(), Cut> + '_ {
    |sample| {
        samples.push(sample);
        Ok(())
    }
}

fn ran(rows: &[Row], mode: Mode, bounds: Bounds, filled: &[u64]) -> Ran {
    drive(rows, mode, bounds, filled, (1_000, 10, 0))
}

fn stepped(rows: &[Row], mode: Mode, bounds: Bounds, filled: &[u64], first_us: u64) -> Ran {
    drive(rows, mode, bounds, filled, (first_us, 0, 100))
}

fn bounds(concurrency: usize) -> Bounds {
    Bounds {
        concurrency: NonZeroUsize::new(concurrency).expect("a slot"),
        cut_us: 1_000_000,
        cut: "limit",
        phase: "load",
        filling: false,
        ends: Ends::AtPoll,
    }
}

/// An open row keeps `begin + offset` as its intended time; a miss is answered by one fill of the key under the missed request's intended time, started behind the miss's end, and a later get of the key hits.
#[test]
fn an_open_row_keeps_its_intended_time_and_a_miss_is_answered_by_a_fill() {
    let rows = [
        row(Some(0), Op::Get, 1),
        row(Some(500), Op::Get, 9),
        row(Some(900), Op::Get, 9),
    ];
    let (ended, samples, _) = ran(
        &rows,
        Mode::Open {
            begin_us: 2_000,
            until_us: None,
        },
        bounds(2),
        &[1],
    );
    assert_eq!(ended, Ok(()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.intended_us, sample.op, sample.key, sample.outcome))
        .collect();
    assert_eq!(
        read,
        [
            (2_000, Op::Get, 1, Outcome::Hit),
            (2_500, Op::Get, 9, Outcome::Miss),
            (2_500, Op::Fill, 9, Outcome::Acked),
            (2_900, Op::Get, 9, Outcome::Hit),
        ]
    );
    for sample in &samples {
        assert!(sample.intended_us <= sample.start_us && sample.start_us < sample.end_us);
        assert_eq!(sample.bytes, 100);
    }
    assert!(
        samples[2].start_us > samples[1].end_us,
        "the fill starts behind the miss"
    );
}

/// A closed loop holds `concurrency` operations in flight, each with its intended time equal to its start; a cycle repeats its rows and starts none once the clock reaches its end.
#[test]
fn a_closed_loop_fills_its_slots_and_a_cycle_ends_at_its_instant() {
    let rows: Vec<Row> = (0..7).map(|key| row(None, Op::Fill, key)).collect();
    let (ended, samples, most) = ran(&rows, Mode::Closed, bounds(3), &[]);
    assert_eq!((ended, samples.len(), most), (Ok(()), 7, 3));
    assert!(
        samples
            .iter()
            .all(|sample| sample.intended_us == sample.start_us)
    );

    let gets = [row(None, Op::Get, 0), row(None, Op::Get, 1)];
    let (ended, samples, most) = ran(&gets, Mode::Cycle { until_us: 1_500 }, bounds(2), &[0, 1]);
    assert_eq!((ended, most), (Ok(()), 2));
    assert!(samples.len() > gets.len(), "the section repeats");
    assert!(samples.iter().all(|sample| sample.start_us < 1_500));
    let mut issued: Vec<_> = (samples.iter())
        .map(|sample| (sample.start_us, sample.key))
        .collect();
    issued.sort_unstable();
    assert!(issued.len() >= 2 * gets.len(), "two whole cycles");
    let cycled = (issued.iter().enumerate()).all(|(at, &(_, key))| key == at as u64 % 2);
    assert!(cycled, "the rows start in the section's order, cycled");

    let (ended, samples, _) = stepped(
        &gets,
        Mode::Cycle { until_us: 2_500 },
        bounds(2),
        &[0, 1],
        1_000,
    );
    assert_eq!(ended, Ok(()));
    let mut starts: Vec<u64> = samples.iter().map(|sample| sample.start_us).collect();
    starts.dedup();
    assert_eq!(
        starts,
        [1_000, 1_300, 1_600, 1_900, 2_200],
        "each pair starts as the pair before it ends, up to the end"
    );
}

#[test]
fn a_fresh_cycle_starts_each_place_as_a_key_of_its_own_and_ends_at_its_instant() {
    let rows: Vec<Row> = (0..3).map(|key| row(None, Op::Fill, key)).collect();
    let mode = Mode::Fresh {
        first: 700,
        until_us: 1_500,
    };
    let (ended, samples, most) = ran(&rows, mode, bounds(2), &[]);
    assert_eq!((ended, most), (Ok(()), 2));
    assert!(samples.len() > 2 * rows.len(), "the section repeats");
    let mut keys: Vec<u64> = samples.iter().map(|sample| sample.key).collect();
    keys.sort_unstable();
    let named: Vec<u64> = (700..700 + samples.len() as u64).collect();
    assert_eq!(keys, named, "each start names the next key past the first");
    let filled = |sample: &Sample| (sample.op, sample.outcome) == (Op::Fill, Outcome::Acked);
    assert!(samples.iter().all(filled));
    assert!(samples.iter().all(|sample| sample.start_us < 1_500));
}

/// With one slot and 10 µs between due times, each successive row starts at or after its predecessor's end with increasing lateness. Its intended time remains `begin_us + offset`.
#[test]
fn a_row_due_behind_a_busy_slot_starts_late_and_keeps_its_intended_time() {
    let rows: Vec<Row> = (0..5).map(|i| row(Some(i * 10), Op::Get, 0)).collect();
    let open = Mode::Open {
        begin_us: 2_000,
        until_us: None,
    };
    let (ended, samples, most) = ran(&rows, open, bounds(1), &[0]);
    assert_eq!((ended, most), (Ok(()), 1));
    let intended: Vec<u64> = samples.iter().map(|sample| sample.intended_us).collect();
    assert_eq!(intended, [2_000, 2_010, 2_020, 2_030, 2_040]);
    let late: Vec<u64> = (samples.iter())
        .map(|sample| sample.start_us - sample.intended_us)
        .collect();
    assert!(late.windows(2).all(|pair| pair[0] < pair[1]), "{late:?}");
    assert!(
        samples
            .windows(2)
            .all(|pair| pair[1].start_us >= pair[0].end_us)
    );
}

/// An open replay issues rows only before its end. Reaching the cut returns `refill-cap`; exhausting the clock readings returns `clock`. Both leave the first request in flight and the sample list empty.
#[test]
fn an_open_replay_stops_at_its_end_and_a_cut_names_itself() {
    let rows: Vec<Row> = (0..10).map(|i| row(Some(i * 100), Op::Get, 0)).collect();
    let (ended, samples, _) = ran(
        &rows,
        Mode::Open {
            begin_us: 2_000,
            until_us: Some(2_400),
        },
        bounds(2),
        &[0],
    );
    assert_eq!(ended, Ok(()));
    let intended: Vec<u64> = samples.iter().map(|sample| sample.intended_us).collect();
    assert_eq!(intended, [2_000, 2_100, 2_200, 2_300]);

    let mut ops = Scripted::new(u32::MAX, &[]);
    let (mut now, mut samples) = (0, Vec::new());
    let mut clock = || {
        now += 10;
        Some(now)
    };
    let cut = Bounds {
        cut_us: 500,
        cut: "refill-cap",
        ..bounds(1)
    };
    let rows = [row(None, Op::Fill, 0)];
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        cut,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("refill-cap".to_owned()));
    assert!(samples.is_empty());
    let pending =
        |ops: &Scripted| -> Vec<Request> { ops.flights.iter().map(|flight| flight.1).collect() };
    assert_eq!(pending(&ops), [rows[0].request]);

    let mut ops = Scripted::new(u32::MAX, &[]);
    let mut readings = (1..=5).map(|reading| reading * 10);
    let mut failing = || readings.next();
    let ended = run(
        &mut ops,
        &mut failing,
        (&rows, &CLASSES),
        Mode::Closed,
        cut,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("clock".to_owned()));
    assert!(samples.is_empty());
    assert_eq!(pending(&ops), [rows[0].request]);
}

/// A miss that completes at or after the replay end contributes only its `Get` sample. The cutoff applies to `end_us` even when `intended_us` and `start_us` precede the cutoff.
#[test]
fn a_miss_in_flight_at_the_end_writes_no_fill_row() {
    let rows = [row(Some(0), Op::Get, 1), row(Some(250), Op::Get, 9)];
    let open = Mode::Open {
        begin_us: 2_000,
        until_us: Some(2_400),
    };
    let (ended, samples, _) = stepped(&rows, open, bounds(2), &[1], 2_000);
    assert_eq!(ended, Ok(()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.intended_us, sample.op, sample.key, sample.outcome))
        .collect();
    assert_eq!(
        read,
        [
            (2_000, Op::Get, 1, Outcome::Hit),
            (2_250, Op::Get, 9, Outcome::Miss),
        ]
    );
    assert_eq!((samples[1].start_us, samples[1].end_us), (2_300, 2_600));
}

struct Inline<'c> {
    now: &'c Cell<u64>,
    pending: Vec<u64>,
    log: Vec<&'static str>,
}

impl Ops for Inline<'_> {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.log.push("start");
        if request.key == 0 {
            self.pending.push(id);
            self.now.set(self.now.get() + 1_000);
            return None;
        }
        Some(Outcome::Refused)
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.log.push("settle");
        ended.extend(self.pending.drain(..).map(|id| (id, Outcome::Acked)));
    }
}

fn inline(keys: &[u64]) -> (Vec<Sample>, Vec<&'static str>) {
    inline_in(keys, Mode::Closed)
}

fn inline_in(keys: &[u64], mode: Mode) -> (Vec<Sample>, Vec<&'static str>) {
    let (ended, samples, log) = inline_ended(keys, mode, bounds(2));
    assert!(ended.is_ok());
    (samples, log)
}

fn inline_ended(
    keys: &[u64],
    mode: Mode,
    bounds: Bounds,
) -> (Result<u64, String>, Vec<Sample>, Vec<&'static str>) {
    let now = Cell::new(1_000);
    let mut ops = Inline {
        now: &now,
        pending: Vec::new(),
        log: Vec::new(),
    };
    let rows: Vec<Row> = keys.iter().map(|&key| row(None, Op::Fill, key)).collect();
    let mut samples = Vec::new();
    let mut clock = || {
        now.set(now.get() + 10);
        Some(now.get())
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        mode,
        bounds,
        &mut kept(&mut samples),
    );
    (ended.map_err(|cut| cut.what), samples, ops.log)
}

#[test]
fn a_cycle_whose_starts_all_end_at_once_refused_is_cut_after_a_bounded_streak() {
    let cycle = Mode::Cycle {
        until_us: 5_000_000,
    };
    let long = Bounds {
        cut_us: 10_000_000,
        ..bounds(2)
    };
    let (ended, samples, _) = inline_ended(&[7, 7], cycle, long);
    assert_eq!(ended, Err("starts-refused".to_owned()));
    let (first, last) = (samples[0], samples[samples.len() - 1]);
    assert!(last.end_us - first.start_us >= 999_000 && last.end_us < 1_100_000);
    assert!(
        samples
            .iter()
            .all(|sample| sample.outcome == Outcome::Refused)
    );

    let (ended, samples, _) = inline_ended(&[0, 7], cycle, long);
    assert!(
        matches!(ended, Ok(end_us) if end_us >= 4_990_000),
        "{ended:?}"
    );
    assert!(
        samples
            .iter()
            .any(|sample| sample.outcome == Outcome::Acked)
    );
}

struct Replying<'c, F> {
    now: &'c Cell<u64>,
    reply: F,
    pending: Vec<(u64, Op)>,
    polls: u32,
}

impl<F: FnMut(u64, Request) -> Option<Outcome>> Ops for Replying<'_, F> {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        let outcome = (self.reply)(self.now.get(), request);
        if outcome.is_none() {
            self.pending.push((id, request.op));
        }
        outcome
    }

    fn poll(&mut self) {
        self.polls += 1;
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        ended.extend(self.pending.drain(..).map(|(id, op)| match op {
            Op::Get => (id, Outcome::Hit),
            Op::Fill | Op::Invalidate => (id, Outcome::Acked),
        }));
    }
}

fn replied(
    slots: usize,
    until_us: u64,
    reply: impl FnMut(u64, Request) -> Option<Outcome>,
) -> (Result<u64, String>, Vec<Sample>) {
    let long = Bounds {
        cut_us: 10_000_000,
        ..bounds(slots)
    };
    replied_under(long, until_us, None, reply)
}

fn replied_under(
    bounds: Bounds,
    until_us: u64,
    jump: Option<(u32, u64)>,
    reply: impl FnMut(u64, Request) -> Option<Outcome>,
) -> (Result<u64, String>, Vec<Sample>) {
    let (ended, samples, _) = replied_polling(bounds, until_us, jump, reply);
    (ended, samples)
}

fn replied_polling(
    bounds: Bounds,
    until_us: u64,
    jump: Option<(u32, u64)>,
    reply: impl FnMut(u64, Request) -> Option<Outcome>,
) -> (Result<u64, String>, Vec<Sample>, u32) {
    let now = Cell::new(0);
    let mut ops = Replying {
        now: &now,
        reply,
        pending: Vec::new(),
        polls: 0,
    };
    let (mut samples, mut readings) = (Vec::new(), 0);
    let mut clock = || {
        readings += 1;
        now.set(match jump {
            Some((reading, to_us)) if reading == readings => to_us,
            _ => now.get() + 10,
        });
        Some(now.get())
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (&[row(None, Op::Get, 7)], &CLASSES),
        Mode::Cycle { until_us },
        bounds,
        &mut kept(&mut samples),
    );
    (ended.map_err(|cut| cut.what), samples, ops.polls)
}

#[test]
fn a_barren_streak_ends_at_an_operation_in_flight_or_at_a_hit_at_once() {
    let until_us = 1_400_000;
    let refused_in = |samples: &[Sample], from_us: u64, to_us: u64| {
        (samples.iter())
            .filter(|sample| sample.outcome == Outcome::Refused)
            .filter(|sample| (from_us..to_us).contains(&sample.start_us))
            .count()
    };

    let (ended, samples) = replied(1, until_us, |at, _| {
        (!(700_000..710_000).contains(&at)).then_some(Outcome::Refused)
    });
    assert!(ended.is_ok(), "{ended:?}");
    assert!(refused_in(&samples, 0, 700_000) > 0);
    assert!(refused_in(&samples, until_us - 1_000, until_us) > 0);
    assert!(samples.iter().any(|sample| sample.outcome == Outcome::Hit));

    let mut hits = 0;
    let (ended, samples) = replied(1, until_us, |at, _| {
        if at < 700_000 || hits == 1 {
            return Some(Outcome::Refused);
        }
        hits += 1;
        Some(Outcome::Hit)
    });
    assert!(ended.is_ok(), "{ended:?}");
    assert!(refused_in(&samples, 0, 700_000) > 0);
    assert!(refused_in(&samples, until_us - 1_000, until_us) > 0);
    let served = (samples.iter()).filter(|sample| sample.outcome == Outcome::Hit);
    assert_eq!(served.count(), 1);
}

#[test]
fn a_cycle_whose_gets_miss_at_once_and_whose_fills_are_refused_at_once_is_cut() {
    for slots in [1, 2] {
        let (ended, samples) = replied(slots, 5_000_000, |_, request| match request.op {
            Op::Get => Some(Outcome::Miss),
            Op::Fill | Op::Invalidate => Some(Outcome::Refused),
        });
        assert_eq!(ended, Err("starts-refused".to_owned()), "{slots} slots");
        let last = samples.last().unwrap();
        assert!((1_000_000..1_100_000).contains(&last.end_us));
        let fills = (samples.iter()).filter(|sample| sample.op == Op::Fill);
        assert!(fills.clone().count() > 0);
        assert!(fills.clone().all(|fill| fill.outcome == Outcome::Refused));

        let (ended, samples) = replied(slots, 5_000_000, |_, request| match request.op {
            Op::Get => Some(Outcome::Miss),
            Op::Fill | Op::Invalidate => None,
        });
        assert!(ended.is_ok(), "{slots} slots: {ended:?}");
        let last = samples.last().unwrap();
        assert!(last.start_us >= 4_999_000, "{slots} slots: {last:?}");
        let acked = |sample: &Sample| sample.outcome == Outcome::Acked;
        assert!(samples.iter().any(acked));
    }
}

#[test]
fn a_fill_queued_behind_a_miss_starts_ahead_of_a_row_with_no_usable_offset() {
    let rows = [row(Some(0), Op::Get, 5), row(None, Op::Get, 6)];
    let open = Mode::Open {
        begin_us: 0,
        until_us: None,
    };
    let (ended, samples, _) = ran(&rows, open, bounds(1), &[]);
    assert_eq!(ended, Err("a row past the clock".to_owned()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.op, sample.key, sample.outcome))
        .collect();
    assert_eq!(
        read,
        [(Op::Get, 5, Outcome::Miss), (Op::Fill, 5, Outcome::Acked)]
    );
}

#[test]
fn an_outcome_at_once_read_at_the_cut_is_recorded_and_names_the_deadline() {
    for filling in [false, true] {
        let cut = Bounds {
            cut_us: 1_040,
            filling,
            ..bounds(1)
        };
        let (ended, samples, log) = inline_ended(&[7], Mode::Closed, cut);
        assert_eq!(ended, Err("limit".to_owned()), "filling {filling:?}");
        let read: Vec<_> = (samples.iter())
            .map(|sample| (sample.outcome, sample.end_us))
            .collect();
        assert_eq!(read, [(Outcome::Refused, 1_040)]);
        assert_eq!(log, ["start"]);
    }
}

#[test]
fn a_fill_queued_behind_a_miss_is_not_prepared_at_or_past_the_cut() {
    let mut ops = Scripted::new(1, &[]);
    ops.prepare_us = 1_000;
    ops.now.set(90);
    let now = Rc::clone(&ops.now);
    let mut clock = || {
        now.set(now.get() + 10);
        Some(now.get())
    };
    let cut = Bounds {
        cut_us: 150,
        ..bounds(1)
    };
    let mut samples = Vec::new();
    let ended = run(
        &mut ops,
        &mut clock,
        (&[row(None, Op::Get, 5)], &CLASSES),
        Mode::Closed,
        cut,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("limit".to_owned()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.op, sample.outcome, sample.end_us))
        .collect();
    assert_eq!(read, [(Op::Get, Outcome::Miss, 140)]);
    assert_eq!((ops.most, ops.now.get()), (1, 150));
}

#[test]
fn a_start_that_carries_the_clock_past_the_cut_is_followed_by_no_step() {
    let cut = Bounds {
        cut_us: 1_500,
        ..bounds(1)
    };
    let (ended, samples, log) = inline_ended(&[0], Mode::Closed, cut);
    assert_eq!(ended, Err("limit".to_owned()));
    assert_eq!(log, ["start"]);
    assert!(samples.is_empty());
}

#[test]
fn a_filling_loop_is_cut_at_the_first_fill_that_is_not_acked() {
    let filling = Bounds {
        filling: true,
        ..bounds(2)
    };
    let closed = Mode::Closed;
    let (ended, samples, log) = inline_ended(&[0, 7, 0, 0], closed, filling);
    assert_eq!(ended, Err("load: fill of key 7 refused".to_owned()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.key, sample.outcome))
        .collect();
    assert_eq!(read, [(7, Outcome::Refused)]);
    assert_eq!(log, ["start", "start"]);

    let (ended, samples, _) = inline_ended(&[0, 7, 0, 0], closed, bounds(2));
    assert!(ended.is_ok());
    assert_eq!(samples.len(), 4);
}

#[test]
fn a_sink_that_refuses_a_sample_ends_the_loop_with_its_cut() {
    let rows: Vec<Row> = (0..7).map(|key| row(None, Op::Fill, key)).collect();
    let mut ops = Scripted::new(1, &[]);
    let (mut now, mut taken) = (0, Vec::new());
    let mut clock = || {
        now += 10;
        Some(now)
    };
    let mut sink = |sample: Sample| {
        if taken.len() == 3 {
            return Err(Cut::new("full"));
        }
        taken.push(sample);
        Ok(())
    };
    let closed = Mode::Closed;
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        closed,
        bounds(1),
        &mut sink,
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("full".to_owned()));
    assert_eq!((taken.len(), ops.filled.len()), (3, 4));
}

struct Failing {
    inner: Scripted,
    polls: u32,
    at: u32,
    failure: &'static str,
}

impl Ops for Failing {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.inner.start(id, request)
    }

    fn poll(&mut self) {
        self.polls += 1;
        self.inner.poll();
    }

    fn failed(&self) -> Option<String> {
        (self.polls >= self.at).then(|| self.failure.to_owned())
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.inner.settle(ended);
    }
}

#[test]
fn a_failed_read_step_ends_the_loop_at_that_poll_with_its_cut() {
    let rows: Vec<Row> = (0..7).map(|key| row(None, Op::Fill, key)).collect();
    let mut ops = Failing {
        inner: Scripted::new(1, &[]),
        polls: 0,
        at: 3,
        failure: "Withdrawn { cause: Flipped }",
    };
    let (mut now, mut taken) = (0, Vec::new());
    let mut clock = || {
        now += 10;
        Some(now)
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        bounds(1),
        &mut kept(&mut taken),
    );
    assert_eq!(
        ended.map_err(|cut| cut.what),
        Err("read-step Withdrawn { cause: Flipped }".to_owned())
    );
    assert_eq!(ops.polls, 3, "the loop ends at the poll that failed");
    assert_eq!(
        (taken.len(), ops.inner.filled.len()),
        (2, 2),
        "the failed poll's operation settles no sample"
    );
}

#[test]
fn an_outcome_at_start_ends_ahead_of_the_next_start_and_a_step_follows_each_pass() {
    let (samples, _) = inline(&[7, 0]);
    assert_eq!(samples[0].outcome, Outcome::Refused);
    assert_eq!(samples[0].end_us, samples[0].start_us + 10);
    assert!(samples[0].end_us < samples[1].start_us);
    assert!(samples[1].end_us >= samples[1].start_us + 1_000);

    let (samples, log) = inline(&[0, 7, 7, 7, 7, 7, 7]);
    assert_eq!(samples.len(), 7);
    assert_eq!(log[..4], ["start", "start", "settle", "start"]);
    assert_eq!((samples[1].key, samples[1].outcome), (0, Outcome::Acked));

    let (samples, log) = inline_in(&[0, 7], Mode::Cycle { until_us: 9_000 });
    assert!(samples.len() > 4);
    for (at, word) in log[..9].iter().enumerate() {
        assert_eq!(
            *word == "settle",
            at % 3 == 2,
            "a settling behind each two starts: {log:?}"
        );
    }
    let acked = samples.iter().position(|sample| sample.key == 0);
    assert_eq!(acked, Some(1), "the pending fill ends at the first step");
}

#[test]
fn a_closed_miss_is_answered_by_a_fill_under_the_missed_request_s_intended_time() {
    let rows = [row(None, Op::Get, 9), row(None, Op::Get, 9)];
    let (ended, samples, _) = ran(&rows, Mode::Closed, bounds(1), &[]);
    assert_eq!(ended, Ok(()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.op, sample.outcome))
        .collect();
    assert_eq!(
        read,
        [
            (Op::Get, Outcome::Miss),
            (Op::Fill, Outcome::Acked),
            (Op::Get, Outcome::Hit),
        ]
    );
    let answered = |samples: &[Sample]| {
        let (miss, fill) = (samples[0], samples[1]);
        assert_eq!(miss.intended_us, miss.start_us);
        assert_eq!(fill.intended_us, miss.intended_us);
        assert!(fill.start_us >= miss.end_us && miss.end_us > miss.intended_us);
        let gets = samples.iter().filter(|sample| sample.op == Op::Get);
        assert!(gets.clone().all(|get| get.intended_us == get.start_us));
    };
    answered(&samples);

    let cycle = Mode::Cycle { until_us: 1_500 };
    let (ended, samples, _) = ran(&rows[..1], cycle, bounds(1), &[]);
    assert_eq!(ended, Ok(()));
    assert_eq!(
        (
            samples[0].op,
            samples[0].outcome,
            samples[1].op,
            samples[1].outcome
        ),
        (Op::Get, Outcome::Miss, Op::Fill, Outcome::Acked)
    );
    assert!(
        samples.len() > 3
            && samples[2..]
                .iter()
                .all(|sample| sample.outcome == Outcome::Hit)
    );
    answered(&samples);
    assert!(samples.iter().all(|sample| sample.start_us < 1_500));

    let far = [row(Some(u64::MAX), Op::Get, 0)];
    let (ended, samples, _) = ran(
        &far,
        Mode::Open {
            begin_us: 2_000,
            until_us: None,
        },
        bounds(1),
        &[],
    );
    assert_eq!(ended, Err("a row past the clock".to_owned()));
    assert!(samples.is_empty());
}

#[test]
fn a_clock_that_reaches_the_cut_at_the_issue_reading_starts_no_row() {
    for (rows, mode) in [
        ([row(None, Op::Fill, 0)], Mode::Closed),
        (
            [row(Some(0), Op::Get, 0)],
            Mode::Open {
                begin_us: 0,
                until_us: None,
            },
        ),
    ] {
        let mut ops = Scripted::new(1, &[]);
        let mut readings = [499, 500].into_iter();
        let mut clock = || readings.next();
        let cut = Bounds {
            cut_us: 500,
            ..bounds(1)
        };
        let mut samples = Vec::new();
        let ended = run(
            &mut ops,
            &mut clock,
            (&rows, &CLASSES),
            mode,
            cut,
            &mut kept(&mut samples),
        );
        assert_eq!(ended.map_err(|cut| cut.what), Err("limit".to_owned()));
        assert!(ops.most == 0 && samples.is_empty());
    }
}

struct Paired(Vec<(u64, u64)>);

impl Ops for Paired {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.0.push((id, request.key));
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let outcome = |key| match key {
            7 => Outcome::Refused,
            8 => Outcome::Error,
            _ => Outcome::Acked,
        };
        ended.extend(self.0.drain(..).map(|(id, key)| (id, outcome(key))));
    }
}

#[test]
fn a_step_that_ends_a_refused_fill_records_its_other_outcomes_and_names_the_deadline_first() {
    let rows = [row(None, Op::Fill, 7), row(None, Op::Fill, 1)];
    for (cut_us, named) in [(1_000_000, "load: fill of key 7 refused"), (1_080, "limit")] {
        let filling = Bounds {
            filling: true,
            cut_us,
            ..bounds(2)
        };
        let (mut now, mut samples) = (1_000, Vec::new());
        let mut clock = || {
            now += 10;
            Some(now)
        };
        let ended = run(
            &mut Paired(Vec::new()),
            &mut clock,
            (&rows, &CLASSES),
            Mode::Closed,
            filling,
            &mut kept(&mut samples),
        );
        assert_eq!(ended.map_err(|cut| cut.what), Err(named.to_owned()));
        let read: Vec<_> = (samples.iter())
            .map(|sample| (sample.key, sample.outcome))
            .collect();
        assert_eq!(read, [(7, Outcome::Refused), (1, Outcome::Acked)]);
    }
}

#[test]
fn a_loop_that_is_not_filling_writes_each_refused_and_failed_fill_and_starts_the_rows_behind() {
    let keys = [7, 8, 1, 7, 2];
    let rows = keys.map(|key| row(None, Op::Fill, key));
    let ended_as = |key| match key {
        7 => Outcome::Refused,
        8 => Outcome::Error,
        _ => Outcome::Acked,
    };
    let (mut now, mut samples) = (1_000, Vec::new());
    let mut clock = || {
        now += 10;
        Some(now)
    };
    let ended = run(
        &mut Paired(Vec::new()),
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        bounds(2),
        &mut kept(&mut samples),
    );
    let last = samples.iter().map(|sample| sample.end_us).max();
    assert_eq!(ended.map_err(|cut| cut.what).ok(), last);
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.key, sample.outcome))
        .collect();
    assert_eq!(read, keys.map(|key| (key, ended_as(key))));

    let (ended, samples, log) = inline_ended(&[7, 0, 7, 0], Mode::Closed, bounds(2));
    assert!(ended.is_ok(), "{ended:?}");
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.key, sample.outcome))
        .collect();
    let (refused, acked) = ((7, Outcome::Refused), (0, Outcome::Acked));
    assert_eq!(read, [refused, acked, refused, acked]);
    assert_eq!(log.iter().filter(|&&word| word == "start").count(), 4);
}

#[test]
fn a_span_leaves_out_the_preparation_ahead_of_its_start_and_the_settling_behind_its_poll() {
    let rows = [
        row(None, Op::Fill, 1),
        row(None, Op::Get, 1),
        row(None, Op::Get, 9),
    ];
    let mut ops = Scripted::new(3, &[]);
    (ops.step_us, ops.prepare_us, ops.settle_us) = (100, 500, 300);
    ops.now.set(1_000);
    let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
    let mut clock = || Some(now.get());
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        bounds(1),
        &mut kept(&mut samples),
    );
    assert!(ended.is_ok());
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.op, sample.outcome, sample.start_us, sample.end_us))
        .collect();
    assert_eq!(
        read,
        [
            (Op::Fill, Outcome::Acked, 1_500, 2_100),
            (Op::Get, Outcome::Hit, 2_100, 2_400),
            (Op::Get, Outcome::Miss, 2_700, 3_000),
            (Op::Fill, Outcome::Acked, 3_800, 4_400),
        ]
    );
    let tied = samples[..3].iter();
    assert!(
        tied.clone()
            .all(|sample| sample.intended_us == sample.start_us)
    );
    assert_eq!(samples[3].intended_us, samples[2].intended_us);
}

#[test]
fn a_cycle_of_one_second_whose_starts_all_end_at_once_refused_or_failed_is_cut_with_its_rows() {
    let until_us = 1_000_010;
    for slots in [1, 2] {
        let mut turn = 0;
        let (ended, samples) = replied(slots, until_us, |_, _| {
            turn += 1;
            Some([Outcome::Refused, Outcome::Error][turn % 2])
        });
        assert_eq!(ended, Err("starts-refused".to_owned()), "{slots} slots");
        let count = |outcome| {
            let ended = (samples.iter()).filter(|sample| sample.outcome == outcome);
            ended.count()
        };
        let (refused, failed) = (count(Outcome::Refused), count(Outcome::Error));
        assert!(refused > 0 && failed > 0, "{slots} slots");
        assert_eq!(refused + failed, samples.len(), "{slots} slots");
        let last = samples.last().unwrap();
        assert!(samples[0].start_us < 100 && last.start_us >= until_us - 100);
        assert!(samples.iter().all(|sample| sample.start_us < until_us));
    }
}

#[test]
fn a_cycle_of_one_second_with_one_start_in_flight_or_served_closes_with_its_refused_rows() {
    let until_us = 1_000_010;
    for accepted in [None, Some(Outcome::Hit)] {
        let mut taken = false;
        let (ended, samples) = replied(1, until_us, |at, _| {
            if at < 500_000 || taken {
                return Some(Outcome::Refused);
            }
            taken = true;
            accepted
        });
        assert!(
            matches!(ended, Ok(end_us) if end_us >= until_us - 100),
            "{accepted:?}: {ended:?}"
        );
        let hits = (samples.iter()).filter(|sample| sample.outcome == Outcome::Hit);
        assert_eq!(hits.count(), 1, "{accepted:?}");
        let refused = (samples.iter()).filter(|sample| sample.outcome == Outcome::Refused);
        assert_eq!(refused.count(), samples.len() - 1, "{accepted:?}");
        assert!(samples[0].start_us < 100, "{accepted:?}");
        assert!(samples.last().unwrap().start_us >= until_us - 100);
    }
}

#[test]
fn a_cycle_that_starts_no_row_closes() {
    let (ended, samples) = replied(2, 10, |_, _| Some(Outcome::Refused));
    assert_eq!((ended, samples.len()), (Ok(10), 0));
}

#[test]
fn an_empty_step_that_reaches_the_barren_second_at_the_cycle_s_end_is_cut() {
    let until_us = 600_000;
    let since_us = 90;
    let polled = 6 + 5 * 3;
    let hit_then_refused = |at: u64, _: Request| match at {
        30 => Some(Outcome::Hit),
        _ => Some(Outcome::Refused),
    };
    let long = Bounds {
        cut_us: 10_000_000,
        ..bounds(1)
    };
    let short = Some((polled, since_us + 999_990));
    let (ended, samples) = replied_under(long, until_us, short, hit_then_refused);
    assert_eq!(ended, Ok(until_us), "a streak short of its second closes");
    assert_eq!(samples.len(), 4);

    let issue = Some((polled + 1, since_us + 999_990));
    let (ended, samples) = replied_under(long, until_us, issue, hit_then_refused);
    assert_eq!(
        ended,
        Ok(until_us),
        "a streak short of its second at the issue reading"
    );
    assert_eq!(samples.len(), 4);
    let issue = Some((polled + 1, since_us + 1_000_000));
    let (ended, samples) = replied_under(long, until_us, issue, hit_then_refused);
    assert_eq!(ended, Err("starts-refused".to_owned()));
    assert_eq!(samples.len(), 4);

    let whole = Some((polled, since_us + 1_000_000));
    let (ended, samples) = replied_under(long, until_us, whole, hit_then_refused);
    assert_eq!(ended, Err("starts-refused".to_owned()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.outcome, sample.end_us))
        .collect();
    let refused = |end_us| (Outcome::Refused, end_us);
    assert_eq!(
        read,
        [(Outcome::Hit, 40), refused(90), refused(140), refused(190)]
    );
}

#[test]
fn a_get_and_a_fill_that_end_at_one_poll_carry_the_poll_s_and_the_settling_s_readings() {
    let rows = [row(None, Op::Fill, 1), row(None, Op::Get, 2)];
    let mut ops = Scripted::new(3, &[2]);
    (ops.step_us, ops.prepare_us, ops.settle_us) = (100, 500, 300);
    ops.now.set(1_000);
    let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
    let mut clock = || Some(now.get());
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        bounds(2),
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Ok(2_400));
    let mut read: Vec<_> = (samples.iter())
        .map(|sample| (sample.op, sample.outcome, sample.start_us, sample.end_us))
        .collect();
    read.sort_by_key(|&(_, _, _, end_us)| end_us);
    assert_eq!(
        read,
        [
            (Op::Get, Outcome::Hit, 1_500, 1_800),
            (Op::Fill, Outcome::Acked, 1_500, 2_400),
        ]
    );
}

#[test]
fn a_pass_ends_at_its_last_operation_s_end_and_reads_no_clock_behind_it() {
    let closed = Mode::Closed;
    let (ended, samples, _) = inline_ended(&[7], closed, bounds(2));
    assert_eq!(ended, Ok(samples[0].end_us));

    let tight = Bounds {
        cut_us: samples[0].end_us + 5,
        ..bounds(2)
    };
    let (ended, again, _) = inline_ended(&[7], closed, tight);
    assert_eq!(ended, Ok(samples[0].end_us));
    assert_eq!(again, samples);

    let (ended, samples, _) = inline_ended(&[], closed, bounds(2));
    assert_eq!((ended, samples.len()), (Ok(1_010), 0));
}

#[test]
fn a_replay_whose_rows_left_are_due_at_or_past_its_end_ends_at_its_last_operation() {
    let rows = [
        row(Some(0), Op::Get, 0),
        row(Some(100), Op::Get, 0),
        row(Some(400), Op::Get, 0),
        row(Some(5_000), Op::Get, 0),
    ];
    let replay = Mode::Open {
        begin_us: 2_000,
        until_us: Some(2_400),
    };
    let (ended, samples, _) = ran(&rows, replay, bounds(2), &[0]);
    assert_eq!(ended, Ok(()));
    let intended: Vec<u64> = samples.iter().map(|sample| sample.intended_us).collect();
    assert_eq!(intended, [2_000, 2_100]);
    let last = samples[1].end_us;
    assert!(last < 2_400);

    let tight = Bounds {
        cut_us: last + 5,
        ..bounds(2)
    };
    let (ended, again, _) = ran(&rows, replay, tight, &[0]);
    assert_eq!((ended, again), (Ok(()), samples));
}

#[test]
fn a_cycle_whose_last_outcome_reaches_its_end_takes_no_reading_behind_it() {
    let tight = Bounds {
        cut_us: 45,
        ..bounds(2)
    };
    let (ended, samples) = replied_under(tight, 35, None, |_, _| Some(Outcome::Hit));
    assert_eq!(ended, Ok(40));
    assert_eq!(samples.len(), 1);
    assert_eq!((samples[0].start_us, samples[0].end_us), (30, 40));
}

#[test]
fn a_cycle_drained_at_the_reading_ahead_of_its_poll_closes_at_its_cutoff_with_no_poll() {
    let hit = |_, _| Some(Outcome::Hit);
    let under = |cut_us| Bounds {
        cut_us,
        ..bounds(1)
    };
    let (ended, samples, polls) = replied_polling(under(55), 45, None, hit);
    assert_eq!((ended, polls), (Ok(45), 0), "the cycle ends at its cutoff");
    assert_eq!(samples.len(), 1);
    assert_eq!((samples[0].start_us, samples[0].end_us), (30, 40));

    let (ended, samples, polls) = replied_polling(under(50), 45, None, hit);
    assert_eq!((ended, polls), (Err("limit".to_owned()), 0));
    assert_eq!(samples.len(), 1);
}

#[test]
fn a_streak_that_reaches_its_second_at_a_reading_behind_a_poll_or_at_a_start_is_cut() {
    let long = Bounds {
        cut_us: 10_000_000,
        ..bounds(1)
    };
    let late_hit = |at: u64, _: Request| match at < 1_000_000 {
        true => Some(Outcome::Refused),
        false => Some(Outcome::Hit),
    };
    for (reading, named) in [
        (5, "ahead of the poll"),
        (6, "behind the poll"),
        (7, "at the issue"),
        (8, "at the start"),
    ] {
        let jump = Some((reading, 1_000_050));
        let (ended, samples, polls) = replied_polling(long, 1_000_200, jump, late_hit);
        assert_eq!(ended, Err("starts-refused".to_owned()), "{named}");
        assert_eq!(polls, u32::from(reading > 5), "{named}");
        let read: Vec<_> = (samples.iter())
            .map(|sample| (sample.outcome, sample.start_us, sample.end_us))
            .collect();
        assert_eq!(read, [(Outcome::Refused, 30, 40)], "{named}");
    }

    let short = Some((6, 1_000_010));
    let (ended, samples) = replied_under(long, 1_000_200, short, late_hit);
    assert!(ended.is_ok(), "{ended:?}");
    let hits = (samples.iter()).filter(|sample| sample.outcome == Outcome::Hit);
    assert!(hits.count() > 0);
}

#[test]
fn a_refusal_whose_end_reaches_the_streak_s_second_is_cut_ahead_of_a_hit_in_the_same_pass() {
    let long = Bounds {
        cut_us: 10_000_000,
        ..bounds(2)
    };
    let jump = Some((12, 1_000_075));
    let (ended, samples) = replied_under(long, 1_000_200, jump, |at, _| match at {
        ..1_000_000 => Some(Outcome::Refused),
        _ => Some(Outcome::Hit),
    });
    assert_eq!(ended, Err("starts-refused".to_owned()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.outcome, sample.end_us))
        .collect();
    let refused = |end_us| (Outcome::Refused, end_us);
    assert_eq!(read, [refused(40), refused(70), refused(1_000_075)]);
}

#[test]
fn a_reading_under_the_one_before_it_is_the_clock_cut() {
    let long = Bounds {
        cut_us: 10_000_000,
        ..bounds(1)
    };
    let back = Some((6, 5));
    let refused = |_, _| Some(Outcome::Refused);
    let (ended, samples) = replied_under(long, 5_000_000, back, refused);
    assert_eq!(ended, Err("clock".to_owned()));
    assert_eq!(samples.len(), 1);
    assert_eq!((samples[0].start_us, samples[0].end_us), (30, 40));

    let now = Cell::new(0);
    let mut ops = Replying {
        now: &now,
        reply: |_, _| Some(Outcome::Hit),
        pending: Vec::new(),
        polls: 0,
    };
    let mut readings = [90, 100, 99, 110].into_iter();
    let mut clock = || readings.next();
    let mut samples = Vec::new();
    let open = Mode::Open {
        begin_us: 0,
        until_us: None,
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (&[row(Some(100), Op::Get, 7)], &CLASSES),
        open,
        long,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("clock".to_owned()));
    assert!(samples.is_empty());

    let mut equal = [90, 100, 100, 100].into_iter();
    let mut clock = || equal.next();
    let ended = run(
        &mut ops,
        &mut clock,
        (&[row(Some(100), Op::Get, 7)], &CLASSES),
        open,
        long,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Ok(100));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.intended_us, sample.start_us, sample.end_us))
        .collect();
    assert_eq!(read, [(100, 100, 100)]);
}

#[test]
fn a_poll_whose_reading_reaches_the_cut_is_followed_by_no_settling() {
    let mut ops = Scripted::new(1, &[5]);
    ops.step_us = 100;
    ops.now.set(50);
    let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
    let mut clock = || Some(now.get());
    let cut = Bounds {
        cut_us: 100,
        ..bounds(1)
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (&[row(None, Op::Get, 5)], &CLASSES),
        Mode::Closed,
        cut,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("limit".to_owned()));
    assert!(samples.is_empty());
    assert_eq!((ops.now.get(), ops.flights.len()), (150, 1));
    let polled: Vec<u32> = ops.flights.iter().map(|flight| flight.2).collect();
    assert_eq!(polled, [0], "the poll ran and no settling took the get");

    let (ended, samples, log) = inline_ended(
        &[0],
        Mode::Closed,
        Bounds {
            cut_us: 2_050,
            ..bounds(1)
        },
    );
    assert_eq!(ended, Err("limit".to_owned()));
    assert_eq!(log, ["start"]);
    assert!(samples.is_empty());
    let (ended, samples, log) = inline_ended(
        &[0],
        Mode::Closed,
        Bounds {
            cut_us: 2_051,
            ..bounds(1)
        },
    );
    assert_eq!((ended, samples.len()), (Err("limit".to_owned()), 1));
    assert_eq!(log, ["start", "settle"]);

    let mut ops = Scripted::new(1, &[]);
    ops.step_us = 100;
    assert_eq!(ops.start(0, row(None, Op::Get, 5).request), None);
    let mut ended = Vec::new();
    ops.step(&mut ended);
    assert_eq!((ended, ops.now.get()), (vec![(0, Outcome::Miss)], 100));
}

#[test]
fn a_fill_of_a_filling_loop_that_ends_in_error_names_itself_at_a_settling_and_at_a_start() {
    let rows = [row(None, Op::Fill, 8), row(None, Op::Fill, 1)];
    let filling = Bounds {
        filling: true,
        ..bounds(2)
    };
    let (mut now, mut samples) = (1_000, Vec::new());
    let mut clock = || {
        now += 10;
        Some(now)
    };
    let ended = run(
        &mut Paired(Vec::new()),
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        filling,
        &mut kept(&mut samples),
    );
    let named = Err("load: fill of key 8 error".to_owned());
    assert_eq!(ended.map_err(|cut| cut.what), named);
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.key, sample.outcome))
        .collect();
    assert_eq!(read, [(8, Outcome::Error), (1, Outcome::Acked)]);

    let at = Cell::new(0);
    let mut ops = Replying {
        now: &at,
        reply: |_, request: Request| (request.key == 8).then_some(Outcome::Error),
        pending: Vec::new(),
        polls: 0,
    };
    let mut clock = || {
        at.set(at.get() + 10);
        Some(at.get())
    };
    let mut samples = Vec::new();
    let rows = [row(None, Op::Fill, 1), row(None, Op::Fill, 8)];
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        filling,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), named);
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.key, sample.outcome))
        .collect();
    assert_eq!(read, [(8, Outcome::Error)]);
    assert_eq!(ops.polls, 0);
}

#[test]
fn a_start_reading_behind_a_preparation_that_reaches_the_cut_or_the_mode_s_end_starts_no_row() {
    let ran = |mode: Mode, cut_us: u64| {
        let mut ops = Scripted::new(1, &[]);
        ops.prepare_us = 100;
        ops.now.set(260);
        let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
        let mut clock = || Some(now.get());
        let cut = Bounds {
            cut_us,
            ..bounds(1)
        };
        let ended = run(
            &mut ops,
            &mut clock,
            (&[row(Some(260), Op::Fill, 1)], &CLASSES),
            mode,
            cut,
            &mut kept(&mut samples),
        );
        let prepared = ops.now.get();
        let ended = ended.map_err(|cut| cut.what);
        (ended, samples.len(), ops.most, prepared)
    };
    let replay = |until_us| Mode::Open {
        begin_us: 0,
        until_us,
    };
    let limit = Err("limit".to_owned());
    assert_eq!(ran(Mode::Closed, 360), (limit.clone(), 0, 0, 360));
    assert_eq!(ran(replay(None), 360), (limit, 0, 0, 360));
    let until = Mode::Cycle { until_us: 360 };
    assert_eq!(ran(until, 1_000), (Ok(360), 0, 0, 360));
    assert_eq!(ran(replay(Some(280)), 1_000), (Ok(360), 0, 0, 360));

    let (ended, rows, most, _) = ran(Mode::Closed, 361);
    assert_eq!((ended.is_ok(), rows, most), (true, 1, 1));
    let (ended, rows, most, _) = ran(replay(Some(361)), 1_000);
    assert_eq!((ended.is_ok(), rows, most), (true, 1, 1));
}

#[test]
fn a_scripted_invalidation_removes_its_key_so_the_next_get_misses() {
    let rows = [
        row(None, Op::Fill, 1),
        row(None, Op::Get, 1),
        row(None, Op::Invalidate, 1),
        row(None, Op::Get, 1),
    ];
    let (ended, samples, _) = ran(&rows, Mode::Closed, bounds(1), &[]);
    assert_eq!(ended, Ok(()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.op, sample.outcome))
        .collect();
    assert_eq!(
        read,
        [
            (Op::Fill, Outcome::Acked),
            (Op::Get, Outcome::Hit),
            (Op::Invalidate, Outcome::Acked),
            (Op::Get, Outcome::Miss),
            (Op::Fill, Outcome::Acked),
        ]
    );
}

#[test]
fn a_replay_that_reaches_its_cutoff_with_a_row_due_its_slack_before_it_unstarted_is_cut() {
    let ran = |until_us: u64, offsets: &[u64], first_us: u64| {
        let mut ops = Scripted::new(1, &[5]);
        ops.step_us = until_us + until_us / 5;
        ops.now.set(first_us);
        let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
        let mut clock = || Some(now.get());
        let rows: Vec<Row> = (offsets.iter())
            .map(|&offset| row(Some(offset), Op::Get, 5))
            .collect();
        let replay = Mode::Open {
            begin_us: 0,
            until_us: Some(until_us),
        };
        let long = Bounds {
            cut_us: 100_000_000,
            phase: "restart",
            ..bounds(1)
        };
        let ended = run(
            &mut ops,
            &mut clock,
            (&rows, &CLASSES),
            replay,
            long,
            &mut kept(&mut samples),
        );
        (ended.map_err(|cut| cut.what), samples.len())
    };
    let behind = |until_us: u64, slack_us: u64, rows: u32| {
        Err(format!(
            "replay-behind: restart reached its cutoff {until_us} with {rows} rows unstarted that were due {slack_us} us or more before it"
        ))
    };

    let ten = 10_000_000;
    let cut = |rows| behind(ten, 1_000_000, rows);
    assert_eq!(ran(ten, &[0, 8_000_000], 0), (cut(1), 1));
    assert_eq!(ran(ten, &[0, 9_000_000], 0), (cut(1), 1));
    let four = [0, 8_000_000, 9_000_000, 9_000_001];
    assert_eq!(ran(ten, &four, 0), (cut(2), 1));
    assert_eq!(ran(ten, &[0, 9_000_001], 0), (Ok(12_000_000), 1));
    assert_eq!(ran(ten, &[0, 9_500_000], 0), (Ok(12_000_000), 1));
    assert_eq!(ran(ten, &[0, ten], 0), (Ok(12_000_000), 1));
    assert_eq!(ran(ten, &[0, 500_000, 9_500_000], ten), (cut(2), 0));
    assert_eq!(ran(ten, &[9_500_000], ten), (Ok(ten), 0));

    assert_eq!(ran(ten, &[ten, 0], 100), (Ok(100), 0));
    assert_eq!(ran(ten, &[ten, 0], ten), (Ok(ten), 0));
    assert_eq!(ran(ten, &[0, ten, 1_000_000], 0), (Ok(12_000_000), 1));

    let one = 1_000_000;
    let cut = |rows| behind(one, 100_000, rows);
    assert_eq!(ran(one, &[0, 500_000], 0), (cut(1), 1));
    assert_eq!(ran(one, &[0, 900_000], 0), (cut(1), 1));
    assert_eq!(ran(one, &[0, 900_001], 0), (Ok(1_200_000), 1));
    let thirty = 30_000_000;
    let cut = |rows| behind(thirty, 1_000_000, rows);
    assert_eq!(ran(thirty, &[0, 29_000_000], 0), (cut(1), 1));
    assert_eq!(ran(thirty, &[0, 29_000_001], 0), (Ok(36_000_000), 1));
}

#[test]
fn a_replay_row_stopped_at_its_start_reading_by_the_cutoff_counts_as_unstarted() {
    let prepared = |prepare_us: u64| {
        let mut ops = Scripted::new(1, &[]);
        ops.prepare_us = prepare_us;
        let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
        let mut clock = || Some(now.get());
        let replay = Mode::Open {
            begin_us: 0,
            until_us: Some(3_000_000),
        };
        let long = Bounds {
            cut_us: 10_000_000,
            phase: "restart",
            ..bounds(1)
        };
        let ended = run(
            &mut ops,
            &mut clock,
            (&[row(Some(0), Op::Fill, 1)], &CLASSES),
            replay,
            long,
            &mut kept(&mut samples),
        );
        (ended.map_err(|cut| cut.what), samples.len(), ops.most)
    };
    let behind = "replay-behind: restart reached its cutoff 3000000 with 1 rows unstarted that were due 300000 us or more before it";
    assert_eq!(prepared(3_000_000), (Err(behind.to_owned()), 0, 0));
    let (ended, rows, most) = prepared(2_999_999);
    assert_eq!((ended.is_ok(), rows, most), (true, 1, 1));
}

struct Split(Vec<u64>);

impl Ops for Split {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        if request.op == Op::Get {
            self.0.push(id);
        }
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        ended.extend(self.0.drain(..).map(|id| (id, Outcome::Hit)));
    }
}

#[test]
fn a_get_that_ends_beside_a_fill_in_flight_is_recorded_ahead_of_a_failed_reading_behind_the_settling()
 {
    let rows = [row(None, Op::Fill, 1), row(None, Op::Get, 2)];
    for (behind, cut) in [(None, "clock"), (Some(60), "clock")] {
        let mut readings = [10, 20, 30, 40, 50, 60, 70].into_iter().chain(behind);
        let mut clock = || readings.next();
        let mut samples = Vec::new();
        let ended = run(
            &mut Split(Vec::new()),
            &mut clock,
            (&rows, &CLASSES),
            Mode::Closed,
            bounds(2),
            &mut kept(&mut samples),
        );
        assert_eq!(ended.map_err(|cut| cut.what), Err(cut.to_owned()));
        let read: Vec<_> = (samples.iter())
            .map(|sample| (sample.op, sample.outcome, sample.start_us, sample.end_us))
            .collect();
        assert_eq!(read, [(Op::Get, Outcome::Hit, 50, 70)], "{behind:?}");
    }
}

#[test]
fn a_last_fill_whose_reading_behind_the_settling_reaches_the_cap_is_recorded_and_cut() {
    let mut ops = Scripted::new(1, &[]);
    (ops.step_us, ops.settle_us) = (100, 300);
    ops.now.set(1_000);
    let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
    let mut clock = || Some(now.get());
    let capped = Bounds {
        cut_us: 1_200,
        cut: "refill-cap",
        ..bounds(1)
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (&[row(None, Op::Fill, 1)], &CLASSES),
        Mode::Closed,
        capped,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("refill-cap".to_owned()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.outcome, sample.start_us, sample.end_us))
        .collect();
    assert_eq!(read, [(Outcome::Acked, 1_000, 1_400)]);
}

#[test]
fn a_get_first_observed_inside_the_settling_is_stamped_and_cut_behind_it_under_that_choice() {
    let ran = |ends: Ends| {
        let mut ops = Scripted::new(1, &[5]);
        (ops.step_us, ops.settle_us) = (900_000, 200_000);
        let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
        let mut clock = || Some(now.get());
        let ended = run(
            &mut ops,
            &mut clock,
            (&[row(None, Op::Get, 5)], &CLASSES),
            Mode::Closed,
            Bounds { ends, ..bounds(1) },
            &mut kept(&mut samples),
        );
        let read: Vec<_> = (samples.iter())
            .map(|sample| (sample.outcome, sample.start_us, sample.end_us))
            .collect();
        (ended.map_err(|cut| cut.what), read)
    };
    let hit = |end_us| vec![(Outcome::Hit, 0, end_us)];
    assert_eq!(
        ran(Ends::BehindSettle),
        (Err("limit".to_owned()), hit(1_100_000))
    );
    assert_eq!(ran(Ends::AtPoll), (Ok(900_000), hit(900_000)));
}

#[test]
fn a_batch_that_ends_behind_the_settling_carries_one_reading_for_its_gets_and_its_fills() {
    let rows = [row(None, Op::Fill, 1), row(None, Op::Get, 2)];
    let mut ops = Scripted::new(3, &[2]);
    (ops.step_us, ops.prepare_us, ops.settle_us) = (100, 500, 300);
    ops.now.set(1_000);
    let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
    let mut clock = || Some(now.get());
    let behind = Bounds {
        ends: Ends::BehindSettle,
        ..bounds(2)
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        behind,
        &mut kept(&mut samples),
    );
    assert_eq!(ended.map_err(|cut| cut.what), Ok(2_400));
    let mut read: Vec<_> = (samples.iter())
        .map(|sample| (sample.op, sample.outcome, sample.start_us, sample.end_us))
        .collect();
    read.sort_by_key(|&(op, ..)| op == Op::Fill);
    assert_eq!(
        read,
        [
            (Op::Get, Outcome::Hit, 1_500, 2_400),
            (Op::Fill, Outcome::Acked, 1_500, 2_400),
        ]
    );
}

#[test]
fn an_outcome_at_once_whose_end_reading_reaches_the_cycle_s_end_is_held_to_the_streak() {
    let until_us = 600_000;
    let since_us = 90;
    let hit_then_refused = |at: u64, _: Request| match at {
        30 => Some(Outcome::Hit),
        _ => Some(Outcome::Refused),
    };
    let long = Bounds {
        cut_us: 10_000_000,
        ..bounds(1)
    };
    let short = Some((14, since_us + 999_990));
    let (ended, samples) = replied_under(long, until_us, short, hit_then_refused);
    assert_eq!(ended, Ok(since_us + 999_990));
    assert_eq!(samples.len(), 3);

    let whole = Some((14, since_us + 1_000_000));
    let (ended, samples) = replied_under(long, until_us, whole, hit_then_refused);
    assert_eq!(ended, Err("starts-refused".to_owned()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.outcome, sample.end_us))
        .collect();
    let refused = |end_us| (Outcome::Refused, end_us);
    assert_eq!(read, [(Outcome::Hit, 40), refused(90), refused(1_000_090)]);
}

struct Held<'c> {
    now: &'c Cell<u64>,
    held: Option<u64>,
    release_us: Option<u64>,
}

impl Ops for Held<'_> {
    fn start(&mut self, id: u64, _: Request) -> Option<Outcome> {
        if self.held.is_none() && self.release_us.is_some() {
            self.held = Some(id);
            return None;
        }
        Some(Outcome::Refused)
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        if self.release_us.is_some_and(|at| self.now.get() >= at) {
            self.release_us = None;
            ended.extend(self.held.take().map(|id| (id, Outcome::Hit)));
        }
    }
}

#[test]
fn refused_starts_beside_an_operation_in_flight_for_over_a_second_are_no_barren_streak() {
    let now = Cell::new(0);
    let mut ops = Held {
        now: &now,
        held: None,
        release_us: Some(1_400_000),
    };
    let mut clock = || {
        now.set(now.get() + 10);
        Some(now.get())
    };
    let mut samples = Vec::new();
    let long = Bounds {
        cut_us: 10_000_000,
        ..bounds(2)
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (&[row(None, Op::Get, 7)], &CLASSES),
        Mode::Cycle {
            until_us: 1_500_000,
        },
        long,
        &mut kept(&mut samples),
    );
    assert!(ended.is_ok(), "{ended:?}");
    let hits: Vec<_> = (samples.iter())
        .filter(|sample| sample.outcome == Outcome::Hit)
        .collect();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].start_us < 100 && hits[0].end_us >= 1_400_000);
    let refused = (samples.iter()).filter(|sample| sample.outcome == Outcome::Refused);
    let mut beside = refused.filter(|sample| sample.end_us < hits[0].end_us);
    let (first, last) = (beside.next().unwrap(), beside.next_back().unwrap());
    assert!(last.end_us - first.start_us > 1_000_000);
}

struct Planted<F> {
    spend: F,
    flight: u32,
    poll_us: u64,
    settle_us: u64,
    start_us: u64,
    idle_us: u64,
    marks: bool,
    left: Option<(u64, u32)>,
    due: bool,
}

impl<F: FnMut(u64)> Planted<F> {
    fn new(spend: F, flight: u32, (poll_us, settle_us, start_us): (u64, u64, u64)) -> Self {
        Self {
            spend,
            flight,
            poll_us,
            settle_us,
            start_us,
            idle_us: 0,
            marks: true,
            left: None,
            due: false,
        }
    }
}

impl<F: FnMut(u64)> Ops for Planted<F> {
    fn start(&mut self, id: u64, _: Request) -> Option<Outcome> {
        assert!(self.left.is_none(), "one slot");
        (self.spend)(self.start_us);
        self.left = Some((id, self.flight));
        None
    }

    fn poll(&mut self) {
        if let Some((_, polls)) = &mut self.left {
            *polls -= 1;
        }
        self.due = self.left.is_some_and(|(_, polls)| polls == 0);
        (self.spend)(match self.due {
            true => self.poll_us,
            false => self.idle_us,
        });
    }

    fn found(&self) -> bool {
        self.due && self.marks
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        if self.due {
            (self.spend)(self.settle_us);
            ended.extend(self.left.take().map(|(id, _)| (id, Outcome::Hit)));
        }
    }
}

fn turned(
    ops: &mut impl Ops,
    clock: &mut impl FnMut() -> Option<u64>,
    until_us: u64,
) -> (u64, Turns) {
    let long = Bounds {
        cut_us: u64::MAX,
        ..bounds(1)
    };
    let mut samples = Vec::new();
    let (end_us, turns) = counted(
        ops,
        clock,
        (&[row(None, Op::Get, 7)], &CLASSES),
        Mode::Cycle { until_us },
        long,
        &mut kept(&mut samples),
    )
    .expect("the cycle closes");
    let hits = (samples.iter()).filter(|sample| sample.outcome == Outcome::Hit);
    assert_eq!(hits.count() as u64, turns.hits, "each hit is a sample");
    (end_us, turns)
}

#[test]
fn the_loop_counts_the_gets_that_read_hit_among_its_samples() {
    let rows = [
        row(Some(0), Op::Get, 1),
        row(Some(500), Op::Get, 9),
        row(Some(900), Op::Get, 9),
    ];
    let open = Mode::Open {
        begin_us: 2_000,
        until_us: None,
    };
    let mut ops = Scripted::new(3, &[1]);
    ops.now.set(1_000);
    let (now, mut samples) = (Rc::clone(&ops.now), Vec::new());
    let mut clock = || {
        now.set(now.get() + 10);
        Some(now.get())
    };
    let tape = (&rows[..], &CLASSES[..]);
    let ended = counted(
        &mut ops,
        &mut clock,
        tape,
        open,
        bounds(2),
        &mut kept(&mut samples),
    );
    let (_, turns) = ended.expect("the rows end");
    let read: Vec<_> = samples
        .iter()
        .map(|sample| (sample.op, sample.outcome))
        .collect();
    let four = [
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Acked),
        (Op::Get, Outcome::Hit),
    ];
    assert_eq!(read, four);
    assert_eq!((turns.hits, turns.busy, turns.busy_us), (2, 0, 0));
}

#[test]
fn an_idle_turn_takes_the_loop_s_two_readings_and_adds_no_busy_time() {
    let (now, readings) = (Cell::new(1_000), Cell::new(0u64));
    let mut ops = Planted::new(|us| now.set(now.get() + us), 50, (100, 0, 0));
    (ops.idle_us, ops.marks) = (100, false);
    let mut clock = || {
        readings.set(readings.get() + 1);
        now.set(now.get() + 10);
        Some(now.get())
    };
    let (_, turns) = turned(&mut ops, &mut clock, 2_000);
    let idle = Turns {
        busy_us: 0,
        busy: 0,
        idle: 50,
        hits: 1,
        ..Turns::default()
    };
    assert_eq!(turns, idle);
    assert!(now.get() >= 1_000 + 50 * 100, "the idle polls took time");
    let opening = 3;
    assert_eq!(readings.get(), opening + 2 * turns.idle);
}

#[test]
fn a_busy_turn_reads_its_poll_its_settle_and_the_start_behind_it_to_the_microsecond() {
    let (poll, settle, start) = (7, 30, 5);
    let counted = |idle_us: u64, span_us: u64| {
        let now = Cell::new(1_000);
        let mut ops = Planted::new(|us| now.set(now.get() + us), 3, (poll, settle, start));
        ops.idle_us = idle_us;
        let (_, turns) = turned(&mut ops, &mut || Some(now.get()), 1_000 + span_us);
        (turns, now.get() - 1_000)
    };

    let (turns, elapsed) = counted(0, 200);
    let whole = Turns {
        busy_us: 4 * (poll + settle + start) + poll + settle,
        busy: 5,
        idle: 10,
        hits: 5,
        ..Turns::default()
    };
    assert_eq!(turns, whole);
    assert_eq!(elapsed, turns.busy_us + start, "all but the first start");

    let (turns, elapsed) = counted(100, 1_100);
    let cut = Turns {
        busy_us: 4 * (poll + settle + start) + poll,
        ..whole
    };
    assert_eq!(
        turns, cut,
        "the loop's last reading stands ahead of the last settle"
    );
    assert_eq!(elapsed, turns.busy_us + start + settle + turns.idle * 100);
}

type Count = fn(&mut Work) -> &mut u64;

#[derive(Clone, Copy)]
enum Step {
    Quiet,
    AtPoll(Count),
    AtSettle(Count),
    End,
}

struct Stepping<'c> {
    now: &'c Cell<u64>,
    steps: VecDeque<Step>,
    flight: Option<u64>,
    work: Work,
}

const MAKING_US: u64 = 40;
const POLL_US: u64 = 100;
const SETTLE_US: u64 = 10;

impl Stepping<'_> {
    fn spend(&self, us: u64) {
        self.now.set(self.now.get() + us);
    }
}

impl Ops for Stepping<'_> {
    fn prepare(&mut self, _: Request) {
        self.spend(MAKING_US);
    }

    fn start(&mut self, id: u64, _: Request) -> Option<Outcome> {
        self.flight = Some(id);
        None
    }

    fn poll(&mut self) {
        self.spend(POLL_US);
        if let Some(Step::AtPoll(count)) = self.steps.front() {
            *count(&mut self.work) += 1;
        }
    }

    fn work(&self) -> Work {
        self.work
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.spend(SETTLE_US);
        match self.steps.pop_front().expect("a step for each turn") {
            Step::Quiet | Step::AtPoll(_) => {}
            Step::AtSettle(count) => *count(&mut self.work) += 1,
            Step::End => ended.extend(self.flight.take().map(|id| (id, Outcome::Acked))),
        }
    }
}

fn through(steps: &[Step], filling: bool) -> (Turns, u64) {
    let (now, readings) = (Cell::new(1_000), Cell::new(0));
    let mut ops = Stepping {
        now: &now,
        steps: steps.iter().copied().collect(),
        flight: None,
        work: Work::default(),
    };
    let ends = steps
        .iter()
        .filter(|step| matches!(step, Step::End))
        .count();
    let rows: Vec<Row> = (0..ends as u64)
        .map(|key| row(None, Op::Fill, key))
        .collect();
    let mut samples = Vec::new();
    let mut clock = || {
        readings.set(readings.get() + 1);
        Some(now.get())
    };
    let ended = counted(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        Bounds {
            filling,
            ..bounds(1)
        },
        &mut kept(&mut samples),
    );
    let (_, turns) = ended.expect("the rows end");
    assert!(
        samples
            .iter()
            .all(|sample| sample.outcome == Outcome::Acked)
    );
    assert_eq!((samples.len(), turns.fills), (ends, ends as u64));
    (turns, readings.get())
}

#[test]
fn a_turn_that_submits_or_ends_a_command_or_takes_bytes_is_busy_in_the_load_and_idle_elsewhere() {
    let counts: [(&str, Count); 7] = [
        ("a write submitted", |work| &mut work.writes_submitted),
        ("a write done", |work| &mut work.writes_done),
        ("a write failed", |work| &mut work.writes_failed),
        ("a metadata command submitted", |work| {
            &mut work.metadata_submitted
        }),
        ("a metadata command done", |work| &mut work.metadata_done),
        ("a metadata command failed", |work| {
            &mut work.metadata_failed
        }),
        ("bytes taken", |work| &mut work.taken),
    ];
    let turn_us = POLL_US + SETTLE_US;
    let quiet = through(&[Step::Quiet, Step::Quiet, Step::End], true);
    let ending = Turns {
        busy_us: turn_us,
        busy: 1,
        idle: 2,
        fills: 1,
        ..Turns::default()
    };
    assert_eq!(quiet.0, ending, "the turn that ends the fill alone is busy");
    for (name, count) in counts {
        for step in [Step::AtPoll(count), Step::AtSettle(count)] {
            let (load, readings) = through(&[Step::Quiet, step, Step::End], true);
            let both = Turns {
                busy_us: 2 * turn_us,
                busy: 2,
                idle: 1,
                ..ending
            };
            assert_eq!((load, readings), (both, quiet.1), "{name}");
            let (saturation, readings) = through(&[Step::Quiet, step, Step::End], false);
            let none = Turns {
                busy_us: 0,
                busy: 0,
                idle: 3,
                ..ending
            };
            assert_eq!((saturation, readings), (none, quiet.1), "{name}");
            let (first, _) = through(&[step, Step::End], true);
            assert_eq!(first, Turns { idle: 0, ..both }, "{name} in the first turn");
        }
    }
}

#[test]
fn the_making_of_a_fill_is_summed_inside_the_busy_turn_that_starts_it() {
    let steps = [Step::End, Step::Quiet, Step::End, Step::End];
    let (load, readings) = through(&steps, true);
    let turn_us = POLL_US + SETTLE_US;
    let made = Turns {
        busy_us: 3 * turn_us + 2 * MAKING_US,
        busy: 3,
        idle: 1,
        hits: 0,
        fills: 3,
        made_us: 2 * MAKING_US,
        apart: None,
    };
    assert_eq!(load, made, "the first fill is made ahead of the first turn");
    let (saturation, unmade) = through(&steps, false);
    let idle = Turns {
        idle: 4,
        fills: 3,
        ..Turns::default()
    };
    assert_eq!((saturation, unmade), (idle, readings));
}

fn thread_cpu_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_THREAD_CPUTIME_ID).map(|ns| ns / 1_000)
}

fn burn(us: u64) {
    if us == 0 {
        return;
    }
    let from = thread_cpu_us().expect("the thread's processor clock");
    while thread_cpu_us().expect("the thread's processor clock") - from < us {
        std::hint::spin_loop();
    }
}

fn on_processor_ns() -> u64 {
    std::thread::sleep(Duration::from_nanos(1));
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").expect("schedstat");
    let fields: Vec<&str> = text.split_ascii_whitespace().collect();
    let [ran, _, _] = fields.as_slice() else {
        panic!("schedstat holds {text:?}");
    };
    ran.parse().expect("nanoseconds on a processor")
}

fn burned(flight: u32, marks: bool, work: (u64, u64, u64), span_us: u64) -> (Turns, u64) {
    let mut ops = Planted::new(burn, flight, work);
    ops.marks = marks;
    let ahead = on_processor_ns();
    let until_us = thread_cpu_us().expect("the thread's processor clock") + span_us;
    let (_, turns) = turned(&mut ops, &mut thread_cpu_us, until_us);
    let ran_ns = on_processor_ns() - ahead;
    assert!(
        ran_ns > 0,
        "the kernel states the thread's time on a processor"
    );
    (turns, ran_ns)
}

#[test]
fn a_planted_busy_share_matches_the_thread_s_schedstat_less_its_idle_turns() {
    const WORK_US: u64 = 300;
    const IDLE_NS: u64 = 225_000;
    let idle_turn_ns = || {
        let (turns, ran_ns) = burned(1_000, false, (0, 0, 0), 40_000);
        assert_eq!((turns.busy, turns.busy_us), (0, 0));
        ran_ns / turns.idle
    };
    let ahead = idle_turn_ns();
    let flight = u32::try_from(IDLE_NS / ahead.max(1)).expect("a count of polls") + 1;
    let (turns, ran_ns) = burned(flight, true, (WORK_US, WORK_US, WORK_US), 150_000);
    let turn_ns = (ahead + idle_turn_ns()) / 2;

    let planted_us = turns.hits * 2 * WORK_US + (turns.hits - 1) * WORK_US;
    let least_us = planted_us - WORK_US;
    assert!(
        (least_us..=planted_us + planted_us / 25).contains(&turns.busy_us),
        "{turns:?} against {planted_us} us of planted work, the last settle counted or cut"
    );

    let idle_ns = turns.idle * turn_ns;
    let busy_ns = turns.busy_us * 1_000 + WORK_US * 1_000;
    assert!(
        busy_ns <= ran_ns,
        "{turns:?} and the first start against {ran_ns} ns on a processor"
    );
    let rest_ns = ran_ns - busy_ns;
    assert!(
        (idle_ns / 2..=idle_ns * 2).contains(&rest_ns),
        "{turns:?} leaves {rest_ns} ns of {ran_ns} ns on a processor beside {idle_ns} ns of idle turns"
    );
    let share_pct = turns.busy_us * 100_000 / ran_ns;
    assert!(
        (60..=90).contains(&share_pct),
        "a busy share of {share_pct}"
    );
}

struct Kinds {
    steps: [u32; 2],
    flights: Vec<(u64, Request, u32)>,
    most: [usize; 2],
}

impl Kinds {
    fn of(request: &Request) -> usize {
        match request.op {
            Op::Get => GETS,
            Op::Fill | Op::Invalidate => FILLS,
        }
    }
}

impl Ops for Kinds {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        let kind = Self::of(&request);
        self.flights.push((id, request, self.steps[kind]));
        let flying = |flight: &&(u64, Request, u32)| Self::of(&flight.1) == kind;
        self.most[kind] = self.most[kind].max(self.flights.iter().filter(flying).count());
        None
    }

    fn poll(&mut self) {
        for flight in &mut self.flights {
            flight.2 -= 1;
        }
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let (done, left) = (self.flights.drain(..)).partition(|flight| flight.2 == 0);
        self.flights = left;
        for (id, request, _) in done {
            let outcome = match request.op {
                Op::Get => Outcome::Hit,
                Op::Fill | Op::Invalidate => Outcome::Acked,
            };
            ended.push((id, outcome));
        }
    }
}

const FIRST_US: u64 = 1_000;

fn apart_run(
    rows: &[Row],
    mode: Mode,
    steps: [u32; 2],
    apart: Option<[usize; 2]>,
) -> (Vec<Sample>, Turns, [usize; 2]) {
    let mut ops = Kinds {
        steps,
        flights: Vec::new(),
        most: [0; 2],
    };
    let now = Cell::new(FIRST_US);
    let mut clock = || {
        now.set(now.get() + 1);
        Some(now.get())
    };
    let mut samples = Vec::new();
    let apart = apart.map(|counts| counts.map(|count| NonZeroUsize::new(count).unwrap()));
    let ran = placed(
        &mut ops,
        &mut clock,
        (rows, &CLASSES),
        mode,
        (bounds(1), apart),
        &mut kept(&mut samples),
    );
    let (_, turns) = ran.expect("the loop runs to its end");
    assert!(ops.flights.is_empty(), "every operation in flight ended");
    (samples, turns, ops.most)
}

fn paced_from(begin_us: u64) -> Mode {
    Mode::Open {
        begin_us,
        until_us: None,
    }
}

#[test]
fn under_two_bounds_a_paced_kind_that_is_full_waits_in_its_own_order_and_the_other_kind_starts() {
    const SLOW: u32 = 1_000;
    let begin_us = FIRST_US + 10;
    for (full, other) in [(Op::Fill, Op::Get), (Op::Get, Op::Fill)] {
        let mut rows: Vec<Row> = (0..5).map(|key| row(Some(0), full, key)).collect();
        rows.push(row(Some(50), other, 9));
        rows.push(row(Some(60), full, 5));
        let steps = match full {
            Op::Get => [SLOW, 1],
            _ => [1, SLOW],
        };
        let counts = match full {
            Op::Get => [2, 8],
            _ => [8, 2],
        };
        let (samples, turns, most) = apart_run(&rows, paced_from(begin_us), steps, Some(counts));
        let of = |key: u64| *samples.iter().find(|sample| sample.key == key).unwrap();
        let (first, lone) = (of(0), of(9));
        assert_eq!(samples.len(), 7, "{full:?}");
        assert!(
            lone.start_us - lone.intended_us <= 8 && lone.end_us < first.end_us,
            "{full:?}: the other kind's request starts at its instant, beside two of the full kind in flight and three that wait: {lone:?} {first:?}"
        );
        let waited: Vec<Sample> = (2..=5).map(of).collect();
        for (at, sample) in waited.iter().enumerate() {
            let due = begin_us + if sample.key == 5 { 60 } else { 0 };
            assert_eq!(
                sample.intended_us, due,
                "{full:?}: the tape's instant stands"
            );
            assert!(
                sample.start_us >= first.end_us
                    && sample.end_us - sample.intended_us >= 2 * u64::from(SLOW),
                "{full:?}: a request that waited starts behind an end of its kind, and its latency holds the wait: {sample:?}"
            );
            let behind = at == 0 || waited[at - 1].start_us <= sample.start_us;
            assert!(
                behind,
                "{full:?}: its kind's order is the tape's: {waited:?}"
            );
        }
        let (full_at, other_at) = match full {
            Op::Get => (GETS, FILLS),
            _ => (FILLS, GETS),
        };
        assert_eq!((most[full_at], most[other_at]), (2, 1), "{full:?}");
        let places = turns.apart.expect("the loop ran under two bounds");
        let idle = Places {
            most: 1,
            waited: 0,
            wait_p99_us: None,
        };
        assert_eq!(places[other_at], idle, "{full:?}");
        assert_eq!(
            (places[full_at].most, places[full_at].waited),
            (2, 4),
            "{full:?}"
        );
        let stated = places[full_at].wait_p99_us.expect("four requests waited");
        let wait = waited[2].start_us - begin_us;
        assert!(
            wait - 70 <= stated && stated <= wait + wait / 8,
            "{full:?}: the longest of four waits, read in steps of an eighth: {stated} beside {wait}"
        );
    }
}

#[test]
fn with_no_bounds_apart_the_loop_holds_one_count_and_states_no_places() {
    let mut rows: Vec<Row> = (0..5).map(|key| row(Some(0), Op::Fill, key)).collect();
    rows.push(row(Some(50), Op::Get, 9));
    let (samples, turns, most) = apart_run(&rows, paced_from(FIRST_US + 10), [1, 1_000], None);
    assert_eq!((samples.len(), turns.apart), (6, None));
    assert_eq!(most, [1, 1], "one operation in flight at a time");
    let get = samples.iter().find(|sample| sample.key == 9).unwrap();
    assert!(
        get.start_us - get.intended_us >= 4_000,
        "under one count the get waits behind the fills: {get:?}"
    );
}

#[test]
fn under_two_bounds_a_closed_mix_follows_the_tape_and_keeps_its_share_of_each_kind() {
    let rows: Vec<Row> = (0..100u64)
        .map(|at| match at % 20 {
            19 => row(None, Op::Fill, 100 + at),
            _ => row(None, Op::Get, at),
        })
        .collect();
    let until_us = FIRST_US + 60_000;
    let cycle = Mode::Cycle { until_us };
    let (samples, turns, most) = apart_run(&rows, cycle, [1, 400], Some([8, 2]));
    let fills = samples
        .iter()
        .filter(|sample| sample.op == Op::Fill)
        .count();
    let all = samples.len();
    assert!(all >= 1_000, "{all} requests started in the span");
    assert!(
        (fills * 100).abs_diff(all * 5) <= all,
        "{fills} fills of {all} requests: the tape's share of 5 in 100, within 1 in 100"
    );
    assert_eq!(most[FILLS], 2, "the fills are the full kind");
    assert!(most[GETS] <= 8, "{most:?}");
    let mut started: Vec<&Sample> = samples.iter().collect();
    started.sort_by_key(|sample| sample.start_us);
    let ordered = started.iter().enumerate().all(|(at, sample)| {
        let taped = rows[at % rows.len()].request;
        (sample.op, sample.key) == (taped.op, taped.key)
    });
    assert!(
        ordered,
        "the started requests are a prefix of the tape's cycle"
    );
    let places = turns.apart.expect("the loop ran under two bounds");
    let waits = [places[GETS].wait_p99_us, places[FILLS].wait_p99_us];
    assert!(
        waits[GETS] <= Some(16) && waits[FILLS] >= Some(300),
        "a get waits a turn for a place and a fill for a fill's end: {places:?}"
    );
    let ceiling = (60_000 / 400 + 1) * 2 * 20;
    assert!(
        all <= ceiling,
        "{all} requests: the gets wait for the fills' places"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Called {
    Start(Op, u64),
    Tend,
    Poll,
    Settle,
}

struct Orderly {
    one: bool,
    calls: Vec<Called>,
    flights: Vec<(u64, Request)>,
}

impl Ops for Orderly {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.calls.push(Called::Start(request.op, request.key));
        self.flights.push((id, request));
        None
    }

    fn poll(&mut self) {
        self.calls.push(Called::Poll);
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.calls.push(Called::Settle);
        for (id, request) in self.flights.drain(..) {
            let outcome = match request.op {
                Op::Get => Outcome::Hit,
                Op::Fill | Op::Invalidate => Outcome::Acked,
            };
            ended.push((id, outcome));
        }
    }

    fn tend(&mut self) {
        self.calls.push(Called::Tend);
    }

    fn begins_more(&self, begun: usize) -> bool {
        begun == 0 || !self.one
    }
}

fn orderly(one: bool, rows: &[Row], mode: Mode) -> (Vec<Sample>, Vec<Called>) {
    let mut ops = Orderly {
        one,
        calls: Vec::new(),
        flights: Vec::new(),
    };
    let now = Cell::new(FIRST_US);
    let mut clock = || {
        now.set(now.get() + 1);
        Some(now.get())
    };
    let mut samples = Vec::new();
    let ran = placed(
        &mut ops,
        &mut clock,
        (rows, &CLASSES),
        mode,
        (bounds(8), None),
        &mut kept(&mut samples),
    );
    ran.expect("the loop runs to its end");
    let first = |call: &Called| matches!(call, Called::Start(..));
    let from = ops.calls.iter().position(first).expect("a start");
    (samples, ops.calls.split_off(from))
}

/// A loop that starts each due fill in one turn, one that holds a get behind a fill that waits for the next turn, and one that polls ahead of `tend` each give another order of calls.
#[test]
fn a_turn_starts_one_fill_where_the_operations_hold_the_next_and_tends_behind_its_starts() {
    use Called::{Poll, Settle, Start, Tend};
    let begin_us = FIRST_US + 10;
    let taped = |offset_us: Option<u64>| {
        [
            row(offset_us, Op::Fill, 0),
            row(offset_us, Op::Fill, 1),
            row(offset_us, Op::Get, 9),
            row(offset_us, Op::Fill, 2),
        ]
    };
    let (samples, calls) = orderly(true, &taped(Some(0)), paced_from(begin_us));
    let paced = [
        Start(Op::Fill, 0),
        Start(Op::Get, 9),
        Tend,
        Poll,
        Settle,
        Start(Op::Fill, 1),
        Tend,
        Poll,
        Settle,
        Start(Op::Fill, 2),
        Tend,
        Poll,
        Settle,
    ];
    assert_eq!(calls[..paced.len()], paced);
    let of = |key: u64| *samples.iter().find(|sample| sample.key == key).unwrap();
    for key in [0, 1, 2, 9] {
        assert_eq!(of(key).intended_us, begin_us, "the tape's instant stands");
    }
    assert!(
        of(0).end_us < of(1).start_us && of(1).end_us < of(2).start_us,
        "a fill that waited for its turn starts behind the end of the fill ahead of it: {samples:?}"
    );
    let (_, calls) = orderly(true, &taped(None), Mode::Closed);
    let closed = [
        Start(Op::Fill, 0),
        Tend,
        Poll,
        Settle,
        Start(Op::Fill, 1),
        Start(Op::Get, 9),
        Tend,
        Poll,
        Settle,
        Start(Op::Fill, 2),
        Tend,
        Poll,
        Settle,
    ];
    assert_eq!(calls[..closed.len()], closed, "the tape's order rules");
    let (_, calls) = orderly(false, &taped(Some(0)), paced_from(begin_us));
    let every = [
        Start(Op::Fill, 0),
        Start(Op::Fill, 1),
        Start(Op::Get, 9),
        Start(Op::Fill, 2),
        Tend,
        Poll,
        Settle,
    ];
    assert_eq!(calls[..every.len()], every);
}
