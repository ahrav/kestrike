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

fn named_apart(inc: &Inc) -> u64 {
    let warm = inc.end().warm.as_ref().expect("the held owner's report");
    warm.warm.suffix_followed_unreadable
}

fn holds_apart(inc: &Inc, what: &str) {
    holds_unreadable(inc, what);
    assert_eq!(
        inc.failed,
        [1 + RETRIES, 0],
        "{what}: every read of the budget fails"
    );
    let warm = inc.end().warm.as_ref().expect("the held owner's report");
    assert_eq!(u64::from(warm.warm.read_retries), RETRIES, "{what}");
    assert_eq!(
        (
            warm.warm.suffix_followed_unreadable,
            warm.warm.suffix_unread,
            warm.warm.suffix_missed,
            warm.warm.unread_units
        ),
        (1, 1, 1, 0),
        "{what}"
    );
    assert_eq!(warm.warm.suffix_damage, 0, "{what}");
    assert_eq!(warm.warm.cause, None, "{what}");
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
            assert_eq!((named_apart(inc), unread_blocks(inc)), (0, 1), "{what}");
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
                assert_eq!((named_apart(inc), unread_blocks(inc)), (0, 1), "{what}");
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
fn the_block_behind_the_last_verified_one_holds_in_the_last_suffix_and_behind_a_later_tenure() {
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
                assert_eq!(named_apart(inc), 0, "{what}");
            }

            let mut world = followed(&base, &format!("seed {seed}"));
            let incs = started(&mut world, unreadable(unit), (2, 1));
            for (start, inc) in incs.iter().enumerate() {
                let what = format!("seed {seed} unit {unit} start {start}, behind a later tenure");
                match wrote {
                    false => holds_apart(inc, &what),
                    true => {
                        holds_unreadable(inc, &what);
                        assert_eq!(named_apart(inc), 0, "{what}");
                    }
                }
            }
            let next = world.incarnate(Identity::standby(), VERIFY, None);
            assert_eq!(
                tally(next.ran(), ledger.0, ledger.1),
                whole(ledger.0),
                "seed {seed} unit {unit}: the start over a device that reads serves the ledger"
            );
        }
    }
}

#[test]
fn a_unit_that_held_saved_state_keeps_the_hold_beside_a_block_named_apart_and_no_checkpoint_is_cleared()
 {
    let base = base(1);
    let later = followed(&base, "seed 1");
    let ledger = (&base.world.held, &base.ever);
    let beside = unreadable(base.unwritten);
    let always = Form::Always(Bad::Failed);
    for (unit, apart) in [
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
            assert_eq!(named_apart(inc), apart, "{what}");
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
    holds_unreadable(inc, "a unit two reads fail alike beside the block");
    assert_eq!((named_apart(inc), unread_blocks(inc)), (1, 1));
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

fn misread_twice(
    world: &mut World,
    (unit, bad): (u64, Bad),
    ever: &Ever,
    what: &str,
) -> (Tally, ShardRecord) {
    let ledger = world.held.clone();
    let misread = recover(world, (unit, Form::Twice(bad)), [1, 0]);
    let following = &misread[0];
    assert_eq!(
        (following.applied, issues(following, unit)),
        (2, 2),
        "{what}: the following tenure reads the block twice and both reads fail its check"
    );
    assert_eq!(
        following.after.ancestry.as_slice().len(),
        following.before.ancestry.as_slice().len() + 1,
        "{what}: the following tenure's suffix follows the misread one"
    );
    let behind = tally(following.ran(), &ledger, ever);
    assert!(
        behind.wrong.is_empty() && behind.odd == 0,
        "{what}: {behind:?}"
    );
    (behind, following.after)
}

fn holds_apart_on_both_hosts(world: &mut World, unit: u64, followed: &ShardRecord, what: &str) {
    let incs = started(world, unreadable(unit), (2, 1));
    for (start, inc) in incs.iter().enumerate() {
        let what = format!("{what}, start {start}");
        holds_apart(inc, &what);
        assert_eq!(issues(inc, unit) as u64, 1 + RETRIES, "{what}");
        assert_eq!(
            (inc.after.ancestry, inc.after.cut, inc.after.pages),
            (followed.ancestry, followed.cut, followed.pages),
            "{what}: the held start appends no suffix and clears nothing"
        );
    }
}

fn reads_then_publishes(world: &mut World, ever: &mut Ever, what: &str) {
    let ledger = world.held.clone();
    let before = shard_record(&world.volume.0);
    let read = world.incarnate(Identity::standby(), TENURE, None);
    let ran = read.ran();
    assert_eq!(
        tally(ran, &ledger, ever),
        whole(&ledger),
        "{what}: the start that reads the block serves the ledger with the block's record applied"
    );
    assert_eq!(firing(&ran.entries), NONE, "{what}");
    assert!(ran.publications >= 1, "{what}: the tenure publishes");
    assert_ne!(read.after.checkpoint, before.checkpoint, "{what}");
    ever.extend(ran.ever.iter().cloned());
    let next = world.incarnate(Identity::standby(), VERIFY, None);
    assert_eq!(
        tally(next.ran(), &world.held, ever),
        whole(&world.held),
        "{what}: the start behind the publication serves the ledger"
    );
}

#[test]
fn a_block_the_following_tenure_misread_as_the_tail_holds_each_start_that_cannot_read_it_on_both_hosts()
 {
    for (one, lying) in [One::Fill, One::Replace, One::Remove]
        .into_iter()
        .flat_map(|one| [(one, true), (one, false)])
    {
        let what = format!("{one:?}, lying {lying}");
        let plan = Plan {
            one: Some(one),
            ..Plan::of(3_000, 14)
        };
        let base = built(1, plan);
        let key = base.closed.expect("the tenure's last mutation");
        let mut ever = base.ever.clone();
        let mut world = base.world.fork();
        let bad = match lying {
            true => Bad::Lying,
            false => Bad::Other(other(base.last)),
        };
        let (behind, followed) = misread_twice(&mut world, (base.last, bad), &ever, &what);
        let absent = behind.lost.contains(&key) || behind.stale.contains(&key);
        assert_eq!(
            (absent, behind.back.contains(&key)),
            (one != One::Remove, false),
            "{what}: the following tenure serves without the fill or the replacement of the tenure's last block, and \
             an invalidated key stays out: {behind:?}"
        );
        holds_apart_on_both_hosts(&mut world, base.last, &followed, &what);
        reads_then_publishes(&mut world, &mut ever, &what);
    }
}

#[test]
fn a_block_behind_blocks_the_following_tenure_misread_holds_where_the_next_start_reads_them() {
    let (seed, units) = (SEEDS.into_iter())
        .flat_map(|seed| [2_u32, 4, 8].map(|units| (seed, units)))
        .find(|&(seed, units)| {
            let base = base(seed);
            let window = base.last - base.last % u64::from(units);
            base.later.first().is_some_and(|first| *first <= window) && window < base.last
        })
        .expect("a read window that holds two written blocks above the certified end alone");
    let base = base(seed);
    let what = format!("seed {seed}, reads of {units} blocks");
    let mut world = base.world.fork();
    let lying = (base.last, Form::Twice(Bad::Lying));
    let misread = span::with_reads(units, || recover(&mut world, lying, [1, 0]));
    let following = &misread[0];
    let (first, span) = following.hit.expect("the misread read");
    assert!(
        first < base.last && base.last < first + span && base.later.contains(&first),
        "{what}: the misread carries written blocks at or above the certified end alone: {span} from {first}"
    );
    let behind = tally(following.ran(), &base.world.held, &base.ever);
    assert!(
        behind.wrong.is_empty() && behind.odd == 0,
        "{what}: {behind:?}"
    );
    assert_eq!(
        following.after.ancestry.as_slice().len(),
        following.before.ancestry.as_slice().len() + 1,
        "{what}: the following tenure's suffix follows the misread one"
    );

    let incs = started(&mut world, unreadable(base.last), (2, 1));
    for (start, inc) in incs.iter().enumerate() {
        let what = format!("{what}, start {start}");
        holds_apart(inc, &what);
        assert!(
            issues(inc, first) >= 1,
            "{what}: the start reads a block the following tenure misread"
        );
    }
    let mut ever = base.ever.clone();
    reads_then_publishes(&mut world, &mut ever, &what);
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
    let defect = unreadable(base.unwritten);
    for units in [4_u32, 8] {
        let mut world = later.fork();
        let incs = span::with_reads(units, || started(&mut world, defect, (1, 0)));
        let inc = &incs[0];
        let what = format!("reads of {units} blocks behind a later tenure");
        holds_apart(inc, &what);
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
        assert_eq!((named_apart(inc), unread_blocks(inc)), (0, 1), "{what}");
        assert_eq!(issues(inc, base.unwritten) as u64, 1 + RETRIES, "{what}");
        assert_eq!(
            issues(inc, base.last),
            2,
            "{what}: a block of the failed read is read once more, alone"
        );
        taken_one_block_a_read(inc, (base.unwritten, base.last), &what);
    }
}
