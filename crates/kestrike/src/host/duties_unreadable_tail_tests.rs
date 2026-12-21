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

fn left(seed: u64) -> (Held, u64) {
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
    (world.held, journal_unit(head + 1))
}

fn followed(base: &Base, what: &str) -> World {
    let mut world = base.world.fork();
    let later = world.incarnate(Identity::owner(), VERIFY, None);
    assert_eq!(
        tally(later.ran(), &base.world.held, &base.ever),
        whole(&base.world.held),
        "{what}: the later tenure serves the ledger"
    );
    let (before, after) = (&later.before, &later.after);
    assert_eq!(
        (after.ancestry.as_slice().len(), after.cut),
        (before.ancestry.as_slice().len() + 1, before.cut),
        "{what}: the later tenure's suffix follows the left one"
    );
    world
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

fn unread_blocks(inc: &Inc) -> u64 {
    let warm = inc.end().warm.as_ref().expect("the held owner's report");
    warm.warm.suffix_unread
}

#[test]
fn an_unreadable_block_behind_the_first_unwritten_block_of_a_tenure_s_range_holds_on_both_hosts() {
    for seed in SEEDS {
        let (held, ahead) = left(seed);
        let base = base(seed);
        let mut world = base.world.fork();
        let defect = unreadable(ahead);
        let tenure = world.incarnate_over(Identity::owner(), TENURE, (None, defect));
        assert_eq!(
            tenure.failed,
            [0, 0],
            "seed {seed}: the tenure neither reads nor writes the unit of its range"
        );
        let covers = |&(start, units): &(u64, u64)| (start..start + units).contains(&ahead);
        assert!(
            !tenure.spans.iter().chain(&tenure.wrote).any(covers),
            "seed {seed}: no command of the tenure covers the unit"
        );
        assert_eq!(world.held, held, "seed {seed}");
        let (head, _) = tenure.ran().log.expect("the tenure's log");
        let left = tenure.after.ancestry;
        let last = *left.as_slice().last().expect("the tenure's suffix");
        assert!(
            journal_unit(head + 1) == ahead && last.certified <= head && head + 1 < last.end,
            "seed {seed}: the unit is the block behind the first unwritten one: {last:?} {head}"
        );
        let incs = started(&mut world, defect, (3, 2));
        for (start, inc) in incs.iter().enumerate() {
            let what = format!("seed {seed} start {start}");
            holds_unreadable(inc, &what);
            assert_eq!(
                (inc.before.ancestry, inc.after.ancestry),
                (left, left),
                "{what}: the tenure's suffix stays the record's last"
            );
            assert_eq!(inc.failed, [1 + RETRIES, 0], "{what}");
            assert_eq!(issues(inc, ahead) as u64, 1 + RETRIES, "{what}");
            assert_eq!((tail_class(inc), unread_blocks(inc)), (0, 1), "{what}");
        }
    }
}

#[test]
fn an_unreadable_written_block_behind_a_first_hole_that_landed_and_was_damaged_holds_on_both_hosts()
{
    for seed in SEEDS {
        let base = base(seed);
        let hole = *base
            .later
            .last()
            .expect("a written block ahead of the last");
        for rest in [Rest::Xor, Rest::Zero] {
            let mut world = base.world.fork();
            damage(&world.volume.1, hole, rest);
            let incs = started(&mut world, unreadable(base.last), (2, 1));
            for (start, inc) in incs.iter().enumerate() {
                let what = format!("seed {seed} {rest:?} start {start}");
                holds_unreadable(inc, &what);
                assert_eq!(inc.failed, [1 + RETRIES, 0], "{what}");
                assert_eq!(issues(inc, base.last) as u64, 1 + RETRIES, "{what}");
                assert_eq!((tail_class(inc), unread_blocks(inc)), (0, 1), "{what}");
                let warm = inc.end().warm.as_ref().expect("the held owner's report");
                assert_eq!(
                    (warm.warm.suffix_tails, warm.warm.suffix_damage),
                    (1, 0),
                    "{what}: the hole has no verified block behind it"
                );
            }
            let next = world.incarnate(Identity::standby(), VERIFY, None);
            assert!(
                next.held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
                "seed {seed} {rest:?}: the block behind the hole verifies once it reads, so the hole is damage"
            );
            assert!(next.before.checkpoint.is_some(), "seed {seed} {rest:?}");
        }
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

            let mut world = followed(&base, &format!("seed {seed}"));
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
    let base = base(1);
    let later = followed(&base, "seed 1");
    let ledger = (&base.world.held, &base.ever);
    let beside = unreadable(base.unwritten);
    let always = Form::Always(Bad::Failed);
    for (unit, tail) in [
        (base.certified[0], 0),
        (base.last, 0),
        (base.slot[0], 1),
        (base.slot[1], 1),
    ] {
        let mut world = later.fork();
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

    let twice = (base.slot[1], Form::Twice(Bad::Lying));
    let mut control = later.fork();
    let dropped = recover(&mut control, twice, [1, 0]);
    assert!(
        dropped[0].held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
        "control: the unit's two reads alone drop the checkpoint"
    );
    let mut world = later.fork();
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
    let mut world = base.world.fork();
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
fn a_block_the_following_tenure_misread_as_the_tail_is_the_tail_again_where_the_next_start_cannot_read_it()
 {
    let base = base(1);
    let ledger = (&base.world.held, &base.ever);
    for bad in [Bad::Lying, Bad::Other(other(base.last))] {
        let mut world = base.world.fork();
        let misread = recover(&mut world, (base.last, Form::Twice(bad)), [1, 0]);
        let following = &misread[0];
        let behind = tally(following.ran(), ledger.0, ledger.1);
        assert!(
            behind.lost.len() + behind.back.len() >= 1,
            "{bad:?}: the following tenure serves without the block's records: {behind:?}"
        );
        assert_eq!(
            following.after.ancestry.as_slice().len(),
            following.before.ancestry.as_slice().len() + 1,
            "{bad:?}: the following tenure's suffix follows the misread one"
        );

        let incs = started(&mut world, unreadable(base.last), (1, 0));
        let inc = &incs[0];
        let Opened::Live(ran) = &inc.opened else {
            let end = inc.end();
            panic!("{bad:?}: the start ended {:?} {}", end.outcome, end.fell);
        };
        assert_eq!(inc.failed, [1 + RETRIES, 0], "{bad:?}");
        let warm = ran.warm.as_ref().expect("the tenure's report").warm;
        assert_eq!(
            (
                warm.suffix_tail_unreadable,
                warm.suffix_unread,
                warm.unread_units
            ),
            (1, 0, 0),
            "{bad:?}"
        );
        let served = tally(ran, ledger.0, ledger.1);
        assert!(
            served.wrong.is_empty() && served.stale.is_empty() && served.odd == 0,
            "{bad:?}: {served:?}"
        );
        assert_eq!(
            (&served.lost, &served.back),
            (&behind.lost, &behind.back),
            "{bad:?}: the start serves what the following tenure served"
        );
    }
}

fn taken_one_block_a_read(inc: &Inc, (failed, beside): (u64, u64), what: &str) {
    let covers = |&(start, units): &(u64, u64), unit: u64| (start..start + units).contains(&unit);
    let first = (inc.spans.iter())
        .position(|span| covers(span, failed))
        .expect("a read of the unit");
    let (start, units) = inc.spans[first];
    assert!(
        units > 1 && covers(&inc.spans[first], beside),
        "{what}: the failed read carries several blocks: {units} from {start}"
    );
    let later = inc.spans[first + 1..].iter();
    let later = later.filter(|span| covers(span, failed) || covers(span, beside));
    let lengths: Vec<u64> = later.map(|&(_, units)| units).collect();
    assert_eq!(
        lengths,
        vec![1; 1 + RETRIES as usize],
        "{what}: each later read of the two blocks is one block long"
    );
}

#[test]
fn a_failed_read_of_several_blocks_is_taken_one_block_a_read_and_its_class_falls_on_the_block_that_fails()
 {
    let base = base(1);
    let later = followed(&base, "seed 1");
    let ledger = (&base.world.held, &base.ever);
    let defect = unreadable(base.unwritten);
    for units in [4_u32, 8] {
        let mut world = later.fork();
        let incs = span::with_reads(units, || started(&mut world, defect, (1, 0)));
        let inc = &incs[0];
        let what = format!("reads of {units} blocks behind a later tenure");
        assert!(
            serves_behind_the_tail(inc, ledger, &what),
            "{what}: the start reads the unit"
        );
        assert_eq!(issues(inc, base.unwritten) as u64, 1 + RETRIES, "{what}");
        assert_eq!(
            issues(inc, base.last),
            2,
            "{what}: a block of the failed read is read once more, alone"
        );
        taken_one_block_a_read(inc, (base.unwritten, base.last), &what);

        let mut world = base.world.fork();
        let incs = span::with_reads(units, || started(&mut world, defect, (1, 0)));
        let inc = &incs[0];
        let what = format!("reads of {units} blocks in the last suffix");
        holds_unreadable(inc, &what);
        assert_eq!((tail_class(inc), unread_blocks(inc)), (0, 1), "{what}");
        assert_eq!(issues(inc, base.unwritten) as u64, 1 + RETRIES, "{what}");
        assert_eq!(
            issues(inc, base.last),
            2,
            "{what}: a block of the failed read is read once more, alone"
        );
        taken_one_block_a_read(inc, (base.unwritten, base.last), &what);
    }
}
