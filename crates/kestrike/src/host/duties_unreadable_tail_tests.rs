use super::*;

const TENURE: Plan = Plan::of(3_000, 20);

fn unreadable(unit: u64) -> Option<Defect> {
    Some(Defect {
        unit,
        span: 1,
        reads: true,
        writes: false,
        times: u64::MAX,
    })
}

struct Left {
    world: World,
    ever: Ever,
    certified: u64,
    last: u64,
    ahead: u64,
    slot: Vec<u64>,
}

fn left(seed: u64) -> Left {
    let base = base(seed);
    let mut world = base.world.fork();
    let tenure = world.incarnate(Identity::owner(), TENURE, None);
    let ran = tenure.ran();
    let (head, durable) = ran.log.expect("the tenure's log");
    let suffix = *(tenure.after.ancestry.as_slice().last()).expect("the tenure's suffix");
    assert!(
        head == durable && suffix.start < head && head + 1 < suffix.end,
        "seed {seed}: the tenure wrote blocks and left two of its range unwritten: {suffix:?} {head}"
    );
    let first = suffix.start.max(tenure.after.cut);
    assert!(
        first < suffix.certified && suffix.certified < head,
        "seed {seed}: the suffix holds a certified block and a later one: {suffix:?} {head}"
    );
    let mut ever = base.ever.clone();
    ever.extend(ran.ever.iter().cloned());
    assert!(
        world.held.len() >= 3,
        "seed {seed}: the ledger holds objects"
    );
    let control = world.fork().incarnate(Identity::owner(), VERIFY, None);
    assert_eq!(
        tally(control.ran(), &world.held, &ever),
        whole(&world.held),
        "seed {seed}: the control serves the ledger"
    );
    let slot: Vec<u64> = (control.reads.iter().copied())
        .filter(|unit| class_of(*unit) == Class::Unit)
        .take(2)
        .collect();
    assert_eq!(slot.len(), 2, "seed {seed}: unit 0 and a data unit");
    Left {
        world,
        ever,
        certified: journal_unit(first),
        last: journal_unit(head - 1),
        ahead: journal_unit(head + 1),
        slot,
    }
}

fn started(
    world: &mut World,
    defect: Option<Defect>,
    (owner, standby): (usize, usize),
) -> Vec<Inc> {
    let mut incs = Vec::new();
    for start in 0..owner + standby {
        if start == owner {
            world.take_over();
        }
        let identity = match start < owner {
            true => Identity::owner(),
            false => Identity::standby(),
        };
        incs.push(world.incarnate_over(identity, VERIFY, (None, defect)));
    }
    incs
}

fn serves_behind_the_tail(inc: &Inc, (held, ever): (&Held, &Ever), what: &str) -> bool {
    let Opened::Live(ran) = &inc.opened else {
        let end = inc.end();
        panic!("{what}: the start ended {:?} {}", end.outcome, end.fell);
    };
    let read = inc.failed[0] > 0;
    let warm = ran.warm.as_ref().expect("the tenure's report").warm;
    if read {
        assert_eq!(
            inc.failed,
            [1 + RETRIES, 0],
            "{what}: every read of the budget fails"
        );
        assert_eq!(u64::from(warm.read_retries), RETRIES, "{what}");
    }
    let tail = u64::from(read);
    assert_eq!(
        (
            warm.suffix_tail_unreadable,
            warm.suffix_missed,
            warm.suffix_unread,
            warm.unread_units
        ),
        (tail, tail, 0, 0),
        "{what}"
    );
    assert_eq!(warm.suffix_damage, 0, "{what}");
    assert!(inc.after.checkpoint.is_some(), "{what}");
    assert_eq!(firing(&ran.entries), NONE, "{what}");
    assert_eq!(tally(ran, held, ever), whole(held), "{what}");
    read
}

fn holds_unreadable(inc: &Inc, what: &str) {
    assert!(
        inc.held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
        "{what}: {:?} {}",
        inc.end().outcome,
        inc.end().fell
    );
    let fired = firing(&inc.end().entries);
    assert!(fired.contains(&("load-refused", 1)), "{what}: {fired:?}");
    assert!(inc.before.checkpoint.is_some(), "{what}");
    assert_eq!(inc.after.checkpoint, inc.before.checkpoint, "{what}");
}

fn tail_class(inc: &Inc) -> u64 {
    let warm = inc.end().warm.as_ref().expect("the held owner's report");
    warm.warm.suffix_tail_unreadable
}

#[test]
fn an_unreadable_block_behind_the_first_unwritten_block_of_a_tenure_s_range_reads_as_the_tail_on_both_hosts()
 {
    for seed in SEEDS {
        let state = left(seed);
        let base = base(seed);
        let mut world = base.world.fork();
        let defect = unreadable(state.ahead);
        let tenure = world.incarnate_over(Identity::owner(), TENURE, (None, defect));
        assert_eq!(
            tenure.failed,
            [0, 0],
            "seed {seed}: the tenure neither reads nor writes the unit of its range"
        );
        assert_eq!(world.held, state.world.held, "seed {seed}");
        let ledger = (&state.world.held, &state.ever);
        let incs = started(&mut world, defect, (3, 2));
        let (mut read, mut held) = (0, 0);
        for (start, inc) in incs.iter().enumerate() {
            let what = format!("seed {seed} start {start}");
            if let Opened::Live(_) = inc.opened {
                assert_eq!(held, 0, "{what}: a start behind a held start holds");
                read += u64::from(serves_behind_the_tail(inc, ledger, &what));
                continue;
            }
            holds_unreadable(inc, &what);
            let last = *(inc.before.ancestry.as_slice().last()).expect("a suffix");
            assert_eq!(
                (journal_unit(last.start), last.certified),
                (state.ahead, last.start),
                "{what}: the unit is the first block of the last suffix, which certified none"
            );
            held += 1;
        }
        assert!(
            issues(&incs[0], state.ahead) as u64 == 1 + RETRIES && read >= 2,
            "seed {seed}: the first start reads the unit through its budget: {read}"
        );
        assert!(
            incs[..3]
                .iter()
                .all(|inc| matches!(inc.opened, Opened::Live(_))),
            "seed {seed}: the owner's three starts serve"
        );
    }
}

#[test]
fn the_block_behind_the_last_verified_one_holds_in_the_last_suffix_and_an_unwritten_one_is_the_tail_behind_a_later_tenure()
 {
    for seed in SEEDS {
        let base = base(seed);
        let ledger = (&base.world.held, &base.ever);
        for (unit, wrote) in [(base.unwritten, false), (base.last, true)] {
            let mut world = base.world.fork();
            let incs = started(&mut world, unreadable(unit), (2, 1));
            for (start, inc) in incs.iter().enumerate() {
                let what = format!("seed {seed} unit {unit} start {start}, the last suffix");
                holds_unreadable(inc, &what);
                assert_eq!(inc.failed, [1 + RETRIES, 0], "{what}");
                assert_eq!(tail_class(inc), 0, "{what}");
            }

            let mut world = base.world.fork();
            let later = world.incarnate(Identity::owner(), VERIFY, None);
            assert_eq!(
                tally(later.ran(), ledger.0, ledger.1),
                whole(ledger.0),
                "seed {seed}"
            );
            let (before, after) = (&later.before, &later.after);
            assert_eq!(
                (after.ancestry.as_slice().len(), after.cut),
                (before.ancestry.as_slice().len() + 1, before.cut),
                "seed {seed}: the later tenure's suffix follows the left one"
            );
            let incs = started(&mut world, unreadable(unit), (1, 0));
            let what = format!("seed {seed} unit {unit}, behind a later tenure");
            match wrote {
                false => assert!(
                    serves_behind_the_tail(&incs[0], ledger, &what),
                    "{what}: the start reads the unit"
                ),
                true => {
                    holds_unreadable(&incs[0], &what);
                    assert_eq!(tail_class(&incs[0]), 0, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_unit_that_held_saved_state_keeps_the_hold_beside_a_block_of_the_tail_and_no_checkpoint_is_cleared()
 {
    let state = left(1);
    let ledger = (&state.world.held, &state.ever);
    let beside = unreadable(state.ahead);
    let always = Form::Always(Bad::Failed);
    for (unit, tail) in [
        (state.certified, 0),
        (state.last, 0),
        (state.slot[0], 1),
        (state.slot[1], 1),
    ] {
        let mut world = state.world.fork();
        let incs = recover_beside(&mut world, (unit, always), beside, [2, 1]);
        assert_eq!(incs.len(), 3, "unit {unit}");
        for (start, inc) in incs.iter().enumerate() {
            let what = format!("unit {unit} start {start}");
            holds_unreadable(inc, &what);
            assert_eq!(tail_class(inc), tail, "{what}");
            assert_eq!(inc.failed, [1 + RETRIES, 0], "{what}");
            assert_eq!(issues(inc, unit) as u64, 1 + RETRIES, "{what}");
        }
    }

    let twice = (state.slot[1], Form::Twice(Bad::Lying));
    let mut control = state.world.fork();
    let dropped = recover(&mut control, twice, [1, 0]);
    assert!(
        dropped[0].held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
        "control: the unit's two reads alone drop the checkpoint"
    );
    let mut world = state.world.fork();
    let incs = recover_beside(&mut world, twice, beside, [1, 0]);
    let inc = &incs[0];
    assert!(
        inc.held_on("Unloadable(StaleWrite)", ("Hold(Unread)", "Held(Unread)")),
        "{:?} {} {}",
        inc.end().outcome,
        inc.end().verdict,
        inc.end().fell
    );
    assert_eq!(tail_class(inc), 1);
    assert!(inc.before.checkpoint.is_some());
    assert_eq!(inc.after.checkpoint, inc.before.checkpoint);
    let next = world.incarnate(Identity::owner(), VERIFY, None);
    assert_eq!(
        tally(next.ran(), ledger.0, ledger.1),
        whole(ledger.0),
        "the next start over a device that reads serves the ledger"
    );

    let every = Some(Defect {
        unit: 0,
        span: u64::MAX,
        reads: true,
        writes: false,
        times: u64::MAX,
    });
    let mut world = state.world.fork();
    let incs = started(&mut world, every, (2, 1));
    for (start, inc) in incs.iter().enumerate() {
        let Opened::Short(end) = &inc.opened else {
            panic!("start {start}: a device whose every read fails serves");
        };
        assert!(matches!(end.exit, Exit::Held { .. }), "start {start}");
        assert!(inc.before.checkpoint.is_some(), "start {start}");
        assert_eq!(inc.after.checkpoint, inc.before.checkpoint, "start {start}");
        assert_ne!(end.fell, "Dropped", "start {start}");
        let fired = firing(&end.entries);
        assert!(
            fired.contains(&("load-refused", 1)),
            "start {start}: {fired:?}"
        );
    }
}

#[test]
fn a_failed_read_of_several_blocks_is_taken_one_block_a_read_and_only_the_block_that_fails_joins_the_tail()
 {
    let state = left(1);
    let ledger = (&state.world.held, &state.ever);
    for units in [2_u32, 4] {
        let mut world = state.world.fork();
        let defect = unreadable(state.ahead);
        let incs = span::with_reads(units, || started(&mut world, defect, (1, 0)));
        let inc = &incs[0];
        let what = format!("reads of {units} blocks");
        assert!(
            serves_behind_the_tail(inc, ledger, &what),
            "{what}: the start reads the unit"
        );
        assert_eq!(issues(inc, state.ahead) as u64, 1 + RETRIES, "{what}");
        let whole = inc.reads.iter().position(|read| *read == state.ahead);
        let beside = match whole {
            Some(at) if at % units as usize > 0 => inc.reads[at - 1],
            Some(at) => inc.reads[at + 1],
            None => panic!("{what}: the load reads the unit"),
        };
        assert_eq!(
            issues(inc, beside),
            2,
            "{what}: a block of the failed read is read once more, alone"
        );
    }
}
