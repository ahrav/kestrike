use super::*;

struct ByNeed;

impl ByNeed {
    fn set() -> Self {
        super::super::BY_NEED.set(true);
        Self
    }
}

impl Drop for ByNeed {
    fn drop(&mut self) {
        super::super::BY_NEED.set(false);
    }
}

#[test]
fn a_lost_unit_costs_its_rows_alone_at_a_tenure_that_steps_by_need() {
    let _by_need = ByNeed::set();
    super::a_data_unit_the_device_cannot_read_costs_what_the_same_unit_damaged_costs_and_its_rows_stay_lost_at_later_starts();
}

#[test]
fn an_acknowledged_invalidate_of_a_lost_key_holds_at_a_tenure_that_steps_by_need() {
    let _by_need = ByNeed::set();
    super::a_tenure_stopped_before_its_replacement_leaves_the_slot_named_and_an_acknowledged_invalidate_of_a_lost_key_holds();
}

#[test]
fn no_fill_is_taken_while_the_replacement_is_owed_at_a_tenure_that_steps_by_need() {
    let _by_need = ByNeed::set();
    super::no_start_serves_a_lost_key_s_row_behind_a_fill_of_the_key_and_no_fill_is_taken_while_the_replacement_is_owed();
}

#[test]
fn a_tenure_that_can_start_no_pass_ends_with_a_rerun_at_a_tenure_that_steps_by_need() {
    let _by_need = ByNeed::set();
    super::a_capture_start_refused_for_want_of_a_slot_while_the_replacement_is_owed_ends_the_tenure_with_a_rerun();
}

fn churned(by_need: bool) -> (u64, Tally, Tally, Tally) {
    let _capturing = Capturing::set();
    let _by_need = by_need.then(ByNeed::set);
    let base = roomy(1);
    let unit = base.slot[2];
    let cost = damaged_at_rest(&base, unit);
    let removing = Plan {
        keys: WIDE,
        gets: Gets::Churned(30),
        ..VERIFY
    };
    let mut world = base.world.fork();
    let first = world.incarnate(Identity::owner(), removing, unreadable(unit));
    let ledger = world.held.clone();
    let ran = first.ran();
    let named = |record: &ShardRecord| record.checkpoint.map(|named| named.slot);
    assert!(
        ran.publications >= 1 && named(&first.after) != named(&first.before),
        "premise: the tenure published another slot: {:?}",
        first.after.checkpoint
    );
    let left = Tally {
        hits: ledger.keys().filter(|n| !cost.lost.contains(n)).count() as u64,
        lost: (cost.lost.iter().copied())
            .filter(|n| ledger.contains_key(n))
            .collect(),
        ..Tally::default()
    };
    let served = tally(ran, &ledger, &base.ever);
    let next = world.incarnate(Identity::owner(), READ, None);
    let again = tally(next.ran(), &ledger, &base.ever);
    (ran.removals, left, served, again)
}

#[test]
fn a_tenure_that_invalidates_restored_keys_while_its_replacement_is_owed_serves_what_it_left_and_so_does_the_next()
 {
    for by_need in [false, true] {
        let (removals, left, served, again) = churned(by_need);
        assert!(
            removals >= 3 && left.hits > 0 && !left.lost.is_empty(),
            "premise: by need {by_need}: {removals} restored keys were invalidated while the replacement was owed: {left:?}"
        );
        assert_eq!(
            served, left,
            "by need {by_need}: behind the replacement the tenure serves what the lost unit and the INVALIDATEs leave"
        );
        assert_eq!(
            again, left,
            "by need {by_need}: the unit reads well at the next start, and no row of it and no invalidated key returns"
        );
    }
}

fn stopped(
    base: &Roomy,
    (by_need, count, reads_well, standby): (bool, u8, bool, bool),
) -> Result<(), String> {
    let _by_need = by_need.then(ByNeed::set);
    let what = format!(
        "by need {by_need}, {count} INVALIDATEs, the unit reads well {reads_well}, a standby next {standby}"
    );
    let unit = base.slot[2];
    let cost = damaged_at_rest(base, unit);
    let removing = Plan {
        keys: WIDE,
        gets: Gets::ChurnedCut(count),
        ..VERIFY
    };
    let mut world = base.world.fork();
    let first = world.incarnate(Identity::owner(), removing, unreadable(unit));
    let ledger = world.held.clone();
    let ran = first.ran();
    let premise = (ran.cut, ran.publications, ran.removals);
    if premise != (Some((true, None)), 0, u64::from(count)) {
        return Err(format!("{what}: premise: {premise:?}"));
    }
    if first.after.checkpoint != first.before.checkpoint {
        return Err(format!("{what}: the stopped tenure changed the named slot"));
    }
    let left = Tally {
        hits: ledger.keys().filter(|n| !cost.lost.contains(n)).count() as u64,
        lost: (cost.lost.iter().copied())
            .filter(|n| ledger.contains_key(n))
            .collect(),
        ..Tally::default()
    };
    let successor = match standby {
        true => Identity::standby(),
        false => Identity::owner(),
    };
    if standby {
        world.take_over();
    }
    let owned = first.after.owner;
    let moved = |next: crate::failover::records::Host| match (next != owned) == standby {
        true => Ok(()),
        false => Err(format!(
            "{what}: premise: the next start's owner is {next:?}"
        )),
    };
    if reads_well {
        let next = world.incarnate(successor, READ, None);
        moved(next.after.owner)?;
        let served = tally(next.ran(), &ledger, &base.ever);
        if served != whole(&ledger) {
            return Err(format!("{what}: the next start served {served:?}"));
        }
        return Ok(());
    }
    let next = world.incarnate(successor, SETTLED, unreadable(unit));
    moved(next.after.owner)?;
    let served = tally(next.ran(), &ledger, &base.ever);
    if served != left {
        return Err(format!(
            "{what}: the next start served {served:?}, not {left:?}"
        ));
    }
    let third = world.incarnate(successor, READ, None);
    let again = tally(third.ran(), &ledger, &base.ever);
    if again != left {
        return Err(format!(
            "{what}: the third start served {again:?}, not {left:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_tenure_stopped_in_its_span_behind_invalidates_of_restored_keys_leaves_each_gone_at_the_next_starts()
 {
    let _capturing = Capturing::set();
    let base = roomy(1);
    let mut wrong = Vec::new();
    for by_need in [false, true] {
        for count in [1, 2, 3, 6, 12, 18] {
            for reads_well in [true, false] {
                for standby in [false, true] {
                    let form = (by_need, count, reads_well, standby);
                    if let Err(words) = stopped(&base, form) {
                        wrong.push(words);
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
