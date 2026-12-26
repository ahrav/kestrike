//! The warm recovery limits cover `min(READ_DEPTH, table_depth)` read windows, and the cell's arena holds a maintenance
//! buffer for each of those reads. Each committed workload's warm attach charge stays within `ENGINE_BUDGET` for
//! its measurement shape, over the cell's arena and the stand's. A composed workload file is held to its member's
//! budget over the cell's arena by the case of the composed module that reads it.

use std::path::Path;

use super::inputs::Workload;
use super::owner::{ENGINE_BUDGET, Shape};
use super::owner_tests::shape;
use super::shape::{Arena, Record, charged, dry_checked, stop_units};
use super::shape_tests::enveloped;
use crate::storage::PoolKind;
use crate::storage::checkpoint::{READ_DEPTH, READ_LEN, WINDOWS};
use crate::storage::test_platform::TestPlatform;

mod composed;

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

const CELL_KINDS: [&str; 4] = ["ebs", "hdd", "io2", "nvme"];

fn committed(root: &Path, workload: &str, record: Option<&str>) -> (String, Shape) {
    let read = |path: &str| {
        std::fs::read(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    };
    let parsed =
        Workload::parse(&read(workload)).unwrap_or_else(|error| panic!("{workload}: {error}"));
    let mut shape = parsed.plan("run", parsed.volume_bytes(), u64::MAX).shape;
    (shape.prefix()).unwrap_or_else(|error| panic!("{workload}: {error}"));
    (parsed.held(&shape)).unwrap_or_else(|error| panic!("{workload}: {error}"));
    shape.record = record
        .map(|path| Record::parse(&read(path)).unwrap_or_else(|error| panic!("{path}: {error}")));
    (parsed.kind, shape)
}

#[test]
fn each_committed_workload_s_dry_warm_charge_stays_within_the_engine_budget() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let targets = "verification/measurement/targets";
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        let held = std::fs::symlink_metadata(root.join(targets));
        let absent = held.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        assert!(absent, "the start tree holds no {targets}");
        return;
    }
    let listed = std::fs::read_dir(root.join(targets)).expect("the targets directory");
    let mut files: Vec<String> = listed
        .map(|entry| {
            entry
                .expect("an entry of the targets directory")
                .file_name()
        })
        .map(|name| name.into_string().expect("a UTF-8 file name"))
        .filter(|name| name.starts_with("workload-") && name.ends_with(".json"))
        .collect();
    files.sort();
    for kind in ["ebs", "io2", "nvme"] {
        assert!(files.contains(&format!("workload-{kind}.json")), "{kind}");
    }
    let contract = (
        "campaign-perf/bench/workload.json".to_owned(),
        Some("campaign-perf/bench/shape.json"),
    );
    let targeted = files.iter().map(|name| format!("{targets}/{name}"));
    let read = |path: &String| std::fs::read(root.join(path)).expect("a workload file");
    let (composed, targeted): (Vec<String>, Vec<String>) =
        targeted.partition(|path| composed::takes(&read(path)));
    assert_eq!(
        composed,
        [format!("{targets}/workload-ebs-full.json")],
        "a case of the composed module holds each composed workload file to its member's budget"
    );
    let targeted = targeted.into_iter().map(|path| (path, None));
    let mut apart = Vec::new();
    for (workload, record) in std::iter::once(contract).chain(targeted) {
        let (kind, shape) = committed(&root, &workload, record);
        assert!(shape.guard().unwrap().is_some(), "{workload}: a warm guard");
        if !CELL_KINDS.contains(&kind.as_str()) {
            let stated =
                "no command of the cell runs this kind, and the input check refuses its workload";
            for arena in [Arena::Cell, Arena::Stand] {
                let budget = super::binding::attach_budget(&kind);
                let (units, charge) = enveloped(dry_checked(&shape, budget, arena).err());
                assert_eq!(units, stop_units(&shape).ok(), "{workload} over {arena:?}");
                assert!(
                    charge > ENGINE_BUDGET,
                    "{workload} over {arena:?}: {stated}: {charge} bytes of {ENGINE_BUDGET} at {units:?} units"
                );
            }
            apart.push((kind, shape.keys, stop_units(&shape)));
            continue;
        }
        let (_, warm, _) = shape.plan(true).unwrap();
        let limits = warm.volume().recovery;
        let reserved = limits.input_bytes + limits.output_bytes;
        for arena in [Arena::Cell, Arena::Stand] {
            let charge = charged(&shape, arena)
                .unwrap_or_else(|refused| panic!("{workload} over {arena:?}: {refused}"));
            assert!(
                charge > reserved,
                "{workload} over {arena:?}: {charge} holds the warm limits' {reserved}"
            );
            assert!(
                charge <= ENGINE_BUDGET,
                "{workload} over {arena:?}: {charge} bytes of {ENGINE_BUDGET}"
            );
            assert_eq!(
                dry_checked(&shape, super::binding::attach_budget(&kind), arena),
                Ok(()),
                "{workload} over {arena:?}"
            );
        }
    }
    let served = ("io2-served".to_owned(), 890_000, Ok(21_709));
    assert_eq!(
        apart,
        [served],
        "the kinds that no command of the cell runs"
    );
}
