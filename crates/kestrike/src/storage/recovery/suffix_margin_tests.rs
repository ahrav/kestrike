use super::delta::{Packer, Record};
use super::delta_tests::{SESSION, shard, wide};
use super::durable::position;
use super::suffix::{SuffixLimits, SuffixLog, SuffixRefusal, widest_span};
use super::suffix_tests::{take, widest};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::checkpoint::{BoundsRefusal, SuffixBounds};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;

const LIMITS: SuffixLimits = SuffixLimits {
    flush_ns: 100_000_000,
    queue_blocks: 64,
    oldest_ns: 1_000_000_000,
    gather_ns: 0,
    uncertified: 1 << 40,
};

const FORMS: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bound {
    Tenure,
    Capacity,
    Reserved,
    ReservedBelowCapacity,
}

const FLOOR: u64 = 3;

impl Bound {
    fn start_blocks_end(self) -> (u64, u64, u64) {
        match self {
            Self::Tenure => (3, 40, 43),
            Self::Capacity => (13, 40, 43),
            Self::Reserved => (3, 60, 43),
            Self::ReservedBelowCapacity => (13, 40, 41),
        }
    }

    fn log(self, write: BlockWrite) -> SuffixLog {
        opened(write, self.start_blocks_end())
    }

    fn refusals(self) -> &'static [SuffixRefusal] {
        match self {
            Self::Tenure => &[SuffixRefusal::Exhausted],
            Self::Capacity => &[SuffixRefusal::Capacity],
            Self::Reserved => &[SuffixRefusal::Reserved],
            Self::ReservedBelowCapacity => &[SuffixRefusal::Reserved, SuffixRefusal::Capacity],
        }
    }

    fn signal(self, log: &SuffixLog, margin: u64) -> bool {
        match self {
            Self::Tenure => log.handoff_due(margin),
            Self::Capacity => log.publication_due(margin),
            Self::Reserved | Self::ReservedBelowCapacity => log.needs_extension(margin),
        }
    }
}

fn opened(write: BlockWrite, ends: (u64, u64, u64)) -> SuffixLog {
    opened_under(LIMITS, write, ends)
}

fn opened_under(
    limits: SuffixLimits,
    write: BlockWrite,
    (start, blocks, end): (u64, u64, u64),
) -> SuffixLog {
    let layout = Layout {
        units: FIRST_SLOT_UNIT + blocks,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let suffix = Suffix {
        session: SESSION,
        start,
        certified: start,
        end,
    };
    let mut log = SuffixLog::default();
    log.seals(write);
    let crc = (Crc32c::detect(), shard());
    assert!(log.open(crc, (limits, &layout), suffix, FLOOR));
    assert_eq!(log.block_write(), write);
    log
}

fn advance(log: &mut SuffixLog, head: u64) {
    while log.head() < head {
        let lsn = log.head();
        let narrow = Record::Insert(wide(0, 8 * lsn, 1));
        assert_eq!(log.append(0, &narrow), Ok(position(lsn, 0)));
        assert_eq!(log.seal_cut(), lsn + 1);
    }
}

const PAYLOAD_START: usize = 10;
const PART_HEADER: usize = 16;
const ONE_EXTENT_INSERT: usize = 80;

fn part_fill(log: &mut SuffixLog, records: usize) -> usize {
    let head = log.head();
    for at in 0..records {
        let narrow = Record::Insert(wide(0, 8 * at as u64, 1));
        assert_eq!(log.append(0, &narrow), Ok(position(head, 0)));
    }
    let open = match records {
        0 => 0,
        records => PAYLOAD_START + (PART_HEADER + ONE_EXTENT_INSERT) * records,
    };
    assert_eq!(log.queued().1, open);
    open
}

#[test]
fn the_widest_record_ends_four_blocks_past_an_empty_block_and_five_past_a_part_full_one() {
    for write in FORMS {
        let (start, ..) = Bound::Reserved.start_blocks_end();
        let mut empty = Bound::Reserved.log(write);
        let landed = empty.append(0, &widest());
        assert_eq!(landed, Ok(position(start + 4, 0)), "{write:?}");
        let mut part_full = Bound::Reserved.log(write);
        assert_eq!(part_fill(&mut part_full, 30), 2890);
        let landed = part_full.append(0, &widest());
        assert_eq!(landed, Ok(position(start + 5, 0)), "{write:?}");
        assert_eq!(Packer::widest(write), 5, "{write:?}");
    }
    assert_eq!(widest_span(), 5);
}

#[test]
fn bounds_are_admitted_from_a_margin_of_five_blocks_and_a_step_of_six() {
    let bounds = |margin, step| SuffixBounds {
        limits: LIMITS,
        step,
        margin,
    };
    for margin in 0..5 {
        let refused = BoundsRefusal::Margin { margin, span: 5 };
        for step in [0, 5, 6, 8] {
            assert_eq!(bounds(margin, step).admitted(), Err(refused));
        }
    }
    for margin in [5, 6, u64::MAX] {
        for step in 0..6 {
            let refused = BoundsRefusal::Step { step, span: 5 };
            assert_eq!(bounds(margin, step).admitted(), Err(refused));
        }
        for step in [6, 7, u64::MAX] {
            let case = format!("margin {margin} step {step}");
            assert_eq!(bounds(margin, step).admitted(), Ok(()), "{case}");
        }
    }
    let unbounded = [
        SuffixLimits {
            queue_blocks: 0,
            ..LIMITS
        },
        SuffixLimits {
            uncertified: 0,
            ..LIMITS
        },
        SuffixLimits {
            oldest_ns: LIMITS.flush_ns,
            ..LIMITS
        },
        SuffixLimits {
            gather_ns: LIMITS.oldest_ns,
            ..LIMITS
        },
    ];
    for limits in unbounded {
        for (margin, step) in [(5, 6), (4, 6), (5, 5), (0, 0)] {
            let under = SuffixBounds {
                limits,
                step,
                margin,
            };
            assert_eq!(under.admitted(), Err(BoundsRefusal::Limits), "{under:?}");
            assert_eq!(under.admitted_over(22), Err(BoundsRefusal::Limits));
        }
    }
}

#[test]
fn over_a_region_bounds_are_admitted_with_a_step_within_it_and_a_margin_below_it() {
    let bounds = |margin, step| SuffixBounds {
        limits: LIMITS,
        step,
        margin,
    };
    let refused = |margin, step, region| {
        Err(BoundsRefusal::Region {
            step,
            margin,
            region,
        })
    };
    for region in 0..6 {
        for (margin, step) in [(5, 6), (5, u64::MAX), (u64::MAX, 6)] {
            let case = format!("margin {margin} step {step} region {region}");
            let over = bounds(margin, step).admitted_over(region);
            assert_eq!(over, refused(margin, step, region), "{case}");
        }
    }
    for (margin, step, region, admitted) in [
        (5, 6, 6, true),
        (5, 7, 6, false),
        (6, 6, 6, false),
        (21, 22, 22, true),
        (21, 23, 22, false),
        (22, 22, 22, false),
        (5, 6, u64::MAX, true),
    ] {
        let case = format!("margin {margin} step {step} region {region}");
        let over = bounds(margin, step).admitted_over(region);
        match admitted {
            true => assert_eq!(over, Ok(()), "{case}"),
            false => assert_eq!(over, refused(margin, step, region), "{case}"),
        }
    }
    let margin = BoundsRefusal::Margin { margin: 4, span: 5 };
    assert_eq!(bounds(4, 6).admitted_over(3), Err(margin));
    let step = BoundsRefusal::Step { step: 5, span: 5 };
    assert_eq!(bounds(5, 5).admitted_over(3), Err(step));
}

#[test]
fn a_created_layout_is_admitted_exactly_where_some_bounds_are_admitted_over_its_delta_region() {
    use crate::failover::records::{LayoutRefusal, delta_blocks};
    let bounds = |margin, step| SuffixBounds {
        limits: LIMITS,
        step,
        margin,
    };
    for blocks in 0..=8 {
        let layout = Layout {
            units: FIRST_SLOT_UNIT + 6 + blocks,
            slots: 3,
            slot_units: 2,
            entries: 41,
        };
        assert_eq!(delta_blocks(&layout), blocks);
        let opens = (0..=9)
            .any(|margin| (0..=9).any(|step| bounds(margin, step).admitted_over(blocks).is_ok()));
        assert_eq!(opens, blocks >= 6, "{blocks} delta blocks: the bounds");
        let refused = LayoutRefusal::TooFewDeltaBlocks {
            units: 15 + blocks,
            least: 21,
        };
        let created = if opens { Ok(()) } else { Err(refused) };
        assert_eq!(layout.check_created(), created, "{blocks} delta blocks");
    }
    assert_eq!(SuffixBounds::least_region(), 5 + 1);
}

#[test]
fn a_reserved_end_five_blocks_past_a_part_full_block_refuses_the_widest_record_and_six_admit_it() {
    let floor_blocks = 60;
    for write in FORMS {
        for (step, records, lands) in [(5, 0, true), (5, 30, false), (6, 0, true), (6, 30, true)] {
            let case = format!("{write:?} step {step} behind {records} records");
            let start = FLOOR;
            let mut log = opened(write, (start, floor_blocks, start + step));
            part_fill(&mut log, records);
            let extension = (log.head() + step).min(log.capacity());
            assert_eq!(
                (log.head(), extension),
                (start, log.recorded().end),
                "{case}"
            );
            let offered = log.append(0, &widest());
            if lands {
                let last = start + 4 + u64::from(records > 0);
                assert_eq!(offered, Ok(position(last, 0)), "{case}");
                continue;
            }
            assert_eq!(offered, Err(SuffixRefusal::Reserved), "{case}");
            assert!(log.needs_extension(widest_span()), "{case}");
        }
    }
}

#[test]
fn below_a_margin_of_five_blocks_a_refusal_for_a_bound_finds_its_signal_down() {
    for write in FORMS {
        for bound in [Bound::Tenure, Bound::Capacity, Bound::Reserved] {
            for margin in 0..5 {
                let (.., nearest) = bound.start_blocks_end();
                let mut log = bound.log(write);
                advance(&mut log, nearest - margin - 1);
                part_fill(&mut log, if margin == 4 { 30 } else { 0 });
                for offer in 0..3 {
                    let case = format!("{write:?} {bound:?} margin {margin} offer {offer}");
                    let refused = Err(bound.refusals()[0]);
                    assert_eq!(log.append(0, &widest()), refused, "{case}");
                    assert!(!bound.signal(&log, margin), "{case}: the signal");
                }
            }
        }
    }
}

#[test]
fn at_a_margin_of_the_widest_span_each_refusal_for_a_bound_finds_its_signal_up() {
    let margin = widest_span();
    let bounds = [
        Bound::Tenure,
        Bound::Capacity,
        Bound::Reserved,
        Bound::ReservedBelowCapacity,
    ];
    for write in FORMS {
        for bound in bounds {
            let (start, _, nearest) = bound.start_blocks_end();
            let (mut landed, mut refusals) = (0, Vec::new());
            for head in start..nearest {
                for records in [0, 30] {
                    let mut log = bound.log(write);
                    advance(&mut log, head);
                    part_fill(&mut log, records);
                    let case = format!("{write:?} {bound:?} head {head} behind {records} records");
                    let due = bound.signal(&log, margin);
                    match log.append(0, &widest()) {
                        Ok(_) => landed += 1,
                        Err(refusal) => {
                            assert!(due, "{case}: {refusal:?} with the signal down");
                            if !refusals.contains(&refusal) {
                                refusals.push(refusal);
                            }
                        }
                    }
                }
            }
            assert!(landed > 0, "{write:?} {bound:?}: no head admits the record");
            assert_eq!(refusals, bound.refusals(), "{write:?} {bound:?}");
            let mut log = bound.log(write);
            let mut filled = 0;
            let (first, due) = loop {
                let due = bound.signal(&log, margin);
                match log.append(0, &widest()) {
                    Ok(_) => filled += 1,
                    Err(refusal) => break (refusal, due),
                }
            };
            assert!(filled > 0, "{write:?} {bound:?}: the fill admits no record");
            assert!(
                due && bound.refusals().contains(&first),
                "{write:?} {bound:?}: the fill's first refusal {first:?}, its signal {due}"
            );
        }
    }
}

/// Limits under which eight blocks may stand above the certified end, so an open block has too little room from
/// four blocks down.
const GATHERING: SuffixLimits = SuffixLimits {
    flush_ns: 10,
    queue_blocks: 8,
    oldest_ns: 1_000_000,
    gather_ns: 1_000,
    uncertified: 8,
};

fn narrow(at: u64) -> Record {
    Record::Insert(wide(0, 8 * at, 1))
}

/// The open block of `log` stays open one nanosecond under `age` and is sealed at `age`, behind its record's append
/// at `now`; the block is then written.
fn sealed_at(log: &mut SuffixLog, now: u64, age: u64, case: &str) {
    let head = log.head();
    assert_eq!(log.append(now, &narrow(head)), Ok(position(head, 0)));
    assert_eq!(log.due(), Some(now + age), "{case}: head {head}");
    log.flush_due(now + age - 1);
    assert_eq!(take(log), None, "{case}: head {head} under its age");
    log.flush_due(now + age);
    let lsn = take(log).map(|(lsn, _)| lsn);
    assert_eq!(lsn, Some(head), "{case}: head {head} at its age");
    log.written(head);
    assert_eq!((log.head(), log.durable()), (head + 1, head + 1));
}

#[test]
fn an_open_block_with_half_the_uncertified_blocks_of_room_or_fewer_is_sealed_at_the_gather_age() {
    // The log admits appends below LSN 11, eight blocks from its start at LSN 3: the blocks from LSN 7 on have
    // four blocks of room or fewer.
    for (gather_ns, short) in [(1_000, 1_000), (0, 10), (9, 10), (10, 10), (11, 11)] {
        let limits = SuffixLimits {
            gather_ns,
            ..GATHERING
        };
        for write in FORMS {
            let case = format!("gather {gather_ns} {write:?}");
            let mut log = opened_under(limits, write, (3, 40, 11));
            let mut now = 0;
            for age in [10, 10, 10, 10, short, short, short, short] {
                sealed_at(&mut log, now, age, &case);
                now += 10_000;
            }
            let past = log.append(now, &narrow(11));
            assert_eq!(past, Err(SuffixRefusal::Reserved), "{case}");
        }
    }
}

#[test]
fn a_block_held_for_its_room_is_due_at_the_flush_age_once_the_reserved_and_the_certified_end_both_give_it_room()
 {
    for write in FORMS {
        for certified_first in [true, false] {
            let case = format!("{write:?}, the certified end first: {certified_first}");
            let mut log = opened_under(GATHERING, write, (3, 40, 11));
            let mut now = 0;
            for _ in 3..7 {
                sealed_at(&mut log, now, 10, &case);
                now += 10_000;
            }
            assert_eq!(log.append(now, &narrow(7)), Ok(position(7, 0)));
            assert_eq!(log.due(), Some(now + 1_000), "{case}");
            // One end alone leaves the block four blocks under the other.
            match certified_first {
                true => log.certified(7),
                false => log.extend(15),
            }
            assert_eq!(log.due(), Some(now + 1_000), "{case}");
            log.flush_due(now + 999);
            assert_eq!(take(&mut log), None, "{case}");
            match certified_first {
                true => log.extend(15),
                false => log.certified(7),
            }
            assert_eq!(log.due(), Some(now + 10), "{case}");
            log.flush_due(now + 999);
            assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(7), "{case}");
        }
    }
}
