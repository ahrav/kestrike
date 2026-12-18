//! The recovery I/O share's split of a host share over its owners and each owner's bucket and report windows under
//! demand above the share, stalled time, refused charges and the suffix reserve.

use super::io_share::{
    HostLane, HostLend, HostShare, IoClass, IoShare, LaneRefused, LendRefused, MAX_OWNERS, RESERVE,
};
use crate::storage::seeded::SplitMix64;

fn host(bytes: u64, interval: u64, owners: u32) -> HostShare {
    HostShare {
        bytes,
        interval,
        owners,
    }
}

/// A host share splits evenly over its owners; a zero interval, no owner, more than `MAX_OWNERS` owners, or an owner
/// part below the largest bulk charge plus the suffix reserve is refused.
#[test]
fn a_host_share_splits_over_its_owners_and_refuses_a_part_too_small_for_its_largest_charge() {
    assert_eq!(host(8 * RESERVE, 10, 4).part(RESERVE), Some(2 * RESERVE));
    assert_eq!(
        host(8 * RESERVE, 10, 5).part(RESERVE),
        None,
        "a part of 1.6 blocks"
    );
    assert_eq!(host(8 * RESERVE, 0, 4).part(RESERVE), None);
    assert_eq!(host(8 * RESERVE, 10, 0).part(RESERVE), None);
    assert_eq!(host(u64::MAX, 10, MAX_OWNERS + 1).part(RESERVE), None);
    assert!(host(u64::MAX, 10, MAX_OWNERS).part(RESERVE).is_some());
    assert_eq!(
        host(RESERVE, 10, 1).part(0),
        Some(RESERVE),
        "a suffix-only part"
    );
    assert!(IoShare::of(host(RESERVE, 10, 1), 1).is_none());
}

/// The bytes `admitted` charges, each a tick and its bytes in tick order, put from `ticks` ticks before the last
/// one's tick through that tick, both ends included.
fn last_span(admitted: &[(u64, u64)], ticks: u64) -> u64 {
    let now = admitted.last().map_or(0, |last| last.0);
    (admitted.iter().rev())
        .take_while(|(at, _)| now - at <= ticks)
        .map(|(_, bytes)| bytes)
        .sum()
}

/// Every owner of a host draws on its own part under random charges and tick steps whose demand is far above the
/// share: at every step the charges one owner made in the last one, two and three intervals sum to at most its
/// capacity plus as many parts, the charges all owners made in the last interval to at most the host share plus the
/// owners' capacities, which is within twice the host share, and a refusal charges nothing. Giving every owner the
/// whole host share fails the host bound, and a share that admits every charge fails the owner bound.
#[test]
fn the_owners_of_one_host_together_stay_within_the_host_share_and_their_capacities_per_interval() {
    const OWNERS: u32 = 4;
    const INTERVAL: u64 = 16;
    const LARGEST: u64 = 6_000;
    let run = |whole: bool| -> Result<(), String> {
        let share = host(4 * 10_000 + 4 * RESERVE, INTERVAL, OWNERS);
        let part = share.part(LARGEST).unwrap();
        // The capacity the module documents: the largest bulk charge, the reserve and the part's drain over one tick
        // of this interval, which is shorter than 64 ticks.
        let capacity = (LARGEST + RESERVE + part.div_ceil(INTERVAL)).min(part);
        assert!(u64::from(OWNERS) * capacity < share.bytes);
        let mut rng = SplitMix64::new(0x1449);
        let mut owners: Vec<_> = (0..OWNERS)
            .map(|_| {
                let each = if whole {
                    HostShare { owners: 1, ..share }
                } else {
                    share
                };
                (IoShare::of(each, LARGEST).unwrap(), Vec::new())
            })
            .collect();
        let (mut now, mut admitted) = (0u64, Vec::new());
        for step in 0..50_000 {
            now += rng.next_u64() % 3;
            for (at, (owner, own)) in owners.iter_mut().enumerate() {
                let bytes = 1 + rng.next_u64() % LARGEST;
                let class = if rng.next_u64().is_multiple_of(4) {
                    IoClass::Suffix
                } else {
                    IoClass::Bulk
                };
                let (peak, saturated) = (owner.peak(), owner.saturated());
                if owner.admit(now, bytes, class) {
                    own.push((now, bytes));
                    admitted.push((now, bytes));
                    let over = (1..=3).find(|&intervals| {
                        last_span(own, intervals * INTERVAL) > capacity + intervals * part
                    });
                    if let Some(intervals) = over.filter(|_| !whole) {
                        return Err(format!(
                            "step {step}: owner {at} passed its capacity and parts in {intervals} intervals"
                        ));
                    }
                } else if owner.peak() != peak || owner.saturated() > saturated + 1 {
                    return Err(format!(
                        "step {step}: a refusal charged bytes or counted twice"
                    ));
                }
            }
            let span = last_span(&admitted, INTERVAL);
            if span > share.bytes + u64::from(OWNERS) * capacity {
                return Err(format!(
                    "step {step}: the host holds {span} bytes in one interval"
                ));
            }
        }
        Ok(())
    };
    assert_eq!(run(false), Ok(()));
    assert!(
        run(true).is_err_and(|error| error.contains("the host holds")),
        "control: each owner taking the whole host share passes the host bound"
    );
    super::io_share::IGNORE.with(|plant| plant.set(true));
    let ignored = run(false);
    super::io_share::IGNORE.with(|plant| plant.set(false));
    assert!(
        ignored
            .as_ref()
            .is_err_and(|error| error.contains("passed its capacity and parts")),
        "control: a share that admits every charge passes an owner's capacity and parts: {ignored:?}"
    );
}

/// Bulk charges leave the reserve to suffix blocks: with bulk demand taking all the room it is offered at polls two
/// ticks apart, the slack's 1/64 of the interval, a suffix block offered once in every interval fits and a second
/// one at that tick is refused, the bulk charges still take the rest of the part, and a suffix block also takes bulk
/// room an idle bucket holds.
#[test]
fn bulk_charges_leave_the_reserve_to_suffix_blocks() {
    const INTERVAL: u64 = 128;
    let mut share = IoShare::of(host(3 * RESERVE, INTERVAL, 1), RESERVE).unwrap();
    let mut bulk = 0u64;
    for now in (0..100 * INTERVAL).step_by(2) {
        while share.admit(now, RESERVE, IoClass::Bulk) {
            bulk += 1;
        }
        if now % INTERVAL == 4 {
            assert!(
                share.admit(now, RESERVE, IoClass::Suffix),
                "tick {now}: the reserve holds a suffix block"
            );
            assert!(
                !share.admit(now, RESERVE, IoClass::Suffix),
                "tick {now}: the reserve is one block"
            );
        }
    }
    assert_eq!(
        bulk, 201,
        "the block the empty bucket holds at the first tick, then the part's three blocks per interval less the \
         suffix block, over 100 intervals"
    );
    let mut idle = IoShare::of(host(3 * RESERVE, INTERVAL, 1), RESERVE).unwrap();
    assert!(idle.admit(0, RESERVE, IoClass::Suffix) && idle.admit(0, RESERVE, IoClass::Suffix));
    assert!(
        !idle.admit(0, RESERVE, IoClass::Bulk),
        "the suffix blocks took the bulk room"
    );
}

/// A charge is for issue: with the clock stalled a bucket 256 bytes short of its bulk room refuses a block however
/// often it is asked, an earlier clock reading drains nothing, a fraction of an interval drains that fraction of the
/// part from the bucket, and one interval after the last charge the bucket is empty although no charged command
/// completed, so a stalled device or store holds no budget; a window counts as saturated once however many charges
/// it refuses.
#[test]
fn a_stalled_clock_admits_nothing_more_and_one_interval_empties_the_bucket() {
    // A part of four blocks per 100 ticks whose bucket holds two bulk blocks, the reserve and 256 bytes of slack.
    let mut share = IoShare::of(host(2 * RESERVE + 8_192, 100, 1), 8_192).unwrap();
    assert!(share.admit(1_000, 4_096, IoClass::Bulk) && share.admit(1_000, 4_096, IoClass::Bulk));
    for _ in 0..10_000 {
        assert!(!share.admit(1_000, RESERVE, IoClass::Bulk));
        assert!(
            !share.admit(900, RESERVE, IoClass::Bulk),
            "an earlier reading drains nothing"
        );
    }
    assert_eq!(share.saturated(), 1, "one saturated window");
    // A third block fits once 3,840 bytes drained: 23 ticks drain 3,768 and 24 ticks drain 3,932.
    assert!(!share.admit(1_023, RESERVE, IoClass::Bulk));
    assert!(share.admit(1_024, RESERVE, IoClass::Bulk));
    assert!(
        share.admit(1_124, 8_192 + 256, IoClass::Bulk),
        "the whole bulk room is back"
    );
    assert!(
        share.admit(1_124, RESERVE, IoClass::Suffix),
        "and the reserve"
    );
    assert!(
        !share.admit(1_124, 1, IoClass::Suffix),
        "the bucket is full"
    );
    assert_eq!((share.peak(), share.saturated()), (3 * RESERVE + 256, 2));
}

/// A window that refused a charge reads full until `interval` ticks after it opened and then reads not full with no
/// later charge, so the clock alone ends the share's pressure reading; a window with no refusal never reads full.
#[test]
fn a_refused_window_reads_full_until_its_interval_passes_with_no_later_charge() {
    let mut share = IoShare::of(host(2 * RESERVE, 100, 1), RESERVE).unwrap();
    assert!(share.admit(1_000, RESERVE, IoClass::Bulk));
    assert!(!share.full(1_000), "a window with no refusal");
    assert!(!share.admit(1_010, RESERVE, IoClass::Bulk));
    for now in 1_010..1_100 {
        assert!(share.full(now), "tick {now}: the open window refused");
    }
    for now in 1_100..10_000 {
        assert!(!share.full(now), "tick {now}: no window is open");
    }
    assert_eq!(share.saturated(), 1);
}

/// The first window opens at the first charge offered, whatever the clock reads then: with a first charge at tick 90
/// of a 100-tick interval, refusals at ticks 95 and 100 fall in one window that reads full through tick 189, and the
/// charges admitted at ticks 90 and 140 count in that window's peak.
#[test]
fn the_first_window_opens_at_the_first_charge_offered() {
    let mut share = IoShare::of(host(2 * RESERVE, 100, 1), RESERVE).unwrap();
    assert!(!share.full(90), "no window is open before the first charge");
    assert!(share.admit(90, RESERVE, IoClass::Bulk));
    assert!(!share.admit(95, RESERVE, IoClass::Bulk));
    assert!(!share.admit(100, RESERVE, IoClass::Bulk));
    assert_eq!(share.saturated(), 1, "both refusals fall in one window");
    assert!(share.admit(140, RESERVE, IoClass::Bulk));
    assert_eq!(share.peak(), 2 * RESERVE, "one window holds both charges");
    for now in 95..190 {
        assert!(share.full(now), "tick {now}: the window opened at tick 90");
    }
    assert!(!share.full(190), "the window is one interval old");
}

/// An interval shorter than 64 ticks gives the capacity one tick of the part's drain as slack, rounded up: a part
/// of 16,392 bytes per 16 ticks drains 1,024.5 bytes a tick, so the bucket holds a bulk charge of one block and
/// 1,025 bytes beside the reserve and not one byte more.
#[test]
fn an_interval_under_64_ticks_has_one_tick_of_the_part_s_drain_as_slack() {
    let mut share = IoShare::of(host(4 * RESERVE + 8, 16, 1), RESERVE).unwrap();
    assert!(share.admit(0, RESERVE + 1_025, IoClass::Bulk));
    assert!(share.admit(0, RESERVE, IoClass::Suffix));
    assert!(!share.admit(0, 1, IoClass::Suffix));
}

/// A refund returns a charge the device turned away: the bucket's room comes back for the next charge, and the peak
/// counts only the bytes left charged in the window.
#[test]
fn a_refund_returns_the_room_and_leaves_the_peak_at_the_charged_bytes() {
    let mut share = IoShare::of(
        HostShare {
            bytes: 2 * RESERVE,
            interval: 10,
            owners: 1,
        },
        RESERVE,
    )
    .unwrap();
    assert!(share.admit(10, RESERVE, IoClass::Bulk));
    assert!(!share.admit(10, 1, IoClass::Bulk), "the bulk room is spent");
    share.refund(RESERVE);
    assert_eq!(share.peak(), 0, "a refunded charge leaves no peak");
    assert!(
        share.admit(11, RESERVE, IoClass::Bulk),
        "the refund returned the room"
    );
    assert_eq!(share.peak(), RESERVE);
    assert!(share.admit(20, 1, IoClass::Bulk), "a new window");
    assert_eq!(share.peak(), RESERVE, "the closed window keeps its peak");
}

/// The share's window limit is its part plus its bucket capacity: the largest bulk charge, the reserve and one tick's
/// drain of the part, at most the part. A share whose capacity stays below its part reads part plus that capacity, one
/// whose capacity clamps to its part reads twice the part, and a sum past `u64::MAX` saturates.
#[test]
fn the_window_limit_is_the_part_plus_the_bucket_capacity() {
    const INTERVAL: u64 = 16;
    const LARGEST: u64 = 6_000;
    let share = host(4 * 100_000 + 4 * RESERVE, INTERVAL, 4);
    let part = 100_000 + RESERVE;
    let capacity = LARGEST + RESERVE + part.div_ceil(INTERVAL);
    assert!(capacity < part, "the capacity stays below the part");
    assert_eq!(
        IoShare::of(share, LARGEST).unwrap().limit(),
        part + capacity
    );
    let clamped = host(1 << 40, 1, 1);
    assert_eq!(IoShare::of(clamped, LARGEST).unwrap().limit(), 1 << 41);
    assert_eq!(
        IoShare::of(host(u64::MAX, 1, 1), LARGEST).unwrap().limit(),
        u64::MAX
    );
}

/// A lend of its own, which lives as long as the process.
fn lend() -> &'static HostLend {
    Box::leak(Box::default())
}

/// Eight owners of a share of 512 blocks per interval, each with a part of 64 blocks, a capacity of three blocks
/// and a room of three blocks. Recording in `lend` when it is given, each owner is built before any charge.
fn eight(lend: Option<&'static HostLend>) -> Vec<IoShare> {
    let share = host(8 * 64 * RESERVE, 1_024, 8);
    (0..8)
        .map(|_| {
            let mut owner = IoShare::of(share, RESERVE).unwrap();
            if let Some(lend) = lend {
                owner.enter(lend).unwrap();
            }
            owner
        })
        .collect()
}

/// One owner of eight charges blocks as fast as it is admitted for four intervals while the seven others charge
/// nothing. With no lend it charges its bucket's two blocks of bulk room and its part of 64 blocks per interval.
/// With every owner recording in one lend it charges the host share of 512 blocks per interval, within the three
/// blocks its bucket and its room hold at the first tick, and its report windows count the blocks its own bucket
/// admitted.
#[test]
fn an_owner_charging_alone_among_idle_owners_charges_the_host_share_through_the_lend() {
    let run = |lend: Option<&'static HostLend>| -> (u64, u64) {
        let mut owners = eight(lend);
        let mut blocks = 0u64;
        for now in 1..=4 * 1_024 {
            // At most eight blocks a tick, above the three a bucket and its room hold.
            for _ in 0..8 {
                if !owners[0].admit(now, RESERVE, IoClass::Bulk) {
                    break;
                }
                blocks += 1;
            }
        }
        (blocks, owners[0].peak())
    };
    let (alone, peak) = run(None);
    assert_eq!(alone, 2 + 4 * 64 - 1, "the bulk room and the part's drain");
    let (lent, lent_peak) = run(Some(lend()));
    assert!(
        (4 * 512..=4 * 512 + 3).contains(&lent),
        "the host share over four intervals: {lent} blocks"
    );
    assert_eq!(
        lent_peak, peak,
        "the windows count the owner's own bucket alone"
    );
}

/// An owner that charges one block each time its part drained one is admitted every time while another owner of
/// the same lend charges as fast as it is admitted, and that owner charges what the first leaves of the host share.
#[test]
fn an_owner_inside_its_part_is_admitted_whatever_another_owner_borrows() {
    let mut owners = eight(Some(lend()));
    let (mut paced, mut greedy) = (0u64, 0u64);
    for now in 1..=4 * 1_024u64 {
        // At most eight blocks a tick, above the three a bucket and its room hold.
        for _ in 0..8 {
            if !owners[0].admit(now, RESERVE, IoClass::Bulk) {
                break;
            }
            greedy += 1;
        }
        // A part of 64 blocks per 1,024 ticks drains one block in 16 ticks.
        if now.is_multiple_of(16) {
            assert!(
                owners[1].admit(now, RESERVE, IoClass::Bulk),
                "tick {now}: a charge inside the part"
            );
            paced += 1;
        }
    }
    assert_eq!(paced, 4 * 64);
    assert!(
        (4 * 512 - paced - 3..=4 * 512 - paced + 3).contains(&greedy),
        "the borrower charges the rest of the host share: {greedy} blocks"
    );
    assert_eq!(owners[1].saturated(), 0);
}

/// Every owner of a host records in one lend and draws under random charges and tick steps whose demand is far above
/// the share: at every step the charges all owners made in the last interval sum to at most the host share, the
/// owners' capacities and one room, which is within twice the host share, each owner's own bucket still admits what
/// it admits with no lend, and a refusal charges nothing. Owners that each record in a lend of their own pass the
/// host bound.
#[test]
fn the_owners_of_one_lend_together_stay_within_the_host_share_their_capacities_and_one_room() {
    const OWNERS: u32 = 4;
    const INTERVAL: u64 = 16;
    const LARGEST: u64 = 6_000;
    let run = |apart: bool| -> Result<u64, String> {
        let share = host(4 * 10_000 + 4 * RESERVE, INTERVAL, OWNERS);
        let part = share.part(LARGEST).unwrap();
        let capacity = (LARGEST + RESERVE + part.div_ceil(INTERVAL)).min(part);
        let room = capacity.min(share.bytes - u64::from(OWNERS) * capacity);
        let bound = share.bytes + u64::from(OWNERS) * capacity + room;
        assert!(room > 0 && bound <= 2 * share.bytes);
        let shared = lend();
        let mut rng = SplitMix64::new(0x1449);
        let mut owners: Vec<_> = (0..OWNERS)
            .map(|_| {
                let mut owner = IoShare::of(share, LARGEST).unwrap();
                owner.enter(if apart { lend() } else { shared }).unwrap();
                (owner, IoShare::of(share, LARGEST).unwrap())
            })
            .collect();
        let (mut now, mut admitted, mut lent) = (0u64, Vec::new(), 0u64);
        for step in 0..50_000 {
            now += rng.next_u64() % 3;
            for (at, (owner, alone)) in owners.iter_mut().enumerate() {
                let bytes = 1 + rng.next_u64() % LARGEST;
                let class = if rng.next_u64().is_multiple_of(4) {
                    IoClass::Suffix
                } else {
                    IoClass::Bulk
                };
                let (peak, saturated) = (owner.peak(), owner.saturated());
                let own = alone.admit(now, bytes, class);
                if owner.admit(now, bytes, class) {
                    admitted.push((now, bytes));
                    lent += u64::from(!own);
                } else if own {
                    return Err(format!(
                        "step {step}: owner {at} refused a charge its own bucket holds"
                    ));
                } else if owner.peak() != peak || owner.saturated() > saturated + 1 {
                    return Err(format!(
                        "step {step}: a refusal charged bytes or counted twice"
                    ));
                }
                if owner.peak() != alone.peak() {
                    return Err(format!(
                        "step {step}: owner {at}'s windows count a lent charge"
                    ));
                }
            }
            let span = last_span(&admitted, INTERVAL);
            if span > bound {
                return Err(format!(
                    "step {step}: the host holds {span} bytes in one interval"
                ));
            }
        }
        Ok(lent)
    };
    let lent = run(false);
    assert!(
        lent.as_ref().is_ok_and(|lent| *lent > 0),
        "the lend lent charges inside the bound: {lent:?}"
    );
    let apart = run(true);
    assert!(
        apart
            .as_ref()
            .is_err_and(|error| error.contains("the host holds")),
        "control: owners recording in lends of their own pass the host bound: {apart:?}"
    );
}

/// A refunded charge leaves the lend. At one tick an owner's bucket admits two blocks and its lend a third, which
/// fills the room. The third, refunded, is lent again and a fourth is refused; a block of the bucket's own, refunded,
/// is admitted again by the bucket. The refusal saturates the window once and the window counts the bucket's two
/// blocks. A lent block refunded in a window that counts none of the owner's own charges leaves the bucket's
/// blocks and the windows' counts as they were.
#[test]
fn a_refunded_charge_leaves_the_lend_and_a_lent_one_leaves_the_bucket_as_it_was() {
    let mut owners = eight(Some(lend()));
    let owner = &mut owners[0];
    assert!(owner.admit(1, RESERVE, IoClass::Bulk));
    assert!(owner.admit(1, RESERVE, IoClass::Bulk));
    assert!(owner.admit(1, RESERVE, IoClass::Bulk), "the lent block");
    owner.refund(RESERVE);
    assert!(
        owner.admit(1, RESERVE, IoClass::Bulk),
        "the refund returned the room"
    );
    assert!(!owner.admit(1, RESERVE, IoClass::Bulk), "the room is full");
    assert_eq!((owner.peak(), owner.saturated()), (2 * RESERVE, 1));
    let owner = &mut owners[1];
    assert!(owner.admit(1, RESERVE, IoClass::Bulk));
    assert!(owner.admit(1, RESERVE, IoClass::Bulk));
    owner.refund(RESERVE);
    assert!(
        owner.admit(1, RESERVE, IoClass::Bulk),
        "the bucket holds the refunded block again"
    );
    assert_eq!(owner.peak(), 2 * RESERVE);
    assert!(
        !owner.admit(1, RESERVE, IoClass::Bulk),
        "the lend holds the two owners' five blocks, above the room"
    );
    let owner = &mut owners[2];
    for now in [2_000, 2_000, 3_020, 3_020] {
        assert!(owner.admit(now, RESERVE, IoClass::Bulk), "the bucket's own");
    }
    // The window that opened at tick 2,000 closes at this offer, 1,025 ticks later, and the bucket holds two blocks.
    assert!(owner.admit(3_025, RESERVE, IoClass::Bulk), "a lent block");
    owner.refund(RESERVE);
    assert!(owner.admit(3_025, RESERVE, IoClass::Bulk), "lent again");
    assert_eq!(
        owner.peak(),
        4 * RESERVE,
        "the closed window's four blocks, and no lent block in the open one"
    );
}

/// A share that was offered a charge is refused the lend and stays as it was: its bucket's refusals stay refusals.
#[test]
fn a_share_that_was_offered_a_charge_enters_no_lend() {
    let share = host(8 * 64 * RESERVE, 1_024, 8);
    let mut owner = IoShare::of(share, RESERVE).unwrap();
    assert!(owner.admit(1, RESERVE, IoClass::Bulk));
    assert_eq!(owner.enter(lend()), Err(LendRefused));
    assert!(owner.admit(1, RESERVE, IoClass::Bulk));
    assert!(
        !owner.admit(1, RESERVE, IoClass::Bulk),
        "no lend holds the third block"
    );
    let mut refused = IoShare::of(share, RESERVE).unwrap();
    assert!(!refused.admit(1, u64::MAX, IoClass::Bulk));
    assert_eq!(
        refused.enter(lend()),
        Err(LendRefused),
        "a refused offer counts"
    );
    assert_eq!(IoShare::of(share, RESERVE).unwrap().enter(lend()), Ok(()));
}

/// A lend lends nothing where its word cannot hold the time: an interval whose drain times pass the word's range
/// leaves no room, and a tick past the range enters nothing. In both the owner's bucket admits what it admits with
/// no lend.
#[test]
fn a_lend_whose_word_cannot_hold_the_time_lends_nothing() {
    let long = host(8 * RESERVE, 1 << 60, 2);
    let mut owner = IoShare::of(long, RESERVE).unwrap();
    owner.enter(lend()).unwrap();
    assert!(owner.admit(1, RESERVE, IoClass::Bulk));
    assert!(
        !owner.admit(1, RESERVE, IoClass::Bulk),
        "the capacity's drain time is past the word's range"
    );
    let mut owners = eight(Some(lend()));
    let late = u64::MAX >> 15;
    assert!(owners[0].admit(late, RESERVE, IoClass::Bulk));
    assert!(owners[0].admit(late, RESERVE, IoClass::Bulk));
    assert!(
        !owners[0].admit(late, RESERVE, IoClass::Bulk),
        "the tick is past the word's range"
    );
}

/// A lane of its own, which lives as long as the process.
fn lane() -> &'static HostLane {
    Box::leak(Box::default())
}

/// The eight owners of [`eight`] in one lend, lined up in `lane` when it is given.
fn lined(lane: Option<&'static HostLane>) -> Vec<IoShare> {
    let mut owners = eight(Some(lend()));
    for owner in &mut owners {
        if let Some(lane) = lane {
            owner.line_up(lane).unwrap();
        }
    }
    owners
}

/// Charges blocks of `owner`'s stated recovery at `now` until one is refused or `left` blocks are charged, at most
/// eight a tick, above the three a bucket and its room hold. Returns the blocks charged.
fn charge(owner: &mut IoShare, now: u64, left: &mut u64) -> u64 {
    let before = *left;
    for _ in 0..8 {
        if *left == 0 || !owner.admit(now, RESERVE, IoClass::Bulk) {
            break;
        }
        *left -= 1;
    }
    before - *left
}

/// Two owners of eight state recoveries of 256 and 128 blocks at one tick and charge as fast as they are admitted,
/// the longer one offered first at every tick, while the six others charge nothing. The host share is 512 blocks
/// per 1,024 ticks. In one lend with no lane the first to ask takes what the lend holds, so the shorter recovery
/// charges its own part until the longer one ends, and ends after it. Lined up in one lane the shorter recovery
/// ends first, in the time the host share takes for its 128 blocks, and the longer one ends in the time the host
/// share takes for both.
#[test]
fn the_recovery_with_the_fewest_bytes_left_takes_the_lend_s_bytes_first() {
    let run = |lane: Option<&'static HostLane>| -> (u64, u64) {
        let mut owners = lined(lane);
        let (mut long, mut short) = (256u64, 128u64);
        owners[0].recover(long * RESERVE);
        owners[1].recover(short * RESERVE);
        let (mut long_done, mut short_done) = (0u64, 0u64);
        for now in 1..=4 * 1_024u64 {
            if long > 0 && charge(&mut owners[0], now, &mut long) > 0 && long == 0 {
                long_done = now;
            }
            if short > 0 && charge(&mut owners[1], now, &mut short) > 0 && short == 0 {
                short_done = now;
            }
        }
        (long_done, short_done)
    };
    let (long, short) = run(None);
    assert!(
        (575..=590).contains(&long) && (755..=770).contains(&short),
        "with no lane the first to ask ends first, at 448 blocks per 1,024 ticks: {long} and {short}"
    );
    let (lined_long, lined_short) = run(Some(lane()));
    assert!(
        (240..=258).contains(&lined_short),
        "128 blocks at 512 per 1,024 ticks: {lined_short}"
    );
    assert!(
        (750..=770).contains(&lined_long),
        "384 blocks at 512 per 1,024 ticks: {lined_long}"
    );
}

/// The recovery that holds the lane offers one block every four ticks, half the host share's rate, and is admitted
/// every time. A longer recovery that waits charges as fast as it is admitted and takes the other half. Once the
/// holder charges as fast as it is admitted, the waiting recovery charges nothing more until the holder's ends.
#[test]
fn a_waiting_recovery_charges_what_the_holder_leaves_of_the_host_share() {
    let mut owners = lined(Some(lane()));
    owners[0].recover(400 * RESERVE);
    owners[1].recover(4_096 * RESERVE);
    let (mut holder, mut waiter) = (400u64, 4_096u64);
    let mut paced = 0u64;
    for now in 1..=1_024u64 {
        if now.is_multiple_of(4) {
            assert!(
                owners[0].admit(now, RESERVE, IoClass::Bulk),
                "tick {now}: the holder's block"
            );
            (holder, paced) = (holder - 1, paced + 1);
        }
        charge(&mut owners[1], now, &mut waiter);
    }
    assert_eq!(paced, 256);
    let backfilled = 4_096 - waiter;
    assert!(
        (240..=258).contains(&backfilled),
        "the waiting recovery takes the half the holder leaves: {backfilled} blocks"
    );
    let mut ended = 0u64;
    for now in 1_025..=2_048u64 {
        let before = waiter;
        if holder > 0 {
            charge(&mut owners[0], now, &mut holder);
            if holder == 0 {
                ended = now;
            }
        }
        charge(&mut owners[1], now, &mut waiter);
        assert!(
            ended != 0 || before - waiter == 0 || now == 1_025,
            "tick {now}: the waiting recovery charged beside a holder that takes the whole share"
        );
    }
    assert!(
        (1_300..=1_330).contains(&ended),
        "the holder's last 144 blocks at the host share's rate: {ended}"
    );
    assert!(
        waiter < 4_096 - backfilled - 300,
        "the waiting recovery holds the lane behind it"
    );
}

/// A claim stands until its time. An owner states 64 blocks and charges one at tick 1, so its claim ends at tick
/// 129, the 128 ticks the host share takes for 64 blocks past its charge. A longer recovery that waits is admitted
/// one block into the empty lend at tick 128, and three blocks at tick 129, where the claim's time has passed and
/// it holds the lane: two in its bucket and one in the lend's room. Where the first owner ends its recovery at tick
/// 1, the second holds the lane at tick 2.
#[test]
fn a_claim_stands_until_its_time_or_until_its_recovery_ends() {
    let offered = |at: u64, ends: bool| -> u64 {
        let mut owners = lined(Some(lane()));
        owners[0].recover(64 * RESERVE);
        owners[1].recover(4_096 * RESERVE);
        assert!(owners[0].admit(1, RESERVE, IoClass::Bulk));
        if ends {
            owners[0].recovered();
        }
        charge(&mut owners[1], at, &mut 4_096)
    };
    assert_eq!(offered(128, false), 1, "the claim stands at tick 128");
    assert_eq!(
        offered(129, false),
        3,
        "the claim's time has passed at tick 129"
    );
    assert_eq!(offered(128, true), 3, "the ended recovery freed the lane");
}

/// A share lines up in a lane once it records in a lend, and a share with no stated recovery passes the lane: its
/// charges are the ones it makes with no lane.
#[test]
fn a_lane_takes_a_share_that_records_in_a_lend_and_passes_a_share_with_no_stated_recovery() {
    let share = host(8 * 64 * RESERVE, 1_024, 8);
    let mut owner = IoShare::of(share, RESERVE).unwrap();
    assert_eq!(owner.line_up(lane()), Err(LaneRefused));
    owner.enter(lend()).unwrap();
    assert_eq!(owner.line_up(lane()), Ok(()));
    let mut owners = lined(Some(lane()));
    owners[0].recover(64 * RESERVE);
    assert!(owners[0].admit(1, RESERVE, IoClass::Bulk), "the holder");
    assert_eq!(
        charge(&mut owners[1], 2, &mut 8),
        2,
        "an owner with no stated recovery charges its bucket's two blocks beside the holder's claim"
    );
    assert_eq!(
        charge(&mut owners[0], 3, &mut 8),
        1,
        "the holder keeps the lane beside a charge outside every recovery"
    );
    owners[2].recover(4_096 * RESERVE);
    assert!(
        owners[2].admit(40, RESERVE, IoClass::Suffix),
        "a suffix block of a waiting recovery"
    );
    assert!(
        owners[2].admit(40, RESERVE, IoClass::Suffix),
        "a second suffix block in the bucket"
    );
}

/// A refunded charge counts against its recovery once. An owner states two blocks, charges one, has it refunded and
/// charges it again: one block is left, so its claim stands and a longer recovery that waits is admitted one block
/// into the empty lend. Once the owner charges its second block the lane is free, and the longer recovery takes
/// three blocks at one tick as its holder.
#[test]
fn a_refunded_charge_counts_against_its_recovery_once() {
    let mut owners = lined(Some(lane()));
    owners[0].recover(2 * RESERVE);
    owners[1].recover(4_096 * RESERVE);
    assert!(owners[0].admit(1, RESERVE, IoClass::Bulk));
    owners[0].refund(RESERVE);
    assert!(owners[0].admit(1, RESERVE, IoClass::Bulk), "offered again");
    assert_eq!(
        charge(&mut owners[1], 3, &mut 4_096),
        1,
        "one block of the first recovery is left, and its claim stands"
    );
    assert!(owners[0].admit(4, RESERVE, IoClass::Bulk), "the last block");
    assert_eq!(
        charge(&mut owners[1], 40, &mut 4_096),
        3,
        "the first recovery is over and the second holds the lane"
    );
}

/// Every owner of a host records in one lend and lines up in one lane, states recoveries at random steps and draws
/// under random charges and tick steps whose demand is far above the share. At every step the charges all owners
/// made in the last interval stay within the bound HOST-LEND states, a refusal charges nothing, and every stated
/// recovery whose bytes the run offers is charged to its end.
#[test]
fn the_owners_of_one_lane_stay_within_the_lend_s_bound_and_every_stated_recovery_ends() {
    const OWNERS: u32 = 4;
    const INTERVAL: u64 = 16;
    const LARGEST: u64 = 6_000;
    let share = host(4 * 10_000 + 4 * RESERVE, INTERVAL, OWNERS);
    let part = share.part(LARGEST).unwrap();
    let capacity = (LARGEST + RESERVE + part.div_ceil(INTERVAL)).min(part);
    let room = capacity.min(share.bytes - u64::from(OWNERS) * capacity);
    let bound = share.bytes + u64::from(OWNERS) * capacity + room;
    let (shared, queue) = (lend(), lane());
    let mut rng = SplitMix64::new(0x1450);
    let mut owners: Vec<(IoShare, u64)> = (0..OWNERS)
        .map(|_| {
            let mut owner = IoShare::of(share, LARGEST).unwrap();
            owner.enter(shared).unwrap();
            owner.line_up(queue).unwrap();
            (owner, 0)
        })
        .collect();
    let (mut now, mut admitted) = (0u64, Vec::new());
    let (mut stated, mut ended) = (0u64, 0u64);
    for step in 0..50_000 {
        now += rng.next_u64() % 3;
        for (at, (owner, left)) in owners.iter_mut().enumerate() {
            if *left == 0 && rng.next_u64().is_multiple_of(64) {
                *left = 1 + rng.next_u64() % 200_000;
                owner.recover(*left);
                stated += 1;
            }
            let bytes = 1 + rng.next_u64() % LARGEST;
            let class = if rng.next_u64().is_multiple_of(4) {
                IoClass::Suffix
            } else {
                IoClass::Bulk
            };
            let (peak, saturated) = (owner.peak(), owner.saturated());
            if owner.admit(now, bytes, class) {
                admitted.push((now, bytes));
                if class == IoClass::Bulk && *left > 0 {
                    *left = left.saturating_sub(bytes);
                    ended += u64::from(*left == 0);
                }
            } else {
                assert!(
                    owner.peak() == peak && owner.saturated() <= saturated + 1,
                    "step {step}: owner {at}'s refusal charged bytes or counted twice"
                );
            }
        }
        let span = last_span(&admitted, INTERVAL);
        assert!(
            span <= bound,
            "step {step}: the host holds {span} bytes in one interval"
        );
    }
    assert!(
        stated >= 100 && ended + u64::from(OWNERS) >= stated,
        "{ended} of {stated} stated recoveries ended"
    );
    for (owner, _) in &mut owners {
        owner.recovered();
    }
    assert!(
        !queue.claimed(),
        "the lane is free once every stated recovery ended"
    );
}

/// A charge whose drain time is above its share's room passes the lane. Eight owners whose capacities are their
/// parts fill the host share, so each share's room is zero and its lend lends nothing. Two of them state
/// recoveries in one lane, and the longer one's bucket admits its block at the tick the shorter one charged, as it
/// does with no lane.
#[test]
fn a_charge_above_its_share_s_room_passes_the_lane() {
    let share = host(8 * 2 * RESERVE, 1_024, 8);
    let (shared, queue) = (lend(), lane());
    let mut owners: Vec<IoShare> = (0..2)
        .map(|_| {
            let mut owner = IoShare::of(share, RESERVE).unwrap();
            owner.enter(shared).unwrap();
            owner.line_up(queue).unwrap();
            owner
        })
        .collect();
    owners[0].recover(4 * RESERVE);
    owners[1].recover(64 * RESERVE);
    assert!(owners[0].admit(1, RESERVE, IoClass::Bulk));
    assert!(
        owners[1].admit(1, RESERVE, IoClass::Bulk),
        "the longer recovery's own bucket holds its block"
    );
    assert!(
        !owners[1].admit(1, RESERVE, IoClass::Bulk),
        "the bucket's bulk room is one block and the lend lends nothing"
    );
    assert!(!queue.claimed(), "no share claimed the lane");
}
