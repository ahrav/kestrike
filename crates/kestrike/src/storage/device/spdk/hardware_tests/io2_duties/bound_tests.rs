//! The bound volume's side of a measured run, with no volume: the plan of its tenure, what its rig brings, and the whole
//! hit span over the simulated rig.

use std::fmt::Write;

use serde_json::{Value, json};

use super::super::TICK;
use super::super::cell::device::{self, Spdk};
use super::super::cell::inputs::Workload;
use super::super::cell::owner::{CellRig, ENGINE_BUDGET};
use super::super::cell::phases;
use super::super::cell::shape::Planner;
use super::super::cell::sim::Sim;
use super::super::cell::tape::Tape;
use super::bound::{Asked, Bound, Local, most, played, shaped};
use super::client_tests::now_us;
use super::hit::Left;
use super::sizing::Plan;
use super::tenure::{Adapter, timed};
use super::tenure_tests::doubled;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::storage::owner_fixture::TestPlatform;

/// The sizes, the rates and the durations of the kind's sealed workload, whose file the start commit's tree does not hold.
fn sealed() -> Value {
    json!({
        "kind": "io2",
        "inputs": [{"path": "a", "sha256": "0".repeat(64)}],
        "sizes": {
            "object_bytes": [8192, 15_743, 241_011, 8076],
            "metadata_bytes": [48, 48, 48, 0],
            "weights": [1, 1, 1, 1],
            "large_object_bytes": 241_011,
            "volume_gib": 64,
            "population_objects": 600_000,
            "keys": "uniform",
        },
        "rates": {
            "concurrency": 8,
            "requests_per_second": 1000,
            "miss_share": 0.05,
            "raw_flush": false,
        },
        "durations": {
            "steady_s": 300,
            "saturation_s": 60,
            "restart_span_s": 60,
            "refill_cap_s": 1800,
        },
        "seeds": [1, 2, 3, 4, 5],
    })
}

/// The sealed workload with each member of `changed`, by its group and its name, in the place of its own.
fn workload(changed: &[(&str, &str, u64)]) -> Workload {
    let mut whole = sealed();
    for (group, member, value) in changed {
        assert!(whole[group][member].is_u64(), "{group}.{member}");
        whole[group][member] = json!(value);
    }
    Workload::parse(whole.to_string().as_bytes()).unwrap()
}

/// The time between two unit writes of a pass over the simulated rig, under which a pass of the small workload lasts five
/// seconds.
pub(super) const PACE_NS: u64 = 1_250_000_000;

/// A workload of 130 objects whose steady span is 11 seconds at 50 requests a second, planned on 64 MiB and sized by its
/// tape as a run sizes it. The open section holds the 3,000 rows of the workload's longest span at that rate. Its row
/// `nth` stands at `nth` times 20 ms and reads key `nth * 37 % 130`, but for each fifteenth row, which reads the next
/// key behind the population, as a miss does. The tape's other sections hold the least that its form admits.
pub(super) fn small() -> (phases::Plan, Tape) {
    const KEYS: u64 = 130;
    let workload = workload(&[
        ("sizes", "population_objects", KEYS),
        ("rates", "requests_per_second", 50),
        ("durations", "steady_s", 11),
    ]);
    let limit_us = now_us() + 90_000_000;
    let plan = workload.plan("a-run", 64 << 20, limit_us);
    let mut text = format!(
        "{{\"form\":1,\"kind\":\"io2\",\"seed\":5,\"workload_sha256\":\"{}\"}}\n",
        "3e0ea657b22e06a1acef3dba3c7cffe842613e7cb79b4d1386f500da88e60e37"
    );
    writeln!(text, "{{\"section\":\"load\",\"rows\":{KEYS}}}").unwrap();
    for key in 0..KEYS {
        writeln!(text, "[null,\"fill\",{key},{},1]", key % 4).unwrap();
    }
    text.push_str("{\"section\":\"open\",\"rows\":3000,\"rate\":50}\n");
    let mut new = KEYS;
    for nth in 0..3_000 {
        let key = match nth % 15 {
            14 => {
                new += 1;
                new - 1
            }
            _ => nth * 37 % KEYS,
        };
        writeln!(text, "[{},\"get\",{key},{},1]", nth * 20_000, key % 4).unwrap();
    }
    writeln!(text, "{{\"section\":\"saturation\",\"rows\":{KEYS}}}").unwrap();
    for key in 0..KEYS {
        writeln!(text, "[null,\"get\",{key},{},1]", key % 4).unwrap();
    }
    let tape = Tape::parse(&text).unwrap();
    (workload.sized(&plan, &tape).unwrap(), tape)
}

/// Plays the span of `asked` over the simulated rig, under a host-local record that the module wrote itself.
pub(super) fn over_the_rig(asked: &Asked<'_>) -> Left {
    over_the_rig_by(asked, &mut || Some(now_us()))
}

/// [`over_the_rig`] by the readings of `clock`.
pub(super) fn over_the_rig_by(asked: &Asked<'_>, clock: &mut dyn FnMut() -> Option<u64>) -> Left {
    let setup = owner_setup();
    let host = owner_records(&setup).host;
    let pair = Adapter::<Sim<'_>>::pair(&doubled());
    std::fs::remove_file(setup.state.join("authority")).unwrap();
    let local = Local::written(&setup.lock, pair).unwrap();
    let arena = asked.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &asked.shape);
    let records = local.records(&setup.lock, host);
    let left = played(&mut rig, &doubled(), records, asked, clock).unwrap();
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
    left
}

/// The bound volume's rig carries the tenure of the sealed workload: the stand's arena holds the plan's pools and the
/// reservation's buffers, the attach runs dry over them inside the stand's budget, and the gated owner's limits pass the
/// tenure's bounds. The plan holds each object of the population, and no plan holds one pass more. The tenure registers
/// the key by which the cell clears the volume's reservation behind each run of the kind.
#[test]
fn the_stand_s_arena_and_the_gated_limits_carry_the_plan_of_the_most_passes() {
    let cell = workload(&[]).plan("a-run", 64 << 30, 0);
    let shape = shaped(&cell).unwrap();
    let residents = [150_000; 4];
    let plan = most(|passes| Plan::new(&shape, &residents, 600_000, passes)).unwrap();
    let slots = plan.layout.slots;
    println!("{slots} passes of {} units", plan.layout.slot_units);
    assert!(slots >= 206 + 2, "{slots} passes");
    assert!(Plan::new(&shape, &residents, 600_000, slots + 1).is_err());
    let bound = Bound::new().unwrap();
    let key = Adapter::<Spdk<'_, '_>>::pair(&bound).key;
    assert_eq!(key.encode(), 0x1_0000_0001);
    let limits = Adapter::<Spdk<'_, '_>>::limits(&bound);
    timed(limits).unwrap();
    let arena = device::arena(&shape, TestPlatform::heap(4096)).unwrap();
    let planner = Planner {
        table_depth: shape.values().table_depth,
        tick: TICK,
        budget: ENGINE_BUDGET,
    };
    plan.carried((64 << 30, &planner), &arena, limits).unwrap();
    let storage = plan.storage().unwrap();
    plan.attachable(&storage, &arena, (&planner, limits))
        .unwrap();
}

/// A run of the module's own parts over the simulated rig plays the span whole: the tenure takes the host-local record
/// that the module wrote, and the span plays the tape's steady rows of loaded keys, each once and at its own offset
/// from the span's begin, by the keys and the offsets that the tape's rule gives and the samples hold. The tape is one
/// that the workload's own sizing admits. The capture that the report named last stays under the slots planned. A run
/// whose time ends ahead of its span's end is cut in the stage that stood at its limit, and the tenure stops clean. A
/// driver that plays one loaded key in another's place, or that ends a stage behind its limit, fails here.
#[test]
fn a_run_plays_its_span_under_the_record_it_wrote_and_ends_at_its_limit() {
    let (cell, tape) = small();
    let mut asked = Asked::of(&cell, &tape).unwrap();
    assert_eq!(
        (asked.plan.paced_unit_ns, asked.plan.timed),
        (100_000, true)
    );
    // The rows that the span plays, by the tape's own rule: each of the first 550 but every fifteenth, at its offset.
    let rows = (0..550).filter(|nth| nth % 15 != 14);
    let expected: Vec<(u64, u64)> = rows.map(|nth| (nth * 20_000, nth * 37 % 130)).collect();
    asked.plan.paced_unit_ns = PACE_NS;
    let left = over_the_rig(&asked);
    assert_eq!(left.span.withheld(), None, "{:?}", left.span);
    assert_eq!(left.span.counts.hits, expected.len() as u64);
    let text = left.samples.text();
    let lines = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect(line));
    let lines: Vec<Value> = lines.collect();
    let at = lines.iter().position(|line| line["phase"] == "steady");
    let at = at.expect("the span's phase");
    let begin_us = lines[at]["begin_us"].as_u64().unwrap();
    let rows = lines[at + 1..].iter().take_while(|line| line.is_array());
    let mut played = Vec::new();
    for row in rows {
        assert_eq!((&row[3], &row[6]), (&json!("get"), &json!("hit")), "{row}");
        let intended_us = row[0].as_u64().unwrap();
        played.push((intended_us - begin_us, row[4].as_u64().unwrap()));
    }
    played.sort_unstable();
    assert_eq!(played, expected);
    assert!(
        left.used < asked.plan.layout.slots,
        "capture {} named",
        left.used
    );
    // Three seconds into a run, its load is over and the first of the two passes that a span opens behind, of five
    // seconds each, still flies: the run's time ends while the span waits for its opening, and the cut says so.
    asked.limit_us = now_us() + 3_000_000;
    let left = over_the_rig(&asked);
    let late_us = now_us().saturating_sub(asked.limit_us);
    assert_eq!(left.span.withheld(), Some("cut"), "{:?}", left.span);
    let cut = left.span.cut.unwrap();
    let ended = "the tenure ended while the span Loaded";
    assert_eq!((cut.what.as_str(), cut.unproven), (ended, false));
    assert!(
        late_us < 2_000_000,
        "the run ended {late_us} us behind its limit"
    );
}

/// A run stops at the first reading of its time that gives none, whatever the readings behind it give. Each of sixteen
/// readings in a row is lost once, early in the load: one of them is the reading of the run's time in the watch's call
/// ahead of the duties, which the call behind the duties follows with a reading inside the limit. A stop that the later
/// reading takes back plays the span whole, and fails here.
#[test]
fn a_run_whose_time_reads_none_once_stops_whatever_the_next_reading_gives() {
    let (cell, tape) = small();
    let mut asked = Asked::of(&cell, &tape).unwrap();
    asked.plan.paced_unit_ns = PACE_NS;
    for lost in 300..316 {
        let mut reads = 0;
        let mut clock = || {
            reads += 1;
            (reads != lost).then(now_us)
        };
        let left = over_the_rig_by(&asked, &mut clock);
        let span = &left.span;
        assert_eq!(span.withheld(), Some("cut"), "reading {lost}: {span:?}");
        assert_eq!(span.counts.hits, 0, "reading {lost}: {span:?}");
    }
}

/// The load states two figures, and each holds its own two readings. The case's clock counts its readings, so no two
/// of them give one instant, and the run ends behind its load. The time between the marks of the load's phase is the
/// samples file's. The last fill's end is the first reading behind the step that took its acknowledgement: it stands
/// inside the phase, ahead of the reading that closed it, since the phase closes in the watch's call behind the duties'
/// turn. A load that states the close of its phase as the end of its last fill gives one figure for both, and fails
/// here.
#[test]
fn the_load_states_the_end_of_its_last_fill_apart_from_the_close_of_its_phase() {
    let (cell, tape) = small();
    let mut asked = Asked::of(&cell, &tape).unwrap();
    asked.plan.paced_unit_ns = PACE_NS;
    asked.limit_us = 2_000_000;
    let mut reads = 0;
    let mut clock = || {
        reads += 1;
        Some(reads)
    };
    let left = over_the_rig_by(&asked, &mut clock);
    let load = left
        .span
        .load
        .expect("the load ended inside the run's readings");
    let text = left.samples.text();
    let marks = ["begin_us", "end_us"].map(|edge| {
        let lines = text.lines().map(serde_json::from_str::<Value>);
        let mut held = lines
            .map_while(Result::ok)
            .filter(|line| line["phase"] == "load");
        held.find_map(|line| line[edge].as_u64()).expect(text)
    });
    assert_eq!(load.phase_us, marks[1] - marks[0], "{text}");
    let fills_us = load.fills_ended_us;
    assert!(0 < fills_us && fills_us < load.phase_us, "{load:?}");
}

/// `RECORD` states a span's requests by their ends at the front, and beside them the rows that the samples file took.
/// A samples file that is full refuses the row of a hit that the front had counted: the span is cut there, the requests
/// that ended are one more than the rows written, and the rows written are the rows of the published text. A record
/// that states the ends as the count of its samples fails here.
#[test]
fn a_span_cut_at_a_full_samples_file_states_its_request_ends_apart_from_its_rows() {
    let (cell, tape) = small();
    let mut asked = Asked::of(&cell, &tape).unwrap();
    asked.plan.paced_unit_ns = PACE_NS;
    asked.samples = 4096;
    let left = over_the_rig(&asked);
    assert_eq!(left.span.withheld(), Some("cut"), "{:?}", left.span);
    let text = left.samples.text();
    let steady = text.split("\"phase\":\"steady\"").nth(1).expect(text);
    let rows = steady.lines().filter(|line| line.starts_with('[')).count();
    assert!(rows > 0, "{text}");
    let stated = left.span.json("io2", None, None);
    let counted = ["rows_written", "requests_ended", "hits_ended"].map(|member| &stated[member]);
    assert_eq!(
        json!(counted),
        json!([rows, rows + 1, rows + 1]),
        "{stated}"
    );
    assert_eq!((stated.get("completed"), stated.get("hits")), (None, None));
}

/// The plan of the most passes is asked of every count that it rules on, the last count among them. A planner that
/// admits each count up to one gives that count's plan, whether the count is 1, lies inside, or is the last count that
/// a plan can hold, and a planner that admits no pass is refused. A search that takes the last count for refused
/// without asking gives one pass fewer than a planner that admits every count holds.
#[test]
fn the_most_passes_are_asked_up_to_the_last_count() {
    let cell = workload(&[]).plan("a-run", 64 << 30, 0);
    let base = Plan::new(&shaped(&cell).unwrap(), &[150_000; 4], 600_000, 1).unwrap();
    let of = |last: u32, passes: u32| {
        let mut plan = base.clone();
        plan.layout.slots = passes;
        (passes <= last).then_some(plan).ok_or("refused".to_owned())
    };
    for last in [1, 2, 7, u32::MAX - 1, u32::MAX] {
        let plan = most(|passes| of(last, passes)).unwrap();
        assert_eq!(plan.layout.slots, last);
    }
    assert!(most(|passes| of(0, passes)).is_err());
}
