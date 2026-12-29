use std::cell::Cell;

use serde_json::Value;

use super::cell::arrival::{self, AT_OFFER, FRAGMENT, IN_TURN, Turn, Word};
use super::cell::binding::OwnerTurn;
use super::cell::ops::{BLOCK, BLOCKS, Class, Local, Op, Ops, Outcome, Pool, Request};
use super::cell::owner::{ENGINE_BUDGET, Storages, open, stop};
use super::cell::owner_tests::{Scratch, shape};
use super::cell::phases::{End, Plan};
use super::cell::phases_tests::FIRST_US;
use super::cell::sim::Sim;
use super::input::Fills;
use super::ops::{Counted, Ended};
use super::rig::Composed;
use super::rig_tests::member;
use super::run::{Given, Ran, five_phases};
use super::run_tests::{
    FULL_SEED, GOLDEN_COMPOSED, GOLDEN_SAMPLES, STEP_US, fixture_run_over, full_plan, full_tape,
    full_workload, phased, ruled,
};
use super::tape::Taped;
use crate::net::HEADER_LEN;
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;

const TURN: Turn = Turn {
    fragments: 32,
    copy_bytes: 33 * FRAGMENT,
};
const STRIDE: usize = HEADER_LEN + FRAGMENT;
/// `FRAGMENTS` gives the number of fragments per record, indexed by full-workload class.
const FRAGMENTS: [u64; 4] = [2, 2, 30, 1];
const PHASES: [&str; 7] = [
    "load",
    "fills-load",
    "steady",
    "saturation",
    "fills-reads",
    "restart",
    "refill",
];

fn laid(seed: u64, classes: &[Class]) -> Pool {
    laid_under(seed, classes, TURN)
}

fn laid_under(seed: u64, classes: &[Class], turn: Turn) -> Pool {
    let longest = classes.iter().map(Class::staged).max().unwrap();
    let pool = Pool::drawn(seed, longest, BLOCKS * FRAGMENT).unwrap();
    let pool = arrival::over(Some(pool), classes, STRIDE, Some((turn, 0)));
    pool.unwrap().expect("a pool")
}

struct Laid {
    plan: Plan,
    ran: Ran,
    bodies: Value,
    fragments: Value,
}

#[derive(Clone, Copy)]
struct Asked {
    population: u64,
    retired_units: u64,
    turn: Option<OwnerTurn>,
    fills: Fills,
    end: End,
    turned: Option<(u64, u64, usize)>,
}

const NO_FILLS: Fills = Fills {
    load: false,
    reads: false,
    seconds: 0,
};
const TWO_SECONDS: Fills = Fills {
    load: true,
    reads: true,
    seconds: 2,
};
const FIVE_PHASES: Asked = Asked {
    population: 0,
    retired_units: 531,
    turn: None,
    fills: NO_FILLS,
    end: End::Refill,
    turned: None,
};

fn laid_run(asked: Asked) -> Laid {
    let Asked {
        population,
        retired_units,
        turn,
        fills,
        end,
        turned,
    } = asked;
    let text = full_workload(population, retired_units, 8);
    let (mut composed, plan) = full_plan(population, retired_units, 8);
    composed.spared(fills, 8).unwrap();
    let tape = Taped::read(&full_tape(&text, population), None).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    let pool = laid(FULL_SEED, &plan.shape.classes);
    let arrival = pool.arrival.as_ref().expect("an arrival");
    if let Some((key, version, fragment)) = turned {
        let class = tape.load()[key as usize].request.class;
        let len = plan.shape.classes[class].staged();
        let slice = pool.slice(key, version, len).unwrap();
        let at = if fragment == 0 { 100 } else { 10 };
        arrival.flip(slice.start() / FRAGMENT + fragment, at);
    }
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn,
        member: Some(composed.member),
        fills,
        end,
        pool: Some(&pool),
        clocks: None,
    };
    let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    });
    let (bodies, fragments) = arrival.record();
    Laid {
        plan,
        ran,
        bodies,
        fragments,
    }
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or_else(|| panic!("a count: {value}"))
}

fn class_of(key: u64) -> usize {
    (SplitMix64::new(key ^ 0x5eed).next_u64() % 4) as usize
}

fn offers(line: &Value) -> u64 {
    let issued = |word: &str| count(&line["issued"][word]);
    issued("fill") + issued("replace") + count(&line["restarted"])
}

#[test]
fn a_run_in_fragments_evicts_in_its_phases_of_fills_refills_and_every_get_that_completes_reads_the_laid_bytes()
 {
    let population = ruled(531, 8);
    let asked = Asked {
        population,
        fills: TWO_SECONDS,
        ..FIVE_PHASES
    };
    let Laid {
        plan,
        ran,
        bodies,
        fragments,
    } = laid_run(asked);
    assert_eq!(ran.cell.cut, None);
    let stated = |name: &str| bodies[name].clone();
    assert_eq!(stated("word"), Word::Fragments.word());
    assert_eq!(
        (stated("begins"), stated("arrival")),
        (AT_OFFER.into(), IN_TURN.into())
    );
    let bounds = (stated("turn_fragments"), stated("turn_copy_bytes"));
    assert_eq!(bounds, (32.into(), (33 * FRAGMENT).into()));
    let mut named: Vec<&str> = fragments
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    named.sort_unstable();
    let mut phases = PHASES;
    phases.sort_unstable();
    assert_eq!(
        named, phases,
        "each phase's loop closes its counts under its name"
    );
    for phase in PHASES {
        let (line, counted) = (phased(&ran, phase), &fragments[phase]);
        let passed = count(&counted["bodies"]);
        assert_eq!(
            passed,
            offers(&line),
            "{phase}: each offer passes its checks once"
        );
        let odd = (count(&counted["mismatched"]), count(&counted["ahead"]));
        assert_eq!(odd, (0, 0), "{phase}");
        assert_eq!(count(&line["ended"]["get"]["mismatched"]), 0, "{phase}");
    }
    let load = phased(&ran, "load");
    assert_eq!(
        count(&load["restarted"]),
        0,
        "premise: the load's fills start once"
    );
    let folded: u64 = (0..population).map(|key| FRAGMENTS[class_of(key)]).sum();
    assert_eq!(count(&fragments["load"]["checked"]), folded);
    for phase in ["fills-load", "fills-reads"] {
        let line = phased(&ran, phase);
        let (issued, acked) = (
            count(&line["issued"]["fill"]),
            count(&line["ended"]["fill"]["acked"]),
        );
        assert!(issued > plan.shape.keys, "{phase}: {issued} new keys");
        assert_eq!(acked, issued, "{phase} {line}");
        assert!(count(&line["evicted"]) > 0, "{phase} {line}");
    }
    let refill = phased(&ran, "refill");
    assert_eq!(
        count(&refill["ended"]["fill"]["acked"]),
        population,
        "{refill}"
    );
    let hits = |phase: &str| count(&phased(&ran, phase)["ended"]["get"]["hit"]);
    for phase in ["steady", "saturation", "restart"] {
        assert!(hits(phase) > 0, "{phase}");
    }
    let saturation = ran
        .cell
        .samples
        .spanned("saturation")
        .expect("a saturation");
    let compared = saturation
        .compared_bytes
        .expect("a count of compared bytes");
    let edges = hits("saturation") * 2 * BLOCK as u64;
    assert!(
        compared >= edges,
        "{compared} bytes compared, {edges} at the hits' edges"
    );
    assert_eq!(ran.cell.samples.mismatched(), 0);
}

#[test]
fn under_the_planned_turn_a_load_in_fragments_fills_a_full_volume_behind_evictions_and_checks_each_fragment_once()
 {
    let turn = OwnerTurn {
        maintain: 1,
        rest_us: 1_000,
        puts: 4,
        run_waiters: 4,
        run_wait_us: 5_000,
        requests: 12,
    };
    let Laid {
        ran,
        bodies,
        fragments,
        ..
    } = laid_run(Asked {
        population: 3_000,
        turn: Some(turn),
        ..FIVE_PHASES
    });
    assert_eq!(ran.cell.cut, None);
    assert_eq!(bodies["begins"], AT_OFFER);
    let folded: u64 = (0..3_000).map(|key| FRAGMENTS[class_of(key)]).sum();
    for phase in ["load", "refill"] {
        let (line, counted) = (phased(&ran, phase), &fragments[phase]);
        assert_eq!(count(&line["ended"]["fill"]["acked"]), 3_000, "{line}");
        assert_eq!(line["refused"], serde_json::json!({}), "{line}");
        assert!(count(&line["evicted"]) > 1_000, "{line}");
        assert!(line["waits"].is_u64(), "{line}");
        let checked = (count(&counted["bodies"]), count(&counted["checked"]));
        assert_eq!(
            checked,
            (3_000, folded),
            "{phase}: each fill's fragments are checked once"
        );
        assert_eq!(count(&counted["ahead"]), 0, "{phase}");
    }
    let samples = ran.cell.samples.text();
    let opening = "{\"phase\":\"load\",\"begin_us\"";
    let rows = (samples.lines()).skip_while(|line| !line.starts_with(opening));
    let rows = rows.skip(1).take_while(|line| line.starts_with('['));
    assert_eq!(
        rows.count(),
        3_000,
        "one row for each fill of the load, from its offer"
    );
}

#[test]
fn a_refused_fill_in_fragments_of_the_load_and_of_a_phase_of_fills_is_offered_again_and_counts_under_its_pressure()
 {
    let caused = |line: &Value| -> Vec<(String, u64)> {
        let causes = line["refused"].as_object().unwrap().iter();
        causes
            .map(|(cause, times)| (cause.clone(), count(times)))
            .collect()
    };
    let overfilled = laid_run(Asked {
        population: 3_000,
        retired_units: 59,
        ..FIVE_PHASES
    });
    assert_eq!(overfilled.ran.cell.cut, None);
    let load = phased(&overfilled.ran, "load");
    let causes = caused(&load);
    let refusals: u64 = causes.iter().map(|(_, times)| times).sum();
    assert!(
        refusals > 0,
        "premise: the load overfills the volume: {load}"
    );
    let room = |(cause, _): &(String, u64)| cause.starts_with("reserve ");
    assert!(causes.iter().all(room), "{load}");
    assert_eq!(count(&load["restarted"]), refusals, "{load}");
    let ended = ["acked", "refused"].map(|word| count(&load["ended"]["fill"][word]));
    assert_eq!(ended, [3_000, 0], "{load}");
    let passed = count(&overfilled.fragments["load"]["bodies"]);
    assert_eq!(passed, 3_000 + refusals, "each start offers the body once");

    let pressed = laid_run(Asked {
        population: 952,
        retired_units: 59,
        fills: TWO_SECONDS,
        end: End::Saturation,
        ..FIVE_PHASES
    });
    assert_eq!(pressed.ran.cell.cut, None);
    for phase in ["fills-load", "fills-reads"] {
        let line = phased(&pressed.ran, phase);
        let causes = caused(&line);
        let named: Vec<&str> = causes.iter().map(|(cause, _)| cause.as_str()).collect();
        assert_eq!(named, ["reserve RetiredPressure"], "{phase} {line}");
        let refusals: u64 = causes.iter().map(|(_, times)| times).sum();
        let ended = |outcome: &str| count(&line["ended"]["fill"][outcome]);
        let restarted = count(&line["restarted"]);
        assert!(
            restarted > 0,
            "premise: a fill of {phase} starts again: {line}"
        );
        assert_eq!(refusals, restarted + ended("refused"), "{phase} {line}");
        assert!(ended("acked") > ended("refused"), "{phase} {line}");
        let passed = count(&pressed.fragments[phase]["bodies"]);
        assert_eq!(
            passed,
            offers(&line),
            "{phase}: each start offers the body once"
        );
    }
}

#[test]
fn a_byte_turned_in_one_fragment_of_the_load_ends_the_run_at_that_fill_by_name() {
    let population = ruled(531, 8);
    let Laid { ran, fragments, .. } = laid_run(Asked {
        population,
        turned: Some((0, 1, 0)),
        ..FIVE_PHASES
    });
    let cut = ran.cell.cut.as_ref().expect("a cut");
    assert_eq!(cut.what, "samples: a row of fill mismatched under load");
    let line = phased(&ran, "load");
    assert_eq!(count(&line["ended"]["fill"]["mismatched"]), 1, "{line}");
    assert_eq!(
        count(&line["ended"]["fill"]["acked"]),
        0,
        "key 0 is the load's first fill: {line}"
    );
    let named: Vec<&String> = fragments.as_object().unwrap().keys().collect();
    assert_eq!(named, ["load"], "the run ends in its load");
    let counted = &fragments["load"];
    assert_eq!(count(&counted["mismatched"]), 1);
}

#[test]
fn with_the_word_unset_the_run_lays_no_fragment_and_the_fixture_s_run_writes_the_golden_files() {
    let unset = |_: &str| None;
    let word = Word::named(&unset).unwrap();
    assert_eq!(word, Word::Whole);
    let planned = Some((TURN.fragments, TURN.copy_bytes));
    for edges in [false, true] {
        assert_eq!(
            arrival::asked(&unset, word, edges, planned),
            Ok(None),
            "{edges}"
        );
    }
    let ran = fixture_run_over(&|classes| {
        let pool = arrival::over(None, classes, STRIDE, None).unwrap();
        assert!(pool.is_none());
        pool
    });
    assert_eq!(ran.cell.cut, None);
    if include_str!("../../binding.rs") == include_str!("../../binding_start.rs") {
        return;
    }
    assert_eq!(ran.composed.as_deref(), Some(GOLDEN_COMPOSED));
    assert_eq!(ran.cell.samples.text(), GOLDEN_SAMPLES);
}

#[test]
fn a_turn_that_checks_a_fragment_or_hands_one_over_is_at_work_for_fills() {
    let (shape, scratch) = (shape(), Scratch::new());
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    let storages = Storages::default();
    let (record, tenure) = {
        let mut rig = Composed::over(&mut sim, &shape, member(ENGINE_BUDGET));
        open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()))
    };
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let one = Turn {
        fragments: 1,
        copy_bytes: FRAGMENT,
    };
    let pool = laid_under(6, &shape.classes, one);
    let arrival = pool.arrival.as_ref().expect("an arrival");
    let mut local = Local::new(&mut sim, &mut tenure, 6, &shape.classes).expect("a reader");
    local.pool = Some(&pool);
    let request = Request {
        op: Op::Fill,
        key: 1,
        version: 1,
        class: 1,
    };
    assert_eq!(local.start(1, request), None);
    let (mut ended, mut turns, mut now) = (Vec::new(), Vec::new(), 1_000u64);
    while ended.is_empty() && turns.len() < 64 {
        now += 100;
        let before = arrival.counts().fragments;
        local.turn(now);
        local.step(&mut ended);
        let [_, fill] = local.worked();
        turns.push((arrival.counts().fragments - before, fill));
    }
    assert_eq!(ended, [(1, Outcome::Acked)]);
    let object: usize = 256 + 200_000;
    assert_eq!(
        (FRAGMENT, object.div_ceil(FRAGMENT)),
        (8_192, 25),
        "premise"
    );
    let checks = [(1, true); 25];
    let copies = [(0, true); 24];
    assert_eq!(turns[..25], checks, "a turn that checks a fragment");
    assert_eq!(turns[25..49], copies, "a turn that hands a fragment over");
    assert_eq!(
        turns[49..],
        [(0, false)],
        "the turn of the fill's end, which the loop counts"
    );
}

#[test]
fn under_the_planned_turn_a_fill_in_fragments_whose_start_finds_every_fill_record_held_stays_in_flight_and_is_acknowledged()
 {
    let (shape, scratch) = (shape(), Scratch::new());
    let turn = OwnerTurn {
        maintain: 1,
        rest_us: 1_000,
        puts: 3,
        run_waiters: 3,
        run_wait_us: 5_000,
        requests: 6,
    };
    assert_eq!(
        shape.filling(),
        2,
        "premise: the tenure holds two fill records"
    );
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    let storages = Storages::default();
    let (record, tenure) = {
        let mut rig = Composed::over(&mut sim, &shape, member(ENGINE_BUDGET));
        rig.turn = Some(turn);
        open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()))
    };
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let storage = tenure.volume().storage();
    let pool = laid(6, &shape.classes);
    let now = Cell::new(1_000u64);
    let mut clock = || Some(now.get());
    let words = Ended::default();
    let mut local = Local::new(&mut sim, &mut tenure, 6, &shape.classes).expect("a reader");
    local.pool = Some(&pool);
    let of = (storage, shape.classes.as_slice(), u64::MAX);
    let ops = Counted::over(local, of, &mut clock, &words, false).unwrap();
    let mut ops = ops.under(Some(turn));
    let mut ended = Vec::new();
    for key in [1, 2, 3] {
        let request = Request {
            op: Op::Fill,
            key,
            version: 1,
            class: 0,
        };
        assert_eq!(ops.start(key, request), None, "{key}");
        assert_eq!(ops.begins(key, now.get()), now.get());
    }
    for _ in 0..4_096 {
        if ended.len() == 3 {
            break;
        }
        now.set(now.get() + 100);
        ops.turn(now.get());
        ops.step(&mut ended);
    }
    ended.sort_unstable_by_key(|&(id, _)| id);
    let acked = [1, 2, 3].map(|id| (id, Outcome::Acked));
    assert_eq!(ended, acked, "{:?}", ops.tally.refused);
    let waits = ops.tally.record_waits.expect("the planned turn's count");
    assert!(
        waits > 0,
        "premise: the third start finds both records held"
    );
    assert!(ops.tally.refused.is_empty(), "{:?}", ops.tally.refused);
    let counts = pool.arrival.as_ref().expect("an arrival").counts();
    assert_eq!(counts.bodies, 3 + waits, "each start offers the body once");
    drop(ops);
    stop(&mut sim, tenure).unwrap();
}

#[test]
fn an_invalidation_revokes_a_replace_of_its_key_whose_fragments_still_arrive() {
    let (shape, scratch) = (shape(), Scratch::new());
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    let storages = Storages::default();
    let (record, tenure) = {
        let mut rig = Composed::over(&mut sim, &shape, member(ENGINE_BUDGET));
        open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()))
    };
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let storage = tenure.volume().storage();
    let narrow = Turn {
        fragments: 2,
        copy_bytes: 3 * FRAGMENT,
    };
    let pool = laid_under(6, &shape.classes, narrow);
    let arrival = pool.arrival.as_ref().expect("an arrival");
    let now = Cell::new(1_000u64);
    let mut clock = || Some(now.get());
    let words = Ended::default();
    let mut local = Local::new(&mut sim, &mut tenure, 6, &shape.classes).expect("a reader");
    local.pool = Some(&pool);
    let of = (storage, shape.classes.as_slice(), u64::MAX);
    let mut ops = Counted::over(local, of, &mut clock, &words, false).unwrap();
    let mut ended = Vec::new();
    let asked = |op: Op, version: u64| Request {
        op,
        key: 1,
        version,
        class: 1,
    };
    macro_rules! turns {
        ($count:expr) => {{
            for _ in 0..$count {
                now.set(now.get() + 100);
                ops.turn(now.get());
                ops.step(&mut ended);
            }
            ended.clone()
        }};
    }
    assert_eq!(ops.start(1, asked(Op::Fill, 1)), None);
    assert_eq!(turns!(64), [(1, Outcome::Acked)]);
    assert_eq!(ops.start(2, asked(Op::Fill, 2)), None);
    assert_eq!(turns!(2), [(1, Outcome::Acked)]);
    assert_eq!(
        arrival.unchecked(),
        1,
        "premise: the replace's fragments still arrive"
    );
    let invalidated = ops.start(3, asked(Op::Invalidate, 1));
    let mut all = turns!(64);
    all.extend(invalidated.map(|outcome| (3, outcome)));
    all.sort_unstable_by_key(|&(id, _)| id);
    let expected = [
        (1, Outcome::Acked),
        (2, Outcome::Refused),
        (3, Outcome::Acked),
    ];
    assert_eq!(all, expected, "{:?}", ops.tally.refused);
    assert_eq!(
        ops.tally.refused.get("revoked"),
        Some(&1),
        "{:?}",
        ops.tally.refused
    );
    assert_eq!(arrival.unchecked(), 0);
    let read = ops.start(4, asked(Op::Get, 1));
    assert_eq!(
        read,
        Some(Outcome::Miss),
        "the invalidated key holds no object"
    );
    drop(ops);
    stop(&mut sim, tenure).unwrap();
}

#[test]
fn a_byte_turned_in_a_fragment_of_a_replace_ends_the_run_at_that_replace_by_name() {
    let population = 64;
    let text = full_workload(population, 531, 8);
    let tape = Taped::read(&full_tape(&text, population), None).unwrap();
    let (_, plan) = full_plan(population, 531, 8);
    let classes = &plan.shape.classes;
    let pool = laid(FULL_SEED, classes);
    let buffers = |request: &Request| {
        let len = classes[request.class].staged();
        let slice = pool.slice(request.key, request.version, len).unwrap();
        let first = slice.start() / FRAGMENT;
        first..first + len.div_ceil(FRAGMENT)
    };
    let open = tape.open();
    let fills = |request: &Request| request.op == Op::Fill || request.key >= population;
    let read_ahead = |upto: usize, buffer: usize| {
        let ahead = tape.load().iter().chain(&open[..upto]);
        let mut ahead = ahead.filter(|row| fills(&row.request));
        ahead.any(|row| buffers(&row.request).contains(&buffer))
    };
    let turned = open.iter().enumerate().find_map(|(at, row)| {
        let request = row.request;
        let fragment = (request.op == Op::Fill)
            .then(|| buffers(&request).position(|buffer| !read_ahead(at, buffer)));
        Some((request, fragment.flatten()?))
    });
    let (replaced, fragment) = turned.expect("a replace with a fragment that no fill ahead reads");
    assert!(replaced.version >= 2, "{replaced:?}");
    let Laid { ran, fragments, .. } = laid_run(Asked {
        population,
        end: End::Saturation,
        turned: Some((replaced.key, replaced.version, fragment)),
        ..FIVE_PHASES
    });
    let load = phased(&ran, "load");
    let filled = count(&load["ended"]["fill"]["acked"]);
    assert_eq!(
        filled, population,
        "premise: no fill of the load reads the turned buffer"
    );
    let cut = ran.cell.cut.as_ref().expect("a cut");
    let named = format!("steady: replace of key {} mismatched", replaced.key);
    assert_eq!(cut.what, named);
    assert_eq!(count(&fragments["steady"]["mismatched"]), 1);
}
