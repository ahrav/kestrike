//! The cases of a fill's arrival in fragments, over the simulated drive and the timed loop.

use std::cell::Cell;
use std::num::NonZeroUsize;

use super::arrival::{
    AT, AT_LANDING, AT_OFFER, Arrival, FRAGMENT, IN_TURN, LIES, PACED, Step, Turn, Word, paced,
    packets,
};
use super::ops::{BLOCK, BLOCKS, Class, Local, Op, Ops, Outcome, Pool, Request};
use super::owner::{BUFFER_BYTES, Cut, Shape, Storages, open, stop};
use super::owner_tests::Scratch;
use super::shape::Record;
use super::sim::Sim;
use super::timed::{Bounds, Ends, Mode, Row, Sample, counted};
use crate::storage::IO_UNIT;
use crate::storage::record::header_bytes;
use crate::storage::test_platform::TestPlatform;

const SEED: u64 = 6;
/// The sealed workload's four sizes, metadata and body.
const SEALED: [Class; 4] = [
    Class {
        metadata: 48,
        body: 8192,
    },
    Class {
        metadata: 48,
        body: 15_743,
    },
    Class {
        metadata: 48,
        body: 241_011,
    },
    Class {
        metadata: 0,
        body: 8076,
    },
];
const LARGE: usize = 2;
const STRIDE: usize = BUFFER_BYTES as usize;
const RUN: usize = 8 * BLOCKS * BLOCK;
const COMMAND: u32 = 131_072;
const WIDE: Turn = Turn {
    fragments: 32,
    copy_bytes: 33 * FRAGMENT,
    jobs: 64,
    threaded: false,
    edged: [true, true],
};

fn shape(classes: &[Class], buffer_bytes: u32) -> Shape {
    let text = format!(
        r#"{{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":{buffer_bytes},"table_depth":8,"metadata_commands":1}}"#
    );
    let record = Record::parse(text.as_bytes()).unwrap();
    let packets = packets(classes, RUN).unwrap();
    Shape {
        bytes: 64 << 20,
        keys: 24,
        classes: classes.to_vec(),
        concurrency: 2,
        record: Some(Record::lending(Some(record), 2, packets)),
        cpus: None,
    }
}

fn pool(classes: &[Class], turn: Turn, us: u64) -> Pool {
    let longest = classes.iter().map(Class::staged).max().unwrap();
    let mut pool = Pool::drawn(SEED, longest, RUN).unwrap();
    pool.arrival = Some(Arrival::laid(&pool, classes, STRIDE, turn, us).unwrap());
    pool
}

fn arrival(pool: &Pool) -> &Arrival {
    pool.arrival.as_ref().unwrap()
}

fn object(pool: &Pool, key: u64, len: usize) -> Vec<u8> {
    let slice = pool.slice(key, 1, len).unwrap();
    let mut bytes = Vec::with_capacity(len);
    while bytes.len() < len {
        let piece = slice.piece(pool, bytes.len());
        assert!(!piece.is_empty(), "the slice holds {len} bytes");
        bytes.extend_from_slice(piece);
    }
    bytes
}

fn row(op: Op, key: u64, class: usize) -> Row {
    let request = Request {
        op,
        key,
        version: 1,
        class,
    };
    Row {
        offset_us: None,
        request,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Start(Op),
    /// The reading the loop handed, and the instant the operation begins at.
    Begins(u64, u64),
    Turn(u64),
    Poll,
    /// The fragments the settle checked, and the fills that passed their last check in it.
    Settle(u64, u64),
}

/// Forwards to `ops` and keeps the order of its calls.
struct Traced<'o, O> {
    ops: &'o mut O,
    arrival: &'o Arrival,
    calls: Vec<Call>,
}

impl<O: Ops> Ops for Traced<'_, O> {
    fn prepare(&mut self, request: Request) {
        self.ops.prepare(request);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.calls.push(Call::Start(request.op));
        self.ops.start(id, request)
    }

    fn begins(&mut self, id: u64, at_us: u64) -> u64 {
        let begins_us = self.ops.begins(id, at_us);
        self.calls.push(Call::Begins(at_us, begins_us));
        begins_us
    }

    fn turn(&mut self, at_us: u64) {
        self.calls.push(Call::Turn(at_us));
        self.ops.turn(at_us);
    }

    fn poll(&mut self) {
        self.calls.push(Call::Poll);
        self.ops.poll();
    }

    fn found(&self) -> bool {
        self.ops.found()
    }

    fn failed(&self) -> Option<String> {
        self.ops.failed()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let before = self.arrival.counts();
        self.ops.settle(ended);
        let after = self.arrival.counts();
        let checked = after.fragments - before.fragments;
        self.calls
            .push(Call::Settle(checked, after.bodies - before.bodies));
    }
}

/// Runs `rows` as one closed section with one request in flight, on a clock that reads `first_us` and `read_us` more at each later reading.
fn drive(ops: &mut impl Ops, classes: &[Class], rows: &[Row], clock: (u64, u64)) -> Vec<Sample> {
    flown(ops, classes, rows, clock, NonZeroUsize::MIN)
}

/// Runs `rows` as [`drive`] does, with up to `slots` requests in flight.
fn flown(
    ops: &mut impl Ops,
    classes: &[Class],
    rows: &[Row],
    (first_us, read_us): (u64, u64),
    slots: NonZeroUsize,
) -> Vec<Sample> {
    let now = Cell::new(first_us - read_us);
    let mut clock = || {
        now.set(now.get() + read_us);
        Some(now.get())
    };
    let bounds = Bounds {
        concurrency: slots,
        cut_us: first_us + read_us * 1_000_000,
        cut: "limit",
        phase: "load",
        filling: false,
        ends: Ends::AtPoll,
    };
    let mut samples = Vec::new();
    let mut take = |sample| {
        samples.push(sample);
        Ok::<(), Cut>(())
    };
    let mode = Mode::Closed;
    let ran = counted(ops, &mut clock, (rows, classes), mode, bounds, &mut take);
    ran.map(drop).unwrap_or_else(|cut| panic!("{}", cut.what));
    samples
}

/// Opens a tenure over a simulated drive for `$classes` and runs `$body` with a `Local` over it whose pool carries an arrival of `$turn` and `$us`.
macro_rules! over {
    ($classes:expr, $turn:expr, $us:expr, |$ops:ident, $pool:ident| $body:block) => {
        over!(
            $classes,
            $turn,
            $us,
            (BUFFER_BYTES, false, None),
            |$ops, $pool, _control| $body
        )
    };
    ($classes:expr, $turn:expr, $us:expr, ($buffer:expr, $unlisted:expr, $recovery:expr), |$ops:ident, $pool:ident, $control:ident| $body:block) => {{
        let scratch = Scratch::new();
        let shape = shape($classes, $buffer);
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape.bytes);
        rig.unlisted = $unlisted;
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let $control = rig.control().cloned().expect("an attached drive");
        let $pool = pool($classes, $turn, $us);
        let mut $ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
        $ops.pool = Some(&$pool);
        $ops.lay(&arena, $recovery).unwrap();
        let out = $body;
        drop($ops);
        stop(&mut rig, tenure).unwrap();
        out
    }};
}
#[test]
fn a_body_of_241011_bytes_stands_ready_as_30_fragments_and_each_sealed_size_reads_back_byte_for_byte()
 {
    let front = header_bytes(1, FRAGMENT as u64) as usize;
    let classes = [
        SEALED[0],
        SEALED[1],
        SEALED[2],
        SEALED[3],
        Class {
            metadata: 0,
            body: 1_000,
        },
        Class {
            metadata: 0,
            body: FRAGMENT - front,
        },
    ];
    over!(
        &classes,
        WIDE,
        0,
        (COMMAND, false, None),
        |ops, pool, _control| {
            ops.keep_hits = true;
            let expected = [
                (2, 1, 1),
                (2, 1, 1),
                (30, 2, 2),
                (1, 1, 0),
                (1, 1, 0),
                (1, 1, 0),
            ];
            for (class, (fragments, commands, lists)) in expected.into_iter().enumerate() {
                let key = class as u64 + 1;
                let len = classes[class].staged();
                let slice = pool.slice(key, 1, len).unwrap();
                let arrived = arrival(&pool).fragments(ops.lent(), class, &slice);
                assert_eq!(arrived.len(), fragments, "class {class}");
                let before = (arrival(&pool).counts(), ops.written().commands);
                let rows = [row(Op::Fill, key, class), row(Op::Get, key, class)];
                let samples = drive(&mut ops, &classes, &rows, (1_000, 1));
                let outcomes: Vec<Outcome> = samples.iter().map(|sample| sample.outcome).collect();
                assert_eq!(outcomes, [Outcome::Acked, Outcome::Hit], "class {class}");
                let counts = arrival(&pool).counts();
                let checked = (
                    counts.bodies - before.0.bodies,
                    counts.fragments - before.0.fragments,
                );
                assert_eq!(checked, (1, fragments as u64), "class {class}");
                let sent = (
                    ops.written().commands - before.1,
                    counts.lists - before.0.lists,
                );
                assert_eq!(sent, (commands, lists), "class {class}");
                let read = ops.verified.take().expect("the get's bytes");
                assert!(read.bytes == arrived.concat(), "class {class}");
                assert!(read.bytes == object(&pool, key, len), "class {class}");
            }
            let counts = arrival(&pool).counts();
            assert_eq!((counts.mismatched, counts.ahead), (0, 0));
            assert_eq!((counts.copied, counts.unlisted), (0, 3));
        }
    );
}
/// A checksum folded when the arena is laid, a turn that checks past its bound, a check ahead of the fill's start and a fill handed to the storage ahead of its last check each give another order of calls.
#[test]
fn a_fill_starts_at_its_offer_and_each_turn_behind_it_checks_up_to_its_bound_once_each() {
    let turn = Turn {
        fragments: 4,
        ..WIDE
    };
    over!(&SEALED, turn, 0, |ops, pool| {
        let mut traced = Traced {
            ops: &mut ops,
            arrival: arrival(&pool),
            calls: Vec::new(),
        };
        // The loop reads 1,000, then 1,200 ahead of the row and 1,400 ahead of its start, and 400 more ahead of each poll from 1,600 on.
        let rows = [row(Op::Fill, 7, LARGE)];
        let samples = drive(&mut traced, &SEALED, &rows, (1_000, 200));
        assert_eq!(samples.len(), 1);
        let Sample {
            intended_us,
            start_us,
            outcome,
            ..
        } = samples[0];
        assert_eq!(
            (intended_us, start_us, outcome),
            (1_400, 1_400, Outcome::Acked)
        );
        let mut expected = vec![Call::Start(Op::Fill), Call::Begins(1_400, 1_400)];
        // Thirty fragments at four a turn: seven turns of four, and the last two in the eighth.
        for turn in 0..7 {
            expected.extend([
                Call::Turn(1_600 + 400 * turn),
                Call::Poll,
                Call::Settle(4, 0),
            ]);
        }
        expected.extend([Call::Turn(4_400), Call::Poll, Call::Settle(2, 1)]);
        let (arrived, rest) = traced.calls.split_at(expected.len());
        assert_eq!(arrived, expected);
        let later = |call: &Call| matches!(call, Call::Turn(_) | Call::Poll | Call::Settle(0, 0));
        assert!(rest.iter().all(later), "{rest:?}");
        let counts = arrival(&pool).counts();
        let counted = (counts.bodies, counts.fragments, counts.ahead);
        assert_eq!(counted, (1, 30, 0));
    });
}

#[test]
fn a_turn_copies_no_more_than_its_copy_bytes() {
    const TWO_EXTENTS: [Class; 1] = [Class {
        metadata: 0,
        body: 300_000,
    }];
    let settles = |copy_bytes: usize| {
        let turn = Turn { copy_bytes, ..WIDE };
        over!(&TWO_EXTENTS, turn, 0, |ops, pool| {
            let mut traced = Traced {
                ops: &mut ops,
                arrival: arrival(&pool),
                calls: Vec::new(),
            };
            let rows = [row(Op::Fill, 7, 0)];
            let samples = drive(&mut traced, &TWO_EXTENTS, &rows, (1_000, 200));
            assert_eq!(samples[0].outcome, Outcome::Acked);
            let counts = arrival(&pool).counts();
            assert_eq!((counts.fragments, counts.copied, counts.lists), (37, 1, 0));
            let passed = |call: &Call| matches!(call, Call::Settle(_, 1));
            let passed = traced.calls.iter().position(passed).expect("a last check");
            let settle = |call: &&Call| matches!(call, Call::Settle(..));
            traced.calls[passed..].iter().filter(settle).count()
        })
    };
    let (narrow, wide) = (settles(FRAGMENT), settles(37 * FRAGMENT));
    assert!(narrow >= 36, "one fragment a turn: {narrow} turns");
    assert!(wide < 36, "thirty-seven fragments a turn: {wide} turns");
}
fn turns(ops: &mut impl Ops, from_us: u64, count: u64) -> Vec<(u64, Outcome)> {
    let mut ended = Vec::new();
    for turn in 0..count {
        ops.turn(from_us + turn);
        ops.poll();
        ops.settle(&mut ended);
    }
    ended
}

#[test]
fn a_first_fragment_s_buffer_takes_no_later_fill_s_header_ahead_of_its_command_s_end() {
    let classes = [SEALED[1]];
    over!(
        &classes,
        WIDE,
        0,
        (BUFFER_BYTES, false, None),
        |ops, pool, control| {
            ops.keep_hits = true;
            let len = classes[0].staged();
            let place = |key: u64| pool.slice(key, 1, len).unwrap().place();
            let twin = (2..100_000).find(|&key| place(key) == place(1));
            let twin = twin.expect("a second key of the first key's place");
            let front = header_bytes(len as u64, FRAGMENT as u64) as usize;
            let slice = pool.slice(1, 1, len).unwrap();
            let (first, offset) = arrival(&pool).place(0, &slice, 0);
            assert_eq!(offset, AT + front);
            let fill = |key| Request {
                op: Op::Fill,
                key,
                version: 1,
                class: 0,
            };
            control.set_halted(true);
            ops.prepare(fill(1));
            assert_eq!(ops.start(0, fill(1)), None);
            assert_eq!(turns(&mut ops, 1_000, 8), []);
            assert!(ops.lent().device_held(first), "the drive holds the command");
            let sealed = ops.lent().read(first, AT, front);
            ops.prepare(fill(twin));
            assert_eq!(ops.start(1, fill(twin)), None);
            assert_eq!(turns(&mut ops, 2_000, 8), []);
            assert!(ops.lent().read(first, AT, front) == sealed);
            control.set_halted(false);
            let mut ended = turns(&mut ops, 3_000, 64);
            ended.sort_unstable_by_key(|&(id, _)| id);
            assert_eq!(ended, [(0, Outcome::Acked), (1, Outcome::Acked)]);
            assert!(!ops.lent().device_held(first), "the commands ended");
            for key in [1, twin] {
                let samples = drive(&mut ops, &classes, &[row(Op::Get, key, 0)], (9_000, 1));
                assert_eq!(samples[0].outcome, Outcome::Hit, "key {key}");
                let read = ops.verified.take().expect("the get's bytes");
                assert!(read.bytes == object(&pool, key, len), "key {key}");
            }
            let counts = arrival(&pool).counts();
            let sent = (counts.bodies, counts.lists, counts.unlisted, counts.copied);
            assert_eq!(sent, (2, 1, 1, 0));
        }
    );
}

#[test]
fn a_drive_that_takes_no_list_counts_each_body_as_copied_and_one_that_takes_them_counts_none() {
    let classes = [SEALED[1], SEALED[2]];
    let counted = |unlisted: bool| {
        over!(
            &classes,
            WIDE,
            0,
            (COMMAND, unlisted, None),
            |ops, pool, _control| {
                ops.keep_hits = true;
                for (key, class) in [(1, 0), (2, 1), (3, 1)] {
                    let rows = [row(Op::Fill, key, class), row(Op::Get, key, class)];
                    let samples = drive(&mut ops, &classes, &rows, (1_000, 1));
                    let outcomes: Vec<Outcome> =
                        samples.iter().map(|sample| sample.outcome).collect();
                    assert_eq!(outcomes, [Outcome::Acked, Outcome::Hit], "key {key}");
                    let read = ops.verified.take().expect("the get's bytes");
                    let len = classes[class].staged();
                    assert!(read.bytes == object(&pool, key, len), "key {key}");
                }
                let report = ops.report();
                let counts = arrival(&pool).counts();
                arrival(&pool).closed("load");
                let (_, fragments) = arrival(&pool).record();
                (counts, report.write_lists, fragments)
            }
        )
    };
    let (taken, lists, record) = counted(false);
    assert_eq!((taken.bodies, taken.copied, taken.unlisted), (3, 0, 0));
    assert_eq!((taken.lists, lists), (5, 5));
    let stated = &record["load"];
    let stated = (&stated["lists"], &stated["copied"], &stated["unlisted"]);
    assert_eq!(stated, (&5.into(), &0.into(), &0.into()));
    let (refused, lists, record) = counted(true);
    assert_eq!(
        (refused.bodies, refused.copied, refused.unlisted),
        (3, 3, 0)
    );
    assert_eq!((refused.lists, lists), (0, 0));
    assert_eq!(record["load"]["copied"], 3);
}
/// A harness that hands the storage the checksum laid with the arena, or that skips the compare, acknowledges this fill and serves its key.
#[test]
fn a_byte_turned_ahead_of_its_check_ends_the_fill_mismatched_and_its_key_stays_a_miss() {
    over!(&SEALED, WIDE, 0, |ops, pool| {
        let len = SEALED[LARGE].staged();
        let slice = pool.slice(9, 1, len).unwrap();
        let (buffer, offset) = arrival(&pool).place(LARGE, &slice, 17);
        ops.lent().flip(buffer, offset + 100);
        let mut traced = Traced {
            ops: &mut ops,
            arrival: arrival(&pool),
            calls: Vec::new(),
        };
        // The get's miss queues a second fill of the key, which meets the same byte.
        let rows = [row(Op::Fill, 9, LARGE), row(Op::Get, 9, LARGE)];
        let samples = drive(&mut traced, &SEALED, &rows, (1_000, 1));
        let outcomes: Vec<Outcome> = samples.iter().map(|sample| sample.outcome).collect();
        let expected = [Outcome::Mismatched, Outcome::Miss, Outcome::Mismatched];
        assert_eq!(outcomes, expected);
        let passed = |call: &Call| matches!(call, Call::Settle(_, 1..));
        assert!(
            !traced.calls.iter().any(passed),
            "no fill passes its checks"
        );
        let counts = arrival(&pool).counts();
        let counted = (counts.bodies, counts.fragments, counts.mismatched);
        assert_eq!(counted, (0, 60, 2));
    });
}

/// The readings of the turns whose settle checked a fragment.
fn check_turns(calls: &[Call]) -> Vec<u64> {
    let mut reading = 0;
    let mut turns = Vec::new();
    for call in calls {
        match *call {
            Call::Turn(at_us) => reading = at_us,
            Call::Settle(1.., _) => turns.push(reading),
            _ => {}
        }
    }
    turns
}

/// A start read behind a check puts that check's turn outside the latency, and one read at the hand-over or the submit hides both.
#[test]
fn a_fill_whose_checks_take_two_turns_holds_both_in_its_latency_and_starts_ahead_of_each() {
    // One class of 15,791 bytes: two fragments.
    let classes = [SEALED[1]];
    let ran = |fragments: u32| {
        let turn = Turn { fragments, ..WIDE };
        over!(&classes, turn, 0, |ops, pool| {
            let mut traced = Traced {
                ops: &mut ops,
                arrival: arrival(&pool),
                calls: Vec::new(),
            };
            let rows = [row(Op::Fill, 3, 0)];
            let samples = drive(&mut traced, &classes, &rows, (1_000, 200));
            assert_eq!(samples.len(), 1);
            assert_eq!(samples[0].outcome, Outcome::Acked);
            let counts = arrival(&pool).counts();
            arrival(&pool).closed("load");
            let record = arrival(&pool).record();
            (samples[0], check_turns(&traced.calls), counts, record)
        })
    };
    let (held, two, slow, record) = ran(1);
    let (prompt, one, fast, _) = ran(2);
    // The loop reads 1,400 ahead of the offer and 1,600 and 2,000 ahead of the first two polls.
    for sample in [held, prompt] {
        assert_eq!((sample.intended_us, sample.start_us), (1_400, 1_400));
    }
    assert_eq!((two, one), (vec![1_600, 2_000], vec![1_600]));
    assert_eq!(
        held.end_us - prompt.end_us,
        400,
        "the second turn of checks"
    );
    assert_eq!((slow.ahead, fast.ahead), (0, 0));
    assert_eq!((slow.wait_us, fast.wait_us), (600, 200));
    let (bodies, fragments) = record;
    let turns = fragments["load"]["turns"]
        .as_u64()
        .expect("a count of turns");
    assert!(turns >= 2, "{turns} turns");
    let stated = (&bodies["word"], &bodies["begins"], &bodies["arrival"]);
    assert_eq!(
        stated,
        (&"fragments".into(), &AT_OFFER.into(), &IN_TURN.into())
    );
    assert_eq!(AT_OFFER, "at the offer, every fragment ready");
    assert_eq!(
        (&bodies["pace_us"], &bodies["gap_ns"]),
        (&0.into(), &0.into())
    );
    let turn = (&bodies["turn_fragments"], &bodies["turn_copy_bytes"]);
    assert_eq!(turn, (&1.into(), &(33 * FRAGMENT).into()));
    let lies = (&bodies["lies"], &bodies["fragment_at"]);
    assert_eq!(lies, (&LIES.into(), &4096.into()));
    assert_eq!(LIES, "the volume's arena, pool packet-receive");
    let held = (&bodies["buffer_bytes"], &bodies["arena_bytes"]);
    let buffers = RUN.div_ceil(FRAGMENT) + 2 + 2 * 512;
    assert_eq!(held, (&16_384.into(), &(buffers * 16_384).into()));
    let checked = (&bodies["check"], &bodies["checker_cpu"], &bodies["edged"]);
    let whole_work = "tag and crc32c".into();
    let edged = serde_json::json!([true, true]);
    assert_eq!(checked, (&whole_work, &serde_json::Value::Null, &edged));
    let load = serde_json::json!({
        "bodies": 1, "checked": 2, "mismatched": 0, "ahead": 0, "checks_us": 600, "checks_us_max": 600,
        "lists": 1, "copied": 0, "unlisted": 0, "by_checker": 0, "by_owner": 2, "waited": 0,
        "first_lent": 1, "first_copied": 0, "last_lent": 1, "last_copied": 0,
        "turns": turns, "checker_turns": 0,
    });
    assert_eq!(fragments, serde_json::json!({"load": load}));
}

/// A paced run that states the counted form's words, or that starts its row at the offer, reads as a counted row.
#[test]
fn under_a_pace_a_fill_starts_where_its_last_fragment_landed_and_the_record_says_a_diagnostic() {
    // Two fragments at 1,600 us for the longest record: 800 us apart.
    let classes = [SEALED[1]];
    over!(&classes, WIDE, 1_600, |ops, pool| {
        let mut traced = Traced {
            ops: &mut ops,
            arrival: arrival(&pool),
            calls: Vec::new(),
        };
        let rows = [row(Op::Fill, 3, 0)];
        let samples = drive(&mut traced, &classes, &rows, (1_000, 200));
        assert_eq!(samples.len(), 1);
        let Sample {
            intended_us,
            start_us,
            outcome,
            ..
        } = samples[0];
        // The offer reads 1,400, so the fragments land at 2,200 and 3,000.
        assert_eq!(
            (intended_us, start_us, outcome),
            (3_000, 3_000, Outcome::Acked)
        );
        assert_eq!(
            traced.calls[..2],
            [Call::Start(Op::Fill), Call::Begins(1_400, 3_000)]
        );
        // The polls read 1,600 and 400 more each: the first fragment is checked at 2,400 and the last at 3,200.
        assert_eq!(check_turns(&traced.calls), [2_400, 3_200]);
        let counts = arrival(&pool).counts();
        assert_eq!((counts.bodies, counts.fragments, counts.ahead), (1, 2, 1));
        assert_eq!(counts.wait_us, 200);
        arrival(&pool).closed("load");
        let (bodies, _) = arrival(&pool).record();
        let stated = (&bodies["begins"], &bodies["arrival"]);
        assert_eq!(stated, (&AT_LANDING.into(), &PACED.into()));
        let pace = (&bodies["pace_us"], &bodies["gap_ns"]);
        assert_eq!(pace, (&1_600.into(), &800_000.into()));
    });
}

/// A record that takes its words from the pace alone states the counted form over a run whose check ran below its start.
#[test]
fn with_no_pace_the_record_states_no_beginning_where_a_first_check_ran_below_its_fill_s_start() {
    let classes = [SEALED[3]];
    let arena = shape(&classes, BUFFER_BYTES).arena(TestPlatform::heap(4096));
    let pool = pool(&classes, WIDE, 0);
    let arrival = arrival(&pool);
    let mut buffers = arrival.lay(&pool, &arena, None).unwrap();
    assert!(arrival.offer(&pool, 0, (1, 1, 0)).is_some());
    assert_eq!(arrival.begins(0, 500), 500);
    arrival.turn(499);
    arrival.receive();
    arrival.hand_over(&mut buffers);
    arrival.verdicts(&mut buffers);
    assert_eq!(arrival.counts().bodies, 1);
    assert!(arrival.offer(&pool, 1, (2, 1, 0)).is_some());
    assert_eq!(arrival.begins(1, 500), 500);
    arrival.turn(500);
    arrival.receive();
    arrival.hand_over(&mut buffers);
    arrival.verdicts(&mut buffers);
    let counts = arrival.counts();
    assert_eq!((counts.bodies, counts.ahead), (2, 1));
    arrival.closed("load");
    let (bodies, fragments) = arrival.record();
    assert_eq!(bodies["begins"], serde_json::Value::Null);
    assert_eq!(fragments["load"]["ahead"], 1);
}
fn var<'v>(set: &'v [(&'v str, &'v str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'v {
    |name| {
        let stated = (set.iter()).find(|(short, _)| name == format!("KESTRIKE_CELL_{short}"));
        stated.map(|(_, value)| std::ffi::OsString::from(value))
    }
}

/// A reader that takes a word by its first letters, by another case or by its trimmed form, or a pace with a sign, takes one of the refused values.
#[test]
fn the_word_and_the_pace_are_read_by_their_whole_text_and_fragments_stands_beside_the_edges_pool_and_a_planned_turn()
 {
    let word = |value: &'static str| Word::named(&var(&[("BODIES", value)]));
    assert_eq!(Word::named(&var(&[])), Ok(Word::Whole));
    assert_eq!(word("whole"), Ok(Word::Whole));
    assert_eq!(word("fragments"), Ok(Word::Fragments));
    for refused in [
        "",
        "fragment",
        "Fragments",
        " fragments",
        "whole\n",
        "edges",
    ] {
        let why = word(refused).expect_err(refused);
        assert!(why.starts_with("KESTRIKE_CELL_BODIES: "), "{why}");
    }
    let pace = |value: &'static str| paced(&var(&[("ARRIVAL_US", value)]));
    assert_eq!(paced(&var(&[])), Ok(None));
    assert_eq!(pace("0"), Ok(Some(0)));
    assert_eq!(pace("1000000"), Ok(Some(1_000_000)));
    for refused in [
        "",
        "1000001",
        "+5",
        "5 ",
        "1e3",
        "0x10",
        "18446744073709551616",
    ] {
        let why = pace(refused).expect_err(refused);
        assert!(why.starts_with("KESTRIKE_CELL_ARRIVAL_US: "), "{why}");
    }
    let planned = Some((32, 33 * FRAGMENT));
    let asked = |set: &[(&str, &str)], word, edges, turn| {
        super::arrival::asked(&var(set), word, edges, (turn, Some((64, false))))
    };
    assert_eq!(asked(&[], Word::Whole, true, planned), Ok(None));
    assert_eq!(asked(&[], Word::Whole, false, None), Ok(None));
    let owner_s = Turn {
        edged: super::arrival::EDGED,
        ..WIDE
    };
    assert_eq!(
        asked(&[], Word::Fragments, true, planned),
        Ok(Some((owner_s, 0)))
    );
    let stated = [("ARRIVAL_US", "10")];
    let paced = asked(&stated, Word::Fragments, true, planned);
    assert_eq!(paced, Ok(Some((owner_s, 10))));
    let whole = asked(&stated, Word::Whole, true, planned).unwrap_err();
    assert!(
        whole.starts_with("KESTRIKE_CELL_ARRIVAL_US: 10: "),
        "{whole}"
    );
    let unpooled = asked(&[], Word::Fragments, false, planned).unwrap_err();
    assert!(
        unpooled.contains("KESTRIKE_CELL_COMPARE=edges"),
        "{unpooled}"
    );
    let unplanned = asked(&[], Word::Fragments, true, None).unwrap_err();
    let named = unplanned.starts_with("KESTRIKE_CELL_BODIES: fragments: ");
    assert!(named && unpooled != unplanned, "{unplanned}");
}

/// An arena laid over a buffer that holds no whole fragment, for a turn that takes none, or at a pace of no nanosecond would check nothing or copy a fragment in parts.
#[test]
fn an_arena_is_laid_for_whole_fragments_a_turn_that_takes_one_and_no_pace_or_a_nanosecond_or_more()
{
    let small = [SEALED[3]];
    let pool = Pool::drawn(SEED, small[0].staged(), RUN).unwrap();
    let laid = |classes: &[Class], stride, turn, us| {
        Arrival::laid(&pool, classes, stride, turn, us).map(drop)
    };
    assert_eq!(laid(&small, STRIDE, WIDE, 0), Ok(()));
    assert_eq!(laid(&small, STRIDE, WIDE, 1), Ok(()));
    let refused = |laid: Result<(), String>| {
        let why = laid.unwrap_err();
        assert!(why.starts_with("arrival: "), "{why}");
    };
    assert_eq!(laid(&small, AT + FRAGMENT, WIDE, 0), Ok(()));
    refused(laid(&small, AT + FRAGMENT - IO_UNIT, WIDE, 0));
    refused(laid(&small, STRIDE + 1, WIDE, 0));
    refused(laid(&[], STRIDE, WIDE, 0));
    let empty = Class {
        metadata: 0,
        body: 0,
    };
    refused(laid(&[empty], STRIDE, WIDE, 0));
    let none = Turn {
        fragments: 0,
        ..WIDE
    };
    refused(laid(&small, STRIDE, none, 0));
    let partial = Turn {
        copy_bytes: FRAGMENT - 1,
        ..WIDE
    };
    refused(laid(&small, STRIDE, partial, 0));
    // 1 us over the 1,001 fragments of a record of 8,200,000 bytes leaves 999 ns in 1,000.
    let long = Class {
        metadata: 0,
        body: 8_200_000,
    };
    refused(laid(&[long], STRIDE, WIDE, 1));
}

/// A turn read from another row of the plan, or a copy budget of the batch alone, gives other counts.
#[test]
fn the_turn_of_a_kind_is_its_plan_s_receive_batch_and_the_bytes_of_that_batch_and_one_fragment() {
    let start_form = include_str!("binding.rs") == include_str!("binding_start.rs");
    // The plan receives 32 datagrams a turn over nvme and 16 over ebs and hdd.
    let planned = |batch: u32| (!start_form).then_some((batch, (batch as usize + 1) * 8192));
    assert_eq!(super::binding::arrival_turn("nvme"), planned(32));
    assert_eq!(super::binding::arrival_turn("ebs"), planned(16));
    assert_eq!(super::binding::arrival_turn("hdd"), planned(16));
    assert_eq!(super::binding::arrival_turn("made"), None);
}

/// A paced fill whose start no call stated never lands, and its request stays in flight to the run's limit.
#[test]
fn under_a_pace_a_fill_whose_start_no_call_stated_is_paced_from_the_next_turn_s_reading() {
    let classes = [SEALED[1]];
    let arena = shape(&classes, BUFFER_BYTES).arena(TestPlatform::heap(4096));
    let pool = pool(&classes, WIDE, 1_600);
    let arrival = arrival(&pool);
    let mut buffers = arrival.lay(&pool, &arena, None).unwrap();
    assert!(arrival.offer(&pool, 0, (1, 1, 0)).is_some());
    assert!(arrival.offer(&pool, 1, (2, 1, 0)).is_some());
    let mut turn = |at_us: u64| {
        arrival.turn(at_us);
        arrival.receive();
        arrival.hand_over(&mut buffers);
        arrival.verdicts(&mut buffers);
        let counts = arrival.counts();
        (counts.bodies, counts.fragments)
    };
    assert_eq!(turn(1_000), (0, 0));
    assert_eq!(turn(1_799), (0, 0));
    assert_eq!(turn(1_800), (0, 2));
    assert_eq!(turn(2_600), (2, 4));
}

#[test]
fn a_later_phase_takes_the_arena_s_buffers_again_and_finds_the_fragments_as_they_were_laid() {
    let classes = [SEALED[2]];
    let scratch = Scratch::new();
    let shape = shape(&classes, COMMAND);
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let pool = pool(&classes, WIDE, 0);
    let len = classes[0].staged();
    let outcomes = |samples: Vec<Sample>| -> Vec<Outcome> {
        samples.iter().map(|sample| sample.outcome).collect()
    };
    {
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
        ops.pool = Some(&pool);
        ops.lay(&arena, None).unwrap();
        let rows = [row(Op::Fill, 1, 0)];
        let load = outcomes(drive(&mut ops, &classes, &rows, (1_000, 1)));
        assert_eq!(load, [Outcome::Acked]);
        let slice = pool.slice(2, 1, len).unwrap();
        let (buffer, offset) = arrival(&pool).place(0, &slice, 5);
        ops.lent().flip(buffer, offset + 9);
    }
    arrival(&pool).closed("load");
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.pool = Some(&pool);
    ops.lay(&arena, None).unwrap();
    ops.keep_hits = true;
    let rows = [row(Op::Fill, 2, 0), row(Op::Fill, 3, 0)];
    let steady = outcomes(drive(&mut ops, &classes, &rows, (5_000, 1)));
    assert_eq!(steady, [Outcome::Mismatched, Outcome::Acked]);
    for key in [1, 3] {
        let hit = outcomes(drive(
            &mut ops,
            &classes,
            &[row(Op::Get, key, 0)],
            (9_000, 1),
        ));
        assert_eq!(hit, [Outcome::Hit], "key {key}");
        let read = ops.verified.take().expect("the get's bytes");
        assert!(read.bytes == object(&pool, key, len), "key {key}");
    }
    drop(ops);
    arrival(&pool).closed("steady");
    let (_, fragments) = arrival(&pool).record();
    let lists = (&fragments["load"]["lists"], &fragments["steady"]["lists"]);
    assert_eq!(lists, (&2.into(), &2.into()));
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn under_the_owner_s_plain_holds_the_storage_copies_a_first_and_a_short_last_fragment() {
    let classes = [SEALED[1], SEALED[2]];
    let plain = Turn {
        edged: [false, false],
        ..WIDE
    };
    over!(
        &classes,
        plain,
        0,
        (COMMAND, false, None),
        |ops, pool, _control| {
            ops.keep_hits = true;
            for (key, class, lists) in [(1, 0, 0), (2, 1, 2)] {
                let before = arrival(&pool).counts().lists;
                let rows = [row(Op::Fill, key, class), row(Op::Get, key, class)];
                let samples = drive(&mut ops, &classes, &rows, (1_000, 1));
                let outcomes: Vec<Outcome> = samples.iter().map(|sample| sample.outcome).collect();
                assert_eq!(outcomes, [Outcome::Acked, Outcome::Hit], "key {key}");
                assert_eq!(arrival(&pool).counts().lists - before, lists, "key {key}");
                let read = ops.verified.take().expect("the get's bytes");
                let len = classes[class].staged();
                assert!(read.bytes == object(&pool, key, len), "key {key}");
            }
            let counts = arrival(&pool).counts();
            assert_eq!(counts.edges, [[0, 2], [0, 2]]);
            assert_eq!((counts.copied, counts.unlisted), (0, 1));
        }
    );
}

fn permitted() -> crate::storage::CpuSet {
    crate::storage::CpuSet::current().expect("the thread's affinity reads")
}

#[test]
fn a_planned_checker_takes_each_fragment_on_its_own_thread_and_processor() {
    let classes = [SEALED[2]];
    let threaded = Turn {
        threaded: true,
        ..WIDE
    };
    let recovery = Some(permitted());
    let last = permitted().cpus().last().expect("a permitted processor");
    if permitted().cpus().count() < 2 {
        return;
    }
    over!(
        &classes,
        threaded,
        0,
        (COMMAND, false, recovery),
        |ops, pool, _control| {
            ops.keep_hits = true;
            assert_eq!(ops.lent().cpu(), Some(last));
            let rows = [row(Op::Fill, 1, 0), row(Op::Get, 1, 0)];
            let samples = drive(&mut ops, &classes, &rows, (1_000, 1));
            let outcomes: Vec<Outcome> = samples.iter().map(|sample| sample.outcome).collect();
            assert_eq!(outcomes, [Outcome::Acked, Outcome::Hit]);
            let read = ops.verified.take().expect("the get's bytes");
            assert!(read.bytes == object(&pool, 1, classes[0].staged()));
            let counts = arrival(&pool).counts();
            assert_eq!(
                (counts.fragments, counts.by_checker, counts.by_owner),
                (30, 30, 0)
            );
            assert_eq!(ops.lent().out(), 0);
            assert!(counts.out_turns <= counts.turns, "{counts:?}");
            arrival(&pool).closed("load");
            let (bodies, _) = arrival(&pool).record();
            assert_eq!(bodies["checker_cpu"], last);
        }
    );
}

/// `SEALED[2]` spans 30 fragments, within `WIDE`’s 32-fragment limit, so one turn lends the entire body before a single hand-over.
#[test]
fn a_turn_lends_its_burst_ahead_of_the_one_hand_over_of_its_landings() {
    let classes = [SEALED[2]];
    over!(
        &classes,
        WIDE,
        0,
        (COMMAND, false, None),
        |ops, pool, _control| {
            let fill = Request {
                op: Op::Fill,
                key: 1,
                version: 1,
                class: 0,
            };
            assert_eq!(arrival(&pool).steps(), []);
            ops.prepare(fill);
            assert_eq!(ops.start(0, fill), None);
            let ended = turns(&mut ops, 1_000, 64);
            assert_eq!(ended, [(0, Outcome::Acked)]);
            let steps = arrival(&pool).steps();
            assert_eq!(steps, [Step::Lent(30), Step::Handed(30)]);
        }
    );
}

#[test]
fn a_fill_whose_verdicts_are_held_stays_unpublished_though_its_sent_commands_have_ended() {
    let classes = [SEALED[2]];
    over!(
        &classes,
        WIDE,
        0,
        (COMMAND, false, None),
        |ops, pool, _control| {
            ops.keep_hits = true;
            let fill = Request {
                op: Op::Fill,
                key: 1,
                version: 1,
                class: 0,
            };
            ops.lent().withheld = true;
            ops.prepare(fill);
            assert_eq!(ops.start(0, fill), None);
            assert_eq!(turns(&mut ops, 1_000, 64), []);
            let sent = (ops.written().commands, ops.report().writes_done);
            // On a volume that sends ahead the header's segment leaves with the last payload command.
            assert_eq!(sent, (2, 2), "both commands went ahead and ended");
            assert_eq!(
                (ops.lent().out(), arrival(&pool).counts().fragments),
                (30, 0)
            );
            let miss = drive(&mut ops, &classes, &[row(Op::Get, 1, 0)], (5_000, 1));
            assert_eq!(miss[0].outcome, Outcome::Miss);
            ops.lent().withheld = false;
            let ended = turns(&mut ops, 6_000, 64);
            assert_eq!(ended, [(0, Outcome::Acked)]);
            assert_eq!(ops.written().commands, 2);
            let hit = drive(&mut ops, &classes, &[row(Op::Get, 1, 0)], (9_000, 1));
            assert_eq!(hit[0].outcome, Outcome::Hit);
            let read = ops.verified.take().expect("the get's bytes");
            assert!(read.bytes == object(&pool, 1, classes[0].staged()));
            assert_eq!(arrival(&pool).counts().waited, 0);
        }
    );
}

#[test]
fn a_fill_that_ends_early_leaves_its_jobs_with_the_checker_and_their_late_verdicts_end_nothing() {
    let classes = [SEALED[2]];
    let narrow = Turn { jobs: 4, ..WIDE };
    over!(
        &classes,
        narrow,
        0,
        (COMMAND, false, None),
        |ops, pool, _control| {
            let len = classes[0].staged();
            let slice = pool.slice(1, 1, len).unwrap();
            let (buffer, offset) = arrival(&pool).place(0, &slice, 10);
            ops.lent().flip(buffer, offset + 3);
            let laid = arrival(&pool).fragments(ops.lent(), 0, &slice);
            let fill = Request {
                op: Op::Fill,
                key: 1,
                version: 1,
                class: 0,
            };
            ops.lent().withheld = true;
            ops.prepare(fill);
            assert_eq!(ops.start(0, fill), None);
            let ended = turns(&mut ops, 1_000, 8);
            assert_eq!(ended, [(0, Outcome::Mismatched)]);
            let counts = arrival(&pool).counts();
            assert_eq!(
                (ops.lent().out(), counts.by_owner, counts.mismatched),
                (4, 26, 1)
            );
            assert!(arrival(&pool).fragments(ops.lent(), 0, &slice) == laid);
            ops.lent().withheld = false;
            assert_eq!(turns(&mut ops, 2_000, 8), []);
            let counts = arrival(&pool).counts();
            assert_eq!(
                (ops.lent().out(), counts.fragments, counts.bodies),
                (0, 26, 0)
            );
            let miss = drive(&mut ops, &classes, &[row(Op::Get, 1, 0)], (5_000, 1));
            assert_eq!(miss[0].outcome, Outcome::Miss);
        }
    );
}

fn checkers() -> usize {
    let tasks = std::fs::read_dir("/proc/self/task").expect("the process lists its threads");
    let named = |task: std::io::Result<std::fs::DirEntry>| {
        let name = std::fs::read_to_string(task.ok()?.path().join("comm")).ok()?;
        (name.trim_end() == "body-check").then_some(())
    };
    tasks.filter_map(named).count()
}

#[test]
fn a_phase_s_end_joins_the_checker_ahead_of_the_return_of_its_buffers() {
    if permitted().cpus().count() < 2 {
        return;
    }
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::cell::arrival_tests::a_phase_s_end_joins_the_checker_ahead_of_the_return_of_its_buffers",
        std::time::Duration::from_secs(600),
        ended_with_its_checker_joined,
    );
}

fn ended_with_its_checker_joined() {
    let classes = [SEALED[2]];
    let threaded = Turn {
        threaded: true,
        ..WIDE
    };
    let scratch = Scratch::new();
    let shape = shape(&classes, COMMAND);
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let pool = pool(&classes, threaded, 0);
    let free = || arena.report(crate::storage::PoolKind::PacketReceive).free;
    let (whole, idle) = (free(), checkers());
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.pool = Some(&pool);
    ops.lay(&arena, Some(permitted())).unwrap();
    assert_eq!(free(), 0);
    let within_a_second = |count: usize| {
        (0..1_000).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            checkers() == count
        })
    };
    assert!(
        within_a_second(idle + 1),
        "a listing of the phase's checker"
    );
    ops.lent().withheld = true;
    let fill = Request {
        op: Op::Fill,
        key: 1,
        version: 1,
        class: 0,
    };
    ops.prepare(fill);
    assert_eq!(ops.start(0, fill), None);
    assert_eq!(turns(&mut ops, 1_000, 4), []);
    assert_eq!(ops.lent().out(), 30);
    drop(ops);
    assert!(
        within_a_second(idle),
        "the checker's thread ended with its phase"
    );
    assert_eq!(
        free(),
        whole,
        "both commands went ahead and ended, so the drive holds no chunk"
    );
    stop(&mut rig, tenure).unwrap();
    assert_eq!(free(), whole);
}

/// Each fragmented fill lends its body, except the small fills of `ebs`, which join by copy. Restart must hit on eight of the nine gets: earlier phases filled those keys, and restart requests key 9 for the first time.
#[test]
fn under_the_plan_of_each_kind_each_fill_of_a_run_in_fragments_lends_and_the_restart_hits_each_get()
{
    use super::merge::parts;
    use super::phases::{End, gated_pooled};
    use super::phases_tests::{FIRST_US, WARM_TAPE, planned};
    use super::samples::header_line;
    use crate::storage::volume_fixture::facts_for;
    use crate::storage::{AttachFacts, QueueGrant};
    fn facts(word: &str, capacity: u64) -> Option<AttachFacts> {
        let (kind, shape) = crate::host::plan::planned_shape(word);
        let mut facts = facts_for(capacity, shape.buffer_bytes);
        facts.kind = kind;
        facts.identify.grant(QueueGrant {
            entries: 128,
            commands: 96,
            pairs: crate::storage::AttachShape::queue_pairs(kind),
            part: 262_144,
        });
        Some(facts)
    }
    type Facts = fn(u64) -> Option<AttachFacts>;
    let drives: [(&str, Facts); 3] = [
        ("nvme", |capacity| facts("nvme", capacity)),
        ("hdd", |capacity| facts("hdd", capacity)),
        ("ebs", |capacity| facts("ebs", capacity)),
    ];
    for (word, facts) in drives {
        let mut plan = planned(200_000);
        let classes = plan.shape.classes.clone();
        let product = Record::selected(word, None).unwrap();
        assert!(
            product.is_some(),
            "premise: the host plans a shape of {word}"
        );
        let journaled = Record::journaled(product, plan.shape.concurrency, word);
        let lent = packets(&classes, RUN).unwrap();
        let record = Record::lending(Some(journaled), plan.shape.concurrency, lent);
        plan.shape.record = Some(record);
        let pool = pool(&classes, WIDE, 0);
        let (scratch, tape) = (Scratch::new(), super::tape::Tape::parse(WARM_TAPE).unwrap());
        let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &plan.shape);
        rig.facts = Some(facts);
        let (_, clocks) = super::journal_tests::clocks();
        let now = Cell::new(FIRST_US);
        let clock = || {
            now.set(now.get() + 250);
            Some(now.get())
        };
        let taken = (Some(&pool), End::Refill, Some(&clocks));
        let ran = gated_pooled(&mut rig, scratch.path(), &plan, &tape, clock, None, taken);
        assert_eq!(
            ran.cut.as_ref().map(|cut| cut.what.as_str()),
            None,
            "{word}"
        );
        assert_eq!(
            ran.samples.mismatched(),
            0,
            "{word}: each hit read the bytes laid"
        );
        let header = header_line(tape.header(), "made-run-1");
        let sampled = parts(ran.samples.text(), &header).unwrap();
        // The tape's load: three fills of 4,096 body bytes and five of 200,000.
        let load = (sampled[0].fills, sampled[0].fill_bytes);
        assert_eq!(load, (8, 3 * 4096 + 5 * 200_000), "{word}");
        let (_, fragments) = arrival(&pool).record();
        let count = |member: &str| fragments["load"][member].as_u64().expect(member);
        assert_eq!(
            count("bodies"),
            8,
            "{word}: each fill's every fragment passed"
        );
        // Two records of more than 131,072 bytes pass the 262,144 bytes of one `ebs` command, so that kind sends each from
        // its fragments and copies the three small fills into joined commands.
        let copied = if word == "ebs" { 3 } else { 0 };
        assert_eq!(
            (count("first_lent") + count("first_copied"), count("copied")),
            (8 - copied, copied),
            "{word}: the fills of the load that lent their fragments, and those that went by a copy: {fragments}"
        );
        let phase = |name: &str| ran.busy.iter().position(|(phase, _)| *phase == name);
        let restart = phase("restart").expect("the restart ran");
        // The restart replays the tape's nine gets. Eight ask for a key that the load filled or, for key 8, that the steady phase filled behind its miss; key 9 lies past the steady span, so its get is the first to ask for it, misses and is filled.
        let (rows, hits) = (sampled[restart].rows, ran.busy[restart].1.turns.hits);
        assert_eq!(
            (rows, hits),
            (10, 8),
            "{word}: nine gets and the fill of key 9"
        );
    }
}

/// A turn that lends a fill's fragments in the settle behind its poll sends the commands one poll later, and the get behind that settle misses.
#[test]
fn a_fill_s_commands_leave_in_the_tend_behind_its_start_and_the_settle_behind_the_next_poll_publishes_it()
 {
    over!(
        &SEALED,
        WIDE,
        0,
        (COMMAND, false, None),
        |ops, pool, _control| {
            assert_eq!(arrival(&pool).counts().fragments, 0);
            let request = |op| Request {
                op,
                key: 7,
                version: 1,
                class: LARGE,
            };
            ops.prepare(request(Op::Fill));
            assert_eq!(ops.start(0, request(Op::Fill)), None);
            let before = ops.work().writes_submitted;
            ops.turn(1_000);
            ops.tend();
            assert_eq!(
                ops.work().writes_submitted - before,
                2,
                "the body's two commands leave ahead of the poll"
            );
            let mut ended = Vec::new();
            ops.poll();
            ops.settle(&mut ended);
            assert_eq!(
                ops.start(1, request(Op::Get)),
                None,
                "the settle behind the poll published the fill"
            );
            ended.extend(turns(&mut ops, 1_001, 64));
            ended.sort_unstable_by_key(|&(id, _)| id);
            assert_eq!(ended, [(0, Outcome::Acked), (1, Outcome::Hit)]);
        }
    );
}
