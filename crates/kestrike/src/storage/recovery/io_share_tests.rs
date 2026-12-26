//! The recovery I/O share's split of a host share over its owners, each owner's bucket and report windows under
//! demand above the share, stalled time, refused charges and the suffix reserve, and the loans of a host's pool.

use super::io_share::{HostPool, HostShare, IoClass, IoShare, MAX_OWNERS, RESERVE};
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

/// Eight owners of a host share of 64 blocks per 64 ticks, each with a part of one block per eight ticks and one
/// block as its largest bulk charge, so the pool's word moves one tick a block.
fn eighth() -> HostShare {
    host(64 * RESERVE, 64, 8)
}

/// One owner of eight under bulk demand at every tick, with a second owner charging one block in each interval
/// and the six others idle. Alone on its part the first owner charges 801 blocks in 100 intervals: the block its
/// empty bucket holds, then one each eight ticks from tick 7. In a pool it charges 6,300: one block a tick, the
/// host's rate, less the tick each of the second owner's 100 blocks takes, so the host charges its share of 6,400
/// blocks and no more. The second owner's block is admitted at its tick behind the loan of that tick, which leaves
/// the pool one block ahead. A pool that counted only its loans would lend the first owner 6,400 blocks beside the
/// 801 its bucket holds, and one that made an owner wait behind a loan would refuse the second owner's block.
#[test]
fn an_owner_under_demand_borrows_what_the_host_s_other_owners_leave_idle() {
    static POOL: HostPool = HostPool::new();
    const TICKS: u64 = 100 * 64;
    let run = |pool: Option<&'static HostPool>| {
        let mut busy = IoShare::of(eighth(), RESERVE).unwrap();
        let mut other = IoShare::of(eighth(), RESERVE).unwrap();
        if let Some(pool) = pool {
            busy.join(pool);
            other.join(pool);
        }
        let mut blocks = 0u64;
        for now in 0..TICKS {
            // At most the 64 blocks of a whole interval are offered at one tick.
            blocks += (0..64)
                .take_while(|_| busy.admit(now, RESERVE, IoClass::Bulk))
                .count() as u64;
            if now % 64 == 4 {
                assert!(
                    other.admit(now, RESERVE, IoClass::Bulk),
                    "tick {now}: an owner's own part waits behind no loan"
                );
            }
        }
        assert_eq!(other.loans(), 0, "an owner within its part borrows nothing");
        (blocks, busy.loans(), busy.peak())
    };
    let window = 9 * RESERVE;
    assert_eq!(
        run(None),
        (801, 0, window),
        "the part's eight blocks and the block the bucket held when the window opened"
    );
    assert_eq!(
        run(Some(&POOL)),
        (6_300, (6_300 - 801) * RESERVE, window),
        "the bucket holds what it held alone, and the rest is lent"
    );
}

/// Four owners in one pool under random charges and tick steps whose demand is far above the host share: at every
/// step the charges all owners made in the last interval, held or lent, sum to at most the host share plus the
/// owners' capacities plus one largest bulk charge, which is within twice the host share, and each owner's bucket
/// holds exactly the charges a bucket outside any pool holds when offered the same ones, so a loan to one owner
/// takes nothing from another's part. Over the run the pool lends, and with each owner in a pool of its own, where
/// no owner's loans see another's charges, the host bound fails.
#[test]
fn the_owners_of_one_pool_stay_within_the_host_share_their_capacities_and_one_loan_per_interval() {
    static SHARED: HostPool = HostPool::new();
    static APART: [HostPool; 4] = [const { HostPool::new() }; 4];
    const INTERVAL: u64 = 16;
    const LARGEST: u64 = 6_000;
    let run = |shared: bool| -> Result<u64, String> {
        let share = host(4 * 40_000, INTERVAL, 4);
        let part = share.part(LARGEST).unwrap();
        let capacity = LARGEST + RESERVE + part.div_ceil(INTERVAL);
        assert!(capacity + LARGEST <= part, "each owner borrows");
        let bound = share.bytes + 4 * capacity + LARGEST;
        assert!(bound <= 2 * share.bytes);
        let mut rng = SplitMix64::new(0x1449);
        let mut owners: Vec<_> = (APART.iter())
            .map(|apart| {
                let mut pooled = IoShare::of(share, LARGEST).unwrap();
                pooled.join(if shared { &SHARED } else { apart });
                (pooled, IoShare::of(share, LARGEST).unwrap())
            })
            .collect();
        let (mut now, mut admitted, mut lent) = (0u64, Vec::new(), 0u64);
        for step in 0..50_000 {
            now += rng.next_u64() % 3;
            for (at, (pooled, alone)) in owners.iter_mut().enumerate() {
                // The last two owners offer charges at one step in eight and stand idle between.
                let offers = if at < 2 || step % 8 == 0 { 4 } else { 0 };
                for _ in 0..offers {
                    let bytes = 1 + rng.next_u64() % LARGEST;
                    let class = if rng.next_u64().is_multiple_of(4) {
                        IoClass::Suffix
                    } else {
                        IoClass::Bulk
                    };
                    let loans = pooled.loans();
                    let charged = pooled.admit(now, bytes, class);
                    let loan = pooled.loans() - loans;
                    if loan != 0 && (!charged || loan != bytes) {
                        return Err(format!(
                            "step {step}: owner {at} holds a loan of {loan} bytes"
                        ));
                    }
                    if alone.admit(now, bytes, class) != (charged && loan == 0) {
                        return Err(format!(
                            "step {step}: owner {at}'s bucket differs from a bucket outside the pool"
                        ));
                    }
                    if charged {
                        admitted.push((now, bytes));
                        lent += loan;
                    }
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
    assert!(
        run(true).is_ok_and(|lent| lent > 0),
        "the pool lends within the host bound"
    );
    assert!(
        run(false).is_err_and(|error| error.contains("the host holds")),
        "control: owners in pools of their own pass the host bound"
    );
}

/// A refund takes the last charge back out of the pool, lent or held. A lent block refunded at its tick leaves no
/// loan, and the pool lends a block at that tick again, which the word one block further on would refuse. A held
/// block refunded and charged again at tick 200 leaves the word where one block stands, so the pool lends the next
/// block one tick later, which the word two blocks on would refuse. A window counts the held blocks alone and
/// reads a refusal where the bucket and the pool both refused.
#[test]
fn a_refund_takes_a_lent_or_a_held_charge_back_out_of_the_pool() {
    static POOL: HostPool = HostPool::new();
    let mut share = IoShare::of(eighth(), RESERVE).unwrap();
    share.join(&POOL);
    assert!(
        share.admit(100, RESERVE, IoClass::Bulk),
        "the bucket's block"
    );
    assert!(
        !share.admit(100, RESERVE, IoClass::Bulk),
        "the pool is one block ahead"
    );
    assert!(share.admit(101, RESERVE, IoClass::Bulk), "a lent block");
    assert_eq!(share.loans(), RESERVE);
    share.refund(RESERVE);
    assert_eq!(share.loans(), 0, "the refund returned the loan");
    assert!(
        share.admit(101, RESERVE, IoClass::Bulk),
        "the pool lends the block again"
    );
    assert!(!share.admit(101, RESERVE, IoClass::Bulk));
    assert!(
        share.admit(200, RESERVE, IoClass::Bulk),
        "the drained bucket's block"
    );
    share.refund(RESERVE);
    assert!(
        share.admit(200, RESERVE, IoClass::Bulk),
        "the refund returned the room"
    );
    assert!(!share.admit(200, RESERVE, IoClass::Bulk));
    assert!(
        share.admit(201, RESERVE, IoClass::Bulk),
        "the word stands one block on"
    );
    assert_eq!(share.loans(), 2 * RESERVE);
    assert_eq!(
        share.peak(),
        RESERVE,
        "a window counts the blocks the bucket held"
    );
    assert_eq!(
        share.saturated(),
        2,
        "the windows of ticks 100 and 200 each refused"
    );
}

/// An owner whose part does not hold its capacity plus its largest bulk charge borrows nothing from an idle pool,
/// so the owners' capacities and a loan together stay within the host share: a part of three blocks holds a
/// capacity of two blocks and 192 bytes, and with a largest bulk charge of one block that is 192 bytes too many.
/// The pool has drained that owner's block by tick 1,022 and its bucket holds the block through tick 1,040, and
/// no tick between lends it a second one. A largest bulk charge of 1,024 bytes leaves room: that owner borrows at
/// tick 5,007, once the pool has drained the 1,216 bytes its bucket holds at twice the part's rate.
#[test]
fn an_owner_whose_part_cannot_hold_a_loan_beside_its_capacity_borrows_nothing() {
    static POOL: HostPool = HostPool::new();
    let mut tight = IoShare::of(host(6 * RESERVE, 128, 2), RESERVE).unwrap();
    tight.join(&POOL);
    assert!(tight.admit(1_000, RESERVE, IoClass::Bulk));
    for now in 1_001..1_041 {
        assert!(!tight.admit(now, RESERVE, IoClass::Bulk), "tick {now}");
    }
    assert!(
        tight.admit(1_041, RESERVE, IoClass::Bulk),
        "the bucket's next block"
    );
    assert_eq!((tight.loans(), tight.saturated()), (0, 1));
    let mut roomy = IoShare::of(host(6 * RESERVE, 128, 2), 1_024).unwrap();
    roomy.join(&POOL);
    assert!(roomy.admit(5_000, 1_024, IoClass::Bulk) && roomy.admit(5_000, 192, IoClass::Bulk));
    for now in [5_000, 5_006] {
        assert!(
            !roomy.admit(now, 1_024, IoClass::Bulk),
            "tick {now}: the pool stands ahead"
        );
    }
    assert!(
        roomy.admit(5_007, 1_024, IoClass::Bulk),
        "the pool drained ahead of the bucket"
    );
    assert_eq!(roomy.loans(), 1_024);
}

/// The pool's word counts 2^-16 ticks, so a clock past `u64::MAX >> 16` lends nothing, and neither does a clock so
/// near that bound that a loan's tolerance passes it: the bucket still holds its own charges there. An owner whose
/// first charge comes six ticks past the bound is lent nothing in the six ticks its bucket holds that block, on a
/// pool no charge has moved.
#[test]
fn a_clock_the_pool_s_word_cannot_hold_lends_nothing() {
    static POOLS: [HostPool; 2] = [const { HostPool::new() }; 2];
    let end = u64::MAX >> 16;
    let mut share = IoShare::of(eighth(), RESERVE).unwrap();
    share.join(&POOLS[0]);
    assert!(share.admit(end - 100, RESERVE, IoClass::Bulk));
    assert!(
        share.admit(end - 99, RESERVE, IoClass::Bulk),
        "a loan inside the word"
    );
    assert!(
        share.admit(end, RESERVE, IoClass::Bulk),
        "the drained bucket's block"
    );
    for now in [end, end + 1, end + 2] {
        assert!(!share.admit(now, RESERVE, IoClass::Bulk), "tick {now}");
    }
    assert_eq!(share.loans(), RESERVE);
    let mut late = IoShare::of(eighth(), RESERVE).unwrap();
    late.join(&POOLS[1]);
    assert!(late.admit(end + 6, RESERVE, IoClass::Bulk));
    for now in end + 6..end + 13 {
        assert!(!late.admit(now, RESERVE, IoClass::Bulk), "tick {now}");
    }
    assert_eq!(late.loans(), 0);
}

/// A charge whose ticks at the host's rate pass what the word holds is lent nothing, on an idle pool too: a charge
/// of `u64::MAX` bytes under a share the word scales, and a charge of 2^60 bytes under a share of 8 MiB per 2^60
/// ticks, whose product with the interval a 128-bit scale drops to nothing and whose owner's own block takes more
/// ticks than the word holds, so that owner borrows nothing.
#[test]
fn a_charge_whose_ticks_pass_the_pool_s_word_is_lent_nothing() {
    static POOLS: [HostPool; 2] = [const { HostPool::new() }; 2];
    let mut share = IoShare::of(eighth(), RESERVE).unwrap();
    share.join(&POOLS[0]);
    assert!(!share.admit(9, u64::MAX, IoClass::Bulk));
    let mut wide = IoShare::of(host(8 << 20, 1 << 60, 8), RESERVE).unwrap();
    wide.join(&POOLS[1]);
    assert!(!wide.admit(0, 1 << 60, IoClass::Bulk));
    assert_eq!((share.loans(), wide.loans()), (0, 0));
}

/// Loans from many threads at one tick move the word one after another: eight threads that start together and each
/// ask a pool 200,000 times at tick 7 for a loan of one tick's bytes, under a tolerance of 100,000 ticks, are lent
/// 100,000 loans between them, the ones that leave the word within the tolerance. A word read and stored in two
/// steps loses a loan another thread made between them and lends more.
#[test]
fn loans_asked_from_many_threads_at_one_tick_stay_within_the_tolerance() {
    static POOL: HostPool = HostPool::new();
    let start = std::sync::Barrier::new(8);
    let lent: usize = std::thread::scope(|scope| {
        let asking: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    (0..200_000)
                        .filter(|_| POOL.lend(7, 1 << 16, 100_000 << 16))
                        .count()
                })
            })
            .collect();
        (asking.into_iter())
            .map(|thread| thread.join().expect("a thread that asks for loans"))
            .sum()
    });
    assert_eq!(lent, 100_000);
}

/// How the owners of one run stand to a pool: on their own parts, in a pool, or in a pool and queued for its turn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    Apart,
    Pooled,
    Queued,
}

/// The tick at which each owner of [`eighth`] charges the last block of its load, `loads[owner]` blocks, with every
/// owner that has blocks left offering blocks at every tick until one is refused, in the order `order` gives the
/// owners at that tick. An owner queues at the seat one above its index.
fn load_ends(loads: &[u64], standing: Standing, order: impl Fn(u64) -> Vec<usize>) -> Vec<u64> {
    let pool: &'static HostPool = Box::leak(Box::new(HostPool::new()));
    let mut owners: Vec<_> = (loads.iter().zip(1u8..))
        .map(|(&blocks, seat)| {
            let mut share = IoShare::of(eighth(), RESERVE).unwrap();
            if standing != Standing::Apart {
                share.join(pool);
            }
            if standing == Standing::Queued {
                share.queue(seat.try_into().unwrap(), blocks * RESERVE);
            }
            (share, blocks)
        })
        .collect();
    let mut ends = vec![None; loads.len()];
    for now in 0..8 * 1_024 {
        for at in order(now) {
            let (share, left) = &mut owners[at];
            while *left > 0 && share.admit(now, RESERVE, IoClass::Bulk) {
                *left -= 1;
                if *left == 0 {
                    ends[at] = Some(now);
                }
            }
        }
    }
    (ends.into_iter())
        .map(|end| end.expect("every load ends inside the run"))
        .collect()
}

/// Eight owners that each load 64 blocks from tick 0 under one host share of a block a tick. On its own part an owner
/// charges the block its empty bucket holds and then one each eight ticks from tick 7, so every load ends at tick
/// `7 + 8 * 62`. A pool without a turn changes nothing: the eight buckets take the host's whole rate, and its word
/// stands ahead of the clock at every tick. Queued, the owners load one after another at the host's rate: the first
/// charges two blocks at tick 0, the one its bucket holds and one lent at the holder's tolerance, and a block at each
/// tick from 1 to 62; each later one takes the turn at the tick its predecessor ends, charges its bucket's block
/// there and its next 63 blocks from two ticks on, behind the word that block moved, so the loads end at ticks 62,
/// 126 and on to 510. The mean end falls from tick 503 to tick 286, the first from 503 to 62, and the last rises by
/// seven ticks, for the blocks the seven waiting owners' empty buckets hold at tick 0. The ends are the same
/// whichever owner is asked first at a tick. A turn that left a waiting owner its bucket would end every load at tick
/// 503, and a holder lent at a waiting owner's tolerance would lose blocks to the owners asked ahead of it.
#[test]
fn owners_that_load_at_one_time_end_their_loads_one_after_another_at_the_host_s_rate() {
    let loads = [64u64; 8];
    let forward = |_: u64| (0..8).collect::<Vec<_>>();
    let even = vec![7 + 8 * 62; 8];
    assert_eq!(load_ends(&loads, Standing::Apart, forward), even);
    assert_eq!(load_ends(&loads, Standing::Pooled, forward), even);
    let queued = load_ends(&loads, Standing::Queued, forward);
    let in_turn: Vec<u64> = (1..=8).map(|turn| 64 * turn - 2).collect();
    assert_eq!(queued, in_turn);
    assert_eq!(
        (queued.iter().sum::<u64>() / 8, even.iter().sum::<u64>() / 8),
        (286, 503)
    );
    let mut backward = load_ends(&loads, Standing::Queued, |_| (0..8).rev().collect());
    backward.reverse();
    assert_eq!(backward, in_turn, "the owner asked first holds the turn");
    let mut rotating = load_ends(&loads, Standing::Queued, |now| {
        (0..8).map(|at| (at + now as usize) % 8).collect()
    });
    rotating.sort_unstable();
    assert_eq!(rotating, in_turn, "whichever owner a tick asks first");
}

/// Loads of 8, 16 and on to 64 blocks queued at tick 0 end in the order of their lengths, each two ticks before
/// the blocks of the loads up to its own have drained at the host's rate: ticks 6, 22, 46, 78, 118, 166, 222 and
/// 286. On its own part a load of `w` blocks ends at tick `7 + 8 * (w - 2)`, so each owner ends sooner in the queue,
/// the one with the longest load by 217 ticks. Asked longest first, each owner takes the turn at tick 0 from the one
/// with more blocks left and charges its bucket's block there, the shortest load holds the turn from tick 0 on, and
/// the loads still end in the order of their lengths with every owner no later than on its own part. A turn that
/// went to the owner that asks first would end the longest load first there, and the load of 8 blocks after tick 55.
#[test]
fn loads_of_several_lengths_end_shortest_first_and_none_later_than_on_its_own_part() {
    let loads: Vec<u64> = (1..=8).map(|at| 8 * at).collect();
    let forward = |_: u64| (0..8).collect::<Vec<_>>();
    let apart = load_ends(&loads, Standing::Apart, forward);
    let own: Vec<u64> = loads.iter().map(|blocks| 7 + 8 * (blocks - 2)).collect();
    assert_eq!(apart, own);
    let sums: Vec<u64> = (1..=8u64).map(|at| 8 * at * (at + 1) / 2 - 2).collect();
    assert_eq!(sums, [6, 22, 46, 78, 118, 166, 222, 286]);
    assert_eq!(load_ends(&loads, Standing::Queued, forward), sums);
    let longest_first = load_ends(&loads, Standing::Queued, |_| (0..8).rev().collect());
    assert!(
        longest_first.is_sorted() && longest_first.iter().zip(&own).all(|(end, own)| end <= own),
        "{longest_first:?} against {own:?}"
    );
}

/// A holder that its device keeps to one block each four ticks leaves the rest of the host's rate to a waiting
/// owner, which charges no bucket: the waiting owner is lent a block at each other tick, as an owner outside the
/// queue is, so in 400 ticks the holder charges its 100 blocks, each at the tick it offers it, the waiting owner is
/// lent 300, and the host charges its whole share, where the waiting owner's own part would hold 51 blocks: the
/// block of tick 0 and one each eight ticks from tick 7. A waiting owner's suffix block takes its bucket, as an
/// owner's outside the queue does. A waiting owner lent at the holder's tolerance would be lent a block at tick 4
/// as well, and one lent nothing would leave three blocks in four of the host's share unused.
#[test]
fn a_holder_below_the_host_s_rate_leaves_the_rest_to_a_waiting_owner() {
    let pool: &'static HostPool = Box::leak(Box::new(HostPool::new()));
    let mut owners = [1u8, 2].map(|seat| {
        let mut share = IoShare::of(eighth(), RESERVE).unwrap();
        share.join(pool);
        share.queue(seat.try_into().unwrap(), 1_000 * u64::from(seat) * RESERVE);
        share
    });
    let mut lent = Vec::new();
    for now in 0..400 {
        if now % 4 == 0 {
            assert!(
                owners[0].admit(now, RESERVE, IoClass::Bulk),
                "tick {now}: the holder's block"
            );
        }
        if owners[1].admit(now, RESERVE, IoClass::Bulk) {
            lent.push(now);
        }
    }
    let other_ticks: Vec<u64> = (0..400).filter(|now| now % 4 != 0).collect();
    assert_eq!(lent, other_ticks);
    assert_eq!(
        (owners[1].loans(), owners[1].peak()),
        (300 * RESERVE, 0),
        "a waiting owner's bucket holds no bulk charge"
    );
    assert!(owners[1].admit(400, RESERVE, IoClass::Suffix));
    assert_eq!(owners[1].peak(), RESERVE);
    let apart = load_ends(&[51], Standing::Apart, |_| vec![0]);
    assert_eq!(apart, [7 + 8 * 49], "51 blocks on an owner's own part");
}

/// A holder that charges nothing for two whole intervals loses the turn to a waiting owner with more blocks left,
/// and takes it back at its next offer. The holder charges one of its 10 blocks at tick 0 and falls silent. The
/// waiting owner is lent a block at each tick from 1 to 127, takes the turn at tick 128, the first tick of the
/// second interval behind the holder's, and charges two blocks there, its bucket's and one lent at the holder's
/// tolerance, and a block at each tick from 129, 192 by tick 191. The first holder offers again from tick 192: it
/// has fewer blocks left, so it holds the turn at that offer and charges its nine blocks at ticks 192 to 200, and
/// the other owner charges nothing from tick 192 to tick 199 and takes the turn again at tick 200, behind the
/// short load's last block. A turn that never went stale would leave the waiting owner waiting at tick 128, with
/// 191 blocks by tick 191.
#[test]
fn a_holder_silent_for_two_intervals_loses_the_turn_and_takes_it_back_with_fewer_blocks_left() {
    let pool: &'static HostPool = Box::leak(Box::new(HostPool::new()));
    let mut owners = [(1u8, 10u64), (2, 500)].map(|(seat, blocks)| {
        let mut share = IoShare::of(eighth(), RESERVE).unwrap();
        share.join(pool);
        share.queue(seat.try_into().unwrap(), blocks * RESERVE);
        share
    });
    let [short, long] = &mut owners;
    assert!(short.admit(0, RESERVE, IoClass::Bulk));
    let (mut blocks, mut returned) = (Vec::new(), Vec::new());
    for now in 0..=200 {
        if now >= 192 && short.admit(now, RESERVE, IoClass::Bulk) {
            returned.push(now);
        }
        while long.admit(now, RESERVE, IoClass::Bulk) {
            blocks.push(now);
        }
        let holds = (128..192).contains(&now) || now == 200;
        assert_eq!(long.holds_turn(), holds, "tick {now}");
    }
    let through = |tick: u64| blocks.iter().filter(|&&at| at <= tick).count();
    assert_eq!((through(127), through(191), through(199)), (127, 192, 192));
    assert_eq!(returned, (192..=200).collect::<Vec<u64>>());
}

/// A holder that refreshed the turn in a later interval than an asking owner's clock reads keeps it. The holder
/// charges a block at tick 321, in the interval that opens at tick 320. A queued owner with more blocks left that
/// offers a block at tick 319, a reading of the interval before, waits and is refused, since the pool's word stands
/// ahead of that tick. At tick 447, the last of the interval behind the holder's, it still waits and is lent the
/// block, the word standing far behind the clock; at tick 448, two intervals behind the holder's refresh, it takes
/// the turn and its bucket holds the next block. A stale reading that took the distance between the two interval
/// counts in one direction alone would hand the owner the turn at tick 319, where the holder's count reads as a
/// distance of the stamp's whole range less one.
#[test]
fn a_holder_refreshed_in_a_later_interval_than_an_owner_s_clock_reads_keeps_the_turn() {
    let pool: &'static HostPool = Box::leak(Box::new(HostPool::new()));
    let mut owners = [(1u8, 10u64), (2, 500)].map(|(seat, blocks)| {
        let mut share = IoShare::of(eighth(), RESERVE).unwrap();
        share.join(pool);
        share.queue(seat.try_into().unwrap(), blocks * RESERVE);
        share
    });
    let [holder, asking] = &mut owners;
    assert!(holder.admit(321, RESERVE, IoClass::Bulk) && holder.holds_turn());
    assert!(!asking.admit(319, RESERVE, IoClass::Bulk));
    assert!(asking.admit(447, RESERVE, IoClass::Bulk));
    assert_eq!((asking.holds_turn(), asking.loans()), (false, RESERVE));
    assert!(asking.admit(448, RESERVE, IoClass::Bulk));
    assert_eq!((asking.holds_turn(), asking.loans()), (true, RESERVE));
}

/// An owner whose part does not hold its capacity plus two largest bulk charges stays outside the queue, so the
/// owners' capacities and a loan to a holder together stay within the host share. Sixteen owners of 64 blocks per
/// 64 ticks have a part of four blocks, which holds a capacity of two blocks and 256 bytes beside one block and not
/// beside two: two such owners that queue each charge the block their own bucket holds at tick 0, as owners outside
/// the queue do, and neither holds the turn. A queue that took them would refuse the second owner's block there,
/// since a waiting owner charges no bucket.
#[test]
fn an_owner_whose_part_cannot_hold_two_loans_beside_its_capacity_stays_outside_the_queue() {
    let pool: &'static HostPool = Box::leak(Box::new(HostPool::new()));
    for seat in [1u8, 2] {
        let mut share = IoShare::of(host(64 * RESERVE, 64, 16), RESERVE).unwrap();
        share.join(pool);
        share.queue(seat.try_into().unwrap(), 8 * RESERVE);
        assert!(share.admit(0, RESERVE, IoClass::Bulk), "seat {seat}");
        assert_eq!(
            (share.holds_turn(), share.peak(), share.loans()),
            (false, RESERVE, 0)
        );
    }
}

/// Four owners queued in one pool, under random charges and tick steps whose demand is far above the host share and
/// with a new load queued at random steps, stay within the bound HOST-TURN states: at every step the charges all
/// owners made in the last interval, held or lent, sum to at most the host share plus the owners' capacities plus
/// two largest bulk charges. The bound holds as well where two owners share a seat. Over the run the pool lends and
/// each owner holds the turn at some charge. With each owner in a pool of its own, where it holds a turn no other
/// owner sees, the host bound fails.
#[test]
fn queued_owners_stay_within_the_host_share_their_capacities_and_one_loan_per_interval() {
    const INTERVAL: u64 = 16;
    const LARGEST: u64 = 6_000;
    let run = |shared: bool, seats: [u8; 4]| -> Result<(u64, usize), String> {
        let pools: [&'static HostPool; 4] =
            std::array::from_fn(|_| &*Box::leak(Box::new(HostPool::new())));
        let share = host(4 * 40_000, INTERVAL, 4);
        let part = share.part(LARGEST).unwrap();
        let capacity = LARGEST + RESERVE + part.div_ceil(INTERVAL);
        let bound = share.bytes + 4 * capacity + 2 * LARGEST;
        assert!(capacity + 2 * LARGEST <= part && bound <= 2 * share.bytes);
        let mut rng = SplitMix64::new(0x581);
        let mut owners: Vec<_> = (pools.iter())
            .map(|&apart| {
                let mut pooled = IoShare::of(share, LARGEST).unwrap();
                pooled.join(if shared { pools[0] } else { apart });
                pooled
            })
            .collect();
        let (mut now, mut admitted, mut lent) = (0u64, Vec::new(), 0u64);
        let mut held = std::collections::BTreeSet::new();
        for step in 0..50_000 {
            now += rng.next_u64() % 3;
            for (at, pooled) in owners.iter_mut().enumerate() {
                if rng.next_u64().is_multiple_of(512) {
                    let load = 1 + rng.next_u64() % (64 * LARGEST);
                    pooled.queue(seats[at].try_into().unwrap(), load);
                }
                for _ in 0..4 {
                    let bytes = 1 + rng.next_u64() % LARGEST;
                    let class = if rng.next_u64().is_multiple_of(4) {
                        IoClass::Suffix
                    } else {
                        IoClass::Bulk
                    };
                    let loans = pooled.loans();
                    if pooled.admit(now, bytes, class) {
                        admitted.push((now, bytes));
                        lent += pooled.loans() - loans;
                        if pooled.holds_turn() {
                            held.insert(at);
                        }
                    }
                }
            }
            let span = last_span(&admitted, INTERVAL);
            if span > bound {
                return Err(format!(
                    "step {step}: the host holds {span} bytes in one interval"
                ));
            }
        }
        Ok((lent, held.len()))
    };
    for seats in [[1, 2, 3, 4], [1, 1, 2, 2]] {
        assert!(
            run(true, seats).is_ok_and(|(lent, held)| lent > 0 && held == 4),
            "seats {seats:?}: the queue charges within the host bound"
        );
    }
    assert!(
        run(false, [1, 2, 3, 4]).is_err_and(|error| error.contains("the host holds")),
        "control: owners queued in pools of their own pass the host bound"
    );
}
