super::cell::binding::head_form! {
use serde_json::Value;

use super::cell::binding::OwnerTurn;
use super::cell::journal::{Journaled, Word};
use super::cell::journal_tests::{clocks, clocks_at};
use super::cell::measure::journaled;
use super::cell::owner::Opened;
use super::cell::owner_tests::Scratch;
use super::cell::phases::{End, Plan};
use super::cell::phases_tests::FIRST_US;
use super::cell::sim::Sim;
use super::input::Fills;
use super::run::{Given, Ran, five_phases};
use super::input::Composed;
use super::run_tests::{STEP_US, full_tape, full_workload, phased};
use super::tape::Taped;
use crate::failover::records::delta_blocks;
use crate::host::plan::{CHANGES_A_KEY, JOURNAL_MAX, JOURNAL_MIN, SLOTS};
use crate::storage::test_platform::TestPlatform;

/// A simulated volume with the planned turn and the seconds of the load's phase of fills that a run over it takes, and the step of its storage clock at each reading, where 0 is the journal cases' 1 ms.
#[derive(Clone, Copy)]
struct Volume {
    bytes: u64,
    turn: OwnerTurn,
    fills_s: u64,
    tick_ns: u64,
}

/// A volume of 64 MiB under a turn of 4 PUTs.
const SMALL: Volume = Volume {
    bytes: 64 << 20,
    turn: OwnerTurn {
        maintain: 1,
        rest_us: 1_000,
        puts: 4,
        run_waiters: 4,
        run_wait_us: 5_000,
        requests: 12,
    },
    fills_s: 2,
    tick_ns: 0,
};

impl Volume {
    fn fills(self) -> Fills {
        Fills {
            load: true,
            reads: false,
            seconds: self.fills_s,
        }
    }

    /// The full workload's plan for `population` on the volume, under the journal of `word` as the input check puts it.
    fn planned(self, word: Word, population: u64) -> Result<(Composed, Plan), String> {
        let text = full_workload(population, 531, 8);
        let mut composed = Composed::parse(text.as_bytes())?;
        let mut plan = (composed.workload).plan("made-full-1", self.bytes, 3_600_000_000);
        journaled(&mut plan, word, End::Refill)?;
        composed.spared(self.fills(), 8)?;
        composed.held(&plan)?;
        Ok((composed, plan))
    }

    /// The largest population that the rule holds under the journal of `word`.
    fn ruled(self, word: Word) -> u64 {
        let (mut low, mut high) = (1, 1 << 20);
        let held = |population: u64| self.planned(word, population).is_ok();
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

    /// A run of five phases with the load's phase of fills, under the planned turn and a clock that ticks, of the full workload's mix at `population`.
    fn ran(self, word: Word, population: u64) -> (Plan, Ran) {
        ran(self, word, population)
    }
}

fn ruled(word: Word) -> u64 {
    SMALL.ruled(word)
}

fn ran(volume: Volume, word: Word, population: u64) -> (Plan, Ran) {
    let text = full_workload(population, 531, 8);
    let (composed, plan) = volume.planned(word, population).unwrap();
    let tape = Taped::read(&full_tape(&text, population), None).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let clocks = match volume.tick_ns {
        0 => clocks().1,
        step => clocks_at(step),
    };
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: Some(volume.turn),
        member: Some(composed.member),
        fills: volume.fills(),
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
    let (plan, ran) = SMALL.ran(Word::Plan, population);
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

/// The same run with the journal closed holds no journal reading, and its restart refuses each fill and each replace for the history, as a warm tenure with no suffix open does. Under the plan's journal the restart acknowledges them.
#[test]
fn the_same_composed_run_with_the_journal_closed_reads_no_journal_and_refuses_its_restart_s_writes() {
    let population = ruled(Word::Plan);
    let (plan, closed) = SMALL.ran(Word::Closed, population);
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
    let (_, open) = SMALL.ran(Word::Plan, population);
    assert_eq!(written(&open, "refused"), (0, 0, 0));
    assert!(written(&open, "acked").0 > 0);
}

/// The volume of 64 MiB under a storage clock that stands 100 ms later at each reading, so the capture policy's ceiling of 60 s passes inside the first tenure.
const PACED: Volume = Volume {
    tick_ns: 100_000_000,
    ..SMALL
};

/// Under the planned turn the pass stage stands at the turn's maintenance stage. With the ceiling passing, passes begin inside the phases of the first tenure, run a transition a turn and publish, and each reading counts them, their time on the owner's thread and the age that the oldest unpublished record reached. The cell's store record is of shared reach, so a tenure's set gives no slot back: behind the opening's publication and three more a due start is refused and counted, steady publishes none, and the clean stop publishes none. The restart then opens from the record of the last publication, replays the journal's tail behind it, and finds each new key that steady filled. Under the cases' clock of 1 ms a reading no ceiling passes, and the first tenure counts its opening's pass alone.
#[test]
fn under_the_planned_turn_a_due_pass_runs_a_transition_a_turn_and_the_restart_replays_the_tail_behind_the_last_publication()
 {
    let population = ruled(Word::Plan);
    let (_, ran) = PACED.ran(Word::Plan, population);
    assert_eq!(ran.cell.cut, None);
    let read = &ran.cell.journal;
    let phases: Vec<&str> = read.phases.iter().map(|(phase, _)| *phase).collect();
    assert_eq!(&phases[..7], ["open", "load", "fills-load", "fills-back", "steady", "saturation", "open"]);
    let counts = |at: usize| read.phases[at].1.counts;
    let (opened, stopped) = (counts(0), counts(5));
    assert_eq!((opened.passes, opened.publications), (1, 1));
    assert_eq!(stopped.publications, 4, "the opening's and one for each slot more: {stopped:?}");
    assert_eq!(stopped.passes_ended, stopped.passes, "{stopped:?}");
    assert!(stopped.pass_ns > 0 && !stopped.pass_unread, "{stopped:?}");
    let since = |at: usize| read.phases[at].1.since(&read.phases[at - 1].1);
    let steady = since(4);
    assert_eq!(steady["publications"], 0, "{steady}");
    assert!(count(&steady["passes_refused"]) > 0, "no slot is free: {steady}");
    assert!(count(&steady["records"]) > 0, "{steady}");
    let ceiling = 60_000_000_000;
    assert!(count(&since(1)["unpublished_age_ns"]) >= ceiling, "{}", since(1));
    let opened: Vec<Opened> = ran.cell.opens.iter().map(|open| open.open).collect();
    assert_eq!(opened, [Opened::Cold, Opened::Warm, Opened::Cold]);
    let new = |phase: &str| {
        let gets = gets(&ran, phase).into_iter();
        gets.filter(|(key, _)| *key >= population).collect::<Vec<_>>()
    };
    let (missed, found) = (new("steady"), new("restart"));
    assert!(!missed.is_empty() && missed.iter().all(|(_, outcome)| outcome == "miss"));
    assert!(!found.is_empty() && found.iter().all(|(_, outcome)| outcome == "hit"), "{found:?}");

    let (_, slow) = SMALL.ran(Word::Plan, population);
    let stopped = slow.cell.journal.phases[5].1.counts;
    assert_eq!((stopped.passes, stopped.publications, stopped.passes_refused), (1, 1, 0));
}
}
