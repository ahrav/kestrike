use std::cell::Cell;

use serde_json::Value;

use super::cell::clocked::Clocks;
use super::cell::ops::SHARDS;
use super::cell::owner::{Cut, ENGINE_BUDGET, Opened, Shape};
use super::cell::owner_tests::Scratch;
use super::cell::phases::{self, End, PHASES, Plan, REFILL_OPENS, SERVE_OPENS, Stretch};
use super::cell::phases_tests::{FIRST_US, WARM_TAPE, planned};
use super::cell::sim::Sim;
use super::cell::tape::Tape;
use super::cell::tools::sha256_of;
use super::input::{Composed, Fills, Member};
use super::ops::Current;
use super::rig::made;
use super::run::{Bench, Given, Ran, Runner, five_phases};
use super::tape::Taped;
use crate::storage::AttachFacts;
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::facts_for;

pub(super) const STEP_US: u64 = 250;

fn plain_run(plan: &Plan) -> (Ran, u64) {
    plain_run_under(plan, None)
}

fn plain_run_under(plan: &Plan, clocks: Option<&Clocks>) -> (Ran, u64) {
    let (scratch, tape) = (Scratch::new(), Taped::read(WARM_TAPE, None).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let now = Cell::new(FIRST_US);
    let given = Given {
        plan,
        tape: &tape,
        turn: None,
        member: None,
        fills: Fills::default(),
        end: End::Refill,
        pool: None,
        clocks,
    };
    let ran = five_phases(&mut rig, scratch.path(), &given, || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    });
    (ran, now.get())
}

fn cell_run(plan: &Plan) -> (phases::Ran, u64) {
    let (scratch, tape) = (Scratch::new(), Tape::parse(WARM_TAPE).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let now = Cell::new(FIRST_US);
    let ran = phases::five_phases(&mut rig, scratch.path(), plan, &tape, || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    });
    (ran, now.get())
}

#[test]
fn a_run_with_no_member_equals_the_cell_s_five_phases_reading_for_reading() {
    let whole = planned(200_000);
    let cut = Plan {
        limit_us: FIRST_US + 2_500_000,
        ..whole.clone()
    };
    for (plan, ends) in [(whole, None), (cut, Some("limit"))] {
        let from = made();
        let (mine, mine_at) = plain_run(&plan);
        let (cell, cell_at) = cell_run(&plan);
        assert_eq!(cell.cut.as_ref().map(|cut| cut.what.as_str()), ends);
        assert_eq!(mine.cell.cut, cell.cut);
        assert_eq!(mine.cell.samples.text(), cell.samples.text());
        assert_eq!(mine.cell.opens, cell.opens);
        assert_eq!(mine.cell.peaks, cell.peaks);
        assert_eq!(mine.cell.drained, cell.drained);
        assert_eq!(mine.cell.written, cell.written);
        assert_eq!(mine.cell.busy.len(), cell.busy.len());
        assert_eq!(mine.cell.restart_wait_us, cell.restart_wait_us);
        assert_eq!(mine_at, cell_at, "the runs read the clock as often");
        assert_eq!((mine.composed, made()), (None, from));
        if ends.is_none() {
            let opened: Vec<Opened> = cell.opens.iter().map(|open| open.open).collect();
            assert_eq!(opened, [Opened::Cold, Opened::Warm, Opened::Cold]);
            assert!(cell.samples.whole() && cell.samples.text().lines().count() > 40);
        }
    }
}

pub(super) const FULL_SEED: u64 = 7;
pub(super) const FULL_RATE: u64 = 100;
const FULL_BYTES: u64 = 64 << 20;

pub(super) fn full_workload(population: u64, retired_units: u64, concurrency: u32) -> String {
    format!(
        concat!(
            r#"{{"kind":"made-full","inputs":[],"sizes":{{"object_bytes":[8192,15743,241011,8076],"#,
            r#""metadata_bytes":[48,48,48,0],"weights":[1,1,1,1],"large_object_bytes":241011,"#,
            r#""volume_gib":1,"population_objects":{population},"keys":"uniform"}},"#,
            r#""rates":{{"concurrency":{concurrency},"requests_per_second":{rate},"miss_share":0.05,"raw_flush":false}},"#,
            r#""durations":{{"steady_s":4,"saturation_s":1,"restart_span_s":2,"refill_cap_s":3600}},"#,
            r#""seeds":[{seed}],"composition":{{"retired_units":{retired_units},"invalidate_share":0.05,"#,
            r#""replace_share":0.1,"attach_budget_bytes":268435456}}}}"#
        ),
        population = population,
        concurrency = concurrency,
        rate = FULL_RATE,
        seed = FULL_SEED,
        retired_units = retired_units,
    )
}

pub(super) fn full_tape(workload: &str, population: u64) -> String {
    let mut draws = SplitMix64::new(FULL_SEED);
    let class = |key: u64| SplitMix64::new(key ^ 0x5eed).next_u64() % 4;
    let digest = sha256_of(workload.as_bytes());
    let mut text = format!(
        "{{\"form\":1,\"kind\":\"made-full\",\"seed\":{FULL_SEED},\"workload_sha256\":\"{digest}\"}}\n"
    );
    text.push_str(&format!("{{\"section\":\"load\",\"rows\":{population}}}\n"));
    for key in 0..population {
        text.push_str(&format!("[null,\"fill\",{key},{},1]\n", class(key)));
    }
    let rows = FULL_RATE * 4;
    text.push_str(&format!(
        "{{\"section\":\"open\",\"rows\":{rows},\"rate\":{FULL_RATE}}}\n"
    ));
    let mut misses = 0;
    for i in 0..rows {
        let offset = i * 1_000_000 / FULL_RATE;
        let (point, key) = (draws.next_u64() % 100, draws.next_u64() % population);
        let (word, key, version) = match point {
            ..5 => {
                misses += 1;
                ("get", population + misses - 1, 1)
            }
            5..10 => ("invalidate", key, 1),
            10..20 => ("replace", key, i + 2),
            20.. => ("get", key, 1),
        };
        text.push_str(&format!(
            "[{offset},\"{word}\",{key},{},{version}]\n",
            class(key)
        ));
    }
    text.push_str(&format!(
        "{{\"section\":\"saturation\",\"rows\":{population}}}\n"
    ));
    for _ in 0..population {
        let key = draws.next_u64() % population;
        text.push_str(&format!("[null,\"get\",{key},{},1]\n", class(key)));
    }
    text
}

pub(super) fn full_plan(population: u64, retired_units: u64, concurrency: u32) -> (Composed, Plan) {
    let text = full_workload(population, retired_units, concurrency);
    let composed = Composed::parse(text.as_bytes()).unwrap();
    let plan = (composed.workload).plan("made-full-1", FULL_BYTES, 3_600_000_000);
    (composed, plan)
}

fn full_run(population: u64, retired_units: u64, concurrency: u32) -> (Plan, Ran) {
    let asked = (Fills::default(), End::Refill);
    full_asked([population, retired_units], concurrency, asked, None)
}

fn full_asked(
    [population, retired_units]: [u64; 2],
    concurrency: u32,
    (fills, end): (Fills, End),
    spare_slots: Option<usize>,
) -> (Plan, Ran) {
    let text = full_workload(population, retired_units, concurrency);
    let (mut composed, plan) = full_plan(population, retired_units, concurrency);
    composed.spared(fills, concurrency).unwrap();
    composed.member.spare_slots = spare_slots.unwrap_or(composed.member.spare_slots);
    let tape = Taped::read(&full_tape(&text, population), None).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: None,
        member: Some(composed.member),
        fills,
        end,
        pool: None,
        clocks: None,
    };
    let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    });
    (plan, ran)
}

super::cell::binding::head_form! {
    /// A run of `full_asked` whose tenures hold the plan's journal over a device of `kind`, with a phase of fills behind the load.
    fn full_journaled(kind: &'static str, facts: fn(u64) -> Option<AttachFacts>) -> (Plan, Ran) {
        use super::cell::shape::Record;
        use crate::storage::portable::scripted::ScriptedClock;
        // The plan of the kind admits no more fills at once than its PUTs.
        let puts = super::cell::binding::puts(kind).unwrap();
        let (retired_units, concurrency) = (531, puts.min(8));
        let population = ruled(retired_units, concurrency) * 3 / 4;
        let text = full_workload(population, retired_units, concurrency);
        let (mut composed, mut plan) = full_plan(population, retired_units, concurrency);
        let fills = Fills {
            reads: false,
            seconds: 20,
            ..TWO_SECONDS
        };
        composed.spared(fills, concurrency).unwrap();
        plan.shape.record = Some(Record::journaled(
            Record::selected(kind).unwrap(),
            concurrency,
            kind,
        ));
        let tape = Taped::read(&full_tape(&text, population), None).unwrap();
        let plan = composed.sized(&plan, &tape).unwrap();
        let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &plan.shape);
        rig.facts = Some(facts);
        let tick = Cell::new(5_000_000_000u64);
        let ticks = move || {
            tick.set(tick.get() + 1_000_000);
            Some(tick.get())
        };
        let open = |_: &dyn Fn() -> bool| Ok(ScriptedClock::trusted());
        let clocks = Clocks::over(Box::new(open), Box::new(ticks));
        let mut now = FIRST_US;
        let given = Given {
            plan: &plan,
            tape: &tape,
            turn: None,
            member: Some(composed.member),
            fills,
            end: End::Refill,
            pool: None,
            clocks: Some(&clocks),
        };
        let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
            now += STEP_US;
            Some(now)
        });
        (plan, ran)
    }

    /// Rejects a composed run that leaves its journal closed, one whose passes free no block of a device that one host alone reaches, a restart that opens no journal behind the clean stop, and one that opens cold because the load left out the keys which the coverage pages exclude.
    #[test]
    fn a_full_volume_under_the_plan_s_journal_turns_its_ring_on_nvme_and_ends_at_the_region_on_ebs() {
        let nvme = |capacity: u64| {
            let mut facts = facts_for(capacity, 131_072);
            (facts.kind, _) = crate::host::plan::planned_shape("nvme");
            Some(facts)
        };
        let (plan, ran) = full_journaled("nvme", nvme);
        assert_eq!(ran.cell.cut, None);
        let stated = &ran.cell.journal;
        let names: Vec<&str> = stated.phases.iter().map(|&(phase, _)| phase).collect();
        let served = ["open", "load", "fills-load", "steady", "saturation"];
        assert_eq!(
            names,
            [&served[..], &["open", "restart", "open", "refill"]].concat()
        );
        let region = stated.opening.expect("the run opened a journal").region;
        let reading = |at: usize| stated.phases[at].1;
        let (load, fills) = (reading(1), reading(2));
        assert!(
            fills.blocks > Some(region),
            "{fills:?} over a region of {region} blocks"
        );
        assert!(
            fills.counts.publications > load.counts.publications,
            "{fills:?}"
        );
        assert_eq!(fills.counts.quarantined, 0);
        let line = phased(&ran, "fills-load");
        let issued = count(&line["issued"]["fill"]);
        assert!(issued > plan.shape.keys, "{issued} new keys evict");
        assert_eq!(count(&line["ended"]["fill"]["acked"]), issued, "{line}");
        let open: Vec<Opened> = ran.cell.opens.iter().map(|open| open.open).collect();
        let expected = [Opened::Cold, Opened::Warm, Opened::Cold];
        assert_eq!(open, expected, "{:?}", ran.cell.opens[1]);
        let restart = phased(&ran, "restart");
        assert!(count(&restart["ended"]["get"]["hit"]) > 0, "{restart}");
        assert_eq!(
            count(&restart["ended"]["get"]["mismatched"]),
            0,
            "{restart}"
        );

        let ebs = |capacity: u64| Some(facts_for(capacity, 131_072));
        let (_, ran) = full_journaled("ebs", ebs);
        let cut = ran.cell.cut.expect("the ebs journal ends");
        assert_eq!(cut.what, "journal-full: region");
    }
}

fn phase_names(ran: &Ran) -> Vec<String> {
    let named = |line: Value| line["phase"].as_str().map(str::to_owned);
    lines(ran).into_iter().filter_map(named).collect()
}

const TWO_SECONDS: Fills = Fills {
    load: true,
    reads: true,
    seconds: 2,
};
const FILLS: [&str; 2] = ["fills-load", "fills-reads"];

fn slotless(ran: &Ran) -> u64 {
    let of = |phase: &&str| refused(&phased(ran, phase));
    let causes = FILLS.iter().flat_map(of);
    let slotless = causes.filter(|(cause, _)| cause == "reserve ObjectSlotsFull");
    slotless.map(|(_, times)| times).sum()
}

#[test]
fn a_phase_of_fills_names_more_new_keys_than_the_plan_has_slots_evicts_as_many_and_ends_whole() {
    let population = ruled(531, 8);
    let (plan, ran) = full_asked([population, 531], 8, (TWO_SECONDS, End::Refill), None);
    assert_eq!(ran.cell.cut, None);
    let all = [
        "load",
        "fills-load",
        "steady",
        "saturation",
        "fills-reads",
        "restart",
        "refill",
    ];
    assert_eq!(phase_names(&ran), all);
    let samples = ran.cell.samples.text();
    assert!(ran.cell.samples.whole() && !samples.contains("fills"));
    let slots = plan.shape.keys;
    assert_eq!(slots, composed_keys(&ran, population) + 8 + 531);
    let bodies = [8192u64, 15743, 241011, 8076];
    let class = |key: u64| SplitMix64::new(key ^ 0x5eed).next_u64() % 4;
    for phase in FILLS {
        let line = phased(&ran, phase);
        let issued = count(&line["issued"]["fill"]);
        let acked = count(&line["ended"]["fill"]["acked"]);
        assert!(issued > slots, "{phase}: {issued} new keys, {slots} slots");
        assert_eq!(acked, issued, "{phase} {line}");
        let evicted = count(&line["evicted"]);
        assert!(
            evicted.abs_diff(acked) * 20 <= acked,
            "{phase}: {evicted} evictions for {acked} fills"
        );
        let drawn: u64 = (0..issued)
            .map(|at| bodies[class(at % population) as usize])
            .sum();
        assert_eq!(count(&line["fill_bytes"]), drawn, "{phase}");
        assert!(count(&line["elapsed_us"]) >= 2_000_000, "{phase} {line}");
        assert_eq!((count(&line["open"]), count(&line["rows"])), (0, 0));
        assert_eq!(refused(&line), [], "{phase}");
    }
    for phase in ["load", "steady", "saturation", "restart", "refill"] {
        let line = phased(&ran, phase);
        assert!(line.get("fill_bytes").is_none(), "{phase} {line}");
    }
    let named: Vec<&str> = ran.commands.iter().map(|(phase, _)| *phase).collect();
    assert_eq!(named, all);
    for (phase, [reads, writes]) in &ran.commands {
        let fills = FILLS.contains(phase);
        assert!(*writes > 0 || *phase == "restart", "{phase}");
        assert!(!fills || *reads == 0, "{phase}: {reads} read commands");
    }
    let settings = serde_json::json!({
        "ends": "refill",
        "fills": ["load", "reads"],
        "fills_s": 2,
        "spare_slots": 539,
        "min_free_slots": 540,
        "retired_units": 531,
        "reserve_units": 1,
        "low_units": 1004,
        "attach_budget_bytes": 268_435_456,
    });
    assert_eq!(ran.settings, Some(settings));
}

fn composed_keys(ran: &Ran, population: u64) -> u64 {
    let steady = phased(ran, "steady");
    let restart = phased(ran, "restart");
    let missed = |line: &Value| count(&line["issued"]["fill"]);
    assert!(missed(&steady) > 0 && missed(&restart) > 0);
    let text = full_workload(population, 531, 8);
    let tape = Taped::read(&full_tape(&text, population), None).unwrap();
    let new = tape.open().iter().map(|row| row.request.key).max().unwrap();
    assert!(new >= population, "the tape names a new key");
    new + 1
}

#[test]
fn a_refused_fill_of_a_phase_of_fills_asks_again_and_each_refusal_counts_under_its_pressure() {
    let (_, ran) = full_asked([952, 59], 8, (TWO_SECONDS, End::Saturation), None);
    assert_eq!(ran.cell.cut, None);
    for phase in FILLS {
        let line = phased(&ran, phase);
        let causes = refused(&line);
        let named: Vec<&str> = causes.iter().map(|(cause, _)| cause.as_str()).collect();
        assert_eq!(
            named,
            ["reserve RetiredPressure"],
            "{phase}: an allowance of one object holds each fill behind the retired units"
        );
        let caused: u64 = causes.iter().map(|(_, times)| times).sum();
        let ended = |outcome: &str| count(&line["ended"]["fill"][outcome]);
        let restarted = count(&line["restarted"]);
        assert!(caused > 0 && restarted > 0, "{phase} {line}");
        assert_eq!(caused, restarted + ended("refused"), "{phase} {line}");
        assert_eq!(
            count(&line["issued"]["fill"]),
            ended("acked") + ended("refused")
        );
        assert!(ended("acked") > ended("refused"), "{phase} {line}");
        assert!(count(&line["evicted"]) > 0, "{phase} {line}");
    }
}

#[test]
fn the_plan_s_spare_slots_keep_a_slot_for_each_fill_where_a_mark_of_one_lets_the_slots_bind() {
    let asked = (TWO_SECONDS, End::Saturation);
    let (spared, ran) = full_asked([952, 59], 8, asked, None);
    assert_eq!(ran.cell.cut, None);
    let settings = ran.settings.as_ref().unwrap();
    assert_eq!(
        (&settings["spare_slots"], &settings["min_free_slots"]),
        (&Value::from(8 + 59), &Value::from(8 + 59 + 1))
    );
    assert_eq!(slotless(&ran), 0, "a slot stands free for each fill");
    let (bare, ran) = full_asked([952, 59], 8, asked, Some(0));
    assert_eq!(ran.cell.cut, None);
    assert_eq!(spared.shape.keys, bare.shape.keys + 8 + 59);
    assert_eq!(ran.settings.as_ref().unwrap()["min_free_slots"], 1);
    if include_str!("../../binding.rs") != include_str!("../../binding_start.rs") {
        assert!(
            slotless(&ran) > 0,
            "a mark of one free slot lets the slots bind"
        );
    }
}

#[test]
fn a_run_that_ends_behind_its_saturation_holds_three_phases_and_its_phases_of_fills_behind_one_open()
 {
    let none = Fills::default();
    for (fills, phases) in [
        (none, &["load", "steady", "saturation"][..]),
        (
            TWO_SECONDS,
            &["load", "fills-load", "steady", "saturation", "fills-reads"][..],
        ),
    ] {
        let (_, ran) = full_asked([952, 531], 8, (fills, End::Saturation), None);
        assert_eq!(ran.cell.cut, None);
        assert_eq!(phase_names(&ran), phases);
        assert_eq!(ran.cell.opens.len(), 1);
        let samples = ran.cell.samples.text();
        assert!(ran.cell.samples.whole() && samples.contains("\"saturation\""));
        assert!(!samples.contains("\"restart\"") && !samples.contains("\"refill\""));
        let closed: Vec<&str> = ran.cell.busy.iter().map(|(phase, _)| *phase).collect();
        assert_eq!(closed, ["load", "steady", "saturation"]);
        assert_eq!(ran.settings.as_ref().unwrap()["ends"], "saturation");
    }
    let (_, whole) = full_asked([952, 531], 8, (none, End::Refill), None);
    let (_, short) = full_asked([952, 531], 8, (none, End::Saturation), None);
    let (whole, short) = (whole.composed.unwrap(), short.composed.unwrap());
    assert!(
        whole.starts_with(&short) && whole.len() > short.len(),
        "the short run's text is the full run's up to the saturation's line"
    );
}

pub(super) fn ruled(retired_units: u64, concurrency: u32) -> u64 {
    let held = |population: u64| {
        let (composed, plan) = full_plan(population, retired_units, concurrency);
        composed.held(&plan).is_ok()
    };
    let (mut low, mut high) = (1, 4096);
    assert!(held(low) && !held(high));
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        match held(middle) {
            true => low = middle,
            false => high = middle,
        }
    }
    low
}

const OUTSIDE: [&str; 4] = ["load", "steady", "saturation", "refill"];
const MUTATIONS: [&str; 3] = ["fill", "replace", "invalidate"];

fn lines(ran: &Ran) -> Vec<Value> {
    let text = ran.composed.as_deref().expect("a composed text");
    assert!(text.ends_with('\n'));
    let parsed = |line: &str| serde_json::from_str(line).unwrap_or_else(|_| panic!("{line}"));
    text.lines().map(parsed).collect()
}

pub(super) fn phased(ran: &Ran, phase: &str) -> Value {
    let found = (lines(ran).into_iter()).find(|line| line["phase"] == phase);
    found.unwrap_or_else(|| panic!("{phase} ran"))
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or_else(|| panic!("a count: {value}"))
}

fn null_span(line: &Value) -> bool {
    let members = line.as_object().expect("a phase line");
    let span = members.get("elapsed_us");
    span.unwrap_or_else(|| panic!("the line holds no elapsed_us: {line}"))
        .is_null()
}

fn refused(phased: &Value) -> Vec<(String, u64)> {
    let causes = phased["refused"].as_object().expect("the causes");
    (causes.iter())
        .map(|(cause, times)| (cause.clone(), count(times)))
        .collect()
}

fn largest_units(shape: &Shape) -> u64 {
    let (_, config, _) = shape.plan(false).unwrap();
    config.largest_geometry().total_units()
}

#[test]
fn a_full_volume_at_the_rule_s_population_acks_each_fill_replace_and_invalidation_outside_the_warm_tenure()
 {
    assert_eq!(SHARDS, 1);
    let slots = 8;
    let retired_units = (u64::from(slots) + 1) * largest_units(&full_plan(1, 59, slots).1.shape);
    assert_eq!(retired_units, 531);
    let population = ruled(retired_units, slots);
    let (_, config, _) = (full_plan(population, retired_units, slots).1.shape)
        .plan(false)
        .unwrap();
    let offered = config.geometry().payload_units() - config.volume().reserve_units;
    assert!(population * 17 <= offered && (population + 1) * 17 > offered);
    let from = made();
    let (plan, ran) = full_run(population, retired_units, slots);
    assert_eq!(ran.cell.cut, None);
    assert_eq!(made(), from + 3, "one storage for each open");
    assert!(plan.shape.keys > population);
    for phase in OUTSIDE {
        let phased = phased(&ran, phase);
        let causes = refused(&phased);
        let allowed =
            |(cause, _): &(String, u64)| ["begin InProgress", "revoked"].contains(&cause.as_str());
        assert!(causes.iter().all(allowed), "{phase} {phased}");
        let caused: u64 = causes.iter().map(|(_, times)| times).sum();
        let unacked: u64 = (MUTATIONS.iter())
            .map(|word| count(&phased["ended"][word]["refused"]))
            .sum();
        assert_eq!(
            unacked + count(&phased["restarted"]),
            caused,
            "{phase} {phased}"
        );
        for word in MUTATIONS {
            assert_eq!(
                count(&phased["ended"][word]["error"]),
                0,
                "{phase} {phased}"
            );
        }
        assert_eq!(count(&phased["history"]), 0, "{phase} {phased}");
        assert!(
            count(&phased["ended"]["fill"]["acked"]) > 0,
            "{phase} {phased}"
        );
        assert!(count(&phased["evicted"]) > 0, "{phase} {phased}");
    }
    let steady = phased(&ran, "steady");
    for word in ["replace", "invalidate"] {
        assert!(count(&steady["ended"][word]["acked"]) > 0, "{steady}");
    }
    let invalidated = count(&steady["ended"]["invalidate"]["acked"]);
    let looked = count(&steady["held"]) + count(&steady["absent"]);
    assert!(looked <= invalidated, "{steady}");
    for phase in ["load", "refill"] {
        let acked = count(&phased(&ran, phase)["ended"]["fill"]["acked"]);
        assert_eq!(acked, population, "{phase}");
    }

    let restart = phased(&ran, "restart");
    let open = count(&restart["open"]) as usize;
    assert_eq!(ran.cell.opens[open].open, Opened::Warm);
    let in_progress: u64 = (refused(&restart).iter())
        .map(|(cause, times)| {
            assert_eq!(cause, "begin InProgress", "{restart}");
            times
        })
        .sum();
    let unacked: u64 = (MUTATIONS.iter())
        .map(|word| count(&restart["ended"][word]["refused"]))
        .sum();
    let history = count(&restart["history"]);
    assert!(history > 0 && history + in_progress == unacked, "{restart}");
    let acked = MUTATIONS.map(|word| count(&restart["ended"][word]["acked"]));
    let absent = count(&restart["absent"]);
    assert_eq!(acked, [0, 0, absent], "{restart}");
    assert!(absent > 0, "{restart}");
    assert_eq!(count(&restart["held"]), 0, "{restart}");
    assert_eq!(count(&restart["evicted"]), 0);
}

#[test]
fn a_load_that_overfills_the_volume_starts_each_refused_fill_again_and_acks_each_key() {
    let population = 3000;
    let (_, ran) = full_run(population, 59, 8);
    assert_eq!(ran.cell.cut, None);
    let (load, refill) = (phased(&ran, "load"), phased(&ran, "refill"));
    for phased in [&load, &refill] {
        let room = |(cause, _): &(String, u64)| cause.starts_with("reserve ");
        assert!(refused(phased).iter().all(room), "{phased}");
        assert!(count(&phased["evicted"]) > 0, "{phased}");
        assert_eq!(count(&phased["issued"]["fill"]), population);
        assert_eq!(count(&phased["ended"]["fill"]["error"]), 0);
    }
    let caused = |phased: &Value| refused(phased).iter().map(|(_, times)| times).sum::<u64>();
    assert!(caused(&load) > 0, "{load}");
    assert_eq!(count(&load["restarted"]), caused(&load));
    let ended = ["acked", "refused"].map(|word| count(&load["ended"]["fill"][word]));
    assert_eq!(ended, [population, 0], "{load}");
    assert!(count(&load["evicted"]) > population / 2, "{load}");
    assert!(caused(&refill) > 0, "{refill}");
    let ended = ["acked", "refused"].map(|word| count(&refill["ended"]["fill"][word]));
    assert_eq!(ended, [population - caused(&refill), caused(&refill)]);
    assert_eq!(count(&refill["restarted"]), 0);
    let samples = ran.cell.samples.text();
    let fills = |phase: &str, outcome: &str| {
        let opening = format!("{{\"phase\":\"{phase}\",\"begin_us\"");
        let rows = samples
            .lines()
            .skip_while(|line| !line.starts_with(&opening));
        let rows = rows.skip(1).take_while(|line| line.starts_with('['));
        rows.filter(|line| line.ends_with(&format!("\"{outcome}\"]")))
            .count() as u64
    };
    assert_eq!(
        [fills("load", "acked"), fills("load", "refused")],
        [population, 0]
    );
    assert_eq!(fills("refill", "refused"), caused(&refill));

    let (_, single) = full_run(population, 118, 1);
    assert_eq!(single.cell.cut, None);
    for phase in OUTSIDE {
        let phased = phased(&single, phase);
        assert!(refused(&phased).is_empty(), "{phase} {phased}");
    }
    let acked = count(&phased(&single, "load")["ended"]["fill"]["acked"]);
    assert_eq!(acked, population);
}

#[test]
fn the_composed_text_states_the_run_s_figures_each_phase_s_open_and_counts_and_each_mutation_s_row()
{
    let population = ruled(531, 8);
    let (plan, ran) = full_run(population, 531, 8);
    assert_eq!(ran.cell.cut, None);
    let lines = lines(&ran);
    let run = &lines[0];
    let members: Vec<&str> = (run.as_object().unwrap().keys())
        .map(String::as_str)
        .collect();
    assert_eq!(
        members,
        [
            "attach_budget_bytes",
            "form",
            "kind",
            "low_units",
            "reserve_units",
            "retired_units",
            "run",
            "seed",
            "workload_sha256"
        ]
    );
    let figures = [
        "form",
        "retired_units",
        "reserve_units",
        "low_units",
        "attach_budget_bytes",
        "seed",
    ];
    assert_eq!(
        figures.map(|key| count(&run[key])),
        [1, 531, 1, 1 + 8 * 59 + 531, 1 << 28, FULL_SEED]
    );
    assert_eq!(
        (run["run"].as_str(), run["kind"].as_str()),
        (Some(plan.run.as_str()), Some("made-full"))
    );
    let header = ran.cell.samples.text().lines().next().unwrap();
    let header: Value = serde_json::from_str(header).unwrap();
    assert_eq!(run["workload_sha256"], header["workload_sha256"]);
    let digest = sha256_of(full_workload(population, 531, 8).as_bytes());
    assert_eq!(run["workload_sha256"], digest.as_str());

    let mut rows = 0;
    let mut by_word = std::collections::BTreeMap::<(String, String), u64>::new();
    let mut phases = Vec::new();
    for line in &lines[1..] {
        if let Some(row) = line.as_array() {
            let word = row[3].as_str().unwrap();
            assert!(["replace", "invalidate"].contains(&word), "{line}");
            assert!(["acked", "refused", "error"].contains(&row[6].as_str().unwrap()));
            assert!(count(&row[1]) <= count(&row[2]), "{line}");
            let ended = (word.to_owned(), row[6].as_str().unwrap().to_owned());
            *by_word.entry(ended).or_default() += 1;
            rows += 1;
            continue;
        }
        assert_eq!(count(&line["rows"]), rows, "{line}");
        let mutated: u64 = (["replace", "invalidate"].iter())
            .flat_map(|word| line["ended"][word].as_object().unwrap().values())
            .map(count)
            .sum();
        assert_eq!(mutated, rows, "{line}");
        for word in ["replace", "invalidate"] {
            for (outcome, times) in line["ended"][word].as_object().unwrap() {
                let rows = by_word.remove(&(word.to_owned(), outcome.clone()));
                assert_eq!(
                    count(times),
                    rows.unwrap_or(0),
                    "the phase's rows of {word} that end {outcome}: {line}"
                );
            }
        }
        assert!(by_word.is_empty(), "{by_word:?}");
        rows = 0;
        phases.push(line.clone());
    }
    assert_eq!(rows, 0, "no row stands behind the last phase line");
    let named: Vec<&str> = phases
        .iter()
        .map(|line| line["phase"].as_str().unwrap())
        .collect();
    assert_eq!(named, PHASES);
    let opens: Vec<u64> = phases.iter().map(|line| count(&line["open"])).collect();
    assert_eq!(opens, [0, 0, 0, 1, 2]);
    assert_eq!(ran.cell.opens.len(), 3);
    let marks: Vec<Value> = (ran.cell.samples.text().lines())
        .filter(|line| line.starts_with("{\"phase\":"))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let marked = |phase: &str, member: &str| {
        let mut of_the_phase = marks.iter().filter(|mark| mark["phase"] == phase);
        of_the_phase.find_map(|mark| mark[member].as_u64())
    };
    for line in &phases {
        let phase = line["phase"].as_str().unwrap();
        let span = marked(phase, "end_us")
            .zip(marked(phase, "begin_us"))
            .map(|(end_us, begin_us)| end_us - begin_us);
        assert_eq!(
            line["elapsed_us"].as_u64(),
            span,
            "{phase}: the span between the phase's two markers in the samples"
        );
        let members: Vec<&str> = (line.as_object().unwrap().keys())
            .map(String::as_str)
            .collect();
        let named = [
            "absent",
            "elapsed_us",
            "ended",
            "evicted",
            "held",
            "history",
            "issued",
            "maintained",
            "open",
            "phase",
            "refused",
            "restarted",
            "rows",
            "writes_failed",
        ];
        assert_eq!(members, named, "{phase}");
        for word in ["get", "fill", "invalidate", "replace"] {
            let ended = line["ended"][word].as_object().unwrap();
            let outcomes: Vec<&str> = ended.keys().map(String::as_str).collect();
            assert_eq!(
                outcomes,
                ["acked", "error", "hit", "mismatched", "miss", "refused"]
            );
            let sum: u64 = ended.values().map(count).sum();
            assert_eq!(sum, count(&line["issued"][word]), "{phase} {word}");
        }
        let busy = ran.cell.busy_in(phase).unwrap();
        assert_eq!(count(&line["elapsed_us"]), busy.span_us, "{phase}");
        let maintained = line["maintained"].as_object().unwrap();
        assert_eq!(maintained.keys().collect::<Vec<_>>(), ["open"], "{phase}");
        let (calls, us) = (
            count(&maintained["open"]["calls"]),
            count(&maintained["open"]["us"]),
        );
        assert_eq!(
            us,
            calls * STEP_US,
            "each call stands between two readings {STEP_US} us apart"
        );
        assert!(calls > 0 && us < busy.span_us, "{phase}");
    }
    let restart = &phases[3];
    let issued = count(&restart["issued"]["replace"]);
    assert!(issued > 0 && count(&restart["ended"]["replace"]["refused"]) == issued);
    let steady = &phases[1];
    let replaced = ["acked", "refused"].map(|word| count(&steady["ended"]["replace"][word]));
    assert!(replaced[0] > 0 && replaced[0] + replaced[1] == count(&steady["issued"]["replace"]));
    let samples = ran.cell.samples.text();
    assert!(!samples.contains("replace") && !samples.contains("invalidate"));
}

const GOLDEN_SAMPLES: &str = include_str!("fixtures/samples.jsonl");
const GOLDEN_COMPOSED: &str = include_str!("fixtures/composed.jsonl");

pub(super) fn fixture_run() -> Ran {
    fixture_run_under(None)
}

fn fixture_run_under(clocks: Option<&Clocks>) -> Ran {
    fixture_run_watched(clocks).0
}

struct Watched<'s, 'a> {
    sim: &'s mut Sim<'a>,
    seen: Vec<Current>,
    highest: Vec<Vec<u64>>,
}

const WATCHED_KEYS: u64 = 10;

impl<'a> Bench<'a> for Watched<'_, 'a> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        let ran = run.stretch(self.sim, stretch);
        self.seen.push(run.current.clone());
        let highest = (0..WATCHED_KEYS).map(|key| run.issued.highest(key));
        self.highest.push(highest.collect());
        ran
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }
}

fn fixture_run_watched(clocks: Option<&Clocks>) -> (Ran, Vec<Current>) {
    use super::input_tests::{TAPE, WORKLOAD};
    let (ran, seen, _) = run_watched((WORKLOAD, TAPE, "made-run-1"), clocks);
    (ran, seen)
}

fn run_watched(
    (workload, tape, run): (&str, &str, &str),
    clocks: Option<&Clocks>,
) -> (Ran, Vec<Current>, Vec<Vec<u64>>) {
    let composed = Composed::parse(workload.as_bytes()).unwrap();
    let tape = Taped::read(tape, Some(composed.workload.tape_rows())).unwrap();
    let plan = (composed.workload).plan(run, FULL_BYTES, 3_600_000_000);
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: None,
        member: Some(composed.member),
        fills: Fills::default(),
        end: End::Refill,
        pool: None,
        clocks,
    };
    let mut bench = Watched {
        sim: &mut rig,
        seen: Vec::new(),
        highest: Vec::new(),
    };
    let ran = five_phases(&mut bench, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    });
    (ran, bench.seen, bench.highest)
}

const UNSHARED_TAPE: &str = include_str!("fixtures/unshared-tape.jsonl");
const UNSHARED_SAMPLES: &str = include_str!(
    "../../../../../../../../../kestrike-tools/src/tools/measure_composed/fixtures/beside-samples.jsonl"
);
const UNSHARED_COMPOSED: &str = include_str!(
    "../../../../../../../../../kestrike-tools/src/tools/measure_composed/fixtures/beside-composed.jsonl"
);

#[test]
fn a_run_of_the_fixture_s_workload_with_no_invalidation_writes_the_files_it_wrote_before_the_versions_stood_apart()
 {
    use super::input_tests::WORKLOAD;
    let shared = "\"invalidate_share\": 0.25";
    assert_eq!(WORKLOAD.matches(shared).count(), 1);
    let workload = WORKLOAD.replace(shared, "\"invalidate_share\": 0.00");
    let (ran, seen, highest) = run_watched((&workload, UNSHARED_TAPE, "made-run-2"), None);
    assert_eq!(ran.cell.cut, None);
    let (samples, composed) = (ran.cell.samples.text(), ran.composed.as_deref().unwrap());
    assert!(
        !composed.contains("\"invalidate\","),
        "the tape words no row as an invalidate"
    );
    if include_str!("../../binding.rs") != include_str!("../../binding_start.rs") {
        assert_eq!(composed, UNSHARED_COMPOSED);
        assert_eq!(samples, UNSHARED_SAMPLES);
    }
    assert_eq!(seen.len(), 4);
    assert_eq!(
        highest,
        [
            vec![0; 10],
            vec![1, 1, 15, 11, 1, 4, 1, 12, 1, 1],
            vec![1, 1, 15, 11, 1, 4, 1, 12, 1, 1],
            vec![2, 2, 16, 12, 2, 5, 2, 13, 1, 1],
        ],
        "the highest version of keys 0 to 9 behind each stretch: a key that the run writes once before \
         its refill stands at 1, and the refill takes the next version of each key of the population"
    );
}

#[test]
fn each_write_of_a_key_takes_a_version_above_the_key_s_earlier_ones_from_the_load_to_the_refill() {
    use super::input_tests::{TAPE, WORKLOAD};
    let (ran, seen, highest) = run_watched((WORKLOAD, TAPE, "made-run-1"), None);
    assert_eq!(ran.cell.cut, None);
    let served = vec![3, 19, 15, 2, 8, 2, 1, 2, 1, 1];
    let refilled = vec![4, 20, 16, 3, 9, 3, 2, 3, 1, 1];
    assert_eq!(
        highest,
        [vec![0; 10], served.clone(), served, refilled.clone()],
        "the highest version of keys 0 to 9 behind the first zeroing, the serving stretch, the second \
         zeroing and the refill: steady replaces key 0 at 2 and the restart's replay of that row takes \
         3, the replays of key 2's replaces at 6 and 13 take 14 and 15, the fills behind the \
         invalidations of keys 3, 5 and 7 take 2, a zeroing keeps each count, and the refill takes the \
         next version of each key of the population"
    );
    let current: Vec<u64> = (0..8).map(|key| seen[3][&key].unwrap()).collect();
    assert_eq!(
        current,
        refilled[..8],
        "the refill's fills are acknowledged at those versions"
    );
}

#[test]
fn the_run_s_one_map_of_current_versions_passes_the_restart_and_is_cleared_at_each_zeroing() {
    let (ran, seen) = fixture_run_watched(None);
    assert_eq!(ran.cell.cut, None);
    let held = |pairs: &[(u64, Option<u64>)]| pairs.iter().copied().collect::<Current>();
    let served = held(&[
        (0, Some(2)),
        (2, Some(13)),
        (3, Some(2)),
        (4, Some(7)),
        (5, Some(2)),
        (7, None),
    ]);
    let refilled = held(&[
        (0, Some(4)),
        (1, Some(20)),
        (2, Some(16)),
        (3, Some(3)),
        (4, Some(9)),
        (5, Some(3)),
        (6, Some(2)),
        (7, Some(3)),
    ]);
    assert_eq!(
        seen,
        [held(&[]), served, held(&[]), refilled],
        "behind the first zeroing, the serving stretch, the second zeroing and the refill: steady \
         acknowledges the tape's replaces of key 0 at 2, of key 2 at 6 and at 13 and of key 4 at 7 \
         and its invalidations of keys 5, 3 and 7, a fill at version 2 follows for key 5 in steady \
         and for key 3 in the saturation, the warm tenure, which the serving stretch ends with, \
         acknowledges no replace and no fill, and the refill fills each key above its earlier versions"
    );
    let warm = phased(&ran, "restart");
    let acked = ["replace", "fill"].map(|word| count(&warm["ended"][word]["acked"]));
    assert_eq!(
        acked,
        [0, 0],
        "the pairs behind the serving stretch are steady's"
    );
}

const FILLED_WORKLOAD: &str = include_str!("fixtures/filled/workload.json");
const FILLED_BYTES: u64 = 16 << 20;

const FILLED_TAPE: &str = include_str!("fixtures/filled/tape.jsonl");

fn filled_run(end: End) -> Ran {
    let mut composed = Composed::parse(FILLED_WORKLOAD.as_bytes()).unwrap();
    let fills = Fills {
        load: false,
        reads: true,
        seconds: 1,
    };
    let plan = (composed.workload).plan("made-run-2", FILLED_BYTES, 3_600_000_000);
    composed.spared(fills, plan.shape.concurrency).unwrap();
    assert_eq!(
        (composed.held(&plan), composed.planned(&plan, end)),
        (Ok(()), Ok(()))
    );
    let tape = Taped::read(FILLED_TAPE, Some(composed.workload.tape_rows())).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: None,
        member: Some(composed.member),
        fills,
        end,
        pool: None,
        clocks: None,
    };
    five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    })
}

const FILLED_SAMPLES: &str = include_str!("fixtures/filled/samples.jsonl");
const FILLED_COMPOSED: &str = include_str!("fixtures/filled/composed.jsonl");

#[test]
fn a_run_that_ends_behind_its_fills_writes_the_filled_files_and_the_run_of_five_phases_begins_with_them()
 {
    let short = filled_run(End::Saturation);
    assert_eq!(short.cell.cut, None);
    let named = ["load", "steady", "saturation", "fills-reads"];
    assert_eq!(phase_names(&short), named);
    let whole = filled_run(End::Refill);
    assert_eq!(whole.cell.cut, None);
    let all = [
        "load",
        "steady",
        "saturation",
        "fills-reads",
        "restart",
        "refill",
    ];
    assert_eq!(phase_names(&whole), all);
    if include_str!("../../binding.rs") == include_str!("../../binding_start.rs") {
        use std::io::Write;
        let said = "composed: the start tree's storage may end the fixture's rows at other readings, so its filled runs are held to their phases alone\n";
        std::io::stderr().write_all(said.as_bytes()).unwrap();
        return;
    }
    assert_eq!(short.composed.as_deref(), Some(FILLED_COMPOSED));
    assert_eq!(short.cell.samples.text(), FILLED_SAMPLES);
    let commands = [
        ("load", [0, 964]),
        ("steady", [997, 643]),
        ("saturation", [2243, 525]),
        ("fills-reads", [0, 3371]),
    ];
    assert_eq!(short.commands, commands);
    for phase in named {
        assert!(count(&phased(&short, phase)["evicted"]) > 0, "{phase}");
    }
    let steady = phased(&short, "steady");
    assert!(count(&steady["held"]) > 0 && count(&steady["ended"]["replace"]["acked"]) > 0);

    let composed = whole.composed.as_deref().unwrap();
    assert!(composed.starts_with(FILLED_COMPOSED) && composed.len() > FILLED_COMPOSED.len());
    let samples = whole.cell.samples.text();
    let restart = samples.find("{\"phase\":\"restart\"").unwrap();
    assert_eq!(&samples[..restart], FILLED_SAMPLES);
    assert_eq!(whole.commands[..4], commands);
}

#[test]
fn the_fixture_s_run_writes_the_samples_and_the_composed_text_of_the_golden_files() {
    let ran = fixture_run();
    assert_eq!(ran.cell.cut, None);
    let (samples, composed) = (ran.cell.samples.text(), ran.composed.as_deref().unwrap());
    if include_str!("../../binding.rs") == include_str!("../../binding_start.rs") {
        use std::io::Write;
        let said = "composed: the start tree's storage may end the fixture's rows at other readings, so its run is held to the golden run line and to five phase lines alone\n";
        std::io::stderr().write_all(said.as_bytes()).unwrap();
        assert_eq!(composed.lines().next(), GOLDEN_COMPOSED.lines().next());
        let phases = composed
            .lines()
            .filter(|line| line.starts_with("{\"absent\""));
        assert_eq!(phases.count(), 5);
        return;
    }
    assert_eq!(composed, GOLDEN_COMPOSED);
    assert_eq!(samples, GOLDEN_SAMPLES);
}

#[test]
fn the_word_scripted_gives_the_golden_files_and_a_provider_s_clock_reaches_each_attach_of_the_run()
{
    use crate::storage::PhysicalClock;
    use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
    let scripted = Clocks::scripted();
    let ran = fixture_run_under(Some(&scripted));
    assert_eq!(ran.cell.cut, None);
    assert_eq!((scripted.word(), scripted.cause()), ("scripted", None));
    assert!(scripted.notes().iter().all(|note| note.wait_us.is_none()));
    if include_str!("../../binding.rs") != include_str!("../../binding_start.rs") {
        assert_eq!(ran.composed.as_deref(), Some(GOLDEN_COMPOSED));
        assert_eq!(ran.cell.samples.text(), GOLDEN_SAMPLES);
    }

    if include_str!("../../binding.rs") == include_str!("../../binding_start.rs") {
        return;
    }
    let opened = std::rc::Rc::new(Cell::new(0usize));
    let open = {
        let opened = opened.clone();
        move |_: &dyn Fn() -> bool| {
            opened.set(opened.get() + 1);
            let (clock, script) = ScriptedClock::with_script();
            script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
            Ok(clock as Box<dyn PhysicalClock>)
        }
    };
    let tick = Cell::new(5_000_000_000u64);
    let ticks = move || {
        tick.set(tick.get() + 1_000);
        Some(tick.get())
    };
    let provided = Clocks::over(Box::new(open), Box::new(ticks));
    let ran = fixture_run_under(Some(&provided));
    assert_eq!(ran.cell.cut, None);
    assert_eq!((provided.word(), provided.cause()), ("segment", None));
    let notes = provided.notes();
    assert_eq!((ran.cell.opens.len(), notes.len()), (3, 3));
    assert!(notes.iter().all(|note| note.wait_us.is_some()), "{notes:?}");
    assert_eq!(
        opened.get(),
        2 * (SERVE_OPENS + REFILL_OPENS),
        "two readers an open"
    );
    assert_eq!(phase_names(&ran), PHASES);
}

#[test]
fn a_run_s_attaches_are_charged_against_the_budget_less_the_invalidation_history() {
    use super::input_tests::{TAPE, WORKLOAD};
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
    let plan = (composed.workload).plan("made-run-1", FULL_BYTES, 3_600_000_000);
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: None,
        member: Some(composed.member),
        fills: Fills::default(),
        end: End::Refill,
        pool: None,
        clocks: None,
    };
    super::rig::attached_under();
    let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    });
    assert_eq!(ran.cell.cut, None);
    assert_eq!(composed.member.attach_budget, 268_435_456);
    let room = 268_435_456 - (2 * 392 + 65_535 * 9);
    assert_eq!(rig.budget, room);
    let under = super::rig::attached_under();
    assert_eq!(under, [room; 3], "each attach of the run, in order");
}

#[test]
fn a_run_charges_each_attach_for_the_population_s_history_where_the_tape_s_keys_pass_a_doubling() {
    use super::input::history;
    let groups = |groups: usize| groups * 392 + 65_535 * 9;
    assert_eq!(
        (history(895), history(896)),
        (Some(groups(128)), Some(groups(256))),
        "895 keys are the most that 128 groups hold"
    );
    super::rig::attached_under();
    let (plan, ran) = full_run(895, 531, 8);
    assert_eq!(ran.cell.cut, None);
    assert_eq!(plan.population, 895);
    assert!(
        plan.shape.keys > 895,
        "the tape adds keys: {}",
        plan.shape.keys
    );
    let under = super::rig::attached_under();
    assert_eq!(
        under,
        vec![268_435_456 - groups(128); ran.cell.opens.len()],
        "each attach is charged for the population's keys, and the plan holds {}",
        plan.shape.keys
    );
    assert_eq!(under.len(), 3);
}

#[test]
fn a_run_s_record_states_the_count_that_its_phases_held_in_flight() {
    use super::cell::measure_tests::{inputs, provenance, released};
    use super::cell::record::{Attached, Unjudged, cell_ended};
    let (plan, ran) = full_run(895, 531, 8);
    assert_eq!(ran.cell.cut, None);
    assert_eq!((plan.shape.concurrency, ran.cell.concurrency), (8, 8));
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let run = (&inputs, "made-composed");
    let stated = |ran: Result<&phases::Ran, String>| {
        let judge = || Ok::<_, Unjudged>(Vec::new());
        let scripted = Attached::scripted();
        let end = cell_ended(run, ran, released(), judge, provenance(), scripted);
        end.record["concurrency"].clone()
    };
    assert_eq!(stated(Ok(&ran.cell)), serde_json::json!(8));
    assert_eq!(stated(Err("no tenure".to_owned())), Value::Null);
}

#[test]
fn a_run_cuts_at_its_tape_where_a_row_s_word_has_a_share_of_zero_or_no_member_stands() {
    use super::input_tests::{TAPE, WORKLOAD};
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
    let plan = (composed.workload).plan("made-run-1", FULL_BYTES, 3_600_000_000);
    let plan = composed.sized(&plan, &tape).unwrap();
    let cut = |member: Option<Member>, tape: &Taped| {
        let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &plan.shape);
        let mut now = FIRST_US;
        let given = Given {
            plan: &plan,
            tape,
            turn: None,
            member,
            fills: Fills::default(),
            end: End::Refill,
            pool: None,
            clocks: None,
        };
        let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
            now += STEP_US;
            Some(now)
        });
        (ran.cell.cut.map(|cut| cut.what), ran.cell.opens.len())
    };
    let member = composed.member;
    assert_eq!(cut(Some(member), &tape).0, None);
    let at_the_tape = (Some("tape".to_owned()), 0);
    let unshared = Member {
        invalidate_share: (0, 1),
        ..member
    };
    assert_eq!(cut(Some(unshared), &tape), at_the_tape);
    let unshared = Member {
        replace_share: (0, 10),
        ..member
    };
    assert_eq!(cut(Some(unshared), &tape), at_the_tape);
    assert_eq!(cut(None, &tape), at_the_tape);
    let whole = Member {
        invalidate_share: (1, 2),
        replace_share: (5, 10),
        ..member
    };
    assert_eq!(
        cut(Some(whole), &tape),
        at_the_tape,
        "the tape gets loaded keys, and shares that sum to 1 leave the writer no such row"
    );
    let reworded: String = (TAPE.lines())
        .map(|line| {
            let key = line
                .split(',')
                .nth(2)
                .and_then(|key| key.parse::<u64>().ok());
            let loaded = !line.starts_with("[null") && key.is_some_and(|key| key < 8);
            match loaded {
                true => line.replacen("\"get\"", "\"invalidate\"", 1) + "\n",
                false => format!("{line}\n"),
            }
        })
        .collect();
    assert_eq!(reworded.matches("\"invalidate\"").count(), 3 + 7);
    let no_loaded_get = Taped::read(&reworded, Some(composed.workload.tape_rows())).unwrap();
    assert_eq!(
        cut(Some(whole), &no_loaded_get).0,
        None,
        "a tape whose gets are of new keys alone runs at shares that sum to 1"
    );
}

#[test]
fn a_phase_line_states_each_count_of_its_tally_under_its_own_member() {
    use super::file::{Figures, Lines, Phased};
    use super::ops::Tally;
    let tape = Taped::read(super::input_tests::TAPE, None).unwrap();
    let figures = Figures {
        retired_units: 1,
        reserve_units: 1,
        low_units: 1,
        attach_budget: 1,
    };
    let mut tally = Tally {
        issued: [1, 2, 3, 4],
        history: 5,
        held: 17,
        absent: 6,
        restarted: 7,
        writes_failed: 8,
        ..Tally::default()
    };
    tally.ended = [
        [20, 21, 22, 23, 24, 25],
        [30, 31, 32, 33, 34, 35],
        [40, 41, 42, 43, 44, 45],
        [50, 51, 52, 53, 54, 55],
    ];
    tally.refused.insert("revoked".to_owned(), 11);
    tally.maintained.insert("open", (12, 13));
    let phased = Phased {
        phase: "steady",
        open: 14,
        tally,
        evicted: 15,
        elapsed_us: Some(16),
        fill_bytes: None,
    };
    let mut lines = Lines::begun(tape.header(), "run", &figures);
    assert_eq!(lines.phase(&phased), Ok(()));
    let text = lines.into_text();
    let line: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    let ended = |hit: u64| {
        serde_json::json!({
            "hit": hit,
            "miss": hit + 1,
            "acked": hit + 2,
            "refused": hit + 3,
            "error": hit + 4,
            "mismatched": hit + 5,
        })
    };
    let stated = serde_json::json!({
        "phase": "steady",
        "open": 14,
        "rows": 0,
        "issued": {"get": 1, "fill": 2, "invalidate": 3, "replace": 4},
        "ended": {"get": ended(20), "fill": ended(30), "invalidate": ended(40), "replace": ended(50)},
        "refused": {"revoked": 11},
        "history": 5,
        "held": 17,
        "absent": 6,
        "restarted": 7,
        "evicted": 15,
        "writes_failed": 8,
        "maintained": {"open": {"calls": 12, "us": 13}},
        "elapsed_us": 16,
    });
    assert_eq!(line, stated);
}

#[test]
fn the_composed_text_takes_a_line_that_ends_at_its_limit_and_keeps_nothing_of_a_line_past_it() {
    use super::cell::ops::{Op, Outcome};
    use super::cell::timed::Sample;
    use super::file::{Figures, Lines, Phased};
    use super::ops::{Tally, Word};
    let tape = Taped::read(super::input_tests::TAPE, None).unwrap();
    let figures = Figures {
        retired_units: 1,
        reserve_units: 1,
        low_units: 1,
        attach_budget: 1,
    };
    let seal_bytes = 2 * 20 + 2 * 64 + 3;
    assert_eq!(super::file::SEAL_BYTES, seal_bytes);
    let begun = |limit: usize| {
        Lines::within(
            tape.header(),
            "run",
            &figures,
            limit.saturating_add(seal_bytes),
        )
    };
    let sample = Sample {
        intended_us: 1,
        start_us: 2,
        end_us: 3,
        op: Op::Fill,
        key: 4,
        bytes: 5,
        outcome: Outcome::Acked,
    };
    let row = "[1,2,3,\"replace\",4,5,\"acked\"]\n";
    let phased = Phased {
        phase: "load",
        open: 0,
        tally: Tally::default(),
        evicted: 0,
        elapsed_us: Some(1),
        fill_bytes: None,
    };
    let mut whole = begun(usize::MAX);
    let head = format!("{}\n", lines_head(&tape));
    assert_eq!(whole.row(Word::Replace, &sample), Ok(()));
    assert_eq!(whole.phase(&phased), Ok(()));
    let whole = whole.into_text();
    assert!(
        whole.starts_with(&format!("{head}{row}"))
            && whole.ends_with("\"rows\":1,\"writes_failed\":0}\n")
    );

    let mut exact = begun(head.len() + row.len());
    assert_eq!(exact.row(Word::Replace, &sample), Ok(()));
    let over = |limit: usize| {
        let limit = limit + seal_bytes;
        Cut::new(format!("composed: the file would pass {limit} bytes"))
    };
    assert_eq!(exact.phase(&phased), Err(over(head.len() + row.len())));
    assert_eq!(exact.into_text(), format!("{head}{row}"));
    let mut short = begun(head.len() + row.len() - 1);
    assert_eq!(
        short.row(Word::Replace, &sample),
        Err(over(head.len() + row.len() - 1))
    );
    assert_eq!(short.into_text(), head);

    let mut exact = begun(whole.len());
    assert_eq!(exact.row(Word::Replace, &sample), Ok(()));
    assert_eq!(exact.phase(&phased), Ok(()));
    let mut sealed = exact.into_text();
    assert_eq!(sealed, whole);
    assert_eq!(super::file::seal(&mut sealed, &"0".repeat(64)), Ok(()));
    assert_eq!(
        sealed.len(),
        whole.len() + seal_bytes,
        "the digest line ends the file at its limit"
    );
    let mut short = begun(whole.len() - 1);
    assert_eq!(short.row(Word::Replace, &sample), Ok(()));
    assert_eq!(short.phase(&phased), Err(over(whole.len() - 1)));
    assert_eq!(short.into_text(), format!("{head}{row}"));
}

fn lines_head(tape: &Taped) -> String {
    let header = tape.header();
    format!(
        "{{\"attach_budget_bytes\":1,\"form\":1,\"kind\":\"{}\",\"low_units\":1,\"reserve_units\":1,\"retired_units\":1,\"run\":\"run\",\"seed\":{},\"workload_sha256\":\"{}\"}}",
        header.kind, header.seed, header.workload_sha256
    )
}

#[test]
fn a_run_whose_clock_fails_at_a_reading_of_steady_is_cut_clock_and_ends_its_text_with_an_open_steady_line()
 {
    use super::input_tests::{TAPE, WORKLOAD};
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
    let plan = (composed.workload).plan("made-run-1", FULL_BYTES, 3_600_000_000);
    let plan = composed.sized(&plan, &tape).unwrap();
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: None,
        member: Some(composed.member),
        fills: Fills::default(),
        end: End::Refill,
        pool: None,
        clocks: None,
    };
    for later in 0..48u64 {
        let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &plan.shape);
        let mut now = FIRST_US;
        let fails_at = FIRST_US + 500_000 + later * STEP_US;
        let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
            now += STEP_US;
            (now < fails_at).then_some(now)
        });
        assert_eq!(
            ran.cell.cut.as_ref().map(|cut| cut.what.as_str()),
            Some("clock"),
            "the reading at {fails_at} fails"
        );
        let lines = lines(&ran);
        let phases: Vec<(&str, bool)> = (lines.iter())
            .filter_map(|line| Some((line["phase"].as_str()?, null_span(line))))
            .collect();
        assert_eq!(phases, [("load", false), ("steady", true)], "{fails_at}");
        let steady = lines.last().unwrap();
        let rows = lines.iter().filter(|line| line.is_array()).count() as u64;
        assert_eq!(count(&steady["rows"]), rows, "{steady}");
    }
}

#[test]
fn a_run_with_a_member_that_its_limit_cuts_in_steady_ends_its_text_with_an_open_steady_line() {
    use super::input_tests::{TAPE, WORKLOAD};
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
    let plan = (composed.workload).plan("made-run-1", FULL_BYTES, 6_000_000);
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: None,
        member: Some(composed.member),
        fills: Fills::default(),
        end: End::Refill,
        pool: None,
        clocks: None,
    };
    let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    });
    assert_eq!(
        ran.cell.cut.as_ref().map(|cut| cut.what.as_str()),
        Some("limit")
    );
    let lines = lines(&ran);
    let phases: Vec<(&str, bool)> = (lines.iter())
        .filter_map(|line| Some((line["phase"].as_str()?, null_span(line))))
        .collect();
    assert_eq!(phases, [("load", false), ("steady", true)]);
    let steady = lines.last().unwrap();
    let rows = lines.iter().filter(|line| line.is_array()).count() as u64;
    assert!(rows > 0 && count(&steady["rows"]) == rows, "{steady}");
    assert!(count(&steady["issued"]["get"]) > 0, "{steady}");
}

#[test]
fn a_run_whose_invalidation_history_exceeds_its_budget_is_cut_ahead_of_its_first_open() {
    use super::input_tests::{TAPE, WORKLOAD};
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
    let plan = (composed.workload).plan("made-run-1", FULL_BYTES, 3_600_000_000);
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let member = Member {
        attach_budget: 2 * 392 + 65_535 * 9 - 1,
        ..composed.member
    };
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: None,
        member: Some(member),
        fills: Fills::default(),
        end: End::Refill,
        pool: None,
        clocks: None,
    };
    let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    });
    let cut = ran.cell.cut.map(|cut| cut.what);
    let over = "composition.attach_budget_bytes: the invalidation history exceeds the budget";
    assert_eq!((cut.as_deref(), ran.cell.opens.len()), (Some(over), 0));
    assert!(ran.cell.drained.is_empty() && ran.cell.written.is_empty());
    assert_eq!(rig.budget, ENGINE_BUDGET, "no attach reached the rig");
}

#[test]
fn the_digest_line_names_the_bytes_ahead_of_it_and_the_samples_as_the_sealed_golden_file_holds_them()
 {
    use super::file::seal;
    let mut text = GOLDEN_COMPOSED.to_owned();
    let samples = "dd15da487288adfe64b163dd60d37657746207c04cae7575fb2b9710b0c8cfbd";
    assert_eq!(sha256_of(GOLDEN_SAMPLES.as_bytes()), samples);
    assert_eq!(seal(&mut text, samples), Ok(()));
    assert_eq!(text, include_str!("fixtures/composed-sealed.jsonl"));
    let mut short = GOLDEN_COMPOSED.to_owned();
    assert_eq!(
        seal(&mut short, &samples[1..]),
        Err("cell-composed: its digest line holds 170 bytes in place of 171".to_owned())
    );
    assert_eq!(short, GOLDEN_COMPOSED);
    let mut of_a_cut_run = GOLDEN_COMPOSED.to_owned();
    assert_eq!(
        super::file::closing(&mut of_a_cut_run, samples, true),
        Ok(())
    );
    assert_eq!(
        of_a_cut_run, GOLDEN_COMPOSED,
        "a cut run's text takes no digest line"
    );
    let mut of_a_whole_run = GOLDEN_COMPOSED.to_owned();
    assert_eq!(
        super::file::closing(&mut of_a_whole_run, samples, false),
        Ok(())
    );
    assert_eq!(of_a_whole_run, text);
    let line = text.strip_prefix(GOLDEN_COMPOSED).unwrap();
    let composed = "57be633baa9c062e6960938f1c41eda0493dc49d6d098cf01d1729bfc1ec4dbd";
    let stated =
        format!("{{\"composed_sha256\":\"{composed}\",\"samples_sha256\":\"{samples}\"}}\n");
    assert_eq!(line, stated);
}

super::cell::binding::head_form! {
fn stepping_ticks() -> Box<dyn Fn() -> Option<u64>> {
    let tick = Cell::new(5_000_000_000u64);
    Box::new(move || {
        tick.set(tick.get() + 1_000);
        Some(tick.get())
    })
}

#[test]
fn a_run_with_no_member_under_a_provider_attaches_that_provider_s_clock() {
    use crate::storage::PhysicalClock;
    let files = Scratch::new();
    let (segment, marker) = (files.path().join("shm0"), files.path().join("vmclock0"));
    let open = move |stopped: &dyn Fn() -> bool| {
        let clock = super::cell::binding::segment_at(&segment, &marker, stopped)?;
        Ok(Box::new(clock) as Box<dyn PhysicalClock>)
    };
    let clocks = Clocks::over(Box::new(open), stepping_ticks());
    let (ran, _) = plain_run_under(&planned(200_000), Some(&clocks));
    assert_eq!(ran.cell.cut, None);
    let read = (clocks.word(), clocks.cause());
    assert_eq!(read, ("segment-untrusted", Some("Missing".to_owned())));
}

#[test]
fn a_run_cut_at_the_load_s_closing_line_under_a_trusted_provider_reads_segment_untrusted() {
    use crate::storage::PhysicalClock;
    use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
    let trusted = || {
        let open = |_: &dyn Fn() -> bool| {
            let (clock, script) = ScriptedClock::with_script();
            script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
            Ok(clock as Box<dyn PhysicalClock>)
        };
        Clocks::over(Box::new(open), stepping_ticks())
    };
    let plan = planned(200_000);
    let whole = trusted();
    let (ran, _) = plain_run_under(&plan, Some(&whole));
    assert_eq!(ran.cell.cut, None);
    assert_eq!((whole.word(), whole.cause()), ("segment", None));
    let text = ran.cell.samples.text();
    let steady = text.find("{\"phase\":\"steady\",\"begin_us\"").unwrap();
    let limit = steady as u64 - 1;
    let bounded = Plan {
        samples_limit: limit,
        ..plan.clone()
    };
    let cut = trusted();
    let (ran, _) = plain_run_under(&bounded, Some(&cut));
    let named = format!("samples: the file would pass {limit} bytes");
    let ended = ran.cell.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!(ended, Some(named.as_str()));
    assert!(text.starts_with(ran.cell.samples.text()));
    let read = (cut.word(), cut.cause());
    assert_eq!(read, ("segment-untrusted", Some("unread".to_owned())));
}
}
