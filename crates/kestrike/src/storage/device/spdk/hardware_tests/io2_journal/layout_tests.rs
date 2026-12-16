//! The journal tenure's plan: its layout beside the cell's, its bounds, and the blocks of a workload's records.

use super::super::cell::ops::Class;
use super::super::cell::owner::Shape;
use super::layout::{Planned, blocks};
use super::tenure_tests::shape;
use crate::storage::recovery::delta::{Cause, Record, identity_of};
use crate::storage::recovery::delta_tests::{packed, packed_sectored, wide};
use crate::storage::{EXTENT_PAYLOAD, IO_UNIT};

/// At the cell's thirty-two delta units the plan's layout is the cell's. At each count from 1 to 40 and at 1,000 the slots, slot units and entries are the cell's, and the prefix is the floor of the cell's slots, the journal blocks and the rounding to a root block.
#[test]
fn the_layout_is_the_cells_with_journal_blocks_in_the_place_of_its_delta_units() {
    let shape = shape();
    let standing = shape.layout().unwrap();
    assert_eq!(Planned::new(&shape, 32).unwrap().layout, standing);
    let floor = standing.units - Planned::new(&shape, 32).unwrap().journal();
    for blocks in (1..=40).chain([1000]) {
        let plan = Planned::new(&shape, blocks).unwrap();
        let (layout, journal) = (plan.layout, plan.journal());
        let slots = (layout.slots, layout.slot_units, layout.entries);
        let cells = (standing.slots, standing.slot_units, standing.entries);
        assert_eq!(slots, cells);
        assert_eq!(layout.check_floor(), Ok(()));
        let units = layout.units;
        assert_eq!((units - journal, units % 4), (floor, 0), "{blocks} blocks");
        assert!(
            (blocks..blocks + 4).contains(&journal),
            "{journal} of {blocks}"
        );
        assert_eq!(plan.shape, shape);
    }
    let past = shape.bytes / IO_UNIT as u64;
    let refused = Planned::new(&shape, past).unwrap_err();
    assert_eq!(refused, "bytes: the metadata prefix fills the volume");
}

/// The suffix's opening reserves the layout's journal blocks in one step and the uncertified bound is as many. The flush value is 1, above the age any block reaches on the tenure's clock, and the log holds 64 blocks unwritten at the most.
#[test]
fn the_bounds_reserve_the_whole_journal_in_one_step() {
    let plan = Planned::new(&shape(), 40).unwrap();
    let (journal, bounds) = (plan.journal(), plan.bounds);
    assert_eq!((bounds.step, bounds.limits.uncertified), (journal, journal));
    assert!(bounds.limits.bounded());
    let working = (bounds.limits.flush_ns, bounds.limits.queue_blocks);
    assert_eq!(working, (1, 64));
}

/// For a shape whose widest class fills four extents, the four extent words of its entry counted here from the class's bytes: at each sampled count, `blocks` is at or above the larger of the block counts the product's packer fills with that many REPLACE records of that entry under the two block encodings, and above that larger count by no more than one block and a tenth of the count, rounded down. For a class of 103 extents, four REPLACE records fill one block of the wider encoding and pass into a second of the narrower, and `blocks` counts the two: a count by the wider encoding's room alone would plan one. A count of none takes one block, and a count whose bytes pass `u64` is refused.
#[test]
fn the_blocks_of_a_count_hold_that_many_replace_records_as_the_product_packs_them() {
    let mut shape = shape();
    (shape.classes[1].metadata, shape.classes[1].body) = (0, 4 * EXTENT_PAYLOAD as usize);
    let entry = wide(0, 8, 4);
    let replace = Record::Replace {
        old: identity_of(&entry),
        cause: Cause::Evict,
        new: entry,
    };
    for count in [1, 23, 24, 25, 120, 215, 1000] {
        let records = vec![replace.clone(); count];
        let packed = packed(0, &records).len();
        let packed = packed.max(packed_sectored(0, &records).len());
        let planned = blocks(&shape, count as u64).unwrap() as usize;
        let most = packed + 1 + packed / 10;
        assert!((packed..=most).contains(&planned), "{planned} for {packed}");
    }
    assert_eq!(blocks(&shape, 0), Ok(1));
    assert!(blocks(&shape, u64::MAX).is_err());

    (shape.classes[1].metadata, shape.classes[1].body) = (0, 103 * EXTENT_PAYLOAD as usize);
    let entry = wide(0, 8, 103);
    let replace = Record::Replace {
        old: identity_of(&entry),
        cause: Cause::Evict,
        new: entry,
    };
    let four = vec![replace; 4];
    let encodings = (packed(0, &four).len(), packed_sectored(0, &four).len());
    assert_eq!(encodings, (1, 2), "the wider and the narrower encoding");
    assert_eq!(blocks(&shape, 4), Ok(2));
}

/// At the sizes of the workload of the binder's kind `ebs`, which the kind `io2` shares, and at the request rate of `ebs`, a tenure of the population and of both spans' misses is planned with journal blocks for the load's records and both spans': 600,000 objects on 64 GiB, and 18,000 misses a span, the mean count at 1,200 requests a second over 300 s with a miss share of 0.05. The kind `io2` takes its rate from a workload file of its own, which this case reads no line of. The plan is admitted, its prefix holds the cell's slots and the journal where the cell's layout holds 33 blocks, and its payload is the volume less that prefix.
#[test]
fn the_workloads_population_and_both_spans_fit_one_journal() {
    const POPULATION: u64 = 600_000;
    const MISSES: u64 = 1_200 * 300 / 20;
    let sized = |metadata, body| Class { metadata, body };
    let shape = Shape {
        bytes: 64 << 30,
        keys: POPULATION + 2 * MISSES,
        classes: vec![
            sized(48, 8192),
            sized(48, 15_743),
            sized(48, 241_011),
            sized(0, 8076),
        ],
        concurrency: 8,
        record: None,
        cpus: None,
    };
    let records = POPULATION + 2 * MISSES;
    let blocks = blocks(&shape, records).unwrap();
    let plan = Planned::new(&shape, blocks).unwrap();
    let cells = Planned::new(&shape, 32).unwrap();
    assert_eq!(
        (cells.layout, cells.journal()),
        (shape.layout().unwrap(), 33)
    );
    let (units, journal) = (plan.layout.units, plan.journal());
    assert!(journal >= blocks && blocks > 33, "{journal} blocks");
    assert_eq!(units - journal, cells.layout.units - 33);
    let payload = shape.payload(&plan.layout).unwrap() as u64;
    assert_eq!(payload, shape.bytes - units * IO_UNIT as u64);
    // The prefix is under a hundredth of the volume, and the payload holds the population and both spans' misses at the mean of the classes, which the workload weighs alike, with two units to spare for each.
    assert!(units * IO_UNIT as u64 * 100 < shape.bytes, "{units} units");
    let mean = shape.classes.iter().map(Class::staged).sum::<usize>() / shape.classes.len();
    assert!(payload / records > (mean + 2 * IO_UNIT) as u64);
}
