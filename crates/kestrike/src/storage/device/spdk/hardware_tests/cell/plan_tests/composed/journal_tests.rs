super::cell::binding::head_form! {
use serde_json::Value;

use super::cell::binding::OwnerTurn;
use super::cell::journal::{Journaled, Word};
use super::cell::journal_tests::clocks;
use super::cell::measure::journal_laid;
use super::cell::owner::Opened;
use super::cell::owner_tests::Scratch;
use super::cell::phases::{End, Plan};
use super::cell::phases_tests::FIRST_US;
use super::cell::sim::Sim;
use super::input::Fills;
use super::run::{Given, Ran, five_phases};
use super::run_tests::{STEP_US, full_plan, full_tape, full_workload, phased};
use super::tape::Taped;
use crate::failover::records::delta_blocks;
use crate::host::plan::{CHANGES_A_KEY, JOURNAL_MAX, JOURNAL_MIN, SLOTS};
use crate::storage::test_platform::TestPlatform;

const TURN: OwnerTurn = OwnerTurn {
    maintain: 1,
    rest_us: 1_000,
    puts: 4,
    run_waiters: 4,
    run_wait_us: 5_000,
    requests: 12,
};
const FILLS: Fills = Fills {
    load: true,
    reads: false,
    seconds: 2,
};

/// The full workload's plan for `population` on the volume of 64 MiB, under the journal of `word` as the input check puts it.
fn planned(word: Word, population: u64) -> Result<Plan, String> {
    let (mut composed, mut plan) = full_plan(population, 531, 8);
    journal_laid(word, &mut plan, ("made-full", End::Refill))?;
    composed.spared(FILLS, 8)?;
    composed.held(&plan)?;
    Ok(plan)
}

/// The largest population that the rule holds under the journal of `word`.
fn ruled(word: Word) -> u64 {
    let (mut low, mut high) = (1, 4096);
    assert!(planned(word, low).is_ok() && planned(word, high).is_err());
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        match planned(word, middle) {
            Ok(_) => low = middle,
            Err(_) => high = middle,
        }
    }
    low
}

/// A run of five phases with the load's phase of fills, under the planned turn and a clock that ticks, of the full workload's mix at `population`.
fn ran(word: Word, population: u64) -> (Plan, Ran) {
    ran_with(word, population, FILLS)
}

/// [`ran`] with the phases of fills that `fills` names.
fn ran_with(word: Word, population: u64, fills: Fills) -> (Plan, Ran) {
    let text = full_workload(population, 531, 8);
    let (mut composed, _) = full_plan(population, 531, 8);
    composed.spared(FILLS, 8).unwrap();
    let plan = planned(word, population).unwrap();
    let tape = Taped::read(&full_tape(&text, population), None).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let (_, clocks) = clocks();
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: Some(TURN),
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

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or_else(|| panic!("a count: {value}"))
}

/// The gets of `phase` in the samples, as key and outcome.
fn gets(ran: &Ran, phase: &str) -> Vec<(u64, String)> {
    let samples = ran.cell.samples.text();
    let opening = format!("{{\"phase\":\"{phase}\",");
    let rows = (samples.lines()).skip_while(|line| !line.starts_with(&opening));
    let rows = rows.skip(1).take_while(|line| line.starts_with('['));
    let fields = rows.map(|row| row.trim_matches(['[', ']']).split(',').collect::<Vec<_>>());
    let gets = fields.filter(|fields| fields[3] == "\"get\"");
    gets.map(|fields| (fields[4].parse().unwrap(), fields[6].trim_matches('"').to_owned()))
        .collect()
}

/// The run fills a full simulated volume: a load of the rule's population, a phase of fills of new keys that evicts it, `fills-back`, and the fills, replaces and invalidations of the mix. Under the plan's journal the volume lays the plan's four checkpoint slots and its journal region for the tenure's keys, each tenure opens its journal behind its open, each phase's reading counts a record for each acknowledged fill and store steps behind its settles, and the journal ends no phase. The clean stop publishes, and the restart opens warm from the store's record with no pass of its own, acknowledges its fills into the journal it opened again, and finds each new key that the first tenure's steady filled.
#[test]
fn a_composed_run_of_fills_under_the_plan_s_journal_keeps_it_open_to_its_end_and_its_restart_opens_from_the_store_s_record()
 {
    let population = ruled(Word::Plan);
    assert!(
        population < ruled(Word::Closed),
        "the journal's slots and region take units of the payload"
    );
    let (plan, ran) = ran(Word::Plan, population);
    assert_eq!(ran.cell.cut, None);
    let layout = plan.shape.admitted().unwrap();
    let asked = (plan.shape.keys * CHANGES_A_KEY).clamp(JOURNAL_MIN, JOURNAL_MAX);
    assert_eq!(
        (u64::from(layout.slots), delta_blocks(&layout)),
        (SLOTS, asked + 3),
        "the host plan's slots and its region for {} keys, rounded to the root's unit",
        plan.shape.keys
    );
    let read = &ran.cell.journal;
    let opening = read.opening.expect("the refill's journal opened");
    assert_eq!(opening.region, delta_blocks(&layout));
    let phases: Vec<&str> = read.phases.iter().map(|(phase, _)| *phase).collect();
    let listed = [
        "open", "load", "fills-load", "fills-back", "steady", "saturation", "open", "restart",
        "open", "refill",
    ];
    assert_eq!(phases, listed);
    let since = |at: usize| read.phases[at].1.since(&read.phases[at - 1].1);
    for (at, phase) in listed.iter().enumerate() {
        if *phase == "open" {
            continue;
        }
        let (line, counted) = (phased(&ran, phase), since(at));
        let ended = |word: &str| count(&line["ended"][word]["acked"]);
        let written = ended("fill") + ended("replace");
        let records = count(&counted["records"]);
        let removals = records.checked_sub(written);
        assert!(written > 0, "{phase} {line}");
        assert!(
            removals.is_some_and(|removals| removals <= ended("invalidate")),
            "{phase}: {records} records for {written} fills and replaces"
        );
        assert!(count(&counted["blocks"]) > 0, "{phase} {counted}");
        assert!(count(&counted["store_steps"]) > 0, "{phase} {counted}");
        assert_eq!(counted["refusals"]["full"], 0, "{phase} {counted}");
        assert_eq!(count(&line["ended"]["fill"]["error"]), 0, "{phase} {line}");
    }
    let opened: Vec<Opened> = ran.cell.opens.iter().map(|open| open.open).collect();
    assert_eq!(opened, [Opened::Cold, Opened::Warm, Opened::Cold]);
    let passed = |at: usize| {
        let counts = read.phases[at].1.counts;
        (counts.passes, counts.publications)
    };
    assert_eq!([passed(0), passed(8)], [(1, 1); 2], "a cold tenure publishes at its opening");
    assert_eq!(passed(6), (0, 0), "the restart opens from the store's record");
    let new = |phase: &str| {
        let gets = gets(&ran, phase).into_iter();
        gets.filter(|(key, _)| *key >= population).collect::<Vec<_>>()
    };
    let missed = new("steady");
    assert!(!missed.is_empty() && missed.iter().all(|(_, outcome)| outcome == "miss"));
    let found = new("restart");
    assert!(!found.is_empty(), "the restart reads new keys of steady");
    assert!(found.iter().all(|(_, outcome)| outcome == "hit"), "{found:?}");
}

#[test]
fn each_phase_that_ran_under_an_open_journal_is_drained_once_ahead_of_its_successor() {
    let population = ruled(Word::Plan);
    let with_fills = [
        "load",
        "fills-load",
        "fills-back",
        "steady",
        "saturation",
        "restart",
        "refill",
    ];
    let without = ["load", "steady", "saturation", "restart", "refill"];
    for (fills, ran_phases) in [(FILLS, &with_fills[..]), (Fills::default(), &without[..])] {
        let (_, ran) = ran_with(Word::Plan, population, fills);
        assert_eq!(ran.cell.cut, None);
        let read = &ran.cell.journal;
        let drains: Vec<&str> = read.drains.iter().map(|(phase, _)| *phase).collect();
        assert_eq!(drains, ran_phases, "one drain a phase, in the order they ran");
        let phased = read.phased();
        for phase in ran_phases {
            assert_eq!(phased[*phase]["drain"], "whole", "{phase}");
        }
        let left = |phase: &str| count(&phased[phase]["drain_blocks"]);
        assert!(left("load") > 0, "premise: the load ends with a block unwritten");
        if fills.load {
            let unwritten = left("fills-load");
            assert!(unwritten > 0, "premise: fills-load ends with a block unwritten");
        }
    }
}

/// The same run with the journal closed holds no journal reading, and its restart refuses each fill and each replace for the history, as a warm tenure with no suffix open does. Under the plan's journal the restart acknowledges them.
#[test]
fn the_same_composed_run_with_the_journal_closed_reads_no_journal_and_refuses_its_restart_s_writes() {
    let population = ruled(Word::Plan);
    let (plan, closed) = ran(Word::Closed, population);
    assert_eq!(closed.cell.cut, None);
    assert!(!plan.shape.journaled());
    assert_eq!(closed.cell.journal, Journaled::default());
    let written = |ran: &Ran, outcome: &str| {
        let restart = phased(ran, "restart");
        let ended = |word: &str| count(&restart["ended"][word][outcome]);
        (ended("fill") + ended("replace"), ended("invalidate"), count(&restart["history"]))
    };
    let (writes, removals, history) = written(&closed, "refused");
    assert!(writes > 0, "the restart's fills and replaces");
    assert_eq!(history, writes + removals, "each refused for the history");
    assert_eq!(written(&closed, "acked").0, 0);
    let (_, open) = ran(Word::Plan, population);
    assert_eq!(written(&open, "refused"), (0, 0, 0));
    assert!(written(&open, "acked").0 > 0);
}
}
