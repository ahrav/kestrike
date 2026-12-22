use super::delta::{Packer, Record};
use super::delta_tests::{SESSION, shard, wide};
use super::durable::position;
use super::suffix::{SuffixLimits, SuffixLog, SuffixRefusal, widest_span};
use super::suffix_tests::widest;
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::checkpoint::{BoundsRefusal, SuffixBounds};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;

const LIMITS: SuffixLimits = SuffixLimits {
    flush_ns: 100_000_000,
    queue_blocks: 64,
    oldest_ns: 1_000_000_000,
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

impl Bound {
    fn first_lsn_and_nearest_bound(self) -> (u64, u64) {
        match self {
            Self::Tenure | Self::Reserved => (3, 43),
            Self::Capacity => (13, 43),
            Self::ReservedBelowCapacity => (13, 41),
        }
    }

    fn log(self, write: BlockWrite) -> SuffixLog {
        let (start, _) = self.first_lsn_and_nearest_bound();
        let (blocks, floor, end) = match self {
            Self::Tenure => (40, 3, 43),
            Self::Capacity => (40, 3, 43),
            Self::Reserved => (60, 3, 43),
            Self::ReservedBelowCapacity => (40, 3, 41),
        };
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
        assert!(log.open(crc, (LIMITS, &layout), suffix, floor));
        assert_eq!(log.block_write(), write);
        log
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
        let (start, _) = Bound::Reserved.first_lsn_and_nearest_bound();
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
fn bounds_are_admitted_from_a_margin_of_five_blocks() {
    let bounds = |margin| SuffixBounds {
        limits: LIMITS,
        step: 8,
        margin,
    };
    for margin in 0..5 {
        let refused = BoundsRefusal::Margin { margin, span: 5 };
        assert_eq!(bounds(margin).admitted(), Err(refused));
    }
    for margin in [5, 6, u64::MAX] {
        assert_eq!(bounds(margin).admitted(), Ok(()), "margin {margin}");
    }
}

#[test]
fn below_a_margin_of_five_blocks_a_refusal_for_a_bound_finds_its_signal_down() {
    for write in FORMS {
        for bound in [Bound::Tenure, Bound::Capacity, Bound::Reserved] {
            for margin in 0..5 {
                let (_, nearest) = bound.first_lsn_and_nearest_bound();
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
            let (start, nearest) = bound.first_lsn_and_nearest_bound();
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
