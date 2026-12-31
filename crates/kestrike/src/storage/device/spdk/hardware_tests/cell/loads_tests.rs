use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

use super::loads::{
    Answer, Ask, Begins, Beside, Bound, End, Flags, LAY_ROUNDS, Life, Load, Pace, Peer, Planned,
    ROW, Rows, Running, Said, Sealed, Stated, TOP_UP, TURNED_AWAY, Tenure, Times, Told, Waits,
    alike, clock, phase, phased, record, tenure,
};
use super::loads_tape::restarted;
use super::ops::{BLOCK, BLOCKS, Class, Compare, Op, Pool, Request, key_bytes};
use super::owner_tests::Scratch;
use super::phases::{self, Step};
use super::timed::Row;

pub(super) const CLASSES: [Class; 2] = [
    Class {
        metadata: 64,
        body: 936,
    },
    Class {
        metadata: 256,
        body: 8_192,
    },
];
pub(super) const BEGIN: u64 = 5_000_000;
pub(super) const STORAGE_PRESSURE: u8 = 9;
const REQUEST_PRESSURE: u8 = 7;
const IN_PROGRESS: u8 = 25;
const MISSING: u8 = 1;
const EXPIRED: u8 = 2;
const INTEGRITY_ERROR: u8 = 16;

fn rows(op: Op, keys: u64) -> Vec<Row> {
    let request = |key| Request {
        op,
        key,
        version: 1,
        class: (key % 2) as usize,
    };
    (0..keys)
        .map(|key| Row {
            offset_us: None,
            request: request(key),
        })
        .collect()
}

fn load(keys: u64, compare: Compare) -> Load {
    load_of(keys, compare, 1_000)
}

fn load_of(keys: u64, compare: Compare, late_ns: u64) -> Load {
    let pool = Pool::drawn(7, 8_448, BLOCKS * BLOCK).expect("a pool");
    let (laid, asked) = (rows(Op::Fill, keys), rows(Op::Get, keys));
    Load::new(&laid, &asked, CLASSES.to_vec(), pool, compare, late_ns).expect("a load")
}

pub(super) fn answered(send: &Planned, late: u64, took: u64) -> Answer {
    let sent = BEGIN + send.at + late;
    let fill = send.op == Op::Fill;
    Answer {
        sent,
        wrote: sent,
        first_data: if fill { sent + 10 } else { 0 },
        end: sent + took,
        own: 0,
        copied: false,
        waited: false,
        again: 0,
        asked_again: 0,
        written_ahead: 0,
        ahead: [0; 3],
        end_kind: if fill { End::Stored } else { End::Hit },
        changed: None,
        with_prepare: false,
        with_data: false,
    }
}

fn ended(send: &Planned, end_kind: End) -> Answer {
    Answer {
        first_data: 0,
        end_kind,
        ..answered(send, 0, 50)
    }
}

pub(super) struct Scripted<F> {
    answer: F,
    offered: Vec<Vec<Planned>>,
    pending: Vec<Answer>,
    pub(super) bounds: Vec<Bound>,
}

impl<F: FnMut(usize, usize, &Planned) -> Answer + Send> Scripted<F> {
    pub(super) fn new(answer: F) -> Self {
        Self {
            answer,
            offered: Vec::new(),
            pending: Vec::new(),
            bounds: Vec::new(),
        }
    }
}

impl<F: FnMut(usize, usize, &Planned) -> Answer + Send> Peer for Scripted<F> {
    fn bound(&mut self, bound: Bound) {
        self.bounds.push(bound);
    }

    fn ready(&mut self) -> Result<bool, String> {
        Ok(true)
    }

    fn offer_from(&mut self, sends: &[Planned], _: Begins<'_>) -> Result<u64, String> {
        let round = self.offered.len();
        let answers = sends.iter().enumerate();
        self.pending = answers
            .map(|(index, send)| (self.answer)(round, index, send))
            .collect();
        self.offered.push(sends.to_vec());
        Ok(BEGIN)
    }

    fn take(&mut self, into: &mut Vec<Answer>) -> Result<bool, String> {
        into.append(&mut self.pending);
        Ok(true)
    }

    fn most(&self) -> (u32, u32, u32) {
        (3, 2, 1)
    }
}

#[derive(Default)]
pub(super) struct Flagged {
    pub(super) live: AtomicBool,
    pub(super) stop: AtomicBool,
    phases: Mutex<Vec<u32>>,
    looks: AtomicUsize,
    evicts_at: usize,
    pub(super) command: Option<u64>,
}

impl Flags for Flagged {
    fn command(&self) -> Option<u64> {
        self.command
    }

    fn live(&self) -> bool {
        self.live.load(Ordering::SeqCst)
    }

    fn phase(&self, index: u32) {
        self.phases.lock().expect("the phases").push(index);
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    fn evicts(&self) -> bool {
        self.looks.fetch_add(1, Ordering::SeqCst) >= self.evicts_at
    }
}

pub(super) fn beside() -> Beside<'static> {
    Beside {
        step: None,
        limit_ns: u64::MAX,
        answers: None,
    }
}

fn ran(
    load: &mut Load,
    asks: &[Ask<'_>],
    peer: &mut impl Peer,
) -> (Tenure<&'static str>, Vec<u32>, bool) {
    ran_beside(load, asks, peer, beside())
}

fn ran_beside(
    load: &mut Load,
    asks: &[Ask<'_>],
    peer: &mut impl Peer,
    beside: Beside<'_>,
) -> (Tenure<&'static str>, Vec<u32>, bool) {
    ran_under(&Flagged::default(), load, asks, peer, beside)
}

fn ran_under(
    flags: &Flagged,
    load: &mut Load,
    asks: &[Ask<'_>],
    peer: &mut impl Peer,
    beside: Beside<'_>,
) -> (Tenure<&'static str>, Vec<u32>, bool) {
    let life = || {
        flags.live.store(true, Ordering::SeqCst);
        while !flags.stop.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        Ok("the owner's report")
    };
    let waits = Waits {
        clock: &clock,
        wait_ns: 10_000_000_000,
    };
    let tenure = tenure(flags, life, peer, load, asks, &waits, beside);
    let phases = flags.phases.lock().expect("the phases").clone();
    (tenure, phases, flags.stop.load(Ordering::SeqCst))
}

fn counted(pace: Pace, sends: &[Planned], answers: &[Answer]) -> Stated {
    counted_of(pace, sends, answers, 1_000)
}

#[test]
fn a_span_fails_a_sealed_phase_that_it_cuts_short_and_a_cycle_that_it_does_not_cut() {
    const SPAN_NS: u64 = 1_000_000_000;
    let row = |due_us, key| Row {
        offset_us: Some(due_us),
        request: Request {
            op: Op::Get,
            key,
            version: 1,
            class: (key % 2) as usize,
        },
    };
    let open = [row(0, 0), row(900_000, 9), row(950_000, 1)];
    let replay = Rows::Open(&open);
    let sealed = |rows, commanded| {
        Ask::Sealed(Sealed {
            name: "part",
            rows,
            most: 2,
            span_ns: Some(SPAN_NS),
            commanded,
            patience_ns: 0,
        })
    };
    let short = "part: 1 fills had not begun at the end of its 1000000000 ns";
    let spent =
        "part: its 4 planned gets ended ahead of its 1000000000 ns: state more gets a second";
    let overdue = "part: 1 rows that were due well ahead of its end at 1000000000 ns had not begun";
    let cases = [
        (sealed(Rows::Laid, false), 4, None),
        (sealed(Rows::Laid, false), 3, Some(short)),
        (sealed(Rows::Cycled(4), false), 4, Some(spent)),
        (sealed(Rows::Cycled(4), false), 3, None),
        (sealed(replay, true), 3, None),
        (sealed(replay, true), 1, Some(overdue)),
    ];
    for (ask, begun, failed) in cases {
        let flags = Flagged {
            command: Some(77),
            ..Flagged::default()
        };
        let mut peer = Scripted::new(move |round, index, send: &Planned| match round {
            1 if index >= begun || send.behind => Answer {
                sent: 0,
                wrote: 0,
                end: 0,
                ..ended(send, End::Unsent)
            },
            _ => answered(send, 0, 40_000),
        });
        let mut load = load(4, Compare::Whole);
        let (tenure, ..) = ran_under(
            &flags,
            &mut load,
            &[Ask::Standing, ask],
            &mut peer,
            beside(),
        );
        let read = tenure.phases[1]
            .failed
            .as_ref()
            .map(|why| format!("part: {why}"));
        assert_eq!(read.as_deref(), failed, "{ask:?} of {begun}");
        let commanded = matches!(ask, Ask::Sealed(sealed) if sealed.commanded);
        let bound = Bound {
            most: Some(2),
            span_ns: Some(SPAN_NS),
            from: commanded.then_some(77),
        };
        assert_eq!(peer.bounds, [Bound::default(), bound]);
    }

    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).expect("the lay");
    let phase = load.phase(sealed(replay, true)).expect("the replay");
    let planned = phase.sends.iter().map(|send| (send.op, send.behind));
    let (get, fill) = ((Op::Get, false), (Op::Fill, true));
    assert!(planned.eq([get, fill, get, fill, get, fill]));
}

fn counted_of(pace: Pace, sends: &[Planned], answers: &[Answer], late_ns: u64) -> Stated {
    let mut stated = Stated::new("hits", pace, CLASSES.len(), late_ns);
    stated.count(sends, 0, BEGIN, answers, false);
    stated.judge();
    stated
}

#[test]
fn an_even_phase_of_a_thousand_sends_keeps_its_spacing_at_the_peer() {
    let mut load = load(16, Compare::Whole);
    let mut peer = Scripted::new(|_, _, send: &Planned| answered(send, 0, 40_000));
    let half = Ask::Hits {
        pace: Pace::Half(8_000),
        sends: 1_000,
    };
    let nine = Ask::Hits {
        pace: Pace::NineTenths(1_000),
        sends: 1_000,
    };
    let (tenure, ..) = ran(&mut load, &[Ask::Standing, half, nine], &mut peer);
    assert_eq!(tenure.cut, None);
    let half = &peer.offered[1];
    assert_eq!(half.len(), 1_000);
    let spaced = |(index, send): (usize, &Planned)| send.at == index as u64 * 250_000;
    assert!(half.iter().enumerate().all(spaced));
    let nine = &peer.offered[2];
    assert_eq!(
        [nine[1].at, nine[2].at, nine[9].at, nine[999].at],
        [1_111_111, 2_222_222, 10_000_000, 1_110_000_000]
    );
    let mut gaps = nine.windows(2).map(|pair| pair[1].at - pair[0].at);
    assert!(gaps.all(|gap| gap == 1_111_111 || gap == 1_111_112));
    assert!(half.iter().all(|send| send.compare == Compare::Whole));
    let hits = &tenure.phases[1];
    let counts = (hits.offered, hits.begun, hits.ended, hits.late);
    assert_eq!(counts, (1_000, 1_000, 1_000, 0));
    assert_eq!(hits.most, (3, 2, 1));
}

#[test]
fn a_late_send_s_time_runs_from_its_planned_instant() {
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Half(2_000);
    let phase = load.phase(Ask::Hits { pace, sends: 2 }).unwrap();
    assert_eq!(phase.sends[1].at, 1_000_000);
    let answers = [
        answered(&phase.sends[0], 0, 40_000),
        answered(&phase.sends[1], 300_000, 50_000),
    ];
    let mut stated = counted(pace, &phase.sends, &answers);
    let counts = (stated.offered, stated.begun, stated.ended, stated.late);
    assert_eq!(counts, (2, 2, 2, 1));
    assert_eq!(stated.gets[0].quantile(1_000), Some(40_000));
    assert_eq!(stated.gets[1].quantile(1_000), Some(350_000));
    let failed = stated.failed.as_deref();
    assert_eq!(
        failed,
        Some("1 of 2 sends began more than 1000 ns behind their planned instants")
    );
}

#[test]
fn a_phase_fails_past_one_late_send_in_a_thousand() {
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Half(2_000);
    let sends = load.phase(Ask::Hits { pace, sends: 1_000 }).unwrap().sends;
    let state = |late_ns: u64, late: [u64; 2]| {
        let late = |index: usize| late.get(index).copied().unwrap_or(0);
        let answers = sends.iter().enumerate();
        let answers: Vec<Answer> = answers
            .map(|(index, send)| answered(send, late(index), 40_000))
            .collect();
        counted_of(pace, &sends, &answers, late_ns)
    };
    for bound in [1_000, 1_000_000] {
        let edge = state(bound, [bound, bound]);
        assert_eq!((edge.late, edge.failed), (0, None), "{bound}");
        let one = state(bound, [bound + 1, 0]);
        assert_eq!((one.late, one.failed), (1, None), "{bound}");
        let mut two = state(bound, [bound + 1, bound + 1]);
        let failed =
            format!("2 of 1000 sends began more than {bound} ns behind their planned instants");
        assert_eq!((two.late, two.failed.clone()), (2, Some(failed)), "{bound}");
        assert_eq!(two.json(told())["late_ns"], bound, "{bound}");
    }
    let answers: Vec<_> = (sends.iter())
        .map(|send| Answer {
            waited: true,
            ..answered(send, 5_000, 40_000)
        })
        .collect();
    let mut full = counted(pace, &sends, &answers);
    assert_eq!((full.late, full.waited, &full.failed), (0, 1_000, &None));
    assert_eq!(
        full.gets.iter_mut().find_map(|times| times.quantile(500)),
        Some(45_000)
    );
}

#[test]
fn a_sender_s_standstill_past_a_millisecond_fails_its_phase_where_the_bound_lies_below_it() {
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Half(2_000);
    let sends = load.phase(Ask::Hits { pace, sends: 1_000 }).unwrap().sends;
    let state = |bound: u64, late: [u64; 3], waited: bool| {
        let late = |index: usize| late.get(index).copied().unwrap_or(0);
        let answers = sends.iter().enumerate();
        let answers: Vec<Answer> = answers
            .map(|(index, send)| Answer {
                waited: waited && late(index) > 0,
                ..answered(send, late(index), 40_000)
            })
            .collect();
        let mut stated = counted_of(pace, &sends, &answers, bound);
        (stated.failed.clone(), stated.json(told()))
    };
    let stood = "a send began 1000001 ns behind its planned instant: its sender stood still for more than 1000000 ns";
    for (bound, name) in [(10_000, "over_10us_ppm"), (5_000, "over_5us_ppm")] {
        let (failed, said) = state(bound, [1_000_000, bound, 1_001], false);
        assert_eq!(failed, None, "{name}");
        assert_eq!(
            (&said["over_1us_ppm"], &said[name]),
            (&json!(3_000), &json!(1_000))
        );
        assert_eq!(said["longest_ms"], json!(1.0));
        let (failed, _) = state(bound, [1_000_001, 0, 0], false);
        assert_eq!(failed.as_deref(), Some(stood), "{name}");
        let (failed, said) = state(bound, [1_000_001; 3], true);
        assert_eq!((failed, &said[name]), (None, &json!(0)), "{name}");
        assert_eq!(
            (&said["over_1us_ppm"], &said["longest_ms"]),
            (&json!(0), &json!(0.0))
        );
    }
    let (failed, said) = state(1_000_000, [12_000_000, 0, 0], false);
    assert_eq!((failed, &said["over_1000us_ppm"]), (None, &json!(1_000)));
    assert_eq!(said["longest_ms"], json!(12.0));
}

/// Four sends are planned in each millisecond. The second one's begin with the third one's, 8 in a span that plans 4.
#[test]
fn a_paced_phase_states_its_fullest_millisecond_over_the_sends_planned_in_it() {
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Half(8_000);
    let sends = load.phase(Ask::Hits { pace, sends: 12 }).unwrap().sends;
    let bunch = |pace: Pace, late: u64| {
        let answers = sends.iter().enumerate();
        let answers: Vec<Answer> = answers
            .map(|(index, send)| {
                let late = if (4..8).contains(&index) { late } else { 0 };
                answered(send, late, 40_000)
            })
            .collect();
        counted_of(pace, &sends, &answers, 1_000_000).json(told())["bunch"].clone()
    };
    assert_eq!(bunch(pace, 0), json!(1.0));
    assert_eq!(bunch(pace, 1_000_000), json!(2.0));
    assert_eq!(bunch(Pace::Closed, 0), Value::Null);
}

/// Five `sent` readings exceed the 10 us bound; every `wrote` reading meets it. The phase must fail because `sent` governs the verdict.
#[test]
fn a_phase_states_its_late_begins_by_both_readings_and_the_one_behind_the_hand_over_judges() {
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Half(8_000);
    let sends = load.phase(Ask::Hits { pace, sends: 1_000 }).unwrap().sends;
    let late = |index: usize| match index {
        0 => (0, 11_000),
        1 => (2_000, 3_000),
        4..8 => (0, 1_000_000),
        _ => (0, 0),
    };
    let answers = sends.iter().enumerate();
    let answers: Vec<Answer> = answers
        .map(|(index, send)| Answer {
            wrote: BEGIN + send.at + late(index).0,
            ..answered(send, late(index).1, 40_000)
        })
        .collect();
    let mut stated = counted_of(pace, &sends, &answers, 10_000);
    let failed = "5 of 1000 sends began more than 10000 ns behind their planned instants";
    assert_eq!(stated.failed.as_deref(), Some(failed));
    let said = stated.json(told());
    let by_sent =
        json!({"over_1us_ppm": 6_000, "over_10us_ppm": 5_000, "longest_ms": 1.0, "bunch": 2.0});
    let by_wrote = json!({"over_1us_ppm": 1_000, "over_10us_ppm": 0, "longest_ms": 0.002, "bunch": 1.0, "sends": 1_000});
    assert_eq!(said["begins"]["sent"], by_sent);
    assert_eq!(said["begins"]["wrote"], by_wrote);
    assert_eq!(said["begins"]["judged_by"], "sent");
    for (name, share) in by_sent.as_object().unwrap() {
        assert_eq!(&said[name.as_str()], share, "{name}");
    }
    let unread: Vec<Answer> = answers
        .iter()
        .map(|answer| Answer {
            wrote: 0,
            ..*answer
        })
        .collect();
    let said = counted_of(pace, &sends, &unread, 10_000).json(told());
    assert_eq!(said["begins"]["sent"], by_sent);
    let none = [
        &said["begins"]["wrote"]["sends"],
        &said["begins"]["wrote"]["over_1us_ppm"],
    ];
    assert_eq!(none, [&json!(0); 2]);
}

#[test]
fn a_refused_fill_or_get_counts_under_its_reason_is_no_end_and_fails_a_counted_phase() {
    let mut load = load(4, Compare::Whole);
    let fills = Ask::Fills {
        pace: Pace::Closed,
        sends: 3,
        passes: 0,
    };
    let sends = load.phase(fills).unwrap().sends;
    let answers = [
        answered(&sends[0], 0, 90_000),
        ended(&sends[1], End::Refused(STORAGE_PRESSURE)),
        ended(&sends[2], End::Refused(IN_PROGRESS)),
    ];
    let mut stated = counted(Pace::Closed, &sends, &answers);
    let counts = (stated.offered, stated.begun, stated.ended, stated.missed);
    assert_eq!(counts, (3, 3, 1, 0));
    assert_eq!(
        stated.failed.as_deref(),
        Some("send 1, a counted fill, was refused StoragePressure")
    );
    assert_eq!(stated.fills.iter().map(Times::count).sum::<usize>(), 1);
    let said = stated.json(told());
    assert_eq!(
        said["refused"],
        json!({"StoragePressure": 1, "InProgress": 1})
    );
    assert_eq!(said["ended"], 1);
    let mut laid = self::load(4, Compare::Whole);
    laid.phase(Ask::Standing).unwrap();
    let pace = Pace::Half(2_000);
    let gets = laid.phase(Ask::Hits { pace, sends: 2 }).unwrap().sends;
    let refused = [
        answered(&gets[0], 0, 40_000),
        ended(&gets[1], End::Refused(REQUEST_PRESSURE)),
    ];
    let hits = counted(pace, &gets, &refused);
    assert_eq!((hits.ended, hits.missed), (1, 0));
    assert_eq!(hits.refused.get(&REQUEST_PRESSURE), Some(&1));
    assert_eq!(
        hits.failed.as_deref(),
        Some("send 1, a counted get, was refused RequestPressure")
    );
    let damaged = [ended(&sends[0], End::Refused(INTEGRITY_ERROR))];
    let stated = counted(Pace::Closed, &sends[..1], &damaged);
    assert_eq!(
        stated.failed.as_deref(),
        Some("send 0 was refused IntegrityError")
    );
}

/// The wait of a get that was asked again stands in its time, each refusal stands in the client's sum, which the owner's has
/// to equal, and one get in 1,000 is the most that a phase of 10,000 gets or more takes.
#[test]
fn a_get_asked_again_is_counted_with_its_wait_and_more_than_one_in_a_thousand_fail_the_phase() {
    let mut laid = load(4, Compare::Whole);
    laid.phase(Ask::Standing).unwrap();
    let pace = Pace::Half(2_000);
    let asked = Ask::Hits {
        pace,
        sends: 10_000,
    };
    let sends = laid.phase(asked).unwrap().sends;
    let phase = |gets: usize, again: usize| {
        let answer = |(at, send): (usize, &Planned)| match at < again {
            true => Answer {
                asked_again: 3,
                ..answered(send, 0, 700_000)
            },
            false => answered(send, 0, 40_000),
        };
        let answers: Vec<Answer> = sends[..gets].iter().enumerate().map(answer).collect();
        counted(pace, &sends[..gets], &answers)
    };
    let mut ten = phase(10_000, 10);
    let counts = (ten.offered, ten.ended, ten.turned_away);
    assert_eq!(
        (counts, ten.failed.as_deref()),
        ((10_000, 10_000, 30), None)
    );
    let said = ten.json(told());
    assert_eq!(said["gets_asked_again"], 10);
    let longest = said["gets"].as_array().unwrap().iter();
    let longest = longest.filter_map(|class| class["max_ns"].as_u64()).max();
    assert_eq!(longest, Some(700_000));
    assert_eq!(
        phase(10_000, 11).failed.as_deref(),
        Some("11 of 10000 gets were refused under pressure and asked again, more than 1 in 1000")
    );
    let few = phase(1_500, 47);
    assert_eq!((few.gets_asked_again, few.failed), (47, None));
}

#[test]
fn a_get_of_an_evicted_key_is_a_miss_and_no_failure() {
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Closed;
    let sends = load.phase(Ask::Hits { pace, sends: 3 }).unwrap().sends;
    let answers = [
        ended(&sends[0], End::Miss),
        ended(&sends[1], End::Refused(MISSING)),
        answered(&sends[2], 0, 30_000),
    ];
    let stated = counted(pace, &sends, &answers);
    let counts = (stated.offered, stated.begun, stated.ended, stated.missed);
    assert_eq!(counts, (3, 3, 1, 2));
    assert!(stated.refused.is_empty());
    assert_eq!(stated.failed, None);
}

#[test]
fn pooled_quantiles_equal_those_of_the_joined_samples() {
    let times = |values: &mut dyn Iterator<Item = u64>| {
        let mut times = Times::default();
        values.for_each(|value| assert!(times.take(value)));
        times
    };
    let mut first = times(&mut (1..=100).rev());
    let mut second = times(&mut (101..=200));
    assert_eq!(
        (first.quantile(990), second.quantile(990)),
        (Some(99), Some(199))
    );
    let mut pooled = Times::pooled(&[&first, &second]).unwrap();
    assert_eq!(pooled.count(), 200);
    let read = [500, 990, 999, 1_000].map(|share| pooled.quantile(share));
    assert_eq!(read, [Some(100), Some(198), Some(200), Some(200)]);
    let (three, one) = (
        times(&mut [30, 10, 20].into_iter()),
        times(&mut [1].into_iter()),
    );
    let mut few = Times::pooled(&[&three, &one]).unwrap();
    assert_eq!([few.quantile(500), few.quantile(990)], [Some(10), Some(30)]);
    assert_eq!(Times::default().quantile(990), None);
}

#[test]
fn the_lay_offers_a_refused_fill_again_until_it_is_stored() {
    let mut load = load(4, Compare::Whole);
    let mut peer = Scripted::new(|round, index, send: &Planned| match (round, index) {
        (0, 1 | 3) | (1, 1) => ended(send, End::Refused(STORAGE_PRESSURE)),
        _ => answered(send, 0, 90_000),
    });
    let (tenure, phases, stopped) = ran(&mut load, &[Ask::Standing], &mut peer);
    assert_eq!(tenure.cut, None);
    assert_eq!(tenure.report, Ok("the owner's report"));
    assert!(stopped);
    assert_eq!(phases, [1, 0]);
    let keys = |round: usize| -> Vec<[u8; 32]> {
        let sends = peer.offered[round].iter();
        sends.map(|send| send.key).collect()
    };
    assert_eq!(peer.offered.len(), 3);
    assert_eq!(keys(0), [0, 1, 2, 3].map(key_bytes));
    assert_eq!(keys(1), [1, 3].map(key_bytes));
    assert_eq!(keys(2), [3].map(key_bytes));
    let lay = &tenure.phases[0];
    assert_eq!((lay.name, lay.offered, lay.ended), ("lay", 7, 4));
    assert_eq!(lay.refused.get(&STORAGE_PRESSURE), Some(&3));
}

#[test]
fn a_lay_whose_fill_stays_refused_through_its_rounds_cuts_the_run() {
    let mut load = load(4, Compare::Whole);
    let mut peer = Scripted::new(|_, index, send: &Planned| match index {
        0 => ended(send, End::Refused(STORAGE_PRESSURE)),
        _ => answered(send, 0, 90_000),
    });
    let hits = Ask::Hits {
        pace: Pace::Closed,
        sends: 4,
    };
    let (tenure, _, stopped) = ran(&mut load, &[Ask::Standing, hits], &mut peer);
    assert_eq!(peer.offered.len(), LAY_ROUNDS);
    assert_eq!(
        tenure.cut.as_deref(),
        Some("lay: 1 fills stayed refused through 8 rounds")
    );
    assert_eq!(tenure.phases.len(), 1);
    assert!(stopped);
}

#[test]
fn a_mix_sends_nineteen_gets_to_a_fill_and_a_refill_stands_ahead_of_the_next_gets() {
    let mut load = load(4, Compare::Whole);
    let mut peer = Scripted::new(|_, _, send: &Planned| answered(send, 0, 40_000));
    let pace = Pace::Closed;
    let mix = Ask::Mix {
        pace,
        sends: 40,
        lead: 20,
    };
    let asks = [Ask::Standing, mix, Ask::Hits { pace, sends: 4 }];
    let (tenure, phases, _) = ran(&mut load, &asks, &mut peer);
    assert_eq!(tenure.cut, None);
    let names: Vec<_> = tenure.phases.iter().map(|phase| phase.name).collect();
    assert_eq!(names, ["lay", "mix", "refill", "hits"]);
    assert_eq!(phases, [1, 0, 2, 0, 3, 0, 4, 0]);
    let [lay, lead, counted, refill, hits] = peer.offered.as_slice() else {
        panic!("four phases, the mix in its lead and its counted sends");
    };
    assert_eq!((lead.len(), counted.len()), (20, 40));
    let mix = [lead.as_slice(), counted.as_slice()].concat();
    let fill = |(index, send): (usize, &Planned)| (send.op == Op::Fill).then_some(index);
    let fills: Vec<usize> = mix.iter().enumerate().filter_map(fill).collect();
    assert_eq!(fills, [19, 39, 59]);
    let keys: Vec<[u8; 32]> = fills.iter().map(|&at| mix[at].key).collect();
    assert_eq!(keys, [4, 5, 6].map(key_bytes));
    let classes: Vec<u8> = fills.iter().map(|&at| mix[at].class).collect();
    assert_eq!(classes, [0, 1, 0]);
    let stated = &tenure.phases[1];
    assert_eq!((stated.lead, stated.offered, stated.ended), (20, 40, 40));
    for (first, second) in lay.iter().zip(refill) {
        assert_eq!((first.op, first.key), (Op::Fill, second.key));
        assert_ne!(first.body.0, second.body.0);
    }
    for hit in hits {
        let laid = refill.iter().find(|send| send.key == hit.key);
        assert_eq!(laid.map(|send| send.body), Some(hit.body));
    }
}

#[test]
fn edges_compare_the_first_and_last_block_and_whole_every_byte() {
    let want: Vec<u8> = (0..1_000u32).map(|at| (at % 251) as u8).collect();
    let spoiled = |at: usize| {
        let mut got = want.clone();
        got[at] ^= 1;
        got
    };
    assert_eq!(alike(Compare::Whole, &want, 0, &want), (true, 1_000));
    assert_eq!(alike(Compare::Edges, &want, 0, &want), (true, 128));
    assert_eq!(alike(Compare::Edges, &want, 0, &spoiled(500)), (true, 128));
    assert_eq!(
        alike(Compare::Whole, &want, 0, &spoiled(500)),
        (false, 1_000)
    );
    for at in [0, 63, 936, 999] {
        let read = alike(Compare::Edges, &want, 0, &spoiled(at));
        assert_eq!(read, (false, 128), "{at}");
    }
    for at in [64, 935] {
        assert!(alike(Compare::Edges, &want, 0, &spoiled(at)).0, "{at}");
    }
    let got = spoiled(940);
    assert_eq!(alike(Compare::Edges, &want, 0, &got[..100]), (true, 64));
    assert_eq!(alike(Compare::Edges, &want, 100, &got[100..900]), (true, 0));
    assert_eq!(alike(Compare::Edges, &want, 900, &got[900..]), (false, 64));
    assert_eq!(alike(Compare::Whole, &want, 990, &want[..11]), (false, 0));
    let short = &want[..100];
    assert_eq!(alike(Compare::Edges, short, 0, short), (true, 100));
}

super::binding::head_form! {
#[test]
fn a_run_of_the_product_s_owner_reads_128_bytes_of_a_hit_where_no_word_says_whole() {
    let named = |word: Option<&'static str>| {
        let var = move |name: &str| match name {
            "KESTRIKE_CELL_OWNER" => Some("product".into()),
            "KESTRIKE_CELL_SINCE_TRIM_BYTES" => Some("0".into()),
            "KESTRIKE_CELL_COMPARE" => word.map(Into::into),
            _ => None,
        };
        let stated = super::counted::stated(&var)?;
        Ok::<_, String>(stated.expect("the words name the owner").0)
    };
    let refused = "KESTRIKE_CELL_COMPARE: sampled: whole or edges";
    assert_eq!(named(Some("sampled")), Err(refused.to_owned()));
    // One hit in 64 is drawn to be read whole, and the least class holds 1,000 bytes.
    for (word, edges) in [
        (None, 577..640),
        (Some("edges"), 577..640),
        (Some("whole"), 0..1),
    ] {
        let mut load = load(64, named(word).unwrap());
        load.phase(Ask::Standing).unwrap();
        let pace = Pace::Closed;
        let hits = load.phase(Ask::Hits { pace, sends: 640 }).unwrap().sends;
        let read = hits.iter().map(|send| {
            let (from, length) = (send.body.0 as usize, send.body.1 as usize);
            let body = &load.bodies()[from..from + length];
            alike(send.compare, body, 0, body).1
        });
        let read = read.filter(|read| *read == 128).count();
        assert!(edges.contains(&read), "{word:?}: {read} of 640");
    }
}
}

#[test]
fn each_standing_key_s_body_lies_at_a_place_of_its_own_inside_the_bodies() {
    let mut load = load(64, Compare::Edges);
    let lay = load.phase(Ask::Standing).unwrap().sends;
    let bodies = load.bodies().len() as u64;
    let inside = |send: &Planned| {
        let (place, length) = send.body;
        place % 64 == 0 && place + u64::from(length) <= bodies
    };
    assert!(lay.iter().all(inside));
    assert_eq!([lay[0].body.1, lay[1].body.1], [1_000, 8_448]);
    let mut places: Vec<u64> = lay.iter().map(|send| send.body.0).collect();
    places.sort_unstable();
    places.dedup();
    assert_eq!(places.len(), 64);
    let pace = Pace::Closed;
    let hits = load.phase(Ask::Hits { pace, sends: 640 }).unwrap().sends;
    let whole = hits.iter().filter(|send| send.compare == Compare::Whole);
    let whole = whole.count();
    assert!(
        (1..64).contains(&whole),
        "{whole} of 640 gets compare whole"
    );
}

/// The owner's counts of a phase that turned `errors` GETs away and no PUT, with 2 PUTs refused for the journal among
/// the parts that no sum reads.
fn refusals(errors: u64) -> Value {
    let mut counts: Map<String, Value> = (TURNED_AWAY.iter())
        .map(|name| ((*name).to_owned(), json!(0)))
        .collect();
    counts["serve_errors"] = json!(errors);
    counts.insert("put_refused_journal".to_owned(), json!(2));
    counts.into()
}

fn report() -> Value {
    json!({
        "owner_code": "of the product",
        "card": "left out",
        "network": "left out",
        "store_ms": 20,
        "start": "cold",
        "plan": {"gets": 64, "puts": 8, "marks": {"low_units": 100}},
        "ran": {"gets": 64, "puts": 8, "marks": {"low_units": 100}},
        "drive_seconds": [
            [[null, null, null, 0, 0, 0, 0, 0, 0]],
            [[4, 900, 70, 1_024, 1, 2, 3, 4, 5], [5, 800, 60, 2_048, null, null, null, null, null]],
        ],
        "owner_refused": [refusals(0), refusals(0)],
        "passes": [{"begun": 1}, {"begun": 0}],
        "stood": [{"writes": 3}, {"writes": 0}],
        "commands": [{"writes": 40}, {"writes": 0}],
        "hits_hashed": [{"tag": 0, "crc": 0}, {"tag": 9_448, "crc": 9_448}],
        "evicted": [0, 0],
        "record_waits": [0, 3],
        "command_waits": [7, 0],
        "journal_least_room": [61_000, null],
        "dropped_by": [{}, {"Unauthenticated": 1}],
        "phase_work": [
            {"busy_ns": 700, "own_ns": 200, "left_out": {"over_shortest_ns": 0}},
            {"busy_ns": 900, "own_ns": 100, "left_out": {"over_shortest_ns": 30}},
        ],
    })
}

#[test]
fn the_record_joins_the_owner_s_report_and_fails_on_a_part_it_could_not_read() {
    let phases = || {
        vec![
            Stated::new("lay", Pace::Closed, 2, 1_000),
            Stated::new("hits", Pace::Half(1_000), 2, 1_000),
        ]
    };
    let base: Map<String, Value> = [("run".to_owned(), json!("made-run"))]
        .into_iter()
        .collect();
    let made = record(base.clone(), &said(), &report(), &mut phases(), None).unwrap();
    assert_eq!(made["run"], "made-run");
    let words = ["owner_code", "card", "network"].map(|name| made[name].clone());
    assert_eq!(words, ["of the product", "left out", "left out"]);
    assert_eq!(
        (&made["store_ms"], &made["selected"]),
        (&json!(20), &json!(true))
    );
    assert_eq!(
        (&made["generator"]["share_ppm"], &made["exit"]),
        (&json!(0), &json!(0))
    );
    let seconds = json!({
        "1-lay": [[null, null, null, 0, 0, 0, 0, 0, 0]],
        "2-hits": [[4, 900, 70, 1_024, 1, 2, 3, 4, 5], [5, 800, 60, 2_048, null, null, null, null, null]],
    });
    assert_eq!(made["drive_seconds"], seconds);
    assert_eq!(made["phases"][1]["index"], 2);
    assert_eq!(made["phases"][1]["stated_rate"], 1_000);
    assert_eq!(made["phases"][1]["pace"], "half");
    assert_eq!(made["phases"][0]["owner_refused"], refusals(0));
    let dropped = [0, 1].map(|at| made["phases"][at]["dropped_by"].clone());
    assert_eq!(dropped, [json!({}), json!({"Unauthenticated": 1})]);
    assert_eq!(made.get("dropped_by"), None);
    assert_eq!(made["phases"][1]["passes"], json!({"begun": 0}));
    assert_eq!(made["phases"][0]["commands"], json!({"writes": 40}));
    assert_eq!(made.get("owner_refused"), None);
    let waits = json!({"fills": 3, "from": "the owner's PutReport::record_waits"});
    assert_eq!(made["phases"][1]["record_waits"], waits);
    assert_eq!(made["phases"][0]["record_waits"]["fills"], 0);
    assert_eq!(made.get("record_waits"), None);
    let held = [0, 1].map(|at| made["phases"][at]["command_waits"].clone());
    assert_eq!(held, [7, 0]);
    assert_eq!(made.get("command_waits"), None);
    let rooms = [0, 1].map(|at| made["phases"][at]["journal_least_room"].clone());
    assert_eq!(rooms, [json!(61_000), Value::Null]);
    assert_eq!(made.get("journal_least_room"), None);
    assert_eq!(made["conditioned"], "once, at the begin of the boot");
    assert_eq!(made["since_trim_bytes"], 1_u64 << 40);
    assert_eq!(made["executable"], "test");
    assert_eq!(made["beside_release"], "a release run of the pair");
    let unsaid = "the load: a test executable states no beside_release";
    assert_eq!(Said::checked(0, None), Err(unsaid.to_owned()));
    assert_eq!(Said::checked(0, Some(Value::Null)), Err(unsaid.to_owned()));
    let spoiled = |edit: &dyn Fn(&mut Value)| {
        let mut report = report();
        edit(&mut report);
        record(base.clone(), &said(), &report, &mut phases(), None)
    };
    let differing = spoiled(&|report| report["ran"]["puts"] = json!(4)).unwrap();
    assert_eq!(
        (&differing["selected"], &differing["exit"]),
        (&json!(false), &json!(0))
    );
    assert_eq!(
        spoiled(&|report| report["ran"]["marks"]["low_units"] = Value::Null),
        Err("the owner's report could not read ran.marks.low_units".to_owned())
    );
    let unread = spoiled(&|report| {
        report["ran"].as_object_mut().unwrap().remove("gets");
    });
    assert_eq!(
        unread,
        Err("the owner's report could not read ran.gets".to_owned())
    );
    let refused: [&dyn Fn(&mut Value); 21] = [
        &|report| report["journal_least_room"] = json!([61_000]),
        &|report| report["journal_least_room"] = json!([61_000, "9"]),
        &|report| report["dropped_by"] = json!([{}]),
        &|report| report["dropped_by"] = json!([{}, 1]),
        &|report| report["record_waits"] = json!([0]),
        &|report| report["record_waits"] = json!([0, null]),
        &|report| report["command_waits"] = json!([0]),
        &|report| report["command_waits"] = json!([0, null]),
        &|report| report["owner_refused"] = json!([{}]),
        &|report| report["owner_refused"] = json!([{}, 3]),
        &|report| report["owner_refused"] = json!([{"serve_errors": null}, refusals(0)]),
        &|report| report["drive_seconds"] = json!([[]]),
        &|report| report["drive_seconds"] = json!([[], [[4, 900, 70, null, 1, 2, 3, 4, 5]]]),
        &|report| report["drive_seconds"] = json!([[], [[4, 900, 70, 1_024]]]),
        &|report| report["drive_seconds"] = json!([[], [[4, 900, 70, 1_024, 1, 2, 3, 4, "5"]]]),
        &|report| report["drive_seconds"] = json!([[], [[4, 900, 70, 1_024, 1, 2, 3, 4, 5, 6]]]),
        &|report| report["store_ms"] = Value::Null,
        &|report| report["owner_code"] = json!("of the cell"),
        &|report| report["card"] = Value::Null,
        &|report| report["selected"] = json!(false),
        &|report| report["plan"] = json!({}),
    ];
    for (at, edit) in refused.into_iter().enumerate() {
        assert!(spoiled(edit).is_err(), "{at}");
    }
    let cut = record(base, &said(), &report(), &mut phases(), Some("hits: late")).unwrap();
    assert_eq!(
        (&cut["exit"], &cut["cut"]),
        (&json!(1), &json!("hits: late"))
    );
    let mut failed = phases();
    failed[1].failed = Some("late".to_owned());
    let failed = record(Map::new(), &said(), &report(), &mut failed, None).unwrap();
    assert_eq!(failed["exit"], 1);
    let twice: Map<String, Value> = [("card".to_owned(), json!("left out"))]
        .into_iter()
        .collect();
    assert_eq!(
        record(twice, &said(), &report(), &mut phases(), None),
        Err("the record holds card twice".to_owned())
    );
}

/// `record` accepts a null only as the end of the final `each` pair when `at_the_end` is `a pass at work`: the pass is still open at phase close.
#[test]
fn the_record_takes_the_null_end_of_a_pass_at_work_at_a_phase_s_end_and_no_other_null() {
    let phases = || {
        vec![
            Stated::new("lay", Pace::Closed, 2, 1_000),
            Stated::new("hits", Pace::Half(1_000), 2, 1_000),
        ]
    };
    let made = |at_the_end: &str, each: Value| {
        let mut report = report();
        report["passes"][1] = json!({"begun": 2, "at_the_end": at_the_end, "each": each});
        record(Map::new(), &said(), &report, &mut phases(), None)
    };
    let at_work = json!([[5, 9], [12, null]]);
    let record = made("a pass at work", at_work.clone()).expect("a pass at work has no end");
    assert_eq!(record["phases"][1]["passes"]["each"], at_work);
    let unread = |path: &str| Err(format!("the owner's report could not read {path}"));
    assert_eq!(
        made("a pass at work", json!([[5, null], [12, 20]])),
        unread("passes[1].each[0][1]")
    );
    assert_eq!(
        made("a pass at work", json!([[5, null], [12, null]])),
        unread("passes[1].each[0][1]")
    );
    assert_eq!(made("no pass", at_work), unread("passes[1].each[1][1]"));
    assert_eq!(
        made("a pass at work", json!([[5, 9], [null, null]])),
        unread("passes[1].each[1][0]")
    );
}

#[test]
fn an_owner_whose_life_ends_ahead_of_the_stop_cuts_the_run() {
    let mut peer = Scripted::new(|_, _, send: &Planned| answered(send, 0, 40_000));
    let mut load = load(4, Compare::Whole);
    let flags = Flagged::default();
    let waits = Waits {
        clock: &clock,
        wait_ns: 10_000_000_000,
    };
    let life = || Err::<(), _>("the start refused the drive".to_owned());
    let asks = [Ask::Standing];
    let ended = tenure(&flags, life, &mut peer, &mut load, &asks, &waits, beside());
    assert_eq!(ended.report, Err("the start refused the drive".to_owned()));
    assert_eq!(
        ended.cut.as_deref(),
        Some("the owner's life ended ahead of the load's stop")
    );
    assert!(peer.offered.is_empty() && ended.phases.is_empty());
    let unserved = Flagged::default();
    let life = || {
        while !unserved.stop.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        Ok(())
    };
    let waits = Waits {
        clock: &clock,
        wait_ns: 2_000_000,
    };
    let ended = tenure(
        &unserved,
        life,
        &mut peer,
        &mut load,
        &[Ask::Standing],
        &waits,
        beside(),
    );
    assert_eq!(
        ended.cut.as_deref(),
        Some("the owner reached no serving turn within the wait")
    );
    assert_eq!(ended.report, Ok(()));
}

/// The thread that hands a frame over can stand still between the hand-over and its second mark. The owner then has the
/// frame, and the peer sends the body, ahead of that mark. DATA ahead of the frame's write is still refused, and the send
/// counts as late by the mark.
#[test]
fn a_fill_s_body_may_leave_ahead_of_the_mark_behind_its_first_frame_and_not_ahead_of_the_write() {
    let mut load = load(4, Compare::Whole);
    let pace = Pace::Half(2_000);
    let fills = Ask::Fills {
        pace,
        sends: 2,
        passes: 1,
    };
    let phase = load.phase(fills).unwrap();
    let last = phase.sends.len() - 1;
    let with = |wrote: u64, first_data: u64| {
        let begun = |at: usize| BEGIN + phase.sends[at].at;
        let mut answers: Vec<Answer> = (phase.sends.iter())
            .map(|send| answered(send, 0, 40_000))
            .collect();
        answers[last].sent = begun(last) + 7_186;
        answers[last].wrote = if wrote == 0 { 0 } else { begun(last) + wrote };
        answers[last].first_data = begun(last) + first_data;
        let mut stated = Stated::new("fills", pace, CLASSES.len(), 10_000);
        stated.count(&phase.sends, phase.lead, BEGIN, &answers, false);
        stated.judge();
        (stated.failed, stated.late)
    };
    assert_eq!(with(34, 3_163), (None, 0));
    let contradicts = Some(format!(
        "the peer's answer to send {last} contradicts the send"
    ));
    assert_eq!(with(34, 33).0, contradicts);
    assert_eq!(with(0, 3_163).0, contradicts);
}

#[test]
fn a_phase_states_a_fill_s_own_time_and_its_copied_bodies_and_fails_by_neither() {
    let mut load = load(4, Compare::Whole);
    let fills = Ask::Fills {
        pace: Pace::Closed,
        sends: 1_000,
        passes: 1,
    };
    let phase = load.phase(fills).unwrap();
    assert_eq!((phase.lead, phase.sends.len()), (4, 1_004));
    let state = |copied: usize| {
        let answers = phase.sends.iter().enumerate();
        let answers: Vec<Answer> = answers
            .map(|(index, send)| Answer {
                own: if index < 4 + 11 { 5_000 } else { 200 },
                with_data: index < 4 + 3,
                copied: index < 4 + copied,
                ..answered(send, 0, 90_000)
            })
            .collect();
        let mut stated = Stated::new("fills", Pace::Closed, CLASSES.len(), 1_000);
        stated.count(&phase.sends, phase.lead, BEGIN, &answers, false);
        stated.judge();
        stated
    };
    let mut one = state(1);
    assert_eq!((one.lead, one.offered, one.copied), (4, 1_000, 1));
    assert_eq!(one.failed, None);
    let said = one.json(told());
    let own = &said["fills_own"];
    assert_eq!(
        (&own[0]["count"], &own[1]["count"]),
        (&json!(500), &json!(500))
    );
    assert_eq!(
        (&own[0]["p50_ns"], &own[0]["max_ns"]),
        (&json!(200), &json!(5_000))
    );
    assert_eq!(said["fills_from_data"][0]["p99_ns"], 89_990);
    let began: u64 = CLASSES
        .map(|class| said["began_with_data"][(class.metadata + class.body).to_string()].as_u64())
        .into_iter()
        .map(|fills| fills.expect("each size of a fill states its count"))
        .sum();
    assert_eq!(began, 3);
    let mut many = state(500);
    assert_eq!((many.copied, many.failed.clone()), (500, None));
    let said = many.json(told());
    assert_eq!(
        (
            &said["copied"],
            &said["laid_ahead"]["fills"],
            &said["fills_offered"]
        ),
        (&json!(500), &json!(500), &json!(1_000))
    );
}

super::binding::head_form! {
#[test]
fn an_answer_that_contradicts_its_send_fails_the_phase() {
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Half(2_000);
    let sends = load.phase(Ask::Hits { pace, sends: 2 }).unwrap().sends;
    let good = [
        answered(&sends[0], 0, 40_000),
        answered(&sends[1], 0, 40_000),
    ];
    assert_eq!(counted(pace, &sends, &good).failed, None);
    let spoiled = |edit: &dyn Fn(&mut Answer)| {
        let mut answers = good;
        edit(&mut answers[1]);
        counted(pace, &sends, &answers).failed
    };
    let contradicts = Some("the peer's answer to send 1 contradicts the send".to_owned());
    assert_eq!(spoiled(&|answer| answer.sent -= 1), contradicts);
    assert_eq!(spoiled(&|answer| answer.end = answer.sent - 1), contradicts);
    assert_eq!(
        spoiled(&|answer| answer.end_kind = End::Stored),
        contradicts
    );
    assert_eq!(
        spoiled(&|answer| answer.end_kind = End::Unanswered),
        Some("send 1 had no answer".to_owned())
    );
    let status = crate::net::Status::TimedOut as u16;
    let owner_s = [
        super::ahead::status_end(status),
        super::peer::wire_status(crate::net::Status::TimedOut),
    ];
    assert_eq!(owner_s[0], owner_s[1], "both forms of the peer");
    assert_eq!(
        spoiled(&|answer| answer.end_kind = owner_s[0]),
        Some("send 1 was refused TimedOut".to_owned())
    );
    assert_eq!(
        spoiled(&|answer| answer.end_kind = End::Unlike),
        Some("send 1 came back with other bytes".to_owned())
    );
    assert_eq!(
        counted(pace, &sends, &good[..1]).failed,
        Some("the peer answered 1 of 2 sends".to_owned())
    );
}
}

fn said() -> Said {
    Said::checked(1 << 40, Some(json!("a release run of the pair"))).expect("a test's words")
}

fn given(offset_us: u64, op: Op, key: u64, version: u64) -> Row {
    let class = (key % 2) as usize;
    Row {
        offset_us: Some(offset_us),
        request: Request {
            op,
            key,
            version,
            class,
        },
    }
}

#[test]
fn a_given_phase_sends_its_rows_at_their_own_instants() {
    let mut load = load(4, Compare::Whole);
    let mut peer = Scripted::new(|_, index, send: &Planned| match index {
        1 if send.op == Op::Get => Answer {
            end_kind: End::Miss,
            ..answered(send, 0, 40_000)
        },
        2 if send.behind => answered(send, 40_000, 40_000),
        3 => answered(send, 2_000, 40_000),
        _ => answered(send, 0, 40_000),
    });
    let rows = [
        given(0, Op::Get, 1, 1),
        given(250, Op::Get, 9, 1),
        given(250, Op::Fill, 9, 1),
        given(1_000, Op::Get, 2, 1),
    ];
    let steady = Ask::Given {
        name: "steady",
        sends: &rows,
        flood: false,
    };
    let hits = Ask::Hits {
        pace: Pace::Closed,
        sends: 4,
    };
    let (mut tenure, ..) = ran(&mut load, &[Ask::Standing, steady, hits], &mut peer);
    assert_eq!(tenure.cut, None);
    let [lay, sent, hits] = peer.offered.as_slice() else {
        panic!("the hits run behind the late phase");
    };
    assert_eq!(hits.len(), 4);
    let at: Vec<u64> = sent.iter().map(|send| send.at).collect();
    assert_eq!(at, [0, 250_000, 250_000, 1_000_000]);
    let asked: Vec<(Op, [u8; 32])> = sent.iter().map(|send| (send.op, send.key)).collect();
    let keys = [1, 9, 9, 2].map(key_bytes);
    let ops = [Op::Get, Op::Get, Op::Fill, Op::Get];
    assert_eq!(asked, ops.into_iter().zip(keys).collect::<Vec<_>>());
    assert_eq!((sent[0].body, sent[3].body), (lay[1].body, lay[2].body));
    let steady = &mut tenure.phases[1];
    assert_eq!(
        (steady.name, steady.pace),
        ("steady", Pace::Given { flood: false })
    );
    assert_eq!(
        steady.failed.as_deref(),
        Some("1 of 4 sends began more than 1000 ns behind their planned instants")
    );
    let counts = (steady.offered, steady.ended, steady.missed, steady.late);
    assert_eq!(counts, (4, 3, 1, 1));
    assert_eq!(steady.gets[0].quantile(1_000), Some(42_000));
    assert!(!load.evicting());
    let refused = [
        [given(0, Op::Fill, 2, 1)],
        [given(0, Op::Fill, 9, 2)],
        [given(0, Op::Invalidate, 2, 1)],
        [Row {
            offset_us: None,
            ..given(0, Op::Get, 1, 1)
        }],
    ];
    for (at, sends) in refused.iter().enumerate() {
        let name = "steady";
        assert!(
            load.phase(Ask::Given {
                name,
                sends,
                flood: false
            })
            .is_err(),
            "{at}"
        );
    }
    let backward = [given(5, Op::Get, 1, 1), given(4, Op::Get, 2, 1)];
    let backward = Ask::Given {
        name: "steady",
        sends: &backward,
        flood: false,
    };
    assert!(load.phase(backward).is_err());
}

#[test]
fn the_phases_variable_reads_each_phase_strictly() {
    let named = |text: &'static str| {
        let var = move |name: &str| (name == "KESTRIKE_CELL_LOADS").then(|| text.into());
        Ask::named(&var)
    };
    let read = named("hits:closed:1000,fills:half:800:400:2,mix:nine-tenths:500000:100:0");
    let asked = [
        Ask::Hits {
            pace: Pace::Closed,
            sends: 1_000,
        },
        Ask::Fills {
            pace: Pace::Half(800),
            sends: 400,
            passes: 2,
        },
        Ask::Mix {
            pace: Pace::NineTenths(500_000),
            sends: 100,
            lead: 0,
        },
    ];
    assert_eq!(read, Ok(asked.to_vec()));
    assert_eq!(Ask::named(&|_| None), Ok(Vec::new()));
    let refused = [
        "",
        "hits:closed:1000,",
        "hits:closed",
        "hits:closed:0",
        "hits:closed:01",
        "hits:closed:+1",
        "hits:closed:1:2",
        "hits:half:1000",
        "hits:half:0:1000",
        "hits:tenth:5:1000",
        "fills:closed:1000",
        "mix:closed:1000:",
        "lay:closed:4",
        "hits:closed:268435457",
        "hits: closed:1",
    ];
    for text in refused {
        assert!(named(text).is_err(), "{text}");
    }
}

fn told() -> Told {
    Told {
        owner_refused: json!({}),
        hashed: (0, 0),
        evicted: 0,
        record_waits: 0,
        command_waits: 0,
        journal_least_room: None,
        dropped_by: json!({}),
        work: json!({}),
        turned_away: 0,
        passes: json!({}),
        drain: Value::Null,
        commands: json!({}),
        stands: "as laid",
        index: 1,
    }
}

#[test]
fn a_full_load_plans_a_fill_behind_each_get_and_counts_a_miss_whose_fill_another_get_s_fill_spared()
{
    let rows = [
        given(0, Op::Get, 1, 1),
        given(5, Op::Get, 1, 1),
        given(10, Op::Get, 2, 1),
    ];
    let steady = Ask::Given {
        name: "steady",
        sends: &rows,
        flood: false,
    };
    let hits = Ask::Hits {
        pace: Pace::Closed,
        sends: 2,
    };
    let mut load = load(4, Compare::Whole).filling(9);
    let unsent = |send: &Planned| Answer {
        sent: 0,
        first_data: 0,
        end: 0,
        end_kind: End::Unsent,
        ..answered(send, 0, 0)
    };
    let mut peer = Scripted::new(|round, index, send: &Planned| match (round, index) {
        (1, 0 | 2) => ended(send, End::Miss),
        (1, 1) => answered(send, 60, 40_000),
        (1.., _) if send.behind => unsent(send),
        _ => answered(send, 0, 40_000),
    });
    let (mut tenure, ..) = ran(&mut load, &[Ask::Standing, steady, hits], &mut peer);
    assert_eq!(tenure.cut, None);
    for sends in &peer.offered[1..] {
        for pair in sends.as_chunks::<2>().0 {
            let [get, fill] = pair;
            assert_eq!(
                (get.op, fill.op, get.behind, fill.behind),
                (Op::Get, Op::Fill, false, true)
            );
            assert_eq!((get.key, get.at, get.body), (fill.key, fill.at, fill.body));
        }
    }
    assert_eq!([peer.offered[1].len(), peer.offered[2].len()], [6, 4]);
    let steady = &mut tenure.phases[1];
    let counts = (
        steady.offered,
        steady.missed,
        steady.standing_missed,
        steady.fills_offered,
    );
    assert_eq!(counts, (4, 2, 2, 1));
    let stated = steady.json(told());
    assert_eq!(
        (&stated["fills_spared"], &stated["topped_up"]),
        (&json!(1), &json!(0))
    );
}

#[test]
fn a_full_lay_goes_on_with_new_keys_until_the_owner_evicts_and_fails_where_it_never_does() {
    let lay = |evicts_at: usize| {
        let flags = Flagged {
            evicts_at,
            ..Flagged::default()
        };
        let mut load = load(300, Compare::Whole).filling(1_000);
        let mut peer = Scripted::new(|_, _, send: &Planned| answered(send, 0, 40_000));
        let (mut tenure, ..) = ran_under(&flags, &mut load, &[Ask::Standing], &mut peer, beside());
        let keys: Vec<Vec<[u8; 32]>> = (peer.offered.iter())
            .map(|round| round.iter().map(|send| send.key).collect())
            .collect();
        assert!(!load.evicting(), "no refill stands ahead of the gets");
        let topped = tenure.phases[0].json(told())["topped_up"].clone();
        (tenure.cut, keys, topped)
    };
    let (cut, keys, topped) = lay(1);
    assert_eq!((cut, topped), (None, json!(TOP_UP)));
    let further: Vec<[u8; 32]> = (1_000..1_000 + TOP_UP).map(key_bytes).collect();
    assert_eq!((keys.len(), keys[0].len()), (2, 300));
    assert_eq!(keys[1], further);
    let (cut, keys, _) = lay(0);
    assert_eq!((cut, keys.len()), (None, 1));
    let (cut, keys, _) = lay(usize::MAX);
    let never = "lay: the owner evicted nothing behind 512 further new keys";
    assert_eq!((cut.as_deref(), keys.len()), (Some(never), 3));
}

/// The record of a life whose hits ask the four laid keys and one new key, which misses. Send `miss.0` ends as `miss.1`,
/// and the owner's counts agree with the client's until `edit`.
fn judged(
    life: Life,
    evicted: Value,
    miss: Option<(usize, End)>,
    edit: &dyn Fn(&mut Value),
) -> Result<Value, String> {
    let mut load = load(4, Compare::Whole);
    let pace = Pace::Closed;
    load.phase(Ask::Standing).unwrap();
    let mut asked: Vec<Planned> = load.phase(Ask::Hits { pace, sends: 4 }).unwrap().sends;
    let new = [given(0, Op::Get, 9, 1)];
    let new = Ask::Given {
        name: "steady",
        sends: &new,
        flood: false,
    };
    asked.extend(load.phase(new).unwrap().sends);
    let answers = asked.iter().enumerate();
    let answers: Vec<Answer> = answers
        .map(|(at, send)| match miss {
            Some((missed, end)) if at == missed => ended(send, end),
            _ if at == 4 => ended(send, End::Miss),
            _ => answered(send, 0, 50),
        })
        .collect();
    let away =
        |answer: &&Answer| answer.end_kind.missed() || matches!(answer.end_kind, End::Refused(_));
    let away = answers.iter().filter(away).count() as u64;
    let mut hits = Stated::new("hits", pace, CLASSES.len(), 1_000);
    hits.count(&asked, 0, BEGIN, &answers, false);
    let mut phases = vec![Stated::new("lay", pace, CLASSES.len(), 1_000), hits];
    let mut report = report();
    report["evicted"] = evicted;
    report["owner_refused"][1] = refusals(away);
    report["hits_hashed"][1] = json!({"tag": 1 << 20, "crc": 1 << 20});
    edit(&mut report);
    record(Map::new(), &said().of(life), &report, &mut phases, None)
}

#[test]
fn a_fresh_life_that_evicts_or_misses_a_laid_key_fails_by_the_phase_s_name() {
    let life = |life: Life, evicted: Value, miss: Option<(usize, End)>| {
        judged(life, evicted, miss, &|_| {})
    };
    let kept = life(Life::Fresh, json!([0, 0]), None).unwrap();
    let hits = &kept["phases"][1];
    assert_eq!(
        (&hits["missed"], &hits["standing_missed"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(
        (&hits["evicted"], &hits["failed"], &kept["exit"]),
        (&json!(0), &Value::Null, &json!(0))
    );
    let failed = |evicted: u64, missed: u64| {
        format!(
            "a fresh life keeps each laid key: the owner evicted {evicted} objects and {missed} gets of laid keys missed"
        )
    };
    let lay = life(Life::Fresh, json!([3, 0]), None).unwrap();
    assert_eq!(
        (&lay["phases"][0]["failed"], &lay["exit"]),
        (&json!(failed(3, 0)), &json!(1))
    );
    assert_eq!(
        (&lay["phases"][0]["evicted"], &lay["phases"][1]["failed"]),
        (&json!(3), &Value::Null)
    );
    for end in [End::Miss, End::Refused(MISSING)] {
        let missed = life(Life::Fresh, json!([0, 0]), Some((2, end))).unwrap();
        let hits = &missed["phases"][1];
        assert_eq!(
            (&hits["missed"], &hits["standing_missed"]),
            (&json!(2), &json!(1))
        );
        assert_eq!(
            (&hits["failed"], &missed["exit"]),
            (&json!(failed(0, 1)), &json!(1))
        );
    }
    let ends = [
        (End::Hit, 0),
        (End::Miss, 1),
        (End::Refused(MISSING), 1),
        (End::Refused(EXPIRED), 1),
        (End::Refused(STORAGE_PRESSURE), 0),
        (End::Refused(INTEGRITY_ERROR), 0),
        (End::Unanswered, 0),
        (End::Unlike, 0),
    ];
    for (end, count) in ends {
        let ended = life(Life::Asked, json!([0, 0]), Some((2, end))).unwrap();
        assert_eq!(ended["phases"][1]["standing_missed"], count, "{end:?}");
    }
    let asked = life(Life::Asked, json!([3, 5]), Some((2, End::Miss))).unwrap();
    assert_eq!(
        (&asked["phases"][1]["evicted"], &asked["exit"]),
        (&json!(5), &json!(0))
    );
    let unread = [
        (
            json!([0]),
            "the owner's report states no evicted for each phase",
        ),
        (
            json!([0, null]),
            "the owner's report states no count in evicted",
        ),
        (
            Value::Null,
            "the owner's report states no evicted for each phase",
        ),
    ];
    for (evicted, why) in unread {
        assert_eq!(life(Life::Fresh, evicted, None), Err(why.to_owned()));
    }
}

/// The first life fills four keys and three new ones and misses the first two. The second fills three further keys.
#[test]
fn the_life_behind_a_stop_asks_each_key_that_the_first_one_answered_and_one_gone_with_no_eviction_fails_it()
 {
    let mut load = load(4, Compare::Whole);
    let (ahead, behind) = restarted(3);
    let miss = |at: [usize; 2]| {
        move |round: usize, index: usize, send: &Planned| match send.op == Op::Get
            && at.contains(&index)
        {
            true => ended(send, End::Miss),
            false => answered(send, round as u64, 50),
        }
    };
    let asked = |peer: &Scripted<_>, round: usize| -> Vec<u64> {
        let keys = peer.offered[round].iter().map(|send| send.key);
        keys.map(|key| {
            (0..99)
                .find(|&number| key_bytes(number) == key)
                .expect("a key")
        })
        .collect()
    };
    let mut peer = Scripted::new(miss([0, 1]));
    let (tenure, ..) = ran(&mut load, &ahead, &mut peer);
    assert_eq!(tenure.cut, None);
    let names: Vec<_> = tenure.phases.iter().map(|phase| phase.name).collect();
    assert_eq!(names, ["lay", "fills", "held"]);
    assert_eq!(asked(&peer, 2), [0, 1, 2, 3, 4, 5, 6]);

    load.stopped(1);
    let mut peer = Scripted::new(miss([1, 3]));
    let (tenure, ..) = ran(&mut load, &behind, &mut peer);
    assert_eq!(
        (asked(&peer, 0), asked(&peer, 1)),
        (vec![7, 8, 9], vec![2, 3, 4, 5, 6])
    );
    let judged = |evicted: [u64; 2]| {
        let mut report = report();
        report["evicted"] = json!(evicted);
        report["owner_refused"][1] = refusals(2);
        report["hits_hashed"][1] = json!({"tag": 1 << 20, "crc": 1 << 20});
        let made = record(
            Map::new(),
            &said(),
            &report,
            &mut tenure.phases.clone(),
            None,
        );
        made.unwrap()["phases"][1]["failed"].clone()
    };
    let lost = "2 of the 5 keys that the owner answered ahead of its stop are gone, and 1 objects were evicted: the youngest of them is key 5";
    assert_eq!(judged([0, 0]), json!(lost));
    for evicted in [[1, 0], [0, 1]] {
        assert_eq!(judged(evicted), Value::Null);
    }
}

#[test]
fn the_laid_set_is_read_as_laid_until_the_owner_evicts_or_starts_warm_and_evictions_alone_make_a_volume_full()
 {
    let read = |evicted: Value, start: &str| {
        let edit = |report: &mut Value| report["start"] = json!(start);
        let made = judged(Life::Asked, evicted, None, &edit).unwrap();
        let read = [0, 1].map(|at| made["phases"][at]["set_read"].clone());
        (read, made["volume_full"].clone())
    };
    let (laid, left) = (json!("as laid"), json!("as the owner left it"));
    let both = |one: &Value| [one.clone(), one.clone()];
    assert_eq!(read(json!([0, 0]), "fresh"), (both(&laid), json!(false)));
    assert_eq!(
        read(json!([0, 2]), "fresh"),
        ([laid, left.clone()], json!(true))
    );
    assert_eq!(read(json!([2, 0]), "fresh"), (both(&left), json!(true)));
    assert_eq!(read(json!([0, 0]), "warm"), (both(&left), json!(false)));
}

#[test]
fn a_full_life_that_evicted_nothing_gives_no_figure_and_a_count_that_stands_unread_is_refused() {
    let together = "the phases of a full volume evicted nothing together";
    let failed = |evicted: Value| {
        let full = judged(Life::Full, evicted, Some((2, End::Miss)), &|_| {}).unwrap();
        let failed = [0, 1].map(|at| full["phases"][at]["failed"].clone());
        (failed, full["exit"].clone())
    };
    assert_eq!(
        failed(json!([0, 0])),
        ([Value::Null, json!(together)], json!(1))
    );
    for evicted in [json!([1, 0]), json!([0, 1])] {
        assert_eq!(failed(evicted), ([Value::Null, Value::Null], json!(0)));
    }
    let unread = judged(Life::Full, json!([1, null]), None, &|_| {});
    let why = "the owner's report states no count in evicted";
    assert_eq!(unread, Err(why.to_owned()));
}

#[test]
fn a_phase_of_fills_on_a_full_volume_evicts_or_gives_no_figure() {
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Closed;
    let fills = Ask::Fills {
        pace,
        sends: 3,
        passes: 0,
    };
    let sends = load.phase(fills).unwrap().sends;
    let answers: Vec<Answer> = sends.iter().map(|send| answered(send, 0, 50)).collect();
    let run = |life: Life, evicted: [u64; 2]| {
        let mut fills = Stated::new("fills", pace, CLASSES.len(), 1_000);
        fills.count(&sends, 0, BEGIN, &answers, false);
        let mut phases = vec![Stated::new("lay", pace, CLASSES.len(), 1_000), fills];
        let mut report = report();
        report["evicted"] = json!(evicted);
        let made = record(Map::new(), &said().of(life), &report, &mut phases, None);
        made.unwrap()["phases"][1]["failed"].clone()
    };
    let nothing = "a phase of fills on a full volume evicted nothing";
    assert_eq!(run(Life::Full, [9, 0]), json!(nothing));
    assert_eq!(run(Life::Full, [9, 1]), Value::Null);
    assert_eq!(run(Life::Asked, [9, 0]), Value::Null);
}

#[test]
fn a_refusal_behind_a_get_that_still_drains_counts_once_in_the_owner_s_sum() {
    // One get of the phase finds its key absent, and one is refused for want of a place.
    let edit = |report: &mut Value| {
        let mut counts = refusals(1);
        counts["serve_refused_peer"] = json!(1);
        counts["serve_refused_draining"] = json!(1);
        report["owner_refused"][1] = counts;
    };
    let refused = Some((2, End::Refused(STORAGE_PRESSURE)));
    let ended = judged(Life::Asked, json!([0, 0]), refused, &edit).unwrap();
    let sums = json!({"client": 2, "owner": 2, "given_up": 0});
    assert_eq!(ended["phases"][1]["turned_away"], sums);
}

#[test]
fn a_phase_whose_client_and_owner_count_other_refusals_fails_with_both_sums() {
    let hits = |miss: Option<(usize, End)>, errors: u64| {
        let edit = |report: &mut Value| report["owner_refused"][1] = refusals(errors);
        judged(Life::Asked, json!([0, 0]), miss, &edit).unwrap()["phases"][1].clone()
    };
    let parted = |client: u64, owner: u64, given_up: u64| {
        json!(format!(
            "the client was turned away {client} times and the owner counts {owner}, with {given_up} requests that the client gave up"
        ))
    };
    let missed = Some((2, End::Miss));
    let agreed = hits(missed, 2);
    let sums = json!({"client": 2, "owner": 2, "given_up": 0});
    assert_eq!(
        (&agreed["turned_away"], &agreed["failed"]),
        (&sums, &Value::Null)
    );
    assert_eq!(hits(missed, 1)["failed"], parted(2, 1, 0));
    assert_eq!(hits(missed, 3)["failed"], parted(2, 3, 0));
    let refused = hits(Some((2, End::Refused(STORAGE_PRESSURE))), 2);
    assert_eq!(refused["turned_away"], sums);

    let unanswered = Some((2, End::Unanswered));
    let given_up = hits(unanswered, 2);
    assert_eq!(
        given_up["turned_away"],
        json!({"client": 1, "owner": 2, "given_up": 1})
    );
    assert_eq!(given_up["failed"], "send 2 had no answer");
}

#[test]
fn the_drain_ahead_of_a_phase_runs_from_the_last_answer_to_the_first_send_and_states_what_stood() {
    let mut load = load(4, Compare::Whole);
    let pace = Pace::Closed;
    let lay = load.phase(Ask::Standing).unwrap().sends;
    let hits = load.phase(Ask::Hits { pace, sends: 2 }).unwrap().sends;
    let counted = |name, sends: &[Planned], begin: u64, late: [u64; 2]| {
        let mut stated = Stated::new(name, pace, CLASSES.len(), 1_000);
        let answers = sends.iter().enumerate();
        let answers: Vec<Answer> = answers
            .map(|(at, send)| answered(send, begin - BEGIN + late[at % 2], 1_000))
            .collect();
        stated.count(sends, 0, begin, &answers, false);
        stated
    };
    let mut phases = vec![
        counted("lay", &lay, BEGIN, [0, 500]),
        counted("hits", &hits, BEGIN + 9_000, [70, 40]),
    ];
    let mut report = report();
    report["hits_hashed"][1] = json!({"tag": 1 << 20, "crc": 1 << 20});
    let made = record(Map::new(), &said(), &report, &mut phases, None).unwrap();
    assert_eq!(made["phases"][0]["drain"], Value::Null);
    let drain = json!({"ns": 9_040 - 1_500, "stood": {"writes": 3}});
    assert_eq!(made["phases"][1]["drain"], drain);
}

#[test]
fn a_phase_whose_owner_hashed_fewer_bytes_than_its_hits_ask_fails_in_the_record() {
    let report = || {
        let mut report = report();
        report["owner_refused"][1] = refusals(1);
        report
    };
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let pace = Pace::Closed;
    let sends = load.phase(Ask::Hits { pace, sends: 3 }).unwrap().sends;
    let answers = [
        answered(&sends[0], 0, 30_000),
        answered(&sends[1], 0, 30_000),
        ended(&sends[2], End::Miss),
    ];
    let phases = || {
        let mut hits = Stated::new("hits", pace, CLASSES.len(), 1_000);
        hits.count(&sends, 1, BEGIN, &answers, false);
        hits.judge();
        vec![Stated::new("lay", pace, CLASSES.len(), 1_000), hits]
    };
    assert_eq!(phases()[1].hits_asked, 1_000 + 8_448);
    let made = record(Map::new(), &said(), &report(), &mut phases(), None).unwrap();
    let hashed = &made["phases"][1]["hashed"];
    assert_eq!(hashed["owner"], json!({"tag": 9_448, "crc": 9_448}));
    assert_eq!(hashed["asked"], json!({"tag": 9_448, "crc": 9_448}));
    assert_eq!(
        (&made["phases"][1]["failed"], &made["exit"]),
        (&Value::Null, &json!(0))
    );
    assert_eq!(made.get("hits_hashed"), None);
    let short = |tag: u64, crc: u64| {
        let mut report = report();
        report["hits_hashed"][1] = json!({"tag": tag, "crc": crc});
        let made = record(Map::new(), &said(), &report, &mut phases(), None).unwrap();
        (made["phases"][1]["failed"].clone(), made["exit"].clone())
    };
    let unhashed = "the owner hashed 0 bytes and summed 9448 of the 9448 that the phase's hits ask";
    assert_eq!(short(0, 9_448), (json!(unhashed), json!(1)));
    assert!(short(9_448, 9_447).0.is_string());
    assert_eq!(short(20_000, 9_448), (Value::Null, json!(0)));
    let unread: [&dyn Fn(&mut Value); 3] = [
        &|report| report["hits_hashed"] = json!([{"tag": 0, "crc": 0}]),
        &|report| report["hits_hashed"][1] = json!({"tag": 9_448}),
        &|report| report["hits_hashed"][1]["crc"] = Value::Null,
    ];
    for (at, edit) in unread.into_iter().enumerate() {
        let mut report = report();
        edit(&mut report);
        let made = record(Map::new(), &said(), &report, &mut phases(), None);
        assert!(made.is_err(), "{at}");
    }
}

#[test]
fn a_closed_lead_offers_its_refused_fills_again_ahead_of_the_counted_sends() {
    let mut load = load(4, Compare::Whole);
    let mut peer = Scripted::new(|round, index, send: &Planned| match (round, index) {
        (0, 2) => ended(send, End::Refused(STORAGE_PRESSURE)),
        _ => answered(send, 0, 90_000),
    });
    let fills = Ask::Fills {
        pace: Pace::Closed,
        sends: 2,
        passes: 1,
    };
    let (tenure, ..) = ran(&mut load, &[fills], &mut peer);
    assert_eq!(tenure.cut, None);
    let keys = |round: usize| -> Vec<[u8; 32]> {
        let sends = peer.offered[round].iter();
        sends.map(|send| send.key).collect()
    };
    assert_eq!(peer.offered.len(), 3);
    assert_eq!(keys(0), [4, 5, 6, 7].map(key_bytes));
    assert_eq!(keys(1), [6].map(key_bytes));
    assert_eq!(keys(2), [8, 9].map(key_bytes));
    let stated = &tenure.phases[0];
    assert_eq!((stated.lead, stated.offered, stated.ended), (5, 2, 2));
    assert!(stated.refused.is_empty());
    let mut refusing = Scripted::new(|round, _, send: &Planned| match round {
        0 => answered(send, 0, 90_000),
        _ => ended(send, End::Refused(STORAGE_PRESSURE)),
    });
    let (tenure, ..) = ran(&mut load, &[fills], &mut refusing);
    assert_eq!(
        tenure.cut.as_deref(),
        Some("fills: send 0, a counted fill, was refused StoragePressure")
    );
    assert_eq!(refusing.offered.len(), 2);
}

struct Gate {
    said: Arc<Mutex<Vec<String>>>,
    line: usize,
    open: usize,
}

impl phases::Peer for Gate {
    fn say(&mut self, line: Vec<u8>) {
        self.line = line.len();
        let line = String::from_utf8(line).expect("a word");
        self.said.lock().expect("the words").push(line);
    }

    fn look(&mut self, heard: usize) -> Option<usize> {
        let said = self.said.lock().expect("the words").len();
        (said <= self.open).then(|| self.line.checked_sub(heard))?
    }
}

#[test]
fn each_phase_waits_at_the_gate_under_its_own_name_and_an_ended_gate_cuts_the_run() {
    let pace = Pace::Closed;
    let mix = Ask::Mix {
        pace,
        sends: 20,
        lead: 0,
    };
    let asks = [Ask::Standing, mix, Ask::Hits { pace, sends: 4 }];
    let gated = |open: usize| {
        let said = Arc::new(Mutex::new(Vec::new()));
        let gate = Gate {
            said: Arc::clone(&said),
            line: 0,
            open,
        };
        let mut step = Step::apart(gate).expect("a gate");
        let mut load = load(4, Compare::Whole);
        let mut peer = Scripted::new(|_, _, send: &Planned| answered(send, 0, 40_000));
        let beside = Beside {
            step: Some(&mut step),
            ..beside()
        };
        let (tenure, _, stopped) = ran_beside(&mut load, &asks, &mut peer, beside);
        let said = said.lock().expect("the words").clone();
        (tenure.cut, said, peer.offered.len(), stopped)
    };
    let (cut, said, offered, _) = gated(usize::MAX);
    assert_eq!(cut, None);
    assert_eq!(said, ["lay\n", "mix\n", "refill\n", "hits\n"]);
    assert_eq!(offered, 4);
    let (cut, said, offered, stopped) = gated(1);
    assert_eq!(cut.as_deref(), Some("mix: the gate: step"));
    assert_eq!(said, ["lay\n", "mix\n"]);
    assert_eq!(offered, 1);
    assert!(stopped);
}

struct Together<P> {
    peer: P,
    offers: Arc<AtomicUsize>,
    rounds: usize,
}

impl<P: Peer> Peer for Together<P> {
    fn bound(&mut self, bound: Bound) {
        self.peer.bound(bound);
    }

    fn ready(&mut self) -> Result<bool, String> {
        self.peer.ready()
    }

    fn offer_from(&mut self, sends: &[Planned], begins: Begins<'_>) -> Result<u64, String> {
        self.rounds += 1;
        self.offers.fetch_add(1, Ordering::SeqCst);
        self.peer.offer_from(sends, begins)
    }

    fn take(&mut self, into: &mut Vec<Answer>) -> Result<bool, String> {
        let all = self.offers.load(Ordering::SeqCst) >= 3 * self.rounds;
        Ok(all && self.peer.take(into)?)
    }

    fn most(&self) -> (u32, u32, u32) {
        self.peer.most()
    }
}

#[test]
fn one_phase_runs_over_three_lives_at_once_behind_one_gate_and_each_keeps_its_own_answers() {
    let (said, offers) = (Arc::default(), Arc::new(AtomicUsize::new(0)));
    let gate = Gate {
        said: Arc::clone(&said),
        line: 0,
        open: usize::MAX,
    };
    let mut step = Step::apart(gate).expect("a gate");
    let flags: [Flagged; 3] = std::array::from_fn(|_| Flagged::default());
    let keys = [4, 6, 8];
    let mut loads = keys.map(|keys| load(keys, Compare::Whole));
    let mut peers = [10_000, 20_000, 30_000].map(|took| Together {
        peer: Scripted::new(move |_, _, send: &Planned| answered(send, 0, took)),
        offers: Arc::clone(&offers),
        rounds: 0,
    });
    let from = std::time::Instant::now();
    let waits = Waits {
        clock: &|| u64::try_from(from.elapsed().as_nanos()).ok(),
        wait_ns: 10_000_000_000,
    };
    let mut lives = Vec::new();
    for ((flags, peer), load) in flags.iter().zip(&mut peers).zip(&mut loads) {
        flags.live.store(true, Ordering::SeqCst);
        lives.push(Running {
            flags,
            ended: &|| Ok(()),
            peer,
            load,
            answers: None,
            phases: Vec::new(),
        });
    }
    let mut gate = (Some(&mut step), u64::MAX);
    let pace = Pace::Closed;
    let asks = [Ask::Standing, Ask::Hits { pace, sends: 5 }];
    assert_eq!(phased(&mut lives, &asks, &waits, &mut gate), Ok(()));
    assert_eq!(*said.lock().expect("the words"), ["lay\n", "hits\n"]);
    let ended = lives.iter().map(|life| {
        let of = |phase: &Stated| (phase.name, phase.offered, phase.ended);
        life.phases.iter().map(of).collect::<Vec<_>>()
    });
    let expected = keys.map(|keys| vec![("lay", keys, keys), ("hits", 5, 5)]);
    assert_eq!(ended.collect::<Vec<_>>(), expected);
    drop(lives);
    for (flags, peer) in flags.iter().zip(&peers) {
        let phases = flags.phases.lock().expect("the phases").clone();
        assert_eq!(phases, [1, 0, 2, 0]);
        assert_eq!(peer.peer.offered.len(), 2);
    }
}

#[test]
fn a_phase_over_two_lives_refills_the_one_that_evicts_and_states_the_one_whose_owner_ended() {
    let flags: [Flagged; 2] = std::array::from_fn(|_| Flagged::default());
    let mut loads = [(); 2].map(|()| load(4, Compare::Whole));
    let mut peers =
        [(); 2].map(|()| Scripted::new(|_, _, send: &Planned| answered(send, 0, 40_000)));
    let over = AtomicBool::new(false);
    let ended = || match over.load(Ordering::SeqCst) {
        true => Err("the owner's life ended".to_owned()),
        false => Ok(()),
    };
    let waits = Waits {
        clock: &clock,
        wait_ns: 2_000_000_000,
    };
    let ends: [super::loads::Ended<'_>; 2] = [&ended, &|| Ok(())];
    let mut lives = Vec::new();
    for (((flags, peer), load), ended) in (flags.iter().zip(&mut peers)).zip(&mut loads).zip(ends) {
        flags.live.store(true, Ordering::SeqCst);
        lives.push(Running {
            flags,
            ended,
            peer,
            load,
            answers: None,
            phases: Vec::new(),
        });
    }
    let (pace, mut gate) = (Pace::Closed, (None, u64::MAX));
    let hits = Ask::Hits { pace, sends: 3 };
    let fills = Ask::Fills {
        pace,
        sends: 2,
        passes: 0,
    };
    phase(&mut lives, Ask::Standing, &waits, &mut gate).expect("both lay");
    phase(&mut lives[1..], fills, &waits, &mut gate).expect("the second fills");
    phase(&mut lives, hits, &waits, &mut gate).expect("both hit");
    let names = |life: &Running<'_, _, _>| {
        let names = life.phases.iter().map(|phase: &Stated| phase.name);
        names.collect::<Vec<_>>()
    };
    assert_eq!(names(&lives[0]), ["lay", "hits"]);
    assert_eq!(names(&lives[1]), ["lay", "fills", "refill", "hits"]);
    over.store(true, Ordering::SeqCst);
    let ran = phase(&mut lives, hits, &waits, &mut gate);
    assert_eq!(ran, Err("the owner's life ended".to_owned()));
    let last = lives
        .iter()
        .map(|life| life.phases.last().map(|phase| phase.ended));
    assert_eq!(last.collect::<Vec<_>>(), [Some(0), Some(3)]);
}

struct Timed<P> {
    peer: P,
    earliest: Option<u64>,
    begins: Vec<u64>,
}

impl<P: Peer> Peer for Timed<P> {
    fn bound(&mut self, bound: Bound) {
        self.peer.bound(bound);
    }

    fn ready(&mut self) -> Result<bool, String> {
        self.peer.ready()
    }

    fn offer_from(&mut self, sends: &[Planned], begins: Begins<'_>) -> Result<u64, String> {
        let earliest = self.earliest.ok_or("the peer takes no phase")?;
        std::thread::sleep(std::time::Duration::from_nanos(earliest));
        self.begins.push(begins(earliest));
        self.peer.offer(sends)
    }

    fn take(&mut self, into: &mut Vec<Answer>) -> Result<bool, String> {
        self.peer.take(into)
    }

    fn most(&self) -> (u32, u32, u32) {
        self.peer.most()
    }
}

/// Several owners play one tape. Where two of them begin together, each large read of one meets the same one of the
/// other.
#[test]
fn the_lives_of_a_paced_phase_begin_50_ms_and_a_share_of_a_gap_apart_and_those_of_a_closed_one_together()
 {
    let begun = |pace: Pace, earliest: [Option<u64>; 3]| {
        let flags: [Flagged; 3] = std::array::from_fn(|_| Flagged::default());
        let mut loads = [(); 3].map(|()| load(4, Compare::Whole));
        let mut peers = [(); 3].map(|()| Timed {
            peer: Scripted::new(|_, _, send: &Planned| answered(send, 0, 40_000)),
            earliest: Some(0),
            begins: Vec::new(),
        });
        let waits = Waits {
            clock: &clock,
            wait_ns: 2_000_000_000,
        };
        let mut gate = (None, u64::MAX);
        let mut lives = Vec::new();
        for ((flags, peer), load) in flags.iter().zip(&mut peers).zip(&mut loads) {
            lives.push(Running {
                flags,
                ended: &|| Ok(()),
                peer,
                load,
                answers: None,
                phases: Vec::new(),
            });
        }
        phase(&mut lives, Ask::Standing, &waits, &mut gate).expect("each lays");
        for (life, earliest) in lives.iter_mut().zip(earliest) {
            life.peer.earliest = earliest;
            life.peer.begins.clear();
        }
        let ran = phase(&mut lives, Ask::Hits { pace, sends: 4 }, &waits, &mut gate);
        drop(lives);
        (ran, peers.map(|peer| peer.begins))
    };
    let earliest = [1_000_000, 30_000_000, 2_000_000];
    let (ran, begins) = begun(Pace::Closed, earliest.map(Some));
    assert_eq!(ran, Ok(()));
    assert_eq!(begins, [[30_000_000]; 3]);
    // Half of 70,100 a second is a send each 28,530.67 ns: 1,753 gaps are the first whole count past 50 ms.
    let (ran, begins) = begun(Pace::Half(70_100), earliest.map(Some));
    assert_eq!(ran, Ok(()));
    assert_eq!(begins, [[30_000_000], [80_023_775], [130_047_551]]);
    let (ran, begins) = begun(Pace::Closed, [Some(1_000_000), None, Some(2_000_000)]);
    assert_eq!(ran, Err("the peer takes no phase".to_owned()));
    assert_eq!(
        begins.map(|begins| begins.len()),
        [1, 0, 1],
        "a life that takes no phase holds no other one back"
    );
}

fn row_of(words: [u64; 5], own: u32, tail: [u8; 4], wrote: u64) -> Vec<u8> {
    let words = words.into_iter().flat_map(u64::to_le_bytes);
    let first = words.chain(own.to_le_bytes()).chain(tail);
    first.chain(wrote.to_le_bytes()).collect()
}

/// The script's `wrote` lies 700 ns ahead of `sent`, and a refused send carries 0. A row that repeats `sent` in its last 8 bytes fails this case.
#[test]
fn each_phase_s_answers_stand_in_a_file_of_56_byte_rows_that_the_record_names() {
    let scratch = Scratch::new();
    let mut load = load(4, Compare::Whole);
    let mut peer = Scripted::new(|round, index, send: &Planned| match (round, index) {
        (0, 1) => Answer {
            own: u64::MAX,
            wrote: 0,
            ..ended(send, End::Refused(STORAGE_PRESSURE))
        },
        _ => Answer {
            wrote: BEGIN + send.at - 700,
            ..answered(send, 0, 90_000)
        },
    });
    let hits = Ask::Hits {
        pace: Pace::Half(2_000),
        sends: 2,
    };
    let beside = Beside {
        answers: Some(scratch.path()),
        ..beside()
    };
    let (mut tenure, ..) = ran_beside(&mut load, &[Ask::Standing, hits], &mut peer, beside);
    assert_eq!(tenure.cut, None);
    let lay = std::fs::read(scratch.path().join("cell-answers-1-lay")).expect("the lay's file");
    assert_eq!((ROW, lay.len()), (56, 5 * 56));
    let stored = |key: u64, class: u8| {
        let instants = [BEGIN, BEGIN, BEGIN + 10, BEGIN + 90_000, key];
        row_of(instants, 0, [class, 1, 2, 0], BEGIN - 700)
    };
    assert_eq!(lay[..56], stored(0, 0));
    let refused = [BEGIN, BEGIN, 0, BEGIN + 50, 1];
    assert_eq!(lay[56..112], row_of(refused, u32::MAX, [1, 1, 3, 9], 0));
    assert_eq!(lay[224..], stored(1, 1));
    let got = std::fs::read(scratch.path().join("cell-answers-2-hits")).expect("the hits' file");
    assert_eq!(got.len(), 2 * 56);
    let due = BEGIN + 1_000_000;
    let second = [due, due, 0, due + 90_000, 1];
    assert_eq!(got[56..], row_of(second, 0, [1, 0, 0, 0], due - 700));
    let made = record(Map::new(), &said(), &report(), &mut tenure.phases, None).unwrap();
    assert_eq!(
        made["phases"][0]["answers"],
        json!({"file": "cell-answers-1-lay", "rows": 5, "row_bytes": 56, "begin_ns": BEGIN})
    );
    assert_eq!(made["phases"][1]["answers"]["rows"], 2);
    assert_eq!(
        made["phases"][1]["thread"],
        json!({"busy_ns": 900, "own_ns": 100, "left_out": {"over_shortest_ns": 30}})
    );
    assert_eq!(
        (&made["phases"][1]["begin_ns"], &made["phases"][1]["end_ns"]),
        (&json!(BEGIN), &json!(due + 90_000))
    );
}

#[test]
fn the_gets_ask_the_youngest_keys_alone_and_a_phase_s_name_holds_its_letters() {
    let mut young = load(16, Compare::Whole)
        .youngest(4)
        .expect("four young keys");
    young.phase(Ask::Standing).unwrap();
    let pace = Pace::Closed;
    let hits = young.phase(Ask::Hits { pace, sends: 6 }).unwrap().sends;
    let asked: Vec<[u8; 32]> = hits.iter().map(|send| send.key).collect();
    assert_eq!(asked, [12, 13, 14, 15, 12, 13].map(key_bytes));
    for keys in [0, 17] {
        assert!(load(16, Compare::Whole).youngest(keys).is_err(), "{keys}");
    }
    let mut load = load(4, Compare::Whole);
    load.phase(Ask::Standing).unwrap();
    let sends = [given(0, Op::Get, 1, 1)];
    for name in [
        "",
        "../steady",
        "Steady",
        "a-name-of-more-than-thirty-two-letters",
    ] {
        let sends = &sends;
        assert!(
            load.phase(Ask::Given {
                name,
                sends,
                flood: false
            })
            .is_err(),
            "{name}"
        );
    }
    let name = "steady-2";
    assert!(
        load.phase(Ask::Given {
            name,
            sends: &sends,
            flood: false,
        })
        .is_ok()
    );
}

#[test]
fn a_fill_behind_a_get_is_late_from_the_get_s_miss_and_stays_unsent_where_the_get_did_not_miss() {
    let rows = [given(0, Op::Get, 9, 1), given(0, Op::Fill, 9, 1)];
    let steady = Ask::Given {
        name: "steady",
        sends: &rows,
        flood: false,
    };
    let run = |get: End, fill: &(dyn Fn(&Planned) -> Answer + Sync)| {
        let mut peer = Scripted::new(|round, index, send: &Planned| match (round, index) {
            (1, 0) => Answer {
                end_kind: get,
                ..answered(send, 0, 2_000_000)
            },
            (1, _) => fill(send),
            _ => answered(send, 0, 40_000),
        });
        let mut load = load(4, Compare::Whole);
        let (mut tenure, ..) = ran(&mut load, &[Ask::Standing, steady], &mut peer);
        assert!(peer.offered[1][1].behind && !peer.offered[1][0].behind);
        (tenure.cut, tenure.phases.remove(1))
    };
    let unsent = |send: &Planned| Answer {
        sent: 0,
        first_data: 0,
        end: 0,
        end_kind: End::Unsent,
        ..answered(send, 0, 0)
    };
    for miss in [End::Miss, End::Refused(MISSING)] {
        let (cut, mut timely) = run(miss, &|send| answered(send, 2_001_000, 40_000));
        assert_eq!((cut, timely.late, timely.missed), (None, 0, 1));
        assert_eq!((timely.offered, timely.fills_offered), (2, 1));
        assert_eq!(timely.fills[1].quantile(1_000), Some(2_041_000));
    }
    let (cut, late) = run(End::Miss, &|send| answered(send, 2_001_001, 40_000));
    let failed = "1 of 2 sends began more than 1000 ns behind their planned instants";
    assert_eq!(
        (cut, late.late, late.failed.as_deref()),
        (None, 1, Some(failed))
    );
    let contradicts = "steady: the peer's answer to send 1 contradicts the send";
    let (cut, _) = run(End::Miss, &|send| answered(send, 1_999_999, 40_000));
    assert_eq!(cut.as_deref(), Some(contradicts));
    let (cut, _) = run(End::Hit, &|send| answered(send, 2_001_000, 40_000));
    assert_eq!(cut.as_deref(), Some(contradicts));

    let (cut, hit) = run(End::Hit, &unsent);
    assert_eq!((cut, hit.offered, hit.fills_offered), (None, 1, 0));
    let (cut, _) = run(End::Miss, &unsent);
    assert_eq!(cut.as_deref(), Some("steady: the peer left send 1 out"));
}

#[test]
fn a_flood_fails_below_99_late_gets_in_100_behind_its_head_and_a_tape_s_sections_run_with_no_refill_between()
 {
    let rows: Vec<Row> = (0..1_001)
        .map(|at| match at {
            50 => given(at * 10, Op::Fill, 9, 1),
            _ => given(at * 10, Op::Get, at % 4, 1),
        })
        .collect();
    let run = |timely: usize| {
        let mut load = load_of(4, Compare::Whole, 1_000_000);
        let mut peer = Scripted::new(|round, index, send: &Planned| match round {
            1 if index >= timely => answered(send, 1_000_000, 40_000),
            _ => answered(send, 999_999, 40_000),
        });
        let mix = Ask::Given {
            name: "steady",
            sends: &rows,
            flood: true,
        };
        let hits = Ask::Hits {
            pace: Pace::Closed,
            sends: 4,
        };
        let (mut tenure, ..) = ran(&mut load, &[Ask::Standing, mix, hits], &mut peer);
        let names: Vec<_> = tenure.phases.iter().map(|phase| phase.name).collect();
        let pace = tenure.phases[1].json(told())["pace"].clone();
        let failed = tenure.phases[1].failed.clone();
        (tenure.cut, failed, names, pace)
    };
    let late = |run: (Option<String>, Option<String>, Vec<&str>, Value)| {
        assert_eq!((run.0, run.3), (None, json!("flood")));
        assert_eq!(run.2, ["lay", "steady", "hits"]);
        run.1
    };
    assert_eq!(late(run(110)), None);
    assert_eq!(late(run(0)), None);
    assert_eq!(
        late(run(111)).as_deref(),
        Some(
            "890 of 900 gets and 0 of 0 fills of a flood began late behind its head, fewer than 99 in 100 of either; of the class that carries its bytes 445 of 450, and it lasted 11040000 ns for a tape of 10000000"
        )
    );
}

/// The tape's last instant is 10.010 s, so a tenth over it is 11.011 s: the last large fill, one second late, ends
/// there behind 1 ms of its own.
#[test]
fn a_flood_of_fills_stands_where_the_large_ones_alone_wait_and_the_phase_outlasts_its_tape_by_a_tenth()
 {
    let rows: Vec<Row> = (0..1_002)
        .map(|at| given(at * 10_000, Op::Fill, 100 + at, 1))
        .collect();
    let run = |small: u64, large: u64, timely: usize, took: u64| {
        let mut load = load_of(4, Compare::Whole, 1_000_000);
        let mut peer = Scripted::new(|round, index, send: &Planned| match (round, send.class) {
            (1, 1) if index >= timely => answered(send, large, took),
            (1, 0) => answered(send, small, took),
            _ => answered(send, 0, took),
        });
        let (name, sends, flood) = ("steady", &rows[..], true);
        let steady = Ask::Given { name, sends, flood };
        let (mut tenure, ..) = ran(&mut load, &[Ask::Standing, steady], &mut peer);
        let failed = tenure.phases[1].failed.is_some();
        let stated = tenure.phases[1].json(told())["flood_late"].clone();
        (failed, stated["sign"].clone(), stated["by_class"].clone())
    };
    let (second, ms) = (1_000_000_000, 1_000_000);
    // Behind the head of 8 s stand the rows from 801 on: 100 small and 101 large.
    let stood = |sign: &str, by: Value| (false, json!(sign), by);
    let fell = |by: Value| (true, Value::Null, by);
    let apart = json!([[0, 100], [101, 101]]);
    assert_eq!(
        run(0, second, 0, ms),
        stood("carrying class", apart.clone())
    );
    assert_eq!(
        run(0, second, 0, ms - 1),
        fell(apart),
        "one nanosecond short"
    );
    let one = json!([[0, 100], [100, 101]]);
    assert_eq!(run(0, second, 802, ms), stood("carrying class", one));
    let two = json!([[0, 100], [99, 101]]);
    assert_eq!(run(0, second, 804, ms), fell(two), "98 in 100 large ones");
    let all = json!([[100, 100], [101, 101]]);
    assert_eq!(run(ms, ms, 0, ms), stood("all sends", all));
    let small = json!([[100, 100], [0, 101]]);
    assert_eq!(run(second, 0, 0, ms), fell(small), "the small ones alone");
}

#[test]
fn a_fill_behind_a_miss_is_late_from_the_miss_s_answer_and_no_refill_follows_a_given_phase() {
    let rows = [given(250, Op::Get, 9, 1), given(250, Op::Fill, 9, 1)];
    let run = |miss: End, behind: u64| {
        let mut load = load(4, Compare::Whole);
        let mut peer = Scripted::new(|round, index, send: &Planned| match (round, index) {
            (1, 0) => Answer {
                end: BEGIN + send.at + 40_000,
                ..ended(send, miss)
            },
            (1, 1) => answered(send, 40_000 + behind, 90_000),
            _ => answered(send, 0, 40_000),
        });
        let sends = &rows;
        let (name, flood) = ("steady", false);
        let steady = Ask::Given { name, sends, flood };
        let hits = Ask::Hits {
            pace: Pace::Closed,
            sends: 4,
        };
        let (mut tenure, ..) = ran(&mut load, &[Ask::Standing, steady, hits], &mut peer);
        let names: Vec<_> = tenure.phases.iter().map(|phase| phase.name).collect();
        assert_eq!((tenure.cut, names), (None, vec!["lay", "steady", "hits"]));
        let steady = &mut tenure.phases[1];
        (steady.late, steady.fills[1].quantile(1_000))
    };
    assert_eq!(run(End::Miss, 1_000), (0, Some(131_000)));
    assert_eq!(run(End::Refused(MISSING), 1_000), (0, Some(131_000)));
    assert_eq!(run(End::Miss, 1_001), (1, Some(131_001)));
}

#[test]
fn a_flood_whose_fills_alone_wait_reads_the_fills_due_behind_eight_seconds() {
    let rows: Vec<Row> = (0..200)
        .map(|at: u64| match at % 2 {
            0 => given(at * 50_000, Op::Get, 1, 1),
            _ => given(at * 50_000, Op::Fill, 100 + at, 1),
        })
        .collect();
    let mut load = load_of(4, Compare::Whole, 1_000_000);
    let mut peer = Scripted::new(|round, _, send: &Planned| {
        let waits = round == 1 && send.op == Op::Fill && send.at > 8_000_000_000;
        answered(send, if waits { 1_000_000 } else { 999_999 }, 40_000)
    });
    let mix = Ask::Given {
        name: "steady",
        sends: &rows,
        flood: true,
    };
    let (tenure, ..) = ran(&mut load, &[Ask::Standing, mix], &mut peer);
    assert_eq!(tenure.cut, None);
    assert_eq!(tenure.phases[1].flood, [(0, 19), (20, 20)]);
}
