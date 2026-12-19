use super::*;

const ALWAYS: u64 = u64::MAX;

/// The defect faults every selected operation on the `span` units starting at `unit` in each incarnation that
/// receives the defect.
fn lasting(unit: u64, span: u64, (reads, writes): (bool, bool)) -> Option<Defect> {
    Some(Defect {
        unit,
        span,
        reads,
        writes,
        times: ALWAYS,
    })
}

const READS: (bool, bool) = (true, false);
const WRITES: (bool, bool) = (false, true);

const TENURE: Plan = Plan::of(3_000, 20);

const LONG: Plan = Plan::of(3_000, 200);

const PROBING: Plan = Plan {
    stop_at: Some(170),
    probes: true,
    ..VERIFY
};

/// `served` tallies GETs against the incarnation's starting ledger; `whole` counts one hit per starting entry.
struct Run {
    inc: Inc,
    served: Tally,
    whole: Tally,
}

fn run(
    world: &mut World,
    ever: &mut Ever,
    (identity, plan): (Identity, Plan),
    defect: Option<Defect>,
) -> Run {
    let held = world.held.clone();
    let inc = world.incarnate_over(identity, plan, (None, defect));
    assert_eq!(inc.missed, 0, "each command of the unit took its fault");
    let served = match &inc.opened {
        Opened::Live(ran) => {
            let served = tally(ran, &held, ever);
            ever.extend(ran.ever.iter().cloned());
            served
        }
        Opened::Short(_) => Tally::default(),
    };
    let whole = Tally {
        hits: held.len() as u64,
        ..Tally::default()
    };
    Run { inc, served, whole }
}

fn host(world: &World, start: usize, owner: usize) -> Identity {
    if start == owner {
        world.take_over();
    }
    match start < owner {
        true => Identity::owner(),
        false => Identity::standby(),
    }
}

fn written(inc: &Inc, class: Class) -> Vec<u64> {
    let mut units = Vec::new();
    for unit in inc.writes.iter().copied() {
        if class_of(unit) == class && !units.contains(&unit) {
            units.push(unit);
        }
    }
    units
}

fn dropped(base: &Base) -> (World, Ever) {
    let (mut world, ever) = (base.world.fork(), base.ever.clone());
    let lie = ReadFault {
        unit: base.certified[0],
        bad: Bad::Lying,
        times: 1,
    };
    let drop = world.incarnate(Identity::owner(), VERIFY, Some(lie));
    assert!(
        drop.held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
        "{:?} {}",
        drop.end().outcome,
        drop.end().fell
    );
    assert_eq!(drop.after.checkpoint, None);
    world.held.clear();
    (world, ever)
}

#[test]
fn a_root_slot_that_fails_a_command_is_unseen_by_warm_opens_and_holds_every_cold_open_of_both_hosts()
 {
    for seed in SEEDS {
        root_slot_rows(seed);
    }
}

fn root_slot_rows(seed: u64) {
    let base = base(seed);
    for (slot, form) in [(0_u64, WRITES), (0, READS), (1, WRITES), (1, READS)] {
        let (reads, writes) = (u64::from(form.0), u64::from(form.1));
        let defect = lasting(slot, 1, form);
        let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
        for _ in 0..2 {
            let warm = run(&mut world, &mut ever, (Identity::owner(), TENURE), defect);
            let ran = warm.inc.ran();
            assert_eq!(warm.served, warm.whole, "slot {slot} {form:?}");
            assert!(
                ran.fills >= 1 && ran.publications >= 1 && ran.refusals.is_empty(),
                "slot {slot} {form:?}: {:?}",
                ran.refusals
            );
            assert_eq!(warm.inc.failed, [reads, 0], "slot {slot} {form:?}");
        }
        let (mut world, mut ever) = dropped(&base);
        let outcome = match (form, slot) {
            (WRITES, _) => "MetadataFailed",
            (_, 0) => "SlotUnreadable { slot: A }",
            _ => "SlotUnreadable { slot: B }",
        };
        for start in 0..5 {
            let identity = host(&world, start, 3);
            let cold = run(&mut world, &mut ever, (identity, TENURE), defect);
            let end = cold.inc.end();
            assert!(matches!(end.exit, Exit::Held { .. }), "{:?}", end.exit);
            let read = end.outcome.map(|outcome| format!("{outcome:?}"));
            assert_eq!(read.as_deref(), Some(outcome), "slot {slot} start {start}");
            assert_eq!(
                (end.verdict.as_str(), end.fell.as_str()),
                ("None", "Kept"),
                "slot {slot} {form:?} start {start}"
            );
            assert_eq!(firing(&end.entries), NONE, "slot {slot} {form:?}");
            assert_eq!(cold.inc.failed, [reads, 3 * writes], "slot {slot} {form:?}");
            assert_eq!(cold.inc.after.attempts, cold.inc.before.attempts + 1);
            assert_eq!(cold.inc.after.checkpoint, None);
        }
        let whole = run(&mut world, &mut ever, (Identity::standby(), TENURE), None);
        let ran = whole.inc.ran();
        assert!(
            ran.fills >= 1 && ran.publications >= 1 && ran.refusals.is_empty(),
            "slot {slot} {form:?}: {:?}",
            ran.refusals
        );
        assert!(whole.inc.after.checkpoint.is_some(), "slot {slot} {form:?}");
    }
}

#[test]
fn a_reset_write_that_fails_past_its_retries_holds_one_incarnation_and_the_next_opens_cold() {
    for seed in SEEDS {
        reset_rows(seed);
    }
}

fn reset_rows(seed: u64) {
    let base = base(seed);
    let owner = Identity::owner();
    for (times, holds) in [(2_u64, false), (3, true)] {
        let (mut world, mut ever) = dropped(&base);
        let passing = Some(Defect {
            unit: 0,
            span: 1,
            reads: false,
            writes: true,
            times,
        });
        let first = run(&mut world, &mut ever, (owner, TENURE), passing);
        assert_eq!(first.inc.failed, [0, times]);
        let opened = match (&first.inc.opened, holds) {
            (Opened::Live(_), false) => first,
            (Opened::Short(end), true) => {
                let read = end.outcome.map(|outcome| format!("{outcome:?}"));
                assert_eq!(read.as_deref(), Some("MetadataFailed"));
                assert!(matches!(end.exit, Exit::Held { .. }), "{:?}", end.exit);
                assert_eq!(first.inc.after.attempts, first.inc.before.attempts + 1);
                run(&mut world, &mut ever, (owner, TENURE), None)
            }
            (opened, _) => panic!(
                "{times} failed writes: live {}",
                matches!(opened, Opened::Live(_))
            ),
        };
        let ran = opened.inc.ran();
        assert_eq!(opened.served, Tally::default(), "{times}");
        assert!(ran.fills >= 1 && ran.publications >= 1, "{times}");
    }
}

fn holds_unreadable(
    world: &mut World,
    ever: &mut Ever,
    defect: Option<Defect>,
    (starts, owner): (usize, usize),
) {
    let named = shard_record(&world.volume.0).checkpoint;
    for start in 0..starts {
        let identity = host(world, start, owner);
        let held = run(world, ever, (identity, TENURE), defect);
        assert!(
            (held.inc).held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
            "start {start}: {:?} {}",
            held.inc.end().outcome,
            held.inc.end().fell
        );
        assert_eq!(held.inc.failed, [1, 0], "start {start}");
        let fired = firing(&held.inc.end().entries);
        assert!(
            fired.contains(&("load-refused", 1)),
            "start {start}: {fired:?}"
        );
        assert_eq!(held.inc.after.checkpoint, named, "start {start}");
    }
}

#[test]
fn a_journal_unit_that_fails_its_writes_stops_a_tenure_each_lap_and_one_that_fails_its_reads_holds_every_start()
 {
    for seed in SEEDS {
        journal_rows(seed);
    }
}

fn journal_rows(seed: u64) {
    let base = base(seed);
    let owner = Identity::owner();
    let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
    let control = run(&mut world, &mut ever, (owner, TENURE), None);
    let blocks = written(&control.inc, Class::Journal);
    let suffix = *(control.inc.after.ancestry.as_slice().last()).expect("the tenure's suffix");
    let (head, _) = control.inc.ran().log.expect("the tenure's log");
    assert!(
        blocks.len() >= 3 && head + 1 < suffix.end,
        "{blocks:?} {suffix:?}"
    );
    let (taken, ahead) = (blocks[2], journal_unit(head + 1));
    assert!(!blocks.contains(&ahead), "{blocks:?} {ahead}");

    let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
    let mut stopped = Vec::new();
    let mut behind = Vec::new();
    for start in 0..8 {
        let identity = host(&world, start, 5);
        let tenure = run(
            &mut world,
            &mut ever,
            (identity, TENURE),
            lasting(taken, 1, WRITES),
        );
        let ran = tenure.inc.ran();
        assert!(
            tenure.served.wrong.is_empty() && tenure.served.odd == 0,
            "start {start}: {:?}",
            tenure.served
        );
        let (head, durable) = ran.log.expect("the tenure's log");
        if stopped.last().is_some_and(|last| last + 1 == start) {
            let short = &tenure.served;
            behind.push(short.lost.len() + short.back.len() + short.stale.len());
        }
        match tenure.inc.failed {
            [0, 0] => assert_eq!(head, durable, "start {start}"),
            failed => {
                assert_eq!(failed, [0, 3], "start {start}");
                assert!(durable < head, "start {start}: {head} {durable}");
                assert_eq!(ran.exit, Exit::Stopped, "start {start}");
                stopped.push(start);
            }
        }
    }
    assert!(
        stopped.len() >= 2 && stopped.windows(2).all(|pair| pair[0] + 1 < pair[1]),
        "{stopped:?}"
    );
    assert!(behind[0] >= 1, "{behind:?}");

    for (unit, form) in [(taken, READS), (ahead, READS), (taken, (true, true))] {
        let defect = lasting(unit, 1, form);
        let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
        let first = run(&mut world, &mut ever, (owner, TENURE), defect);
        assert_eq!(first.served, first.whole, "unit {unit} {form:?}");
        let wrote = written(&first.inc, Class::Journal).contains(&unit);
        assert_eq!(wrote, unit == taken, "unit {unit} {form:?}");
        let failed = match form.1 {
            true => [0, 3],
            false => [0, 0],
        };
        assert_eq!(first.inc.failed, failed, "unit {unit} {form:?}");
        holds_unreadable(&mut world, &mut ever, defect, (5, 3));
    }
}

#[test]
fn a_payload_read_that_the_device_fails_ends_its_get_and_no_entry_field_or_row_counts_it() {
    for seed in SEEDS {
        failed_read_rows(seed);
    }
}

fn failed_read_rows(seed: u64) {
    use crate::failover::serving::State;
    let base = base(seed);
    let owner = Identity::owner();
    let verified = base.world.fork().incarnate(owner, VERIFY, None);
    let (n, units) = (verified.ran().payloads.iter())
        .find(|(n, units)| base.world.held.contains_key(n) && !units.is_empty())
        .expect("a saved object's payload");
    let (n, unit) = (*n, units[0]);
    let failed_get = format!("object {n}: the GET ended Failed(DeviceError)");

    let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
    let defect = lasting(unit, 1, READS);
    let probed = run(&mut world, &mut ever, (owner, PROBING), defect);
    let ran = probed.inc.ran();
    assert_eq!(ran.odd, vec![failed_get.clone()]);
    let failed = ran.probes.get("restored Failed(DeviceError)").copied();
    assert!(failed >= Some(1), "{:?}", ran.probes);
    let [reads, writes] = probed.inc.failed;
    assert!(
        reads > failed.unwrap_or(0) && writes == 0,
        "{reads} {writes}"
    );
    assert_eq!(ran.marks, Vec::<String>::new());
    let hits = Tally {
        hits: probed.whole.hits - 1,
        odd: 1,
        ..Tally::default()
    };
    assert_eq!(probed.served, hits);
    let defects = ran.entries.iter().filter_map(|entry| entry.read_defects);
    assert_eq!(defects.max(), Some(0));
    assert_eq!(firing(&ran.entries), NONE);
    let again = run(&mut world, &mut ever, (owner, VERIFY), defect);
    assert_eq!(again.inc.ran().odd, vec![failed_get]);
    assert_eq!(again.served, hits);

    let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
    let area = lasting(layout().units, ALWAYS, READS);
    for (start, plan) in [PROBING, TENURE, TENURE].into_iter().enumerate() {
        let identity = host(&world, start, 2);
        let saved = world.held.len();
        let tenure = run(&mut world, &mut ever, (identity, plan), area);
        let ran = tenure.inc.ran();
        let none = Tally {
            odd: saved,
            ..Tally::default()
        };
        assert_eq!(tenure.served, none, "start {start}: {:?}", ran.odd);
        assert!(saved >= 3 && ran.entries.len() >= 2, "start {start}");
        assert!(
            !ran.probes.keys().any(|outcome| outcome.ends_with(" hit")),
            "start {start}: {:?}",
            ran.probes
        );
        for entry in &ran.entries {
            let read = (entry.serving, entry.served, entry.read_defects);
            assert_eq!(
                read,
                (Some(State::Serving), Some(0), Some(0)),
                "start {start}"
            );
        }
        assert_eq!(firing(&ran.entries), NONE, "start {start}");
        if start > 0 {
            assert!(ran.fills >= 3 && ran.publications >= 1, "start {start}");
            assert!(tenure.inc.after.checkpoint.is_some(), "start {start}");
        }
    }
}

#[test]
fn a_payload_unit_that_fails_its_writes_costs_each_tenure_one_fill_and_no_saved_object() {
    for seed in SEEDS {
        failed_fill_rows(seed);
    }
}

fn failed_fill_rows(seed: u64) {
    let base = base(seed);
    let control = (base.world.fork()).incarnate(Identity::owner(), TENURE, None);
    let unit = written(&control, Class::Payload)[0];
    let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
    for start in 0..4 {
        let identity = host(&world, start, 3);
        let tenure = run(
            &mut world,
            &mut ever,
            (identity, TENURE),
            lasting(unit, 1, WRITES),
        );
        let ran = tenure.inc.ran();
        assert_eq!(tenure.served, tenure.whole, "start {start}");
        let refused: Vec<(&str, u64)> = (ran.refusals.iter())
            .map(|(refusal, count)| (refusal.as_str(), *count))
            .collect();
        assert_eq!(refused, [("fill write failed", 1)], "start {start}");
        assert_eq!(tenure.inc.failed, [0, 1], "start {start}");
        let handed = (tenure.inc.writes.iter()).filter(|written| **written == unit);
        assert_eq!(handed.count(), 1, "start {start}");
        assert!(ran.fills >= 3 && ran.publications >= 1, "start {start}");
        assert_eq!(firing(&ran.entries), NONE, "start {start}");
    }
}

#[test]
fn a_checkpoint_slot_unit_that_fails_its_writes_costs_each_tenure_one_pass_and_one_slot() {
    for seed in SEEDS {
        slot_rows(seed);
    }
}

fn slot_rows(seed: u64) {
    let base = base(seed);
    let slots = layout().slots;
    let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
    let control = run(&mut world, &mut ever, (Identity::owner(), LONG), None);
    assert_eq!(control.inc.ran().publications, u64::from(slots));
    for slot in 0..slots {
        let unit = layout()
            .prefix_unit(slot, 0)
            .expect("the slot's first unit");
        let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
        for start in 0..3 {
            let identity = host(&world, start, 2);
            let tenure = run(
                &mut world,
                &mut ever,
                (identity, LONG),
                lasting(unit, 1, WRITES),
            );
            let ran = tenure.inc.ran();
            assert_eq!(tenure.served, tenure.whole, "slot {slot} start {start}");
            assert_eq!(tenure.inc.failed, [0, 4], "slot {slot} start {start}");
            assert_eq!(
                ran.publications,
                u64::from(slots) - 1,
                "slot {slot} start {start}"
            );
            assert!(ran.fills >= 10, "slot {slot} start {start}: {}", ran.fills);
            let abandoned = (ran.entries.last()).and_then(|entry| entry.captures.abandoned);
            assert_eq!(abandoned, Some(1), "slot {slot} start {start}");
        }
    }
}
