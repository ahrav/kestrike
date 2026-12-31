use serde_json::{Value, json};

use super::cell::binding::OwnerTurn;
use super::cell::inputs_tests::{admitted, given};
use super::cell::measure_tests::on_low_cpus;
use super::cell::owner_tests::Scratch;
use super::cell::phases::{End, Plan};
use super::cell::phases_tests::FIRST_US;
use super::cell::sim::Sim;
use super::cell::tools::sha256_of;
use super::input::{Composed, Fills};
use super::input_tests::WORKLOAD;
use super::measure::checked;
use super::run::{Given, Ran, five_phases, past};
use super::run_tests::{FULL_RATE, FULL_SEED, STEP_US, full_plan, full_workload, phased};
use super::tape::Taped;
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;

pub(super) const TURN: OwnerTurn = OwnerTurn {
    kind: super::cell::binding::UNMAPPED,
    small_puts: 0,
    maintain: 1,
    rest_us: 1_000,
    puts: 2,
    run_waiters: 2,
    run_wait_us: 5_000,
    requests: 4,
};
pub(super) const POPULATION: u64 = 40;
pub(super) const RETIRED: u64 = 531;
pub(super) const ROWS: u64 = FULL_RATE * 4;
pub(super) const NEW: u64 = ROWS / 2 - 1;
pub(super) const YOUNG: u64 = 4;

pub(super) fn new_keys_tape(workload: &str, asked: u64) -> String {
    let class = |key: u64| SplitMix64::new(key ^ 0x5eed).next_u64() % 4;
    let digest = sha256_of(workload.as_bytes());
    let mut text = format!(
        "{{\"form\":1,\"kind\":\"made-full\",\"seed\":{FULL_SEED},\"workload_sha256\":\"{digest}\"}}\n"
    );
    text.push_str(&format!("{{\"section\":\"load\",\"rows\":{POPULATION}}}\n"));
    for key in 0..POPULATION {
        text.push_str(&format!("[null,\"fill\",{key},{},1]\n", class(key)));
    }
    text.push_str(&format!(
        "{{\"section\":\"open\",\"rows\":{ROWS},\"rate\":{FULL_RATE}}}\n"
    ));
    let young = |at: u64| POPULATION - 1 - (at / 2) % asked;
    for at in 0..ROWS {
        let offset = at * 1_000_000 / FULL_RATE;
        let key = match at % 2 {
            0 if at < 2 * NEW => POPULATION + at / 2,
            0 => young(at - 1),
            _ => young(at.min(2 * NEW - 1)),
        };
        text.push_str(&format!("[{offset},\"get\",{key},{},1]\n", class(key)));
    }
    text.push_str(&format!(
        "{{\"section\":\"saturation\",\"rows\":{POPULATION}}}\n"
    ));
    for at in 0..POPULATION {
        let key = POPULATION - 1 - at % asked;
        text.push_str(&format!("[null,\"get\",{key},{},1]\n", class(key)));
    }
    text
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or_else(|| panic!("a count: {value}"))
}

fn sized_under(planned: bool, fills: Fills, asked: u64) -> (Composed, Plan, Taped) {
    let text = full_workload(POPULATION, RETIRED, 1);
    let (mut composed, plan) = full_plan(POPULATION, RETIRED, 1);
    composed.turned(planned);
    composed.spared(fills, 1).unwrap();
    let tape = Taped::read(&new_keys_tape(&text, asked), None).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    (composed, plan, tape)
}

pub(super) fn ran_under(turn: Option<OwnerTurn>, end: End, asked: u64) -> (u64, Ran) {
    let (composed, plan, tape) = sized_under(turn.is_some(), Fills::default(), asked);
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn,
        member: Some(composed.member),
        fills: Fills::default(),
        end,
        pool: None,
        clocks: None,
    };
    let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    });
    (plan.shape.keys, ran)
}

super::cell::binding::head_form! {
#[test]
fn a_tape_of_more_new_keys_than_the_table_holds_runs_under_the_planned_turn_to_its_end_and_each_hit_is_the_pattern_s_bytes()
 {
    let (keys, ran) = ran_under(Some(TURN), End::Refill, YOUNG);
    assert_eq!(keys, POPULATION, "the table holds the population's keys");
    assert!(NEW > keys + 1, "premise: more new keys than object slots");
    let first = "        fresh: past(plan, tape),\n";
    assert_eq!(include_str!("run.rs").matches(first).count(), 1);
    assert_eq!(ran.cell.cut, None);
    for phase in ["load", "steady", "saturation", "restart", "refill"] {
        let line = phased(&ran, phase);
        let waiting = match phase {
            "restart" => count(&line["issued"]["fill"]),
            _ => 0,
        };
        let held = match waiting {
            0 => json!({}),
            fills => json!({"reserve Bootstrapping": fills}),
        };
        assert_eq!(line["refused"], held, "{line}");
        for word in ["get", "fill", "invalidate", "replace"] {
            let ended = &line["ended"][word];
            let odd = (count(&ended["mismatched"]), count(&ended["error"]));
            assert_eq!(odd, (0, 0), "{line}");
        }
        let unfilled = count(&line["ended"]["fill"]["refused"]);
        assert_eq!(unfilled, count(&line["history"]) + waiting, "{line}");
        assert_eq!(unfilled > 0, phase == "restart", "{line}");
    }
    let gets = |line: &Value| {
        let ended = &line["ended"]["get"];
        (count(&ended["hit"]), count(&ended["miss"]))
    };
    let steady = phased(&ran, "steady");
    let (hits, misses) = gets(&steady);
    assert_eq!(hits + misses, ROWS, "{steady}");
    assert!(misses >= NEW && hits > 0, "{steady}");
    let fills = count(&steady["ended"]["fill"]["acked"]);
    assert_eq!(fills, misses, "each miss is filled: {steady}");
    let evicted = count(&steady["evicted"]);
    assert!(evicted + 1 >= fills && evicted > keys + 1, "{steady}");
    let saturation = phased(&ran, "saturation");
    let (hits, misses) = gets(&saturation);
    assert!(hits > 0, "{saturation}");
    let fills = count(&saturation["ended"]["fill"]["acked"]);
    assert_eq!(fills, misses, "{saturation}");
    let restart = phased(&ran, "restart");
    let (hits, misses) = gets(&restart);
    assert!(hits > 0 && misses > 0, "{restart}");
}
}

#[test]
fn the_same_tape_under_the_cell_s_turn_sizes_a_slot_for_each_of_its_keys_and_evicts_nothing() {
    let (keys, ran) = ran_under(None, End::Saturation, YOUNG);
    assert_eq!(keys, POPULATION + NEW);
    assert_eq!(ran.cell.cut, None);
    let steady = phased(&ran, "steady");
    let ended = &steady["ended"]["get"];
    assert_eq!(
        (count(&ended["hit"]), count(&ended["miss"])),
        (ROWS - NEW, NEW)
    );
    assert_eq!(count(&steady["evicted"]), 0, "{steady}");
}

#[test]
fn the_planned_turn_sizes_the_population_and_the_spare_slots_and_a_phase_of_fills_starts_past_the_tape_s_keys()
 {
    let asked = Fills {
        load: true,
        reads: false,
        seconds: 1,
    };
    let spare = 1 + RETIRED;
    for (fills, spare) in [(Fills::default(), 0), (asked, spare)] {
        let (composed, cell, tape) = sized_under(false, fills, YOUNG);
        assert_eq!(cell.shape.keys, POPULATION + NEW + spare);
        assert_eq!(
            past(&cell, &tape),
            cell.shape.keys,
            "as under the cell's turn"
        );
        let rows = ROWS as f64;
        let above = 4 * rows.sqrt().ceil() as u64;
        let expected = ROWS.div_ceil(20);
        let count = POPULATION + expected + above + spare;
        assert_eq!(composed.counted(), Some([count, expected, above, spare]));

        let (composed, planned, tape) = sized_under(true, fills, YOUNG);
        assert_eq!(planned.shape.keys, POPULATION + spare);
        assert_eq!(composed.counted(), Some([POPULATION + spare, 0, 0, spare]));
        let first = past(&planned, &tape);
        assert_eq!(first, (POPULATION + NEW).max(POPULATION + spare));
        let named = tape.open().iter().map(|row| row.request.key).max();
        assert!(named.is_some_and(|last| last < first), "{named:?}");
    }
}

const DRIVE_MOST: u64 = 1_801_225;
const DRIVE_RATE: u64 = 87_500;
const ENVELOPE: &str = "KESTRIKE_CELL_WORKLOAD: storage: Envelope(EngineBudgetExceeded { limit: 268435456, used: 0, requested: ";

fn drive_file(population: u64, rate: u64) -> String {
    format!(
        concat!(
            r#"{{"kind":"made-drive","inputs":[],"sizes":{{"object_bytes":[8192,15743,241011,8076],"#,
            r#""metadata_bytes":[48,48,48,0],"weights":[1,1,1,1],"large_object_bytes":241011,"#,
            r#""volume_gib":120,"population_objects":{population},"keys":"uniform"}},"#,
            r#""rates":{{"concurrency":8,"requests_per_second":{rate},"miss_share":0.05,"raw_flush":false}},"#,
            r#""durations":{{"steady_s":48,"saturation_s":60,"restart_span_s":48,"refill_cap_s":3600}},"#,
            r#""seeds":[1],"composition":{{"retired_units":531,"invalidate_share":0,"#,
            r#""replace_share":0,"attach_budget_bytes":1073741824}}}}"#
        ),
        population = population,
        rate = rate,
    )
}

fn drive_planned(population: u64, (planned, fills): (bool, Fills)) -> Result<(), String> {
    let composed = Composed::parse(drive_file(population, DRIVE_RATE).as_bytes());
    let mut composed = composed.unwrap_or_else(|why| panic!("{why}"));
    composed.turned(planned);
    composed.spared(fills, 8)?;
    let bytes = composed.workload.volume_bytes();
    let plan = composed.workload.plan("run", bytes, u64::MAX);
    composed.held(&plan)?;
    composed.planned(&plan)
}

super::cell::binding::head_form! {
#[test]
fn the_planned_turn_admits_the_largest_population_of_a_drive_s_table_at_a_rate_whose_new_keys_the_cell_s_turn_refuses()
 {
    let none = Fills::default();
    assert_eq!(drive_planned(DRIVE_MOST, (true, none)), Ok(()));
    assert_eq!(
        drive_planned(DRIVE_MOST + 1, (true, none)),
        Err(format!("{ENVELOPE}268438896 }})")),
        "one key more passes the engine budget"
    );
    assert_eq!(
        drive_planned(DRIVE_MOST, (false, none)),
        Err(format!(
            "{ENVELOPE}331734384 }}): the input check plans 2019425 keys, the 1801225 of the population, 210000 expected new keys of the open rows, 8200 above them and 0 spare slots, and the largest count that this plan holds is 1801225"
        ))
    );
    let fits = DRIVE_MOST - 210_000 - 8_200;
    assert_eq!(drive_planned(fits, (false, none)), Ok(()));
    assert!(drive_planned(fits + 1, (false, none)).is_err());

    let asked = Fills {
        load: true,
        reads: true,
        seconds: 48,
    };
    let spare = 8 + 531;
    assert_eq!(drive_planned(DRIVE_MOST - spare, (true, asked)), Ok(()));
    let count = DRIVE_MOST + 1;
    let population = count - spare;
    assert_eq!(
        drive_planned(population, (true, asked)),
        Err(format!(
            "{ENVELOPE}268438896 }}): under KESTRIKE_CELL_TURN=plan the input check plans {count} keys, the {population} of the population and {spare} spare slots, since the fill behind a get of a new key takes a slot that an eviction freed, and the largest count that this plan holds, the population and those spare slots, is {DRIVE_MOST}"
        ))
    );
}
}

super::cell::binding::head_form! {
#[test]
fn a_run_in_fragments_on_a_drive_counts_its_packet_buffers_into_the_pools_and_holds_the_largest_table_of_a_run_in_whole_bodies()
 {
    let _memory = super::cell::binding::holding_mib(810);
    use super::cell::shape::{Arena, charged};
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let check = |population: u64, bodies: &str| {
        let workload = scratch.path().join(format!("drive-{population}.json"));
        let text = drive_file(population, DRIVE_RATE);
        let changes = [
            ("made-drive", "nvme"),
            ("\"retired_units\":531", "\"retired_units\":1416"),
        ];
        let text = changes.iter().fold(text, |text, (from, to)| {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text.replace(from, to)
        });
        std::fs::write(&workload, text).unwrap();
        let bytes = (120_u64 << 30).to_string();
        let changes = [
            ("WORKLOAD", workload.to_str().unwrap()),
            ("SEED", "1"),
            ("CLASS", "characterization"),
            ("TURN", "plan"),
            ("BYTES", bytes.as_str()),
            ("BODIES", bodies),
            ("COMPARE", "edges"),
        ];
        let changed = given(&whole, &changes);
        let read = on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)));
        read.map(|read| {
            let shape = &read.plan.shape;
            let pools = Arena::Cell.pools(shape).map(|pools| pools.charges());
            let attach = charged(shape, Arena::Cell);
            (shape.keys, shape.values().packets, pools, attach)
        })
    };
    let (keys, packets, pools, attach) = check(DRIVE_MOST, "whole").unwrap();
    assert_eq!(
        (keys, packets, pools),
        (DRIVE_MOST, None, Ok([50_331_648, 8_200]))
    );
    assert!(attach.is_ok(), "the table is charged: {attach:?}");
    let lent = Ok([4_479_516_672, 5_415_520]);
    assert_eq!(
        check(DRIVE_MOST, "fragments"),
        Ok((DRIVE_MOST, Some(270_366), lent, attach)),
        "the packet buffers add to the pools' backing and records and to no charge of the table"
    );
    assert_eq!(
        check(DRIVE_MOST + 1, "fragments").map(drop),
        Err(format!("{ENVELOPE}268438896 }})")),
        "one key more passes the engine budget"
    );
}
}

super::cell::binding::head_form! {
#[test]
fn the_cell_charges_a_table_of_the_host_plan_s_most_slots_no_more_than_the_plan_and_on_a_drive_both_pass_the_default_budget()
 {
    use crate::host::config::ENGINE_BYTES;
    use crate::host::plan::sizing::Sizing;
    const SLOTS: u64 = 1_835_008;
    const DRIVE: u64 = 120 << 30;
    // The product lays slots for the removals of 80 ms at 87,700 objects a second above the table and its 64 spare slots.
    const REMOVALS: u64 = 7_016;
    let small = Sizing::of(2 << 30, SLOTS - 64, 1024, ENGINE_BYTES, None);
    let small = small.unwrap_or_else(|refused| panic!("{refused}"));
    let entries = small.layout.entries;
    assert_eq!(
        (u64::from(entries), small.engine_charge),
        (SLOTS, 268_336_496)
    );
    let refused = Sizing::of(DRIVE, SLOTS - 64, 241_011, ENGINE_BYTES, None).unwrap_err();
    let asked = "storage: EngineBudgetExceeded { limit: 268435456, used: 0, requested: 272723312 }";
    assert!(refused.refusal.starts_with(asked), "{refused}");
    let lifted = Sizing::of(DRIVE, SLOTS - 64 - REMOVALS, 241_011, 1 << 29, None);
    let plan = lifted.unwrap_or_else(|refused| panic!("{refused}"));
    let entries = plan.layout.entries;
    assert_eq!(
        (u64::from(entries), plan.engine_charge),
        (SLOTS, 272_747_888)
    );

    let composed = Composed::parse(drive_file(SLOTS - 1, DRIVE_RATE).as_bytes()).unwrap();
    let shape = composed.workload.plan("run", DRIVE, u64::MAX).shape;
    assert_eq!(
        shape.keys + 1,
        SLOTS,
        "the cell's storage holds one slot more than its keys"
    );
    let refused = shape.plan(false).map(drop).unwrap_err();
    let cell = refused
        .strip_prefix(
            "storage: Envelope(EngineBudgetExceeded { limit: 268435456, used: 0, requested: ",
        )
        .and_then(|rest| rest.strip_suffix(" })"))
        .and_then(|bytes| bytes.parse::<usize>().ok());
    let cell = cell.unwrap_or_else(|| panic!("{refused}"));
    assert_eq!(cell, 272_719_216);
    assert!(cell <= plan.engine_charge);
    assert_eq!(plan.engine_charge - cell, 28_672);
}
}

super::cell::binding::head_form! {
#[test]
fn the_input_check_plans_the_population_s_table_under_the_planned_turn_and_the_tape_s_keys_under_the_cell_s()
 {
    let _memory = super::cell::binding::holding_mib(1_250);
    let scratch = Scratch::new();
    let workload = scratch.path().join("composed.json");
    let changes = [
        ("\"kind\": \"made-composed\"", "\"kind\": \"nvme\""),
        ("\"retired_units\": 150,", "\"retired_units\": 8000,"),
        (
            "\"requests_per_second\": 6,",
            "\"requests_per_second\": 1000000,",
        ),
        ("\"steady_s\": 2,", "\"steady_s\": 33,"),
    ];
    let mut text = WORKLOAD.to_owned();
    for (from, to) in changes {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text = text.replace(from, to);
    }
    std::fs::write(&workload, text).unwrap();
    let whole = given(
        &admitted(&scratch),
        &[
            ("WORKLOAD", workload.to_str().unwrap()),
            ("SEED", "34"),
            ("CLASS", "characterization"),
        ],
    );
    let check = |turn: &str| {
        let changed = given(&whole, &[("TURN", turn)]);
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let read = check("plan").unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(read.composed.counted(), Some([8, 0, 0, 0]));
    assert_eq!(read.plan.shape.keys, 8);
    let refused = check("cell").map(drop).unwrap_err();
    assert_eq!(
        refused,
        "KESTRIKE_CELL_WORKLOAD: bytes: the metadata prefix fills the volume: the input check plans 4147988 keys, the 8 of the population, 4125000 expected new keys of the open rows, 22980 above them and 0 spare slots, and the largest count that this plan holds is 753826"
    );
}
}
