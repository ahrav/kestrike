//! The cases of a fill's arrival in fragments, over the simulated drive and the timed loop.

use std::cell::Cell;
use std::num::NonZeroUsize;

use super::arrival::{AT_LANDING, AT_OFFER, Arrival, FRAGMENT, IN_TURN, PACED, Turn, Word, paced};
use super::ops::{BLOCK, BLOCKS, Class, Local, Op, Ops, Outcome, Pool, Request};
use super::owner::{Cut, Shape, Storages, open, stop};
use super::owner_tests::Scratch;
use super::sim::Sim;
use super::timed::{Bounds, Ends, Mode, Row, Sample, counted};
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
const STRIDE: usize = 192 + FRAGMENT;
const WIDE: Turn = Turn {
    fragments: 32,
    copy_bytes: 33 * FRAGMENT,
};

fn shape(classes: &[Class]) -> Shape {
    Shape {
        bytes: 64 << 20,
        keys: 24,
        classes: classes.to_vec(),
        concurrency: 2,
        record: None,
        cpus: None,
    }
}

/// A pool whose slices start at multiples of `FRAGMENT`, with the arrival laid over it at a pace of `us`.
fn pool(classes: &[Class], turn: Turn, us: u64) -> Pool {
    let longest = classes.iter().map(Class::staged).max().unwrap();
    let mut pool = Pool::drawn(SEED, longest, BLOCKS * FRAGMENT).unwrap();
    pool.arrival = Some(Arrival::laid(&pool, classes, STRIDE, turn, us).unwrap());
    pool
}

fn arrival(pool: &Pool) -> &Arrival {
    pool.arrival.as_ref().unwrap()
}

/// The object's bytes as the pool hands them to a fill of the whole word: its block, then its slice of the run.
fn object(pool: &Pool, key: u64, len: usize) -> Vec<u8> {
    let slice = pool.slice(key, 1, len).unwrap();
    [slice.piece(pool, 0), slice.piece(pool, BLOCK)].concat()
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
    ($classes:expr, $turn:expr, $us:expr, |$ops:ident, $pool:ident| $body:block) => {{
        let scratch = Scratch::new();
        let shape = shape($classes);
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape.bytes);
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let $pool = pool($classes, $turn, $us);
        let mut $ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
        $ops.pool = Some(&$pool);
        let out = $body;
        drop($ops);
        stop(&mut rig, tenure).unwrap();
        out
    }};
}

/// A fragment that is lost, out of its order or cut at another byte, and a first fragment without the object's block, each read back as other bytes than the pool's object.
#[test]
fn a_body_of_241011_bytes_stands_ready_as_30_fragments_and_each_sealed_size_reads_back_byte_for_byte()
 {
    over!(&SEALED, WIDE, 0, |ops, pool| {
        ops.keep_hits = true;
        // Staged, the sizes are 8,240, 15,791, 241,059 and 8,076 bytes.
        for (class, fragments) in [2, 2, 30, 1].into_iter().enumerate() {
            let key = class as u64 + 1;
            let before = arrival(&pool).counts();
            let rows = [row(Op::Fill, key, class), row(Op::Get, key, class)];
            let samples = drive(&mut ops, &SEALED, &rows, (1_000, 1));
            let outcomes: Vec<Outcome> = samples.iter().map(|sample| sample.outcome).collect();
            assert_eq!(outcomes, [Outcome::Acked, Outcome::Hit], "class {class}");
            let counts = arrival(&pool).counts();
            let arrived = (
                counts.bodies - before.bodies,
                counts.fragments - before.fragments,
            );
            assert_eq!(arrived, (1, fragments), "class {class}");
            let read = ops.verified.take().expect("the get's bytes");
            let len = SEALED[class].staged();
            assert!(read.bytes == object(&pool, key, len), "class {class}");
        }
        let counts = arrival(&pool).counts();
        assert_eq!((counts.mismatched, counts.ahead), (0, 0));
    });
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

/// A copy with no bound hands the storage the thirty fragments in the turn of the last check.
#[test]
fn a_turn_copies_no_more_than_its_copy_bytes() {
    let settles = |copy_bytes: usize| {
        let turn = Turn { copy_bytes, ..WIDE };
        over!(&SEALED, turn, 0, |ops, pool| {
            let mut traced = Traced {
                ops: &mut ops,
                arrival: arrival(&pool),
                calls: Vec::new(),
            };
            let rows = [row(Op::Fill, 7, LARGE)];
            let samples = drive(&mut traced, &SEALED, &rows, (1_000, 200));
            assert_eq!(samples[0].outcome, Outcome::Acked);
            let passed = |call: &Call| matches!(call, Call::Settle(_, 1));
            let passed = traced.calls.iter().position(passed).expect("a last check");
            let settle = |call: &&Call| matches!(call, Call::Settle(..));
            traced.calls[passed..].iter().filter(settle).count()
        })
    };
    let (narrow, wide) = (settles(FRAGMENT), settles(30 * FRAGMENT));
    assert!(narrow >= 30, "one fragment a turn: {narrow} turns");
    assert!(wide < 30, "thirty fragments a turn: {wide} turns");
}

/// The first fill consumes `FRAGMENT` bytes of the turn's copy budget, leaving 19 bytes for the second fill's first block.
#[test]
fn a_turn_whose_copy_bytes_end_inside_a_fill_s_first_block_hands_those_bytes_over_and_restores_the_buffer()
 {
    const CLASSES: [Class; 2] = [
        Class {
            metadata: 0,
            body: FRAGMENT,
        },
        Class {
            metadata: 48,
            body: FRAGMENT,
        },
    ];
    let turn = Turn {
        copy_bytes: FRAGMENT + 19,
        ..WIDE
    };
    over!(&CLASSES, turn, 0, |ops, pool| {
        ops.keep_hits = true;
        let lens = CLASSES.map(|class| class.staged());
        let buffer = |key: u64| pool.slice(key, 1, lens[0]).unwrap().start() / FRAGMENT;
        let fills = [row(Op::Fill, 1, 0), row(Op::Fill, 2, 0)];
        let two = NonZeroUsize::new(2).unwrap();
        let samples = flown(&mut ops, &CLASSES, &fills, (1_000, 1), two);
        let outcomes: Vec<Outcome> = samples.iter().map(|sample| sample.outcome).collect();
        assert_eq!(outcomes, [Outcome::Acked; 2]);
        // The second fragment of `behind` reuses key 2's starting buffer to check that the fill restored the run's bytes.
        let behind = (3..100_000).find(|&key| buffer(key) + 1 == buffer(2));
        let behind = behind.expect("a key whose slice starts one buffer ahead of key 2's");
        let samples = drive(&mut ops, &CLASSES, &[row(Op::Fill, behind, 1)], (9_000, 1));
        assert_eq!(
            samples[0].outcome,
            Outcome::Acked,
            "the buffer holds the run's bytes"
        );
        for (key, class) in [(1, 0), (2, 0), (behind, 1)] {
            let samples = drive(&mut ops, &CLASSES, &[row(Op::Get, key, class)], (20_000, 1));
            assert_eq!(samples[0].outcome, Outcome::Hit, "key {key}");
            let read = ops.verified.take().expect("the get's bytes");
            assert!(read.bytes == object(&pool, key, lens[class]), "key {key}");
        }
        let counts = arrival(&pool).counts();
        assert_eq!(
            (counts.bodies, counts.fragments, counts.mismatched),
            (3, 4, 0)
        );
    });
}

/// A harness that hands the storage the checksum laid with the arena, or that skips the compare, acknowledges this fill and serves its key.
#[test]
fn a_byte_turned_ahead_of_its_check_ends_the_fill_mismatched_and_its_key_stays_a_miss() {
    over!(&SEALED, WIDE, 0, |ops, pool| {
        let len = SEALED[LARGE].staged();
        let first = pool.slice(9, 1, len).unwrap().start() / FRAGMENT;
        arrival(&pool).flip(first + 17, 100);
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
        // Each fill folds fragments 0 to 17.
        let counts = arrival(&pool).counts();
        let counted = (counts.bodies, counts.fragments, counts.mismatched);
        assert_eq!(counted, (0, 36, 2));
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
    let load = serde_json::json!({
        "bodies": 1, "checked": 2, "mismatched": 0, "ahead": 0, "checks_us": 600, "checks_us_max": 600,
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
    let pool = pool(&classes, WIDE, 0);
    let arrival = arrival(&pool);
    let mut through = Vec::new();
    assert!(arrival.offer(&pool, 0, (1, 1, 0)));
    assert_eq!(arrival.begins(0, 500), 500);
    arrival.turn(499);
    arrival.check(&pool, &mut through);
    assert_eq!(through.len(), 1);
    assert!(arrival.offer(&pool, 1, (2, 1, 0)));
    assert_eq!(arrival.begins(1, 500), 500);
    arrival.turn(500);
    arrival.check(&pool, &mut through);
    assert_eq!((through.len(), arrival.counts().ahead), (2, 1));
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
        super::arrival::asked(&var(set), word, edges, turn)
    };
    assert_eq!(asked(&[], Word::Whole, true, planned), Ok(None));
    assert_eq!(asked(&[], Word::Whole, false, None), Ok(None));
    assert_eq!(
        asked(&[], Word::Fragments, true, planned),
        Ok(Some((WIDE, 0)))
    );
    let stated = [("ARRIVAL_US", "10")];
    let paced = asked(&stated, Word::Fragments, true, planned);
    assert_eq!(paced, Ok(Some((WIDE, 10))));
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
    let pool = Pool::drawn(SEED, small[0].staged(), BLOCKS * FRAGMENT).unwrap();
    let laid = |classes: &[Class], stride, turn, us| {
        Arrival::laid(&pool, classes, stride, turn, us).map(drop)
    };
    assert_eq!(laid(&small, STRIDE, WIDE, 0), Ok(()));
    assert_eq!(laid(&small, STRIDE, WIDE, 1), Ok(()));
    let refused = |laid: Result<(), String>| {
        let why = laid.unwrap_err();
        assert!(why.starts_with("arrival: "), "{why}");
    };
    refused(laid(&small, STRIDE - BLOCK, WIDE, 0));
    refused(laid(&small, STRIDE + 1, WIDE, 0));
    refused(laid(&[], STRIDE, WIDE, 0));
    refused(laid(&[small[0]; 47], STRIDE, WIDE, 0));
    let short = Class {
        metadata: 0,
        body: 2 * BLOCK - 1,
    };
    refused(laid(&[short], STRIDE, WIDE, 0));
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
    assert_eq!(super::binding::arrival_turn("nvme", None), Ok(planned(32)));
    assert_eq!(super::binding::arrival_turn("ebs", None), Ok(planned(16)));
    assert_eq!(super::binding::arrival_turn("hdd", None), Ok(planned(16)));
    assert_eq!(super::binding::arrival_turn("made", None), Ok(None));
}

/// A paced fill whose start no call stated never lands, and its request stays in flight to the run's limit.
#[test]
fn under_a_pace_a_fill_whose_start_no_call_stated_is_paced_from_the_next_turn_s_reading() {
    let classes = [SEALED[1]];
    let pool = pool(&classes, WIDE, 1_600);
    let arrival = arrival(&pool);
    let mut through = Vec::new();
    assert!(arrival.offer(&pool, 0, (1, 1, 0)));
    assert!(arrival.offer(&pool, 1, (2, 1, 0)));
    // Two fragments 800 us apart from the turn that reads 1,000: they land at 1,800 and 2,600.
    arrival.turn(1_000);
    arrival.check(&pool, &mut through);
    arrival.turn(1_799);
    arrival.check(&pool, &mut through);
    assert_eq!((through.len(), arrival.counts().fragments), (0, 0));
    arrival.turn(1_800);
    arrival.check(&pool, &mut through);
    assert_eq!((through.len(), arrival.counts().fragments), (0, 2));
    arrival.turn(2_600);
    arrival.check(&pool, &mut through);
    let passed: Vec<u64> = through.iter().map(|checked| checked.id).collect();
    assert_eq!((passed, arrival.unchecked()), (vec![0, 1], 0));
}
