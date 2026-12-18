//! The warm recovery limits cover `min(READ_DEPTH, table_depth)` read windows, and the cell's arena holds a maintenance
//! buffer for each of those reads.

use super::owner::Shape;
use super::owner_tests::shape;
use super::shape::Record;
use crate::storage::PoolKind;
use crate::storage::checkpoint::{READ_DEPTH, READ_LEN, WINDOWS};
use crate::storage::test_platform::TestPlatform;

fn recorded(table_depth: u16, metadata_commands: u32) -> Shape {
    let text = format!(
        r#"{{"read_ops":2,"read_commands":1,"read_ahead":0,"buffer_bytes":16384,"table_depth":{table_depth},"metadata_commands":{metadata_commands}}}"#
    );
    Shape {
        record: Some(Record::parse(text.as_bytes()).expect("a shape record")),
        ..shape()
    }
}

/// The warm plan reserves input and decode output for `min(READ_DEPTH, table_depth)` windows, plus input space for
/// two guards. The cold plan reserves `max(window, 16 KiB)` input bytes. The cell arena reserves
/// `max(metadata_commands, reads)` maintenance buffers. `Shape::arena` reserves one maintenance buffer per metadata
/// command.
#[test]
fn the_cell_s_plan_sizes_its_warm_limits_and_maintenance_pool_for_the_table_s_depth() {
    for (depth, metadata) in [(8, 1), (12, 2), (16, 1), (24, 1), (24, 18)] {
        let shape = recorded(depth, metadata);
        let values = shape.values();
        let reads = READ_DEPTH.min(usize::from(depth));
        assert_eq!(values.warm_reads() as usize, reads, "{depth}");
        let window = (values.buffer_bytes as usize).min(READ_LEN as usize);
        let guard = shape.guard().unwrap().expect("a warm guard");
        let (_, warm, _) = shape.plan(true).unwrap();
        let (_, cold, _) = shape.plan(false).unwrap();
        let (warm, cold) = (warm.volume().recovery, cold.volume().recovery);
        let per_byte = cold.output_bytes / cold.input_bytes;
        assert_eq!(per_byte, 24, "{depth}");
        assert_eq!(warm.jobs as usize, WINDOWS + 2);
        assert_eq!(
            (warm.input_bytes, warm.output_bytes),
            (reads * window + 2 * guard, reads * window * per_byte),
            "{depth}: the warm plan holds {reads} windows"
        );
        assert_eq!(cold.input_bytes, window.max(4 * 4096), "{depth}");
        let held = |arena: &crate::storage::BufferArena<TestPlatform>| {
            arena.config().pool(PoolKind::Maintenance).count
        };
        let cell = shape.cell_arena(TestPlatform::heap(4096));
        let other = shape.arena(TestPlatform::heap(4096));
        assert_eq!(held(&cell), metadata.max(reads as u32), "{depth}");
        assert_eq!(held(&other), metadata, "{depth}");
    }
}
