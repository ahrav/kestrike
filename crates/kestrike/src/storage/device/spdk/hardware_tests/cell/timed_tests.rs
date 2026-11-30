//! The timed loop over scripted operations and a counting clock: intended times, slots, ends and cuts.

use super::ops::{Class, Op, Ops, Outcome, Request};
use super::timed::{Bounds, Mode, Row, Sample, run};

/// Operations that each end `steps` steps behind their start: a get hits a key in `filled` and misses any other, and a fill adds its key.
struct Scripted {
    steps: u32,
    filled: Vec<u64>,
    flights: Vec<(u64, Request, u32)>,
    most: usize,
    started: Vec<Request>,
}

impl Ops for Scripted {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.started.push(request);
        self.flights.push((id, request, self.steps));
        self.most = self.most.max(self.flights.len());
        None
    }

    fn step(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        for flight in &mut self.flights {
            flight.2 -= 1;
        }
        let (done, left) = (self.flights.drain(..)).partition(|flight| flight.2 == 0);
        self.flights = left;
        for (id, request, _) in done {
            let outcome = match request.op {
                Op::Get if self.filled.contains(&request.key) => Outcome::Hit,
                Op::Get => Outcome::Miss,
                Op::Fill | Op::Invalidate => {
                    self.filled.push(request.key);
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

fn ran(
    rows: &[Row],
    mode: Mode,
    bounds: Bounds,
    filled: &[u64],
) -> (Result<(), String>, Vec<Sample>, usize) {
    let mut ops = Scripted {
        steps: 3,
        filled: filled.to_vec(),
        flights: Vec::new(),
        most: 0,
        started: Vec::new(),
    };
    let (mut now, mut samples) = (1_000, Vec::new());
    let mut clock = || {
        now += 10;
        Some(now)
    };
    let ended = run(
        &mut ops,
        &mut clock,
        (rows, &CLASSES),
        mode,
        bounds,
        &mut samples,
    );
    assert!(ops.flights.is_empty(), "every operation in flight ended");
    let mut fills = (ops.started.iter()).filter(|request| request.op == Op::Fill);
    assert!(fills.all(|fill| fill.version == 1 && fill.class == 0));
    (ended.map_err(|cut| cut.what), samples, ops.most)
}

fn bounds(concurrency: usize, until_us: Option<u64>) -> Bounds {
    Bounds {
        concurrency,
        until_us,
        cut_us: 1_000_000,
        cut: "limit",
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
    let (ended, samples, _) = ran(&rows, Mode::Open { begin_us: 2_000 }, bounds(2, None), &[1]);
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
    let (ended, samples, most) = ran(&rows, Mode::Closed { cycle: false }, bounds(3, None), &[]);
    assert_eq!((ended, samples.len(), most), (Ok(()), 7, 3));
    assert!(
        samples
            .iter()
            .all(|sample| sample.intended_us == sample.start_us)
    );

    let gets = [row(None, Op::Get, 0), row(None, Op::Get, 1)];
    let (ended, samples, most) = ran(
        &gets,
        Mode::Closed { cycle: true },
        bounds(2, Some(1_500)),
        &[0, 1],
    );
    assert_eq!((ended, most), (Ok(()), 2));
    assert!(samples.len() > gets.len(), "the section repeats");
    assert!(samples.iter().all(|sample| sample.start_us < 1_500));
    let mut issued: Vec<_> = (samples.iter())
        .map(|sample| (sample.start_us, sample.key))
        .collect();
    issued.sort_unstable();
    let cycled = (issued.iter().enumerate()).all(|(at, &(_, key))| key == at as u64 % 2);
    assert!(cycled, "the rows start in the section's order, cycled");
    assert!(
        samples.iter().any(|sample| sample.start_us >= 1_400),
        "rows are issued up to the end"
    );
}

/// An open replay issues no row whose instant is at or past its end; a loop whose clock reaches the cut, or whose clock fails, ends with that name and records no sample for an operation still in flight.
#[test]
fn an_open_replay_stops_at_its_end_and_a_cut_names_itself() {
    let rows: Vec<Row> = (0..10).map(|i| row(Some(i * 100), Op::Get, 0)).collect();
    let (ended, samples, _) = ran(
        &rows,
        Mode::Open { begin_us: 2_000 },
        bounds(2, Some(2_400)),
        &[0],
    );
    assert_eq!(ended, Ok(()));
    let intended: Vec<u64> = samples.iter().map(|sample| sample.intended_us).collect();
    assert_eq!(intended, [2_000, 2_100, 2_200, 2_300]);

    let mut ops = Scripted {
        steps: u32::MAX,
        filled: Vec::new(),
        flights: Vec::new(),
        most: 0,
        started: Vec::new(),
    };
    let (mut now, mut samples) = (0, Vec::new());
    let mut clock = || {
        now += 10;
        Some(now)
    };
    let cut = Bounds {
        cut_us: 500,
        cut: "refill-cap",
        ..bounds(1, None)
    };
    let rows = [row(None, Op::Fill, 0)];
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed { cycle: false },
        cut,
        &mut samples,
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("refill-cap".to_owned()));
    assert!(samples.is_empty());

    let mut dead = || None;
    let ended = run(
        &mut ops,
        &mut dead,
        (&rows, &CLASSES),
        Mode::Closed { cycle: false },
        cut,
        &mut samples,
    );
    assert_eq!(ended.map_err(|cut| cut.what), Err("clock".to_owned()));
}

/// The loop starts a fill row only if the clock is before the replay end when the get returns a miss.
#[test]
fn a_miss_in_flight_at_the_end_writes_no_fill_row() {
    let rows = [row(Some(0), Op::Get, 1), row(Some(380), Op::Get, 9)];
    let open = Mode::Open { begin_us: 2_000 };
    let (ended, samples, _) = ran(&rows, open, bounds(2, Some(2_400)), &[1]);
    assert_eq!(ended, Ok(()));
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.intended_us, sample.op, sample.key, sample.outcome))
        .collect();
    assert_eq!(
        read,
        [
            (2_000, Op::Get, 1, Outcome::Hit),
            (2_380, Op::Get, 9, Outcome::Miss),
        ]
    );
    assert!(samples[1].start_us < 2_400 && samples[1].end_us >= 2_400);
}

struct Inline<'c> {
    now: &'c std::cell::Cell<u64>,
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

    fn step(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.log.push("step");
        ended.extend(self.pending.drain(..).map(|id| (id, Outcome::Acked)));
    }
}

fn inline(keys: &[u64]) -> (Vec<Sample>, Vec<&'static str>) {
    inline_in(keys, Mode::Closed { cycle: false }, None)
}

fn inline_in(keys: &[u64], mode: Mode, until: Option<u64>) -> (Vec<Sample>, Vec<&'static str>) {
    let now = std::cell::Cell::new(1_000);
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
        bounds(2, until),
        &mut samples,
    );
    assert!(ended.is_ok());
    (samples, ops.log)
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
    assert_eq!(log[..4], ["start", "start", "step", "start"]);
    assert_eq!((samples[1].key, samples[1].outcome), (0, Outcome::Acked));

    let (samples, log) = inline_in(&[0, 7], Mode::Closed { cycle: true }, Some(9_000));
    assert!(samples.len() > 4);
    for (at, word) in log[..9].iter().enumerate() {
        assert_eq!(
            *word == "step",
            at % 3 == 2,
            "a step behind each two starts: {log:?}"
        );
    }
    let acked = samples.iter().position(|sample| sample.key == 0);
    assert_eq!(acked, Some(1), "the pending fill ends at the first step");
}

#[test]
fn a_closed_miss_is_answered_by_a_fill_under_its_own_start() {
    let rows = [row(None, Op::Get, 9), row(None, Op::Get, 9)];
    let (ended, samples, _) = ran(&rows, Mode::Closed { cycle: false }, bounds(1, None), &[]);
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
    assert!(
        samples
            .iter()
            .all(|sample| sample.intended_us == sample.start_us)
    );
    assert!(samples[1].start_us > samples[0].end_us);

    let cycle = Mode::Closed { cycle: true };
    let (ended, samples, _) = ran(&rows[..1], cycle, bounds(1, Some(1_500)), &[]);
    assert_eq!(ended, Ok(()));
    assert_eq!(
        (samples[1].op, samples[1].outcome),
        (Op::Fill, Outcome::Acked)
    );
    assert!(
        samples.len() > 3
            && samples[2..]
                .iter()
                .all(|sample| sample.outcome == Outcome::Hit)
    );
    assert!(
        samples
            .iter()
            .all(|sample| sample.intended_us == sample.start_us)
    );
    assert!(samples.iter().all(|sample| sample.start_us < 1_500));

    let far = [row(Some(u64::MAX), Op::Get, 0)];
    let (ended, samples, _) = ran(&far, Mode::Open { begin_us: 2_000 }, bounds(1, None), &[]);
    assert_eq!(ended, Err("a row past the clock".to_owned()));
    assert!(samples.is_empty());
}

#[test]
fn a_clock_that_reaches_the_cut_at_the_issue_reading_starts_no_row() {
    for (rows, mode) in [
        ([row(None, Op::Fill, 0)], Mode::Closed { cycle: false }),
        ([row(Some(0), Op::Get, 0)], Mode::Open { begin_us: 0 }),
    ] {
        let mut ops = Scripted {
            steps: 1,
            filled: Vec::new(),
            flights: Vec::new(),
            most: 0,
            started: Vec::new(),
        };
        let mut readings = [499, 500].into_iter();
        let mut clock = || readings.next();
        let cut = Bounds {
            cut_us: 500,
            ..bounds(1, None)
        };
        let mut samples = Vec::new();
        let ended = run(
            &mut ops,
            &mut clock,
            (&rows, &CLASSES),
            mode,
            cut,
            &mut samples,
        );
        assert_eq!(ended.map_err(|cut| cut.what), Err("limit".to_owned()));
        assert!(ops.started.is_empty() && samples.is_empty());
    }
}
