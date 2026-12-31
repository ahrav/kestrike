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

/// The slot, the unit and the key number of each resident, in the slots' order.
type Standing = Vec<(usize, u64, usize)>;

fn expired_pool(free: usize) -> (Storage<TestPlatform>, Standing) {
    let pool = drawn_pool(free, ENDS_S * SECOND_NS, 1);
    pool.0.platform.ticks(&[Some(ENDS_S * SECOND_NS)]);
    pool
}

/// A pool whose low-unit mark is `marks` times its floor.
fn drawn_pool(free: usize, deadline: u64, marks: u64) -> (Storage<TestPlatform>, Standing) {
    let storage = marked_volume(RESIDENTS + 1, RESIDENTS, 0, marks);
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
            laid.push((n, lay(&storage, n, 100, deadline)));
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
    let mut standing: Standing = laid
        .into_iter()
        .filter(|(n, _)| !gone.contains(n))
        .map(|(n, (slot, unit))| (slot, unit, n))
        .collect();
    standing.sort_unstable();
    assert_eq!(storage.maintain_totals().evicted, 0);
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
        .map(|(_, unit, _)| *unit)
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

#[test]
fn a_largest_fill_over_living_residents_gets_its_run_inside_the_owner_s_hold_while_the_count_lies_under_the_mark()
 {
    let (storage, _) = drawn_pool(8, u64::MAX, 4);
    let at_rest = storage.domain_report().unwrap();
    assert!(
        at_rest.free_units < at_rest.low_units
            && at_rest.free_slots >= at_rest.min_free_slots
            && at_rest.longest_run < LARGEST_UNITS as u64,
        "premise: the count lies under the mark, the slots meet their floor and no run stands: {at_rest:?}"
    );
    let least = storage.maintain_minimum();
    let bytes = FOUR_SIZES[3];
    let mut claimed = storage.reserve(Some(0), Some(bytes), &mut work());
    assert_eq!(
        claimed.as_ref().map(drop),
        Err(&ReserveError::CleanReserve),
        "premise: eight free units hold no room for the fill"
    );
    let mut held = 0;
    while claimed.is_err() && held < HOLD {
        let maintained = storage.maintain(&mut WorkBudget::new(least));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
        held += 1;
        claimed = storage.reserve(Some(0), Some(bytes), &mut work());
    }
    let (totals, at) = (storage.maintain_totals(), storage.domain_report().unwrap());
    assert!(
        claimed.is_ok(),
        "no run of {LARGEST_UNITS} units behind {HOLD} calls, {} residents evicted, {} of them by place, {} units \
         free under a mark of {}. The wrong form gives each call to the policy's hand while the count lies under \
         the mark, and its victims of one unit lie apart: {at:?}",
        totals.evicted,
        totals.placed,
        at.free_units,
        at.low_units
    );
    assert!(
        at.free_units < at.low_units && totals.evicted <= 4 * LARGEST_UNITS as u64,
        "the run stands behind {held} calls for {} victims, {} of them by place, with {} units free under a mark \
         of {}",
        totals.evicted,
        totals.placed,
        at.free_units,
        at.low_units
    );
}

#[test]
fn a_call_under_the_mark_is_the_policy_s_while_the_window_rests() {
    let (storage, standing) = drawn_pool(100, u64::MAX, 1);
    let at_rest = storage.domain_report().unwrap();
    let payload = at_rest.free_units + at_rest.used_units;
    let resident: std::collections::HashMap<u64, usize> =
        standing.iter().map(|&(_, unit, n)| (unit, n)).collect();
    let (mut at, mut run, mut open) = (0, 0, None);
    for unit in 0..=payload {
        match (resident.contains_key(&unit) || unit == payload, open) {
            (false, None) => open = Some(unit),
            (true, Some(start)) => {
                if unit - start > run {
                    (at, run) = (start, unit - start);
                }
                open = None;
            }
            _ => {}
        }
    }
    assert!(
        at_rest.free_units < at_rest.low_units && run == at_rest.longest_run && run < 8,
        "premise: 100 free units lie under the mark in runs of {run} at the most: {at_rest:?}"
    );
    let wide = LARGEST_UNITS as u64;
    let beside = [at.checked_sub(1), Some(at + run)];
    let spans = (0..6)
        .map(|span| (span * wide..(span + 1) * wide).find(|unit| resident.contains_key(unit)));
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = beside
        .into_iter()
        .chain(spans)
        .flatten()
        .filter_map(|unit| resident.get(&unit))
        .map(|&n| reader.lookup(&numbered(n), RETRIES, &mut work()))
        .collect();
    assert!(
        leases.len() >= 7 && leases.iter().all(Result::is_ok),
        "premise: a lease stands on each side of the longest free run and in each of the round's six other spans"
    );
    let claimed = storage.reserve(Some(0), Some(FOUR_SIZES[3]), &mut work());
    assert_eq!(
        claimed.as_ref().map(drop),
        Err(&ReserveError::PayloadFull),
        "premise: the fill finds no run"
    );
    let least = storage.maintain_minimum();
    let call = || match storage.maintain(&mut WorkBudget::new(least)) {
        Ok(Maintained::Open(report)) => report,
        other => panic!("an open call: {other:?}"),
    };
    let rests = (0..200).any(|_| call().window_resting);
    let before = storage.maintain_totals();
    assert!(
        rests && before.evicted == 0,
        "premise: the window's rounds find a lease in every position and it rests, with no victim: {before:?}"
    );
    for _ in 0..REST_CALLS {
        call();
    }
    let behind = storage.maintain_totals();
    assert!(
        behind.evicted > 0 && behind.placed == 0,
        "{} victims in the twelve calls of the window's rest, {} of them by place. The wrong form gives the \
         resting window each call under the mark, so no resident leaves for the free units",
        behind.evicted,
        behind.placed
    );
    drop(leases);
    let mut calls = 0;
    while storage.maintain_totals().placed == 0 && calls < 100 {
        call();
        calls += 1;
    }
    let at = storage.domain_report().unwrap();
    assert!(
        storage.maintain_totals().placed > 0 && at.free_units < at.low_units,
        "no victim by place in the {calls} calls behind the rest's twelve, with {} units free under a mark of {}. \
         The wrong form counts the rest in the window's own steps alone, so it lasts until the policy has \
         refilled the mark",
        at.free_units,
        at.low_units
    );
}

const HOLES: usize = 800;
const THREE_SIZES: [usize; 3] = [FOUR_SIZES[0], FOUR_SIZES[1], FOUR_SIZES[2]];

/// 2,000 times a resident of two, of three and of four units and one of one unit, in the order of place. A drawn
/// order then replaces each of the 6,000 larger residents by one of its size at its place, and the residents of one
/// unit leave but the last: 1,999 free units stand in holes of one unit, and one more at the volume's end.
fn three_sizes_between_holes() -> Storage<TestPlatform> {
    const TURNS: usize = 2_000;
    let storage = marked_volume(10 * TURNS + 1, 4 * TURNS, 0, 1);
    let sizes = [THREE_SIZES[0], THREE_SIZES[1], THREE_SIZES[2], 100];
    for n in 0..4 * TURNS {
        lay(&storage, n, sizes[n % 4], u64::MAX);
    }
    let mut stream = SplitMix64::new(14);
    let mut drawn: Vec<usize> = (0..4 * TURNS).filter(|n| n % 4 != 3).collect();
    for at in (1..drawn.len()).rev() {
        drawn.swap(at, stream.below(at as u64 + 1) as usize);
    }
    for &n in &drawn {
        invalidate(&storage, &numbered(n)).unwrap();
        let _ = storage.certify(&mut work()).unwrap();
        storage.service(&mut work()).unwrap();
        lay(&storage, 4 * TURNS + n, sizes[n % 4], u64::MAX);
    }
    for n in (3..4 * TURNS - 4).step_by(4) {
        invalidate(&storage, &numbered(n)).unwrap();
    }
    for _ in 0..8 {
        let _ = storage.certify(&mut work()).unwrap();
        storage.service(&mut work()).unwrap();
    }
    assert_eq!(storage.maintain_totals().evicted, 0);
    storage
}

#[test]
fn fills_of_three_sizes_find_two_runs_a_call_while_the_free_units_that_meet_the_mark_are_holes_of_one_unit()
 {
    const TURNS: usize = 400;
    let storage = three_sizes_between_holes();
    let at_rest = storage.domain_report().unwrap();
    assert!(
        at_rest.free_units == 2_000
            && at_rest.free_units >= 2 * at_rest.low_units
            && at_rest.longest_run == 1,
        "premise: the free units are twice the mark and each is a hole of one unit: {at_rest:?}"
    );
    let (mut next, mut found) = (1 << 20, 0);
    for _ in 0..TURNS {
        let maintained = storage.maintain(&mut WorkBudget::new(1 << 20));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
        for _ in 0..4 {
            let bytes = THREE_SIZES[next % 3];
            if let Ok(mut claim) = storage.reserve(Some(0), Some(bytes), &mut work()) {
                claim.mark_written();
                let Ok(completed) = claim.complete(numbered(next), u64::MAX, &mut work()) else {
                    panic!("fill {next} completes");
                };
                completed
                    .publish(TRIES, &mut work())
                    .expect("a published fill");
                found += 1;
            }
            next += 1;
        }
    }
    let (totals, at) = (storage.maintain_totals(), storage.domain_report().unwrap());
    assert!(
        found >= 2 * TURNS,
        "{found} fills of two, three and four units found a run in {TURNS} calls, four tried behind each call, with \
         {} residents evicted, {} of them by place, and {} units free over a mark of {}. The wrong form counts the \
         holes of one unit as room, so the policy's hand gets no call and each run is one the window made",
        totals.evicted,
        totals.placed,
        at.free_units,
        at.low_units
    );
}

const SIXTEEN_UNITS: usize = 16 * IO_UNIT - 300;
const EIGHT_UNITS: usize = 8 * IO_UNIT - 300;

/// `oldest` gives the sizes in bytes of the first residents in eviction order. Sixteen pairs follow, each a resident
/// of 16 units and a resident of one unit, then 800 pairs in reverse order, then 2,100 residents of 16 units. The
/// 800 one-unit residents leave one-unit holes. In each of the first sixteen pairs, a new 16-unit resident occupies
/// the original 16-unit resident's extent.
fn wide_residents_between_holes(oldest: &[usize]) -> Storage<TestPlatform> {
    let lone = oldest.len();
    let units: usize = oldest.iter().map(|bytes| bytes.div_ceil(IO_UNIT)).sum();
    let (apart, wide) = (16, HOLES + 2_100);
    let keys = lone + 2 * apart + HOLES + wide;
    let storage = marked_volume(units + 17 * apart + 16 * wide + HOLES + 1, keys, 0, 1);
    let first = oldest.iter().copied();
    let lone_units = [SIXTEEN_UNITS, 100].into_iter().cycle().take(2 * apart);
    let between = [100, SIXTEEN_UNITS].into_iter().cycle().take(2 * HOLES);
    let behind = std::iter::repeat_n(SIXTEEN_UNITS, 2_100);
    for (n, bytes) in first
        .chain(lone_units)
        .chain(between)
        .chain(behind)
        .enumerate()
    {
        lay(&storage, n, bytes, u64::MAX);
    }
    for hole in 0..HOLES {
        invalidate(&storage, &numbered(lone + 2 * apart + 2 * hole)).unwrap();
    }
    let _ = storage.certify(&mut work()).unwrap();
    storage.service(&mut work()).unwrap();
    for n in 0..apart {
        invalidate(&storage, &numbered(lone + 2 * n)).unwrap();
        let _ = storage.certify(&mut work()).unwrap();
        storage.service(&mut work()).unwrap();
        let (_, unit) = lay(&storage, (1 << 19) + n, SIXTEEN_UNITS, u64::MAX);
        assert_eq!(
            unit as usize,
            units + 17 * n,
            "premise: the new resident stands where the one that left stood"
        );
    }
    assert_eq!(storage.maintain_totals().evicted, 0);
    storage
}

fn victims_behind(storage: &Storage<TestPlatform>, calls: usize) -> (u64, u64, u64) {
    for _ in 0..calls {
        let maintained = storage.maintain(&mut WorkBudget::new(1 << 20));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
    }
    let totals = storage.maintain_totals();
    (totals.evicted, totals.evicted_units, totals.placed)
}

#[test]
fn a_preview_that_finds_no_room_in_sixteen_candidates_reads_the_next_sixteen_and_sets_the_hand_at_them()
 {
    let storage = wide_residents_between_holes(&[]);
    let at_rest = storage.domain_report().unwrap();
    assert!(
        at_rest.free_units == HOLES as u64 + 1
            && at_rest.free_units >= at_rest.low_units
            && at_rest.longest_run == 1
            && at_rest.kept_run == 0,
        "premise: the free units meet the mark and each is a hole of one unit: {at_rest:?}"
    );
    assert_eq!(
        victims_behind(&storage, 100),
        (0, 0, 0),
        "victims behind 100 calls. The sixteen candidates ahead of the hand hold one unit each between \
         residents, so none makes a run of the 16 units of the smallest extent of late"
    );
    for n in 0..16 {
        lay(&storage, (1 << 20) + n, 100, u64::MAX);
    }
    let (evicted, units, placed) = victims_behind(&storage, 400);
    let at = storage.domain_report().unwrap();
    let fit = at.free_units - at.unfit_units;
    assert!(
        evicted > 0
            && units == 16 * evicted
            && placed == 0
            && (at.low_units..at.low_units + 17).contains(&fit),
        "behind sixteen fills of one unit and 400 calls: {evicted} victims of {units} units, {placed} of them \
         by place, and {fit} free units in runs of 16 or more over a mark of {}. The second preview reads the \
         sixteen candidates behind the first sixteen, each a resident of 16 units, and sets the hand at the \
         first of them, so each victim holds 16 units and the sixteen residents of one unit stand. The wrong \
         form starts each preview at the hand, reads the same sixteen candidates and never gives the hand \
         the call: {at:?}",
        at.low_units
    );
}

#[test]
fn sixteen_candidates_of_8_units_side_by_side_count_as_room_for_an_extent_of_16_units() {
    let storage = wide_residents_between_holes(&[EIGHT_UNITS; 16]);
    let at_rest = storage.domain_report().unwrap();
    assert!(
        at_rest.free_units == HOLES as u64 + 1
            && at_rest.free_units >= at_rest.low_units
            && at_rest.low_units > 8 * 16
            && at_rest.longest_run == 1
            && at_rest.kept_run == 0,
        "premise: the free units meet a mark above 128 units and each is a hole of one unit: {at_rest:?}"
    );
    assert_eq!(
        victims_behind(&storage, 100),
        (32, 16 * 8 + 16, 0),
        "victims behind 100 calls. Each of the sixteen candidates ahead of the hand holds 8 units beside \
         another, and two make a run of the 16 units of the smallest extent of late, so the counter is \
         sixteen and the hand has the call. Its first victim stands beside no free unit and lowers the \
         counter to fifteen, each of the next fifteen joins the units of the victim before it and raises \
         it, to sixteen, and the sixteen victims of one unit between residents lower it to zero. The wrong \
         form counts a candidate by its own units alone, reads no candidate of 16 units and takes none"
    );
}

#[test]
fn a_hand_whose_victims_hold_under_the_smallest_extent_of_late_loses_the_count_and_candidates_that_hold_it_give_it_back()
 {
    let storage = wide_residents_between_holes(&[SIXTEEN_UNITS; 12]);
    let at_rest = storage.domain_report().unwrap();
    assert!(
        at_rest.free_units == HOLES as u64 + 1
            && at_rest.free_units >= at_rest.low_units
            && at_rest.longest_run == 1
            && at_rest.kept_run == 0,
        "premise: the free units meet the mark and each is a hole of one unit: {at_rest:?}"
    );
    let calls = |count: usize| {
        for _ in 0..count {
            let maintained = storage.maintain(&mut WorkBudget::new(1 << 20));
            assert!(matches!(maintained, Ok(Maintained::Open(_))));
        }
        let totals = storage.maintain_totals();
        (totals.evicted, totals.evicted_units, totals.placed)
    };
    assert_eq!(
        calls(100),
        (28, 12 * 16 + 16, 0),
        "victims behind 100 calls. Of the sixteen candidates ahead of the hand twelve hold the 16 units of the \
         smallest extent of late, so the counter is twelve and the hand has the call. Its twelve victims of 16 \
         units raise the counter to sixteen, and sixteen victims of one unit lower it to zero. The wrong form \
         keeps the count and takes residents until the free units in runs of 16 meet the mark"
    );
    for n in 0..16 {
        lay(&storage, (1 << 20) + n, 100, u64::MAX);
    }
    let (evicted, units, placed) = calls(400);
    let at = storage.domain_report().unwrap();
    let fit = at.free_units - at.unfit_units;
    assert!(
        evicted > 28
            && (units - 208) % 16 == 0
            && placed == 0
            && (at.low_units..at.low_units + 17).contains(&fit),
        "behind sixteen fills of one unit and 400 calls, the sixteen candidates each a resident of 16 units: \
         {evicted} victims of {units} units, {placed} of them by place, and {fit} free units in runs of 16 or \
         more over a mark of {}. The hand takes residents of 16 units until the first reading that meets the \
         mark, a victim adding its 16 units and at most one hole. The wrong form never reads the count again \
         once the hand lost it: {at:?}",
        at.low_units
    );
}

const FILLS_OF_64: u64 = 280_000;

const JOINS: [(u32, bool); 2] = [(IO_UNIT as u32, false), (IO_UNIT as u32, true)];

/// Counts residents that leave before their deadline second across `FILLS_OF_64` fills of new keys. A fill each
/// 5,332,545 ns yields about 187.53 fills a second. The 64 lifetimes span 10 s to 73 s and average 41.5 s, for an
/// estimated steady population of about 7,782 living keys, 0.95 of `RESIDENTS`. Each fill gets one maintenance
/// call with the plan's four-step budget.
fn living_that_left(join: (u32, bool)) -> u64 {
    let storage = laid_volume(20_000, RESIDENTS, join, (1, 1));
    let steps = storage.maintain_steps(4);
    let mut due_s = vec![None; RESIDENTS + 64];
    let (mut now, mut left) = (SECOND_NS, 0);
    for n in 0..FILLS_OF_64 {
        now += 5_332_545;
        storage.platform.ticks(&[Some(now)]);
        let deadline = now + (10 + n % 64) * SECOND_NS;
        let (slot, _) = lay(&storage, n as usize, 100, deadline);
        assert_eq!(
            due_s[slot].replace(deadline / SECOND_NS),
            None,
            "slot {slot} holds one resident"
        );
        let mut report = MaintainReport::default();
        let mut gone = Vec::new();
        let call = storage.maintain_into(&mut WorkBudget::new(steps), &mut report, |member| {
            gone.push(member.allocation.slot_index());
        });
        assert!(matches!(call, Ok(None)));
        for slot in gone {
            let second = due_s[slot].take().expect("a resident the case laid");
            left += u64::from(second > now / SECOND_NS);
        }
    }
    left
}

#[test]
fn a_full_volume_that_joins_its_writes_takes_an_ended_resident_for_each_fill_of_64_lifetimes() {
    for join in JOINS {
        let left = living_that_left(join);
        assert!(
            left * 1_000 <= FILLS_OF_64,
            "{left} residents left ahead of their deadline in {FILLS_OF_64} fills, each while ended residents stood. \
         The wrong form reads 16 slots of the table a step for an ended resident and takes the queue's oldest \
         living resident where those hold none, for one fill in five"
        );
    }
}

#[test]
fn a_full_volume_that_joins_no_writes_takes_an_ended_resident_for_each_fill_of_64_lifetimes() {
    assert_eq!(
        [false, true].map(|best_fit| living_that_left((0, best_fit))),
        [0, 0]
    );
}

fn offered(
    (join, multiple): ((u32, bool), usize),
    (burst, reads): (usize, usize),
    ends_after: impl Fn(usize) -> Option<u64>,
) -> (usize, usize) {
    let storage = laid_volume(20_000, RESIDENTS, join, (1, 1));
    let steps = storage.maintain_steps(multiple);
    let mut now = SECOND_NS;
    storage.platform.ticks(&[Some(now)]);
    for n in 0..RESIDENTS {
        lay(&storage, n, 100, u64::MAX);
    }
    let mut reader = storage.register().unwrap();
    let mut draws = SplitMix64::new(400);
    let (mut refused, mut empty) = (0, 0);
    for n in RESIDENTS..RESIDENTS + 24_000 {
        now += 5_332_545;
        storage.platform.ticks(&[Some(now)]);
        let deadline = ends_after(n).map_or(u64::MAX, |life_s| now + life_s * SECOND_NS);
        match storage.reserve(Some(0), Some(100), &mut work()) {
            Ok(mut claim) => {
                claim.mark_written();
                let Ok(completed) = claim.complete(numbered(n), deadline, &mut work()) else {
                    panic!("fill {n} completes");
                };
                let published = completed.publish(TRIES, &mut work());
                published.expect("a published resident");
            }
            Err(_) => refused += 1,
        }
        for _ in 0..reads {
            let key = n - draws.below(RESIDENTS as u64) as usize;
            drop(reader.lookup(&numbered(key), RETRIES, &mut work()));
        }
        if (n + 1).is_multiple_of(burst) {
            let call = storage.maintain(&mut WorkBudget::new(steps));
            let Ok(Maintained::Open(report)) = call else {
                panic!("an open call: {call:?}");
            };
            empty += usize::from(report.evicted + report.expired == 0);
        }
    }
    (refused, empty)
}

#[test]
fn fills_that_come_two_four_and_eight_a_call_find_room_beside_few_that_end() {
    for form in JOINS.into_iter().flat_map(|join| [(join, 4), (join, 6)]) {
        for burst in [2, 4, 8] {
            for (every, life_s) in [(50, 1), (400, 4), (2_000, 1)] {
                let ends = |n: usize| n.is_multiple_of(every).then_some(life_s);
                let (refused, _) = offered(form, (burst, 0), ends);
                assert_eq!(
                    refused, 0,
                    "{form:?}, {burst} fills a call, one in {every} ends. A walk that leaves the visits of one \
                     eviction, where the volume lacks {burst}, lets its free slots run out"
                );
            }
        }
    }
}

#[test]
fn beside_four_reads_a_fill_each_call_finds_its_victim_behind_the_members_that_were_read() {
    let few = |n: usize| n.is_multiple_of(400).then_some(4);
    let many = |n: usize| Some(10 + (n % 64) as u64);
    for form in JOINS.into_iter().flat_map(|join| [(join, 4), (join, 6)]) {
        for (refused, empty) in [offered(form, (1, 4), few), offered(form, (1, 4), many)] {
            assert!(
                refused == 0 && empty <= 10,
                "{form:?}: {refused} fills refused and {empty} of 24,000 calls with no victim. A walk that leaves \
                 an eviction one look takes the looks that it needs to pass the members that were read"
            );
        }
    }
}

#[test]
fn a_walk_that_met_no_victim_in_16_384_slots_reads_16_a_call_until_it_meets_one_and_no_eviction_waits()
 {
    JOINS
        .into_iter()
        .for_each(the_walk_gets_short_and_long_again);
}

fn the_walk_gets_short_and_long_again(join: (u32, bool)) {
    const LEASED: usize = 4_000;
    let storage = laid_volume(20_000, RESIDENTS, join, (1, 1));
    storage.platform.ticks(&[Some(SECOND_NS)]);
    for n in 0..RESIDENTS {
        let deadline = if n == LEASED {
            ENDS_S * SECOND_NS
        } else {
            u64::MAX
        };
        lay(&storage, n, 100, deadline);
    }
    let mut reader = storage.register().unwrap();
    let lease = reader.lookup(&numbered(LEASED), RETRIES, &mut work());
    assert!(lease.is_ok(), "premise: a lease keeps the one that ends");
    storage.platform.ticks(&[Some(ENDS_S * SECOND_NS)]);
    let steps = storage.maintain_steps(4);
    let mut laid = RESIDENTS;
    let mut fill_and_call = || {
        lay(&storage, laid, 100, u64::MAX);
        laid += 1;
        let call = storage.maintain(&mut WorkBudget::new(steps));
        let Ok(Maintained::Open(report)) = call else {
            panic!("an open call: {call:?}");
        };
        assert_eq!(
            report.evicted + report.expired,
            1,
            "fill {laid} has its victim in its own call. A walk that leaves the eviction no visits ends the call \
             ahead of it: {report:?}"
        );
        (report.expiry.visited, report.expired)
    };
    let long: usize = (0..200)
        .map(|_| fill_and_call().0)
        .take_while(|&visited| visited >= 200)
        .sum();
    assert!(
        (16_384..17_000).contains(&long),
        "{long} visits in calls of 200 or more, for a walk that is as long as the call funds until 16,384 slots \
         held no victim"
    );
    let most = (0..200).map(|_| fill_and_call().0).max();
    assert_eq!(
        most,
        Some(17),
        "the oldest member and 16 slots of the walk, for each call that has nothing to take"
    );
    drop(lease);
    let found = (0..600).any(|_| fill_and_call().1 == 1);
    assert!(
        found,
        "premise: a round of 8,256 slots meets the one that ended"
    );
    let behind = fill_and_call().0;
    assert!(
        behind >= 200,
        "{behind} visits in the call behind the one that met a victim"
    );
}

/// Reads of uniformly drawn keys of the last `RESIDENTS` that were laid come between the fills, so the queue's hand meets members that were read since it passed.
#[test]
fn a_trial_of_sizes() {
    for (units, bytes, hot) in [(20_000usize, 100usize, true), (26_000, 12_000, false), (26_000, 12_000, true)] {
        let multiple = 4usize;
        for (every, life) in [(2_000usize, 1u64), (50, 1), (1, 40)] {
            for reads in [0usize, 4, 19] {
                for burst in [1usize, 2, 4, 8] {
                    let storage = laid_volume(units, RESIDENTS, (IO_UNIT as u32, true), (1, 1));
                    let steps = storage.maintain_steps(multiple);
                    let mut now = SECOND_NS;
                    storage.platform.ticks(&[Some(now)]);
                    for n in 0..RESIDENTS {
                        lay(&storage, n, bytes, u64::MAX);
                    }
                    let mut reader = storage.register().unwrap();
                    let mut laid = RESIDENTS;
                    let mut draw = 0x9E37_79B9_7F4A_7C15u64;
                    let (mut refused, mut visited, mut least_free, mut calls_short, mut hits, mut none) = (0u64, 0u64, usize::MAX, 0u64, 0u64, 0u64);
                    let mut most = 0usize;
                    let calls = 24_000 / burst;
                    for _ in 0..calls {
                        for _ in 0..burst {
                            // 5,332,545 ns a fill, as the author's case of 64 lifetimes has it, so 40 s hold 7,501 fills.
                            now += 5_332_545;
                            storage.platform.ticks(&[Some(now)]);
                            let life = if every == 1 { 10 + (laid % 64) as u64 } else { life };
                            let deadline = if every != 0 && laid % every == 0 { now + life * SECOND_NS } else { u64::MAX };
                            match storage.reserve(Some(0), Some(bytes), &mut work()) {
                                Ok(mut claim) => {
                                    claim.mark_written();
                                    let Ok(completed) = claim.complete(numbered(laid), deadline, &mut work()) else {
                                        panic!("completes");
                                    };
                                    completed.publish(TRIES, &mut work()).expect("published");
                                }
                                Err(_) => refused += 1,
                            }
                            laid += 1;
                            for _ in 0..reads {
                                draw = draw.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                                let span = if hot && (draw >> 20) % 10 != 0 { RESIDENTS / 10 } else { RESIDENTS };
                                let key = laid - 1 - (draw >> 33) as usize % span;
                                if let Ok(lease) = reader.lookup(&numbered(key), RETRIES, &mut work()) {
                                    hits += 1;
                                    drop(lease);
                                }
                            }
                        }
                        let Ok(Maintained::Open(report)) = storage.maintain(&mut WorkBudget::new(steps)) else {
                            panic!("open");
                        };
                        visited += report.expiry.visited as u64;
                        let gone = report.evicted + report.expired;
                        most = most.max(gone);
                        none += u64::from(gone == 0);
                        let domain = storage.domain_report().unwrap();
                        least_free = least_free.min(domain.free_slots);
                        calls_short += u64::from(domain.short());
                    }
                    let totals = storage.maintain_totals();
                    println!(
                        "SIZES bytes {bytes} hot {hot} x{multiple} every {every} reads {reads} burst {burst}: refused {refused} evicted {} expired {} least free {least_free} most gone {most} calls {calls} with none gone {none} left short {calls_short} visits {} hits {hits}",
                        totals.evicted, totals.expired, visited / calls as u64
                    );
                }
            }
        }
    }
}

/// Reads of uniformly drawn keys of the last `RESIDENTS` that were laid come between the fills, so the queue's hand meets members that were read since it passed.
#[test]
fn a_trial_of_one_cell() {
    for (units, bytes, hot, round) in (100..220u64).flat_map(|r| [(20_000usize, 100usize, true, r), (26_000, 12_000, false, r), (26_000, 12_000, true, r)]) {
        let multiple = 4usize;
        for (every, life) in [(1usize, 40u64)] {
            for reads in [19usize] {
                for burst in [8usize] {
                    let storage = laid_volume(units, RESIDENTS, (IO_UNIT as u32, true), (1, 1));
                    let steps = storage.maintain_steps(multiple);
                    let mut now = SECOND_NS;
                    storage.platform.ticks(&[Some(now)]);
                    for n in 0..RESIDENTS {
                        lay(&storage, n, bytes, u64::MAX);
                    }
                    let mut reader = storage.register().unwrap();
                    let mut laid = RESIDENTS;
                    let mut draw = 0x9E37_79B9_7F4A_7C15u64 ^ (round * 0x1234_5678_9ABD);
                    let (mut refused, mut visited, mut least_free, mut calls_short, mut hits, mut none) = (0u64, 0u64, usize::MAX, 0u64, 0u64, 0u64);
                    let mut most = 0usize;
                    let calls = 24_000 / burst;
                    for _ in 0..calls {
                        for _ in 0..burst {
                            // 5,332,545 ns a fill, as the author's case of 64 lifetimes has it, so 40 s hold 7,501 fills.
                            now += 5_332_545;
                            storage.platform.ticks(&[Some(now)]);
                            let life = if every == 1 { 10 + (laid % 64) as u64 } else { life };
                            let deadline = if every != 0 && laid % every == 0 { now + life * SECOND_NS } else { u64::MAX };
                            match storage.reserve(Some(0), Some(bytes), &mut work()) {
                                Ok(mut claim) => {
                                    claim.mark_written();
                                    let Ok(completed) = claim.complete(numbered(laid), deadline, &mut work()) else {
                                        panic!("completes");
                                    };
                                    completed.publish(TRIES, &mut work()).expect("published");
                                }
                                Err(_) => refused += 1,
                            }
                            laid += 1;
                            for _ in 0..reads {
                                draw = draw.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                                let span = if hot && (draw >> 20) % 10 != 0 { RESIDENTS / 10 } else { RESIDENTS };
                                let key = laid - 1 - (draw >> 33) as usize % span;
                                if let Ok(lease) = reader.lookup(&numbered(key), RETRIES, &mut work()) {
                                    hits += 1;
                                    drop(lease);
                                }
                            }
                        }
                        let Ok(Maintained::Open(report)) = storage.maintain(&mut WorkBudget::new(steps)) else {
                            panic!("open");
                        };
                        visited += report.expiry.visited as u64;
                        let gone = report.evicted + report.expired;
                        most = most.max(gone);
                        none += u64::from(gone == 0);
                        let domain = storage.domain_report().unwrap();
                        least_free = least_free.min(domain.free_slots);
                        calls_short += u64::from(domain.short());
                    }
                    let totals = storage.maintain_totals();
                    println!(
                        "CELL round {round} bytes {bytes} hot {hot} x{multiple} every {every} reads {reads} burst {burst}: refused {refused} evicted {} expired {} least free {least_free} most gone {most} calls {calls} with none gone {none} left short {calls_short} visits {} hits {hits}",
                        totals.evicted, totals.expired, visited / calls as u64
                    );
                }
            }
        }
    }
}
