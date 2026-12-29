//! The scout's passes through the internal eviction step, against victim
//! orders and visit counts worked by hand from SIEVE's rule: the hand
//! clears a read member's bit and passes it, takes an unread member, and
//! keeps an unread newest member while another is linked.

use super::evict_tests::{domain, evict, generous, hit, publish, ready, victim};
use super::owner::Storage;
use super::test_platform::TestPlatform;

/// One Headroom step whose predicate reads no shortage: it selects nothing.
fn rest(storage: &Storage<TestPlatform>) {
    let report = storage.evict_step(&mut generous(), |_, _| false).unwrap();
    assert_eq!(report.commit, None, "{report:?}");
}

/// Members 0 to 7 in the order of their publication, 0 the oldest, with one slot free.
fn eight() -> (Storage<TestPlatform>, Vec<usize>) {
    let storage = ready(9);
    let slots = (0..8).map(|n| publish(&storage, n)).collect();
    (storage, slots)
}

#[test]
fn a_resting_step_passes_the_read_members_and_each_eviction_then_visits_its_victim_alone() {
    let (storage, slots) = eight();
    for n in [1, 2, 3, 5] {
        hit(&storage, n);
    }
    rest(&storage);
    let (members, hand, ..) = domain(&storage);
    let order: Vec<usize> = [7, 6, 4, 0, 5, 3, 2, 1].map(|n| slots[n]).into();
    assert_eq!(
        (members, hand),
        (order, slots[0] as u32),
        "head to tail: the unread members keep their order in front of the hand, which names the oldest, \
         and the four read members lie behind it in their own order. The wrong form clears their bits \
         where they lie, and the hand then takes them as unread"
    );
    // The hand alone takes 0, clears 1, 2 and 3 and takes 4, clears 5 and
    // takes 6, keeps the newest, 7, and takes 1, 2, 3 and 5 from the tail.
    let steps = [(0, 1), (4, 1), (6, 1), (1, 2), (2, 1), (3, 1), (5, 1)];
    for (n, visits) in steps {
        let report = evict(&storage);
        assert_eq!(
            (victim(&report), report.visited, report.cleared),
            (Some(slots[n]), visits, 0),
            "member {n}: the victims leave in the hand's own order, and no eviction visits a read member. \
             With no scout the second eviction visits four members and clears three bits"
        );
    }
}

#[test]
fn a_read_behind_the_scout_s_pass_keeps_its_member_for_the_next_sweep() {
    let (storage, slots) = eight();
    for n in [1, 2, 3, 5] {
        hit(&storage, n);
    }
    rest(&storage);
    // 4 is read where the scout left it unread, in front of the hand, and 2
    // where the scout passed it, behind the hand.
    hit(&storage, 4);
    hit(&storage, 2);
    let steps = [
        (0, 1, 0),
        (6, 2, 1),
        (1, 2, 0),
        (3, 2, 1),
        (5, 1, 0),
        (4, 1, 0),
    ];
    for (n, visits, cleared) in steps {
        let report = evict(&storage);
        assert_eq!(
            (victim(&report), report.visited, report.cleared),
            (Some(slots[n]), visits, cleared),
            "member {n}: the hand clears 4's bit on its way to 6, and 2, read behind the scout's pass, is \
             kept for the sweep: the hand clears its bit on its way to 3. The wrong form passes a member \
             twice in one sweep and takes 2 behind 1"
        );
    }
}

#[test]
fn a_scout_that_examined_the_head_examines_a_member_linked_behind_it() {
    let (storage, slots) = eight();
    hit(&storage, 1);
    hit(&storage, 7);
    rest(&storage);
    assert_eq!(victim(&evict(&storage)), Some(slots[0]));
    // 8 links at the head, in front of every member the scout examined.
    let newest = publish(&storage, 8);
    hit(&storage, 8);
    rest(&storage);
    let (members, hand, ..) = domain(&storage);
    let order: Vec<usize> = [6, 5, 4, 3, 2]
        .map(|n| slots[n])
        .into_iter()
        .chain([newest, slots[7], slots[1]])
        .collect();
    assert_eq!(
        (members, hand),
        (order, slots[2] as u32),
        "head to tail: the read member that linked behind the scout's pass of the head lies behind the \
         hand, in the order of the passes. The wrong form leaves the scout resting"
    );
}

#[test]
fn the_scout_waits_at_an_unread_newest_member_and_passes_it_once_it_is_read() {
    let (storage, slots) = eight();
    rest(&storage);
    let (members, hand, ..) = domain(&storage);
    let order: Vec<usize> = [7, 6, 5, 4, 3, 2, 1, 0].map(|n| slots[n]).into();
    assert_eq!(
        (members, hand),
        (order.clone(), slots[0] as u32),
        "no member is read, so none moves"
    );
    // 7 is the newest member, which the hand keeps while it is unread.
    hit(&storage, 7);
    rest(&storage);
    let (members, ..) = domain(&storage);
    let order: Vec<usize> = [6, 5, 4, 3, 2, 1, 0, 7].map(|n| slots[n]).into();
    assert_eq!(
        members, order,
        "head to tail: the scout waited at the newest member and passed it behind its first read. The \
         wrong form examines a member once, ahead of that read, and leaves its bit for the hand"
    );
}
