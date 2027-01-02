use super::*;

const TENURE: Plan = Plan::of(3_000, 16);

fn unreadable(unit: u64) -> Option<Defect> {
    Some(Defect {
        unit,
        span: 1,
        reads: true,
        writes: false,
        times: u64::MAX,
        bad: Bad::Failed,
        least: 1,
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
    assert_eq!(fired, held_rows(inc.end()), "{what}");
    assert!(inc.before.checkpoint.is_some(), "{what}");
    assert_eq!(inc.after.checkpoint, inc.before.checkpoint, "{what}");
}

fn holds_on_one_failed_read(inc: &Inc, what: &str) {
    held_and_nothing_written(inc, what);
    assert_eq!(
        inc.failed,
        [1, 0],
        "{what}: the failed read is not issued again"
    );
    let warm = &inc
        .end()
        .warm
        .as_ref()
        .expect("the held owner's report")
        .warm;
    assert_eq!(
        (warm.suffix_unread, warm.suffix_missed, warm.unread_units),
        (1, 1, 0),
        "{what}"
    );
    assert_eq!(
        (warm.disputed_blocks, warm.disputed_units),
        (0, 0),
        "{what}"
    );
    assert_eq!((warm.suffix_damage, warm.cause), (0, None), "{what}");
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
            assert_eq!(inc.failed, [1, 0], "{what}");
            assert_eq!(issues(inc, ahead), 1, "{what}");
            assert_eq!(unread_blocks(inc), 1, "{what}");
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
                assert_eq!(inc.failed, [1, 0], "{what}");
                assert_eq!(issues(inc, base.last), 1, "{what}");
                assert_eq!(unread_blocks(inc), 1, "{what}");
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

fn closed_suffixes(inc: &Inc) -> u32 {
    let warm = inc.ran().warm.as_ref().expect("the tenure's report").warm;
    warm.suffix_closed
}

/// `inc` opens warm over a device that fails the one read of `unit`, a block at a closed end, and answers as
/// `served` says.
fn opens_warm_beside_one_failed_read(
    inc: &Inc,
    ledger: (&Held, &Ever),
    served: &Tally,
    unit: u64,
    what: &str,
) {
    let ran = inc.ran();
    assert_eq!(
        &tally(ran, ledger.0, ledger.1),
        served,
        "{what}: the start answers each key"
    );
    assert_eq!(firing(&ran.entries), NONE, "{what}");
    let warm = ran.warm.as_ref().expect("the tenure's report").warm;
    assert_eq!(
        (warm.unread_units, warm.suffix_unread, warm.suffix_missed),
        (0, 0, 0),
        "{what}: no unit and no block of the load went unread"
    );
    assert_eq!(
        (inc.failed, issues(inc, unit)),
        ([1, 0], 1),
        "{what}: the start reads the block at the closed end once, and the failed read holds nothing"
    );
    assert_eq!(
        inc.after.attempts,
        inc.before.attempts + 1,
        "{what}: the start takes its own tenure"
    );
}

#[test]
fn the_block_behind_the_last_verified_one_holds_in_the_last_suffix_and_opens_warm_at_a_closed_end()
{
    on_case_threads(SEEDS.len(), |at| {
        let seed = SEEDS[at];
        let base = base(seed);
        let ledger = (&base.world.held, &base.ever);
        for unit in [base.unwritten, base.last] {
            let mut world = base.world.fork();
            let incs = started(&mut world, unreadable(unit), (2, 1));
            for (start, inc) in incs.iter().enumerate() {
                let what = format!("seed {seed} unit {unit} start {start}, the last suffix");
                holds_unreadable(inc, &what);
                assert_eq!(inc.failed, [1, 0], "{what}");
            }
        }

        let mut world = followed(&base, &format!("seed {seed}"));
        let incs = started(&mut world, unreadable(base.last), (2, 1));
        for (start, inc) in incs.iter().enumerate() {
            let what = format!("seed {seed} start {start}, below the end a later tenure closed");
            holds_unreadable(inc, &what);
            assert_eq!(inc.failed, [1, 0], "{what}");
        }
        let next = world.incarnate(Identity::standby(), VERIFY, None);
        assert_eq!(
            tally(next.ran(), ledger.0, ledger.1),
            whole(ledger.0),
            "seed {seed}: the start over a device that reads serves the ledger"
        );

        for hosts in [(1, 0), (0, 1)] {
            let mut world = followed(&base, &format!("seed {seed}"));
            let incs = started(&mut world, unreadable(base.unwritten), hosts);
            let what = format!("seed {seed} starts {hosts:?}, at the end a later tenure closed");
            opens_warm_beside_one_failed_read(
                &incs[0],
                ledger,
                &whole(ledger.0),
                base.unwritten,
                &what,
            );
            assert_eq!(
                closed_suffixes(&incs[0]),
                1,
                "{what}: the start counts the suffix the later tenure closed"
            );
        }
    });
}

#[test]
fn a_unit_two_reads_fail_alike_drops_the_checkpoint_beside_a_block_at_a_closed_end_and_holds_beside_one_below_it()
 {
    use crate::storage::LoadCause;
    let base = base(1);
    let later = followed(&base, "seed 1");
    let ledger = (&base.world.held, &base.ever);
    let at_the_end = unreadable(base.unwritten);
    let below_the_end = unreadable(base.last);
    let always = Form::Always(Bad::Failed);
    for unit in [base.certified[0], base.last, base.slot[0], base.slot[1]] {
        let mut world = later.fork();
        let incs = recover_beside(&mut world, (unit, always), at_the_end, [2, 1]);
        assert_eq!(incs.len(), 3, "unit {unit}");
        for (start, inc) in incs.iter().enumerate() {
            let what = format!("unit {unit} start {start}");
            holds_unreadable(inc, &what);
            assert_eq!(
                (inc.failed, issues(inc, base.unwritten)),
                ([1, 0], 1),
                "{what}: the start reads the block at the closed end once"
            );
            assert_eq!(issues(inc, unit), 1, "{what}");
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
    let incs = recover_beside(&mut world, twice, at_the_end, [1, 0]);
    let inc = &incs[0];
    assert!(
        inc.held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
        "beside an unreadable block at a closed end the unit's two reads drop the checkpoint: {:?} {}",
        inc.end().outcome,
        inc.end().fell
    );
    let warm = refusal_of(inc).warm;
    assert_eq!(
        (
            warm.cause,
            warm.suffix_unread,
            warm.suffix_missed,
            warm.suffix_closed
        ),
        (Some(LoadCause::Saved), 0, 0, 1),
        "the refusal names the unit's cause, counts no unread block and counts the closed suffix apart"
    );
    assert_eq!(
        (inc.failed, issues(inc, base.unwritten)),
        ([1, 0], 1),
        "the start reads the block at the closed end once, and the failed read bars no drop"
    );
    let (ended, control) = (&inc.after, &dropped[0].after);
    assert_eq!(
        (ended.checkpoint, ended.cut, ended.ancestry),
        (control.checkpoint, control.cut, control.ancestry),
        "the drop leaves the record as the control's drop leaves it"
    );

    let mut world = later.fork();
    let incs = recover_beside(&mut world, twice, below_the_end, [1, 0]);
    let inc = &incs[0];
    holds_unreadable(
        inc,
        "a unit two reads fail alike beside an unreadable block below the closed end",
    );
    assert_eq!(unread_blocks(inc), 1);
    let next = world.incarnate(Identity::owner(), VERIFY, None);
    assert_eq!(
        tally(next.ran(), ledger.0, ledger.1),
        whole(ledger.0),
        "the next start over a device that reads serves the ledger"
    );

    let mut world = base.world.fork();
    let incs = recover_beside(&mut world, twice, at_the_end, [1, 0]);
    let inc = &incs[0];
    holds_unreadable(
        inc,
        "a unit two reads fail alike beside an unreadable block of the last suffix",
    );
    assert_eq!(unread_blocks(inc), 1);

    let (seed, units) = (SEEDS.into_iter())
        .flat_map(|seed| [2_u32, 4, 8].map(|units| (seed, units)))
        .find(|&(seed, units)| !self::base(seed).last.is_multiple_of(u64::from(units)))
        .expect("a read window that holds the last written block and the block ahead of it");
    let wide = self::base(seed);
    let mut world = followed(&wide, &format!("seed {seed}"));
    let twice = (wide.slot[1], Form::Twice(Bad::Lying));
    let spanned = span::with_reads(units, || {
        recover_beside(&mut world, twice, unreadable(wide.last), [1, 0])
    });
    let inc = &spanned[0];
    holds_unreadable(
        inc,
        "a unit two reads fail alike beside a failed command that ends at the closed end",
    );
    let covers = |&&(start, units): &&(u64, u64)| (start..start + units).contains(&wide.last);
    let failed: Vec<_> = inc.spans.iter().filter(covers).collect();
    assert!(
        unread_blocks(inc) >= 2
            && failed
                .iter()
                .all(|(start, units)| start + units <= wide.unwritten)
            && issues(inc, wide.unwritten) == 1,
        "the failed command leaves its blocks below the end unread and covers no block at the end, which a \
         command of its own reads once: {} unread, {failed:?}",
        unread_blocks(inc)
    );

    let once = (base.slot[1], Form::Once(Bad::Lying));
    for beside in [None, at_the_end] {
        let mut world = later.fork();
        let incs = recover_beside(&mut world, once, beside, [1, 0]);
        let inc = &incs[0];
        let what = format!("a unit whose two reads differ, beside {beside:?}");
        holds_unreadable(inc, &what);
        let warm = refusal_of(inc).warm;
        assert_eq!(
            (
                warm.disputed_units,
                warm.unread_units,
                warm.suffix_unread,
                warm.cause
            ),
            (1, 1, 0, None),
            "{what}: the unit is the one unread unit, and the hold names no cause"
        );
    }

    let every = Some(Defect {
        unit: 0,
        span: u64::MAX,
        reads: true,
        writes: false,
        times: u64::MAX,
        bad: Bad::Failed,
        least: 1,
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
        assert_eq!(fired, held_rows(end), "start {start}");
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

/// Whether `later` answers as `earlier` with removals counted and nothing else: the same hits, no key that newly
/// answers an older version, and each key that no longer answers its replaced version among the lost ones.
fn counts_removals_alone(earlier: &Tally, later: &Tally) -> bool {
    let within = |part: &[u8], all: &[u8]| part.iter().all(|key| all.contains(key));
    let mut lost = earlier.lost.clone();
    lost.extend(
        earlier
            .stale
            .iter()
            .filter(|key| !later.stale.contains(key)),
    );
    lost.sort_unstable();
    later.hits == earlier.hits
        && within(&later.back, &earlier.back)
        && within(&later.stale, &earlier.stale)
        && later.lost == lost
        && later.wrong.is_empty()
        && later.odd == 0
}

/// The starts behind a tenure that answered `behind` and closed its predecessor's suffix below `units`, in two
/// worlds. In one the start reads each of the blocks whole, once, and answers as `behind` with their removals
/// counted. In the other the device fails the read of `units[0]`: the start reads each block once, opens warm and
/// counts the blocks it read whole alone. That start publishes a checkpoint of what it serves, so the record's cut
/// then stands above the closed suffix, and the start behind it reads no block of it and answers as it did. Returns
/// what the start beside the failed read answers and what the start that reads each block answers.
fn later_starts_on(
    world: &mut World,
    hosts: (usize, usize),
    behind: &Tally,
    ever: &Ever,
    units: &[u64],
) -> [Tally; 2] {
    let ledger = world.held.clone();
    let what = format!("starts {hosts:?}");
    let mut whole = world.fork();
    let read = started(&mut whole, None, hosts);
    let counted = tally(read[0].ran(), &ledger, ever);
    assert!(
        counts_removals_alone(behind, &counted),
        "{what}: the start that reads each block answers as the following tenure did, less what the blocks \
         remove: {counted:?} behind {behind:?}"
    );
    assert_eq!(firing(&read[0].ran().entries), NONE, "{what}");
    let incs = started(world, unreadable(units[0]), hosts);
    let failing = tally(incs[0].ran(), &ledger, ever);
    assert!(
        counts_removals_alone(behind, &failing) && counts_removals_alone(&failing, &counted),
        "{what}: beside the failed read the start answers as the following tenure did, less what the blocks \
         it read whole remove: {failing:?} behind {behind:?}, ahead of {counted:?}"
    );
    opens_warm_beside_one_failed_read(&incs[0], (&ledger, ever), &failing, units[0], &what);
    for inc in [&read[0], &incs[0]] {
        for unit in units {
            assert_eq!(
                issues(inc, *unit),
                1,
                "{what}: the start reads each block at or above the closed end once"
            );
        }
        assert_eq!(
            closed_suffixes(inc),
            1,
            "{what}: the start counts the suffix the following tenure closed"
        );
    }
    let identity = match hosts {
        (_, 0) => Identity::owner(),
        _ => Identity::standby(),
    };
    let next = world.incarnate(identity, VERIFY, None);
    assert_eq!(
        (&tally(next.ran(), &ledger, ever), closed_suffixes(&next)),
        (&failing, 0),
        "{what}: the start beside the failed read published its checkpoint, so the start behind it reads no \
         block of the closed suffix and answers each key as that start did"
    );
    assert_eq!(firing(&next.ran().entries), NONE, "{what}");
    [failing, counted]
}

#[test]
fn a_block_the_following_tenure_misread_as_the_tail_counts_for_its_removal_alone_at_the_start_that_reads_it_on_both_hosts()
 {
    for (one, lying) in [One::Fill, One::Replace, One::Remove]
        .into_iter()
        .flat_map(|one| [(one, true), (one, false)])
    {
        let plan = Plan {
            one: Some(one),
            ..Plan::of(3_000, 14)
        };
        let base = built(1, plan);
        let key = base.closed.expect("the tenure's last mutation");
        let bad = match lying {
            true => Bad::Lying,
            false => Bad::Other(other(base.last)),
        };
        for hosts in [(1, 0), (0, 1)] {
            let what = format!("{one:?}, lying {lying}, starts {hosts:?}");
            let mut world = base.world.fork();
            let (behind, _) = misread_twice(&mut world, (base.last, bad), &base.ever, &what);
            let absent = behind.lost.contains(&key) || behind.stale.contains(&key);
            assert_eq!(
                (absent, behind.back.contains(&key)),
                (one != One::Remove, false),
                "{what}: the following tenure serves without the fill or the replacement of the tenure's last \
                 block, and an invalidated key stays out: {behind:?}"
            );
            assert_eq!(
                (behind.lost.contains(&key), behind.stale.contains(&key)),
                (one == One::Fill, one == One::Replace),
                "{what}: the filled key answers no version, and the replaced key answers the version the \
                 replacement removed, whose unit no later fill took: {behind:?}"
            );
            let [failing, reading] =
                later_starts_on(&mut world, hosts, &behind, &base.ever, &[base.last]);
            assert_eq!(
                failing, behind,
                "{what}: while the block's read fails, the start answers as the following tenure did"
            );
            // The start that reads the block whole counts the removing half of the replacement, so the replaced
            // key misses. A fill in the block stays out, and an invalidated key stays out as it did.
            let mut counted = behind;
            if one == One::Replace {
                counted.stale.retain(|stale| *stale != key);
                counted.lost.push(key);
                counted.lost.sort_unstable();
            }
            assert_eq!(
                reading, counted,
                "{what}: the start that reads the block answers no version that the block replaced"
            );
        }
    }
}

#[test]
fn blocks_the_following_tenure_misread_in_one_read_count_for_their_removals_alone_at_the_start_that_reads_them_on_both_hosts()
 {
    let (seed, units) = (SEEDS.into_iter())
        .flat_map(|seed| [2_u32, 4, 8].map(|units| (seed, units)))
        .find(|&(seed, units)| {
            let base = base(seed);
            let window = base.last - base.last % u64::from(units);
            base.later.first().is_some_and(|first| *first <= window) && window < base.last
        })
        .expect("a read window that holds two written blocks above the certified end alone");
    let base = base(seed);
    for hosts in [(1, 0), (0, 1)] {
        let what = format!("seed {seed}, reads of {units} blocks, starts {hosts:?}");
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
        let [_, reading] =
            later_starts_on(&mut world, hosts, &behind, &base.ever, &[base.last, first]);
        assert!(
            reading.back.len() + reading.stale.len() < behind.back.len() + behind.stale.len(),
            "{what}: the misread blocks hold a removal of an entry the following tenure served: {reading:?} \
             behind {behind:?}"
        );
    }
}

#[test]
fn an_unreadable_block_behind_three_verified_ones_above_the_certified_end_holds_on_both_hosts() {
    let plan = Plan {
        one: Some(One::Remove),
        ..Plan::of(3_000, 16)
    };
    for seed in SEEDS {
        let base = built(seed, plan);
        assert_eq!(
            base.later.len(),
            3,
            "seed {seed}: three blocks verify from the certified end on"
        );
        for unit in [base.last, base.unwritten] {
            let mut world = base.world.fork();
            let before = shard_record(&world.volume.0);
            let incs = started(&mut world, unreadable(unit), (2, 1));
            for (start, inc) in incs.iter().enumerate() {
                let what = format!("seed {seed} unit {unit} start {start}");
                holds_on_one_failed_read(inc, &what);
                assert_eq!(
                    (inc.after.checkpoint, inc.after.ancestry, inc.after.cut),
                    (before.checkpoint, before.ancestry, before.cut),
                    "{what}"
                );
            }
            let next = world.incarnate(Identity::standby(), VERIFY, None);
            assert_eq!(
                tally(next.ran(), &base.world.held, &base.ever),
                whole(&base.world.held),
                "seed {seed} unit {unit}: the start that reads the block serves the ledger"
            );
        }
    }
}
