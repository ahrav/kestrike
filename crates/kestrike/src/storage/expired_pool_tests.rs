//! Slot-order expiry frees scattered units in the full pool.

use super::*;

const SECOND_NS: u64 = 1_000_000_000;
const RESIDENTS: usize = 8_192;
const ENDS_S: u64 = 10;
const LARGEST_UNITS: usize = 59;

fn work() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

fn lay(storage: &Storage<TestPlatform>, n: usize, bytes: usize, deadline: u64) -> (usize, u64) {
    let mut claim = storage
        .reserve(Some(0), Some(bytes), &mut work())
        .expect("a unit for a resident");
    claim.mark_written();
    let Ok(completed) = claim.complete(numbered(n), deadline, &mut work()) else {
        panic!("resident {n} completes");
    };
    let id = completed
        .publish(TRIES, &mut work())
        .expect("a published resident");
    (id.slot_index(), held_units(storage, id).0)
}

fn expired_pool(free: usize) -> (Storage<TestPlatform>, Vec<(usize, u64)>) {
    let storage = full_volume(RESIDENTS + 1, RESIDENTS);
    let pairs = RESIDENTS / 2;
    for n in 0..pairs {
        lay(&storage, RESIDENTS + n, 2 * IO_UNIT - 300, u64::MAX);
    }
    let mut stream = SplitMix64::new(14);
    let mut drawn: Vec<usize> = (0..pairs).collect();
    for at in (1..pairs).rev() {
        drawn.swap(at, stream.below(at as u64 + 1) as usize);
    }
    let mut laid = Vec::with_capacity(RESIDENTS);
    for (turn, &pair) in drawn.iter().enumerate() {
        invalidate(&storage, &numbered(RESIDENTS + pair)).unwrap();
        let _ = storage.certify(&mut work()).unwrap();
        storage.service(&mut work()).unwrap();
        for n in [2 * turn, 2 * turn + 1] {
            laid.push((n, lay(&storage, n, 100, ENDS_S * SECOND_NS)));
        }
    }
    let mut keys: Vec<usize> = (0..RESIDENTS).collect();
    for at in (1..RESIDENTS).rev() {
        keys.swap(at, stream.below(at as u64 + 1) as usize);
    }
    for &n in &keys[..free] {
        invalidate(&storage, &numbered(n)).unwrap();
    }
    let _ = storage.certify(&mut work()).unwrap();
    storage.service(&mut work()).unwrap();
    let gone: std::collections::HashSet<usize> = keys[..free].iter().copied().collect();
    let mut standing: Vec<(usize, u64)> = laid
        .into_iter()
        .filter(|(n, _)| !gone.contains(n))
        .map(|(_, place)| place)
        .collect();
    standing.sort_unstable();
    assert_eq!(storage.maintain_totals().evicted, 0);
    storage.platform.ticks(&[Some(ENDS_S * SECOND_NS)]);
    (storage, standing)
}

fn longest_run(mut units: Vec<u64>) -> usize {
    units.sort_unstable();
    let (mut longest, mut run) = (0, 0);
    for (at, unit) in units.iter().enumerate() {
        run = match at > 0 && units[at - 1] + 1 == *unit {
            true => run + 1,
            false => 1,
        };
        longest = longest.max(run);
    }
    longest
}

#[test]
fn a_largest_fill_over_a_pool_of_residents_past_their_lifetime_gets_its_run_inside_the_owner_s_hold()
 {
    let (storage, standing) = expired_pool(1_000);
    let at_rest = storage.domain_report().unwrap();
    assert!(
        at_rest.free_units >= at_rest.low_units
            && at_rest.free_slots >= at_rest.min_free_slots
            && at_rest.longest_run < LARGEST_UNITS as u64,
        "premise: the pool meets its marks and has no run for the fill: {at_rest:?}"
    );
    let first: Vec<u64> = standing
        .iter()
        .take(HOLD as usize)
        .map(|(_, unit)| *unit)
        .collect();
    assert!(
        longest_run(first) + 2 * (at_rest.longest_run as usize) < LARGEST_UNITS,
        "premise: the residents of the first {HOLD} slots stand apart"
    );
    let least = storage.maintain_minimum();
    let bytes = FOUR_SIZES[3];
    let mut claimed = storage.reserve(Some(0), Some(bytes), &mut work());
    assert_eq!(
        claimed.as_ref().map(drop),
        Err(&ReserveError::PayloadFull),
        "premise: the fill finds no run"
    );
    let mut held = 0;
    while claimed.is_err() && held < HOLD {
        let maintained = storage.maintain(&mut WorkBudget::new(least));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
        held += 1;
        claimed = storage.reserve(Some(0), Some(bytes), &mut work());
    }
    let totals = storage.maintain_totals();
    assert!(
        claimed.is_ok(),
        "no run of {LARGEST_UNITS} units behind {HOLD} calls, {} residents expired and {} evicted, {} of them \
         by place. The wrong form leaves the Headroom stage out of every call whose expiry step removed a \
         resident, so the residents leave one a call in the slot table's order and their units lie apart: {:?}",
        totals.expired,
        totals.evicted,
        totals.placed,
        storage.domain_report()
    );
}

#[test]
fn a_pool_of_residents_past_their_lifetime_takes_two_fills_a_call_that_is_funded_for_three_removals()
 {
    const ROUNDS: usize = 1_000;
    let (storage, _) = expired_pool(8);
    let least = storage.maintain_minimum();
    let mut refused = 0;
    for round in 0..ROUNDS {
        for fill in 0..2 {
            let n = 2 * RESIDENTS + 2 * round + fill;
            match storage.reserve(Some(0), Some(100), &mut work()) {
                Ok(mut claim) => {
                    claim.mark_written();
                    let Ok(completed) = claim.complete(numbered(n), u64::MAX, &mut work()) else {
                        panic!("fill {n} completes");
                    };
                    completed
                        .publish(TRIES, &mut work())
                        .expect("a published fill");
                }
                Err(_) => refused += 1,
            }
        }
        let maintained = storage.maintain(&mut WorkBudget::new(3 * least));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
    }
    let totals = storage.maintain_totals();
    assert_eq!(
        refused,
        0,
        "fills refused of {} in {ROUNDS} calls, {} residents expired and {} evicted. The wrong form removes \
         one resident a call whatever its allowance, so each second fill finds no unit",
        2 * ROUNDS,
        totals.expired,
        totals.evicted
    );
}

#[test]
fn a_largest_fill_gets_its_run_inside_the_owner_s_hold_while_small_fills_and_expiry_go_on() {
    let (storage, _) = expired_pool(8);
    let least = storage.maintain_minimum();
    let bytes = FOUR_SIZES[3];
    let mut next = 2 * RESIDENTS;
    let (mut held, mut beside, mut served) = (0, 0, false);
    while held < HOLD {
        if storage.reserve(Some(0), Some(bytes), &mut work()).is_ok() {
            served = true;
            break;
        }
        for _ in 0..2 {
            if let Ok(mut claim) = storage.reserve(Some(0), Some(100), &mut work()) {
                claim.mark_written();
                let Ok(completed) = claim.complete(numbered(next), u64::MAX, &mut work()) else {
                    panic!("fill {next} completes");
                };
                completed
                    .publish(TRIES, &mut work())
                    .expect("a published fill");
                next += 1;
            }
        }
        let placed = storage.maintain_totals().placed;
        let Ok(Maintained::Open(report)) = storage.maintain(&mut WorkBudget::new(least)) else {
            panic!("an open call");
        };
        beside += usize::from(report.expired != 0 && storage.maintain_totals().placed != placed);
        held += 1;
    }
    let totals = storage.maintain_totals();
    assert!(
        served,
        "no run of {LARGEST_UNITS} units behind {HOLD} calls, {} residents expired and {} evicted, {} of them by \
         place. The wrong form repeats the expiry step in a call in which the window has its span chosen, so the \
         call's allowance ends there, the slot service returns half as many slots a call, and the window's \
         victims wait behind the expired residents' slots: {:?}",
        totals.expired,
        totals.evicted,
        totals.placed,
        storage.domain_report()
    );
    assert!(
        beside != 0,
        "no call expired a resident and evicted one by place, of {held} calls with {} residents expired and {} \
         evicted by place. The wrong form leaves the Expiry stage out while the window has its span chosen",
        totals.expired,
        totals.placed
    );
}
