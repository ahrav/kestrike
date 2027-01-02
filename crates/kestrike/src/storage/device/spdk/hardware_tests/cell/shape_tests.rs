use std::collections::HashMap;

use serde_json::json;

use super::device::{io_shape, queue_depth};
use super::inputs::{USAGE, Workload};
use super::inputs_tests::{EMPTIED, admitted as variables_of, refusal};
use super::measure::cell_checked;
use super::measure_tests::{
    GOLDEN_WORKLOAD, WARM_WORKLOAD, inputs, on_low_cpus, provenance, released,
};
use super::owner::{ENGINE_BUDGET, Opened, Shape};
use super::owner_tests::Scratch;
use super::phases::{Plan, five_phases};
use super::phases_tests::{TAPE, WARM_TAPE, plan};
use super::record::{Provenance, Unjudged, ended};
use super::shape::{
    Arena, DRY_BACKING, Dry, IO_QUEUE, REFUSED, Record, TABLE_DEPTH, VARIABLE, Values, charged,
    dry_checked, held, stop_units,
};
use super::sim::Sim;
use super::tape::Tape;
use super::tools::sha256_of;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{Disk, IO_UNIT, MAX_READ_AHEAD, Platform, PoolKind, QuiesceStatus};

const DEFAULT: &str = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
const WIDE: &str = r#"{"read_ops":5,"read_commands":6,"read_ahead":2,"buffer_bytes":32768,"table_depth":12,"metadata_commands":2}"#;

fn recorded(text: &str) -> Record {
    Record::parse(text.as_bytes()).unwrap()
}

fn with(shape: &Shape, text: &str) -> Shape {
    Shape {
        record: Some(recorded(text)),
        ..shape.clone()
    }
}

fn member(text: &str, name: &str, value: &str) -> String {
    let mut object: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(text).unwrap();
    object.insert(name.to_owned(), serde_json::from_str(value).unwrap());
    serde_json::Value::Object(object).to_string()
}

fn pools(shape: &Shape) -> [(u32, u32); 4] {
    let arena = shape.arena(TestPlatform::heap(4096));
    let config = arena.config();
    [
        PoolKind::ReadResponse,
        PoolKind::ReceiveWrite,
        PoolKind::Maintenance,
        PoolKind::Reservation,
    ]
    .map(|kind| (config.pool(kind).count, config.pool(kind).buffer_len))
}

fn planned(shape: &Shape, warm: bool) -> [u32; 4] {
    let (_, config, _) = shape.plan(warm).unwrap();
    let volume = config.volume();
    [
        volume.read_ops,
        volume.read_commands,
        u32::from(volume.read_ahead),
        volume.metadata_commands,
    ]
}

fn recovery(shape: &Shape) -> (usize, usize) {
    let (_, config, _) = shape.plan(false).unwrap();
    let recovery = config.volume().recovery;
    (recovery.input_bytes, recovery.output_bytes)
}

fn driven(rig: &mut Sim<'_>) -> (u32, u32) {
    use super::owner::CellRig;
    let disk = rig.driver().unwrap();
    let geometry = disk.geometry();
    let stated = disk
        .attach_facts()
        .map(|facts| facts.identify.transfer().command);
    assert_eq!(stated, Some(geometry.max_transfer));
    rig.stop_driver(disk).unwrap();
    (geometry.queue_depth, geometry.max_transfer)
}

/// The measuring cell's rule for its maintenance pool and the attach shape's function give one count for
/// every shape: over tables from 1 to 40 slots, and from 1 to 20 metadata commands, the cell's
/// `Values::maintenance` equals `AttachShape::maintenance` of the same members. So a cell and a planned owner
/// of one shape hold one maintenance pool. A function that counted the funded read windows, one read length
/// over the buffer, would give 16 where the cell holds 8 at its own table of 8 and buffers of 16,384 bytes. The
/// start form, whose crate holds no attach shape, holds the cell's count of 8 alone.
#[test]
fn the_cell_s_maintenance_rule_and_the_attach_shape_s_function_give_one_count_for_every_shape() {
    super::binding::head_form! {
        for (table_depth, metadata_commands) in
            (1..=40).flat_map(|depth| (1..=20).map(move |m| (depth, m)))
        {
            let cell = Values {
                table_depth,
                metadata_commands,
                ..Values::absent(2)
            };
            let shape = crate::storage::AttachShape {
                read_ops: cell.read_ops,
                read_commands: cell.read_commands,
                read_ahead: cell.read_ahead,
                buffer_bytes: cell.buffer_bytes,
                table_depth: cell.table_depth,
                metadata_commands: cell.metadata_commands,
                write_join: cell.write_join,
            };
            assert_eq!(cell.maintenance(), shape.maintenance(), "{cell:?}");
        }
    }
    assert_eq!(Values::absent(2).maintenance(), 8);
}

/// The arena's and the storage's configuration name the node that the host states for the owner's processor.
/// For node 0 they equal the ones of a shape without a processor, and so do they where the host states no node.
#[test]
fn the_arena_and_the_storage_stand_on_the_node_of_the_owner_s_processor_and_on_node_0_where_none_is_stated()
 {
    let bare = plan().shape;
    let pair = super::owner::cpus_of(crate::storage::CpuSet::current(), Ok(u32::MAX)).unwrap();
    let on = |node| Shape {
        cpus: Some(pair.on(node)),
        ..bare.clone()
    };
    let mask = |node| crate::storage::placement::NodeMask::from_nodes(&[node]).unwrap();
    let placed = |shape: &Shape| {
        let volume = shape.fixture(1 << 20, 4, 8).unwrap();
        (volume.nodes, shape.placement().control_home)
    };
    let far = on(Some(1));
    for pools in [far.pools().unwrap(), far.cell_pools().unwrap()] {
        assert_eq!(*pools.nodes(), mask(1));
    }
    assert_eq!(placed(&far), (mask(1), 1));
    for near in [on(Some(0)), on(None)] {
        assert_eq!(near.pools(), bare.pools());
        assert_eq!(near.cell_pools(), bare.cell_pools());
        assert_eq!(placed(&near), (mask(0), 0));
    }
    let named = |node| (pair.on(node).node(), pair.on(node).memory_node());
    assert_eq!(named(Some(1)), (Some(1), 1));
    assert_eq!(named(None), (None, 0));
    let past = on(Some(u32::MAX)).cell_pools();
    assert_eq!(past, Err(format!("arena: node {}", u32::MAX)));
}

/// The kernel answers for each mapping of a storage that its first page lies on the node of the owner's
/// processor.
#[test]
fn a_storage_s_mappings_lie_on_the_node_that_the_host_states_for_the_owner_s_processor() {
    let shape = Shape {
        cpus: Some(super::owner::cpus().unwrap()),
        ..plan().shape
    };
    let Some(node) = shape.cpus.and_then(|cpus| cpus.node()) else {
        return;
    };
    let storage = shape.storage(false).unwrap();
    let mapped = storage.platform.log().mapped();
    assert!(!mapped.is_empty());
    for (base, _) in mapped {
        let page = std::ptr::NonNull::new(base as *mut u8).unwrap();
        // SAFETY: `storage` holds the live mapping that starts at `page`.
        let answered = unsafe { crate::storage::os::LinuxPlatform.page_node(page) };
        assert_eq!(answered, Ok(node as usize));
    }
}

#[test]
fn an_absent_record_builds_the_plan_and_the_pools_of_a_file_of_the_default_s_values() {
    let absent = plan().shape;
    assert_eq!(absent.record, None);
    let filed = with(&absent, DEFAULT);
    let default = Values {
        read_ops: 2,
        read_commands: 4,
        read_ahead: 0,
        buffer_bytes: 16384,
        table_depth: 8,
        metadata_commands: 1,
        write_join: 0,
        best_fit: false,
        hold_full: false,
        read_buffers: None,
        write_buffers: None,
        read_buffer_bytes: None,
        fills: None,
        gets: None,
        packets: None,
        kept_tails: false,
        shared_tails: false,
        short_removals: false,
        kept_bytes: crate::storage::KeptBytes::NONE,
    };
    assert_eq!((absent.values(), filed.values()), (default, default));
    for warm in [false, true] {
        assert_eq!(planned(&absent, warm), [2, 4, 0, 1]);
        assert_eq!(absent.plan(warm).unwrap(), filed.plan(warm).unwrap());
    }
    let fixture = crate::storage::test_volume_with(1 << 20, 64, 4).recovery;
    assert_eq!(
        recovery(&absent),
        (fixture.input_bytes, fixture.output_bytes)
    );
    assert_eq!(fixture.output_bytes % fixture.input_bytes, 0);
    let today = [(8, 16384), (16, 16384), (1, 16384), (2, 4096)];
    assert_eq!((pools(&absent), pools(&filed)), (today, today));
    let wide = Shape {
        concurrency: 12,
        ..absent.clone()
    };
    assert_eq!(wide.values().read_ops, 12);
    assert_eq!(pools(&wide)[..2], [(16, 16384), (32, 16384)]);
    assert_eq!(queue_depth(TABLE_DEPTH), 10);
    let arena = absent.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, absent.bytes);
    assert_eq!((rig.depth, driven(&mut rig)), (8, (8, 16384)));
    assert_eq!(
        (
            dry_checked(&absent, ENGINE_BUDGET, Arena::Cell),
            dry_checked(&filed, ENGINE_BUDGET, Arena::Cell),
        ),
        (Ok(()), Ok(()))
    );
    let shape = filed.record.as_ref().map(Record::json);
    let mut rendered: serde_json::Value = serde_json::from_str(DEFAULT).unwrap();
    rendered["sha256"] = sha256_of(DEFAULT.as_bytes()).into();
    assert_eq!(shape, Some(rendered));
    let one = Shape {
        concurrency: 1,
        ..absent.clone()
    };
    assert_eq!(one.values().read_ops, 2);
    let ahead = with(&absent, &member(DEFAULT, "read_ahead", "2"));
    assert_eq!(pools(&ahead)[..2], [(10, 16384), (20, 16384)]);
}

#[test]
fn a_record_that_differs_in_every_member_holds_in_the_plan_the_pools_and_io() {
    let absent = plan().shape;
    let wide = with(&absent, WIDE);
    let (was, read) = (absent.values(), wide.values());
    assert!(
        was.read_ops != read.read_ops
            && was.read_commands != read.read_commands
            && was.read_ahead != read.read_ahead
            && was.buffer_bytes != read.buffer_bytes
            && was.table_depth != read.table_depth
            && was.metadata_commands != read.metadata_commands
    );
    for warm in [false, true] {
        assert_eq!(planned(&wide, warm), [5, 6, 2, 2]);
    }
    let (window, decoded) = recovery(&absent);
    assert_eq!(recovery(&wide), (2 * window, 2 * decoded));
    let held = [(19, 32768), (38, 32768), (2, 32768), (2, 4096)];
    assert_eq!(pools(&wide), held);
    let storage = wide.storage(false).unwrap();
    let arena = wide.arena(TestPlatform::heap(4096));
    let io = io_shape(
        &storage,
        &arena,
        read.table_depth,
        super::device::limits().unwrap().commands(),
    );
    let expected = json!({
        "table_depth": 12,
        "queue_depth_requested": 12,
        "read_ops": 5,
        "read_commands": 6,
        "read_ahead": 2,
        "metadata_commands": 2,
        "reservation_commands": 2,
        "buffer_bytes": 32768,
    });
    assert_eq!(io, expected);
    let mut rig = Sim::shaped(&arena, &wide);
    assert_eq!(driven(&mut rig), (12, 32768));
    assert_eq!(dry_checked(&wide, ENGINE_BUDGET, Arena::Cell), Ok(()));
}

#[test]
fn five_phases_over_the_simulated_rig_at_a_read_ahead_of_2_and_6_read_commands_end_whole_and_unrefused()
 {
    let ahead = member(&member(DEFAULT, "read_commands", "6"), "read_ahead", "2");
    let ahead = member(&ahead, "table_depth", "12");
    let four = member(&ahead, "read_ops", "4");
    for (bytes, text, record, concurrency, body, restart) in [
        (
            GOLDEN_WORKLOAD,
            TAPE,
            ahead.as_str(),
            2,
            1048576,
            Opened::Cold,
        ),
        (
            GOLDEN_WORKLOAD,
            TAPE,
            four.as_str(),
            4,
            1048576,
            Opened::Cold,
        ),
        (WARM_WORKLOAD, WARM_TAPE, WIDE, 2, 200000, Opened::Warm),
    ] {
        let (workload, tape) = (Workload::parse(bytes).unwrap(), Tape::parse(text).unwrap());
        let mut plan = workload.plan("made-run-1", 67108864, u64::MAX);
        plan.shape.concurrency = concurrency;
        plan.shape.record = Some(recorded(record));
        let sized = workload.sized(&plan, &tape).unwrap();
        assert_eq!(sized.shape.record, plan.shape.record);
        assert_eq!(
            dry_checked(&sized.shape, ENGINE_BUDGET, Arena::Cell),
            Ok(())
        );
        let ran = run(&sized, &tape);
        assert_eq!(ran.cut, None, "{record}");
        assert!(ran.samples.whole());
        let warm = restart == Opened::Warm;
        assert_eq!((ran.opens[1].open, ran.opens[1].fallback), (restart, !warm));
        let samples = ran.samples.text();
        let rows = samples.lines().filter(|line| line.starts_with('['));
        let rows: Vec<serde_json::Value> =
            rows.map(|row| serde_json::from_str(row).unwrap()).collect();
        let hit = |row: &&serde_json::Value| row[3] == "get" && row[6] == "hit";
        let hits = rows.iter().filter(hit);
        assert!(
            hits.filter(|row| row[5].as_u64() >= Some(body)).count() > 0,
            "{samples}"
        );
        let short = |row: &&serde_json::Value| {
            row[6] == "refused" || row[6] == "error" || row[6] == "mismatched"
        };
        let named = |row: &serde_json::Value| (row[3].clone(), row[4].clone(), row[6].clone());
        let short: Vec<_> = rows.iter().filter(short).map(named).collect();
        let refused = [(json!("fill"), json!(9), json!("refused"))];
        assert_eq!(short, refused[..usize::from(warm)], "{samples}");
    }
}

fn run(plan: &Plan, tape: &Tape) -> super::phases::Ran {
    let scratch = Scratch::new();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = 1_000_000u64;
    five_phases(&mut rig, scratch.path(), plan, tape, || {
        now += 250;
        Some(now)
    })
}

#[test]
fn the_dry_driver_refuses_each_submit_and_reads_as_stopped() {
    use crate::storage::{
        CommandToken, CompletionSink, DeviceRange, DmaRange, RefusalReason, SubmitRefusal,
    };
    let values = plan().shape.values();
    let limits = super::device::limits().unwrap();
    let mut disk = Dry::new(64 << 20, &values, limits).unwrap();
    let geometry = disk.geometry();
    assert_eq!(
        (
            geometry.capacity,
            geometry.max_transfer,
            geometry.queue_depth
        ),
        (64 << 20, 16384, 10)
    );
    assert_eq!(disk.reservation_limits(), Some(limits));
    assert!(disk.attach_facts().is_some());
    let gone = Err(SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    });
    let device = DeviceRange::new(0, 4096).unwrap();
    let mut page = [0u8; 4096];
    let base = std::ptr::NonNull::from(&mut page).cast();
    let memory = DmaRange::new(base, 0, 4096);
    // SAFETY: No reference to `page` lives across the call. `memory` and `device` each hold 4096 bytes, a multiple
    // of the 512-byte block, and `Dry` holds no outstanding token. `Dry` refuses the command, which ends the
    // obligation on `memory` at once.
    let read = unsafe { disk.submit_read(CommandToken::from_raw(1), device, memory) };
    // SAFETY: As for the read above.
    let write = unsafe { disk.submit_write(CommandToken::from_raw(2), device, memory) };
    assert_eq!((read, write), (gone, gone));
    let report = crate::storage::ReservationCommand::Report { not_before: 0 };
    let bytes = limits.report_bytes();
    let reported = DmaRange::new(base, 0, bytes);
    // SAFETY: As for the read above, with `bytes` of `page` for the report.
    let reserved = unsafe { disk.submit_reservation(CommandToken::from_raw(4), report, reported) };
    assert_eq!(reserved, gone);
    let picked = |disk: &mut Dry| {
        let mut out = Vec::with_capacity(4);
        let mut sink = CompletionSink::new(&mut out, 4);
        disk.pick_completions(&mut sink);
        (sink.refused(), out.len())
    };
    assert_eq!(picked(&mut disk), (0, 0));
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    // SAFETY: As for the read above.
    let late = unsafe { disk.submit_read(CommandToken::from_raw(3), device, memory) };
    // SAFETY: As for the report above.
    let after = unsafe { disk.submit_reservation(CommandToken::from_raw(5), report, reported) };
    assert_eq!((late, after), (gone, gone));
    assert_eq!(picked(&mut disk), (0, 0));
    let wide = Dry::new(64 << 20, &recorded(WIDE).values(), limits).unwrap();
    assert_eq!(
        (wide.geometry().max_transfer, wide.geometry().queue_depth),
        (32768, 12)
    );
    let large = recorded(&member(WIDE, "buffer_bytes", "524288")).values();
    let large = Dry::new(64 << 20, &large, limits).unwrap();
    assert_eq!(large.geometry().max_transfer, 256 << 10);
    for dry in [&disk, &wide, &large] {
        let stated = dry
            .attach_facts()
            .map(|facts| facts.identify.transfer().command);
        assert_eq!(stated, Some(dry.geometry().max_transfer));
        assert_eq!(dry.geometry().block_size, 512);
    }
}

fn shaped(scratch: &Scratch) -> (HashMap<String, String>, std::path::PathBuf) {
    let file = scratch.path().join("shape.json");
    (variables_of(scratch), file)
}

fn refused_as(scratch: &Scratch, text: &str) -> Option<String> {
    let (whole, file) = shaped(scratch);
    std::fs::write(&file, text).unwrap();
    refusal(&whole, &[("SHAPE", file.to_str().unwrap())])
}

fn checked_as(scratch: &Scratch, text: &str) -> Shape {
    let (mut whole, file) = shaped(scratch);
    std::fs::write(&file, text).unwrap();
    whole.insert(VARIABLE.to_owned(), file.to_str().unwrap().to_owned());
    let read = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)));
    let read = read.unwrap_or_else(|refused| panic!("{refused}"));
    Shape {
        cpus: None,
        ..read.plan.shape
    }
}

#[test]
fn the_input_check_reads_the_record_onto_the_plan_s_shape() {
    let scratch = Scratch::new();
    let (mut whole, file) = shaped(&scratch);
    let read = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)));
    let read = read.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!((&read.plan.shape.record, &read.shape), (&None, &None));
    std::fs::write(&file, WIDE).unwrap();
    whole.insert(VARIABLE.to_owned(), file.to_str().unwrap().to_owned());
    let read = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)));
    let read = read.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(read.plan.shape.record, Some(recorded(WIDE)));
    assert_eq!(read.shape, Some(recorded(WIDE).json()));
    assert_eq!(read.plan.shape.values().table_depth, 12);
    let padded = format!(" {WIDE}\n");
    std::fs::write(&file, &padded).unwrap();
    let read =
        on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into))).unwrap();
    let shape = read.shape.unwrap();
    assert_eq!(shape["sha256"], sha256_of(padded.as_bytes()));
    assert_ne!(shape["sha256"], sha256_of(WIDE.as_bytes()));
    assert_eq!(read.plan.shape.values(), recorded(WIDE).values());
    std::fs::write(&file, WIDE).unwrap();
    let eight = super::measure_tests::WORKLOAD.replace("\"concurrency\":2", "\"concurrency\":8");
    std::fs::write(scratch.path().join("workload.json"), eight).unwrap();
    let short =
        on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into))).err();
    let below = format!("{REFUSED}: read_ops 5 is below rates.concurrency 8");
    assert_eq!(short, Some(below));
    std::fs::write(&file, member(WIDE, "read_ops", "8")).unwrap();
    let read = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)));
    let read = read.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(planned(&read.plan.shape, false), [8, 6, 2, 2]);
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_record_the_attach_refuses_ends_the_input_check_with_the_product_s_variant() {
    let scratch = Scratch::new();
    let refused = |text: &str| refused_as(&scratch, text);
    let named = |variant: &str| Some(format!("{REFUSED}: {variant}"));
    let built = checked_as(&scratch, DEFAULT);
    let crowded = member(DEFAULT, "metadata_commands", "2");
    assert_eq!(refused(&crowded), named("MetadataCommandsOutOfRange"));
    let over = (MAX_READ_AHEAD + 1).to_string();
    let ahead = member(DEFAULT, "read_ahead", &over);
    assert_eq!(refused(&ahead), named("ReadAheadOutOfRange"));
    let shallow = member(DEFAULT, "table_depth", "7");
    assert_eq!(refused(&shallow), named("BurstAboveDepth"));
    let queue = IO_QUEUE - IO_QUEUE / 4;
    assert_eq!(queue, 192);
    let deep = |depth: u32| member(DEFAULT, "table_depth", &depth.to_string());
    assert_eq!(refused(&deep(queue)), None);
    assert_eq!(refused(&deep(queue + 1)), named("Table"));
    assert_eq!(refused(&deep(u32::from(u16::MAX))), named("Table"));
    let split = member(DEFAULT, "buffer_bytes", "4096");
    assert_eq!(refused(&split), named("ChunkLenNotDividingBuffer"));
    let few = member(DEFAULT, "read_ops", "1");
    let below = format!("{REFUSED}: read_ops 1 is below rates.concurrency 2");
    assert_eq!(refused(&few), Some(below));
    for (name, why) in [
        ("read_ops", "read_ops 0 is below rates.concurrency 2"),
        ("read_commands", "ReadCommandsOutOfRange"),
        ("buffer_bytes", "arena config: ZeroBufferLen(ReadResponse)"),
        ("table_depth", "Table"),
        ("metadata_commands", "ZeroMetadataField"),
    ] {
        assert_eq!(refused(&member(DEFAULT, name, "0")), named(why), "{name}");
    }
    let record = |ops: u64| member(DEFAULT, "read_ops", &ops.to_string());
    let charge = |ops: u64| charged(&with(&built, &record(ops)), Arena::Cell).unwrap() as u64;
    let each = (charge(2000) - charge(1000)) / 1000;
    // The arrays that `read_ops` alone sizes are a part of every charge, and of the growth between two counts.
    let arrays = |ops: u32| crate::storage::warm_cycle::read_arrays(ops) as u64;
    assert!(arrays(1000) > 0 && charge(1000) >= arrays(1000));
    assert!(charge(2000) - charge(1000) >= arrays(2000) - arrays(1000));
    let edge = 1 << 28;
    let (under, over) = (edge / each / 2, edge / each * 3 / 2);
    assert!(charge(under) < edge && charge(over) > edge, "{each}");
    assert_eq!(refused(&record(under)), None);
    let (units, charged_over) = enveloped(refused(&record(over)));
    assert_eq!(units, Some(stop_units(&built).unwrap()));
    assert!(charged_over > edge as usize, "{charged_over}");
    let default = &built;
    let exact = charged(default, Arena::Cell).unwrap();
    assert_eq!(held(default, exact, Arena::Cell), Ok(()));
    assert_eq!(
        held(default, exact - 1, Arena::Cell),
        Err(format!("{REFUSED}: Envelope"))
    );
    let margin = "    let admitted = budget - budget.div_ceil(100);\n";
    assert_eq!(include_str!("shape.rs").matches(margin).count(), 1);
    let (whole, _) = shaped(&scratch);
    let unfiled = |population: u64| {
        let from = "\"volume_gib\":1,\"population_objects\":8,";
        let sizes = format!("\"volume_gib\":1024,\"population_objects\":{population},");
        let workload = super::measure_tests::WORKLOAD;
        assert_eq!(workload.matches(from).count(), 1);
        let file = scratch.path().join("populous.json");
        std::fs::write(&file, workload.replacen(from, &sizes, 1)).unwrap();
        let file = ("WORKLOAD", file.to_str().unwrap());
        refusal(&whole, &[file, ("BYTES", "1099511627776")])
    };
    assert_eq!(unfiled(8), None);
    let (units, populous) = enveloped(unfiled(600_000));
    let stopped = crate::failover::records::slot_units(600_000);
    assert_eq!(units.map(u64::from), Some(stopped));
    assert!(populous > edge as usize, "{populous}");
    let populous = unfiled(1_200_000).expect("a storage past the budget");
    let storage = "KESTRIKE_CELL_WORKLOAD: storage: Envelope(";
    assert!(populous.starts_with(storage), "{populous}");
    let large = member(&record(6000), "buffer_bytes", "2097152");
    let [backing, records] = with(&built, &large).cell_pools().unwrap().charges();
    assert!(records < 1 << 28 && backing > DRY_BACKING);
    let bound =
        format!("the buffer pools take {backing} bytes, above the input check's {DRY_BACKING}");
    assert_eq!(refused(&large), named(&bound));
    let many = member(&record(4_500_000), "buffer_bytes", "4096");
    let [backing, records] = with(&built, &many).cell_pools().unwrap().charges();
    assert!(records > edge as usize && backing > DRY_BACKING);
    let bound = format!("the buffer pools' records take {records} bytes, above {edge}");
    assert_eq!(refused(&many), named(&bound));
    let source = include_str!("shape.rs");
    let order = [
        "    if bookkeeping > ENGINE_BUDGET {\n        return Err(",
        "    if backing > DRY_BACKING {\n        return Err(",
        "    let pools = arena.pools(shape)?;\n    budgeted(&pools)?;\n",
        "    let storage = shape.storage(false)?;\n",
        "    let arena = unbudgeted_arena(&pools, shape.platform())?;\n",
    ];
    let at = order.map(|line| (source.matches(line).count(), source.find(line)));
    assert!(at.iter().all(|at| at.0 == 1) && at.is_sorted(), "{at:?}");
    let half = member(DEFAULT, "buffer_bytes", "524288");
    let quarter = member(DEFAULT, "buffer_bytes", "262144");
    let bytes_for = |text: &str| charged(&with(&built, text), Arena::Cell);
    let (half_bytes, quarter_bytes) = (bytes_for(&half), bytes_for(&quarter));
    assert!(half_bytes.is_ok());
    assert_eq!(half_bytes, quarter_bytes);
    let window = crate::storage::checkpoint::READ_LEN as usize;
    assert_eq!(recovery(&with(&built, &half)), (window, 24 * window));
    assert_eq!(refused(&half), None);
    let overflow = named("read_ops, read_ahead: the buffer pools");
    assert_eq!(refused(&record(u64::from(u32::MAX))), overflow);
    let (whole, file) = shaped(&scratch);
    std::fs::write(&file, shallow).unwrap();
    let unpinned = [("SHAPE", file.to_str().unwrap()), ("TOOLS", "/nonexistent")];
    assert_eq!(refusal(&whole, &unpinned), named("BurstAboveDepth"));
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_read_ahead_of_4_is_admitted_exactly_where_the_build_s_cap_is_4_or_more() {
    let scratch = Scratch::new();
    let four = member(DEFAULT, "read_ahead", "4");
    let refused = refused_as(&scratch, &four);
    let expected = (MAX_READ_AHEAD < 4).then(|| format!("{REFUSED}: ReadAheadOutOfRange"));
    assert_eq!(refused, expected);
    let held = with(&plan().shape, &four);
    assert_eq!(
        dry_checked(&held, ENGINE_BUDGET, Arena::Cell).is_ok(),
        MAX_READ_AHEAD >= 4
    );
}

#[test]
fn a_member_at_the_largest_value_of_its_type_reads_that_value_and_one_above_it_is_out_of_range() {
    let largest = r#"{"read_ops":4294967295,"read_commands":4294967295,"read_ahead":255,"buffer_bytes":4294967295,"table_depth":65535,"metadata_commands":4294967295}"#;
    let values = recorded(largest).values();
    assert_eq!(
        (values.read_ops, values.read_commands),
        (u32::MAX, u32::MAX)
    );
    assert_eq!(
        (values.buffer_bytes, values.metadata_commands),
        (u32::MAX, u32::MAX)
    );
    assert_eq!((values.read_ahead, values.table_depth), (u8::MAX, u16::MAX));
    let above = [
        ("read_ops", "4294967296", "4294967295"),
        ("read_commands", "4294967296", "4294967295"),
        ("read_ahead", "256", "255"),
        ("buffer_bytes", "4294967296", "4294967295"),
        ("table_depth", "65536", "65535"),
        ("metadata_commands", "4294967296", "4294967295"),
    ];
    for (name, value, high) in above {
        let refused = Record::parse(member(largest, name, value).as_bytes()).err();
        let why = format!("{name}: is not an integer from 0 to {high}");
        assert!(
            refused.as_ref().is_some_and(|text| text.ends_with(&why)),
            "{name}: {refused:?}"
        );
    }
}

#[test]
fn a_record_s_optional_write_join_reaches_the_plan_and_the_attach_check_and_an_absent_one_reads_zero()
 {
    super::binding::head_form! {
        let scratch = Scratch::new();
        let absent = plan().shape;
        let plain = with(&absent, DEFAULT);
        let joined = with(&absent, &member(DEFAULT, "write_join", "16384"));
        assert_eq!(
            (plain.values().write_join, joined.values().write_join),
            (0, 16384)
        );
        for (shape, join) in [(&plain, 0), (&joined, 16384)] {
            let (_, validated, _) = shape.plan(false).unwrap();
            assert_eq!(validated.volume().write_join, join);
        }
        let json = |shape: &Shape| shape.record.as_ref().map(Record::json).unwrap();
        assert_eq!(json(&plain).get("write_join"), None);
        assert_eq!(json(&joined)["write_join"], 16384);
        assert_eq!(dry_checked(&joined, ENGINE_BUDGET, Arena::Cell), Ok(()));
        let named = Some(format!("{REFUSED}: WriteJoin"));
        for join in ["6144", "20480"] {
            let off = member(DEFAULT, "write_join", join);
            assert_eq!(refused_as(&scratch, &off), named, "{join}");
        }
        let above = Record::parse(member(DEFAULT, "write_join", "4294967296").as_bytes()).err();
        let why = "write_join: is not an integer from 0 to 4294967295";
        assert!(
            above.as_ref().is_some_and(|text| text.ends_with(why)),
            "{above:?}"
        );
        let unknown = Record::parse(member(DEFAULT, "write_joins", "0").as_bytes()).err();
        let why = "write_joins: the key is unknown";
        assert!(
            unknown.as_ref().is_some_and(|text| text.ends_with(why)),
            "{unknown:?}"
        );
    }
}

/// A record's `best_fit` and `hold_full` parse and plan, each by itself, in both forms: a switch that the record states false or leaves out reads false in its values, and its json leaves a false switch out and writes a true one. The plan's volume config holds each switch as the record's values give it, and the record of the kind `ebs` states both, in the head form alone: the start commit's config holds neither switch and its crate no attach shape.
#[test]
fn a_record_s_best_fit_and_hold_full_reach_the_plan_and_the_ebs_kind_s_record_states_both() {
    let absent = plan().shape;
    let fit = member(DEFAULT, "best_fit", "true");
    // A record's text, then its `best_fit` and its `hold_full`. The two differ in three rows, so a switch that took the other's value fails there.
    let rows = [
        (DEFAULT.to_owned(), false, false),
        (member(&fit, "hold_full", "true"), true, true),
        (fit.clone(), true, false),
        (member(DEFAULT, "hold_full", "true"), false, true),
        (member(&fit, "hold_full", "false"), true, false),
    ];
    let json = |shape: &Shape| shape.record.as_ref().map(Record::json).unwrap();
    let shown = |set: bool| set.then_some(&serde_json::Value::Bool(true));
    for (text, best_fit, hold_full) in rows {
        let shape = with(&absent, &text);
        let values = shape.values();
        assert_eq!(values.best_fit, best_fit, "{text}");
        assert_eq!(values.hold_full, hold_full, "{text}");
        let planned = shape.plan(false);
        assert!(planned.is_ok(), "{:?}", planned.as_ref().err());
        super::binding::head_form! {
            let (_, validated, _) = planned.unwrap();
            let volume = validated.volume();
            assert_eq!(volume.best_fit, best_fit, "{text}");
            assert_eq!(volume.hold_full, hold_full, "{text}");
        }
        let record = json(&shape);
        assert_eq!(record.get("best_fit"), shown(best_fit), "{text}");
        assert_eq!(record.get("hold_full"), shown(hold_full), "{text}");
    }
    let number = Record::parse(member(DEFAULT, "best_fit", "1").as_bytes()).err();
    let why = "best_fit: is not a boolean";
    assert!(
        number.as_ref().is_some_and(|text| text.ends_with(why)),
        "{number:?}"
    );
    super::binding::head_form! {
        let rows = [
            ("ebs", (true, true)),
            ("hdd", (false, false)),
            ("nvme", (true, false)),
        ];
        for (kind, row) in rows {
            let values = Record::selected(kind, None).unwrap().expect(kind).values();
            assert_eq!((values.best_fit, values.hold_full), row, "{kind}");
        }
    }
}

#[test]
fn a_record_without_one_of_its_six_members_is_refused_by_that_member_s_name() {
    let names = [
        "read_ops",
        "read_commands",
        "read_ahead",
        "buffer_bytes",
        "table_depth",
        "metadata_commands",
    ];
    for name in names {
        let mut object: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(DEFAULT).unwrap();
        assert!(object.remove(name).is_some());
        let text = serde_json::Value::Object(object).to_string();
        let refused = Record::parse(text.as_bytes()).err().unwrap_or_default();
        let why = format!("{name}: the key is missing");
        assert!(
            refused.starts_with(VARIABLE) && refused.ends_with(&why),
            "{name}: {refused}"
        );
    }
}

/// The input check holds the workload's population against a tenure's payload before it reads the record, so a workload a tenure cannot hold is refused by its own name beside a record the attach refuses.
#[test]
fn a_workload_a_tenure_cannot_hold_is_named_ahead_of_a_record_the_attach_refuses() {
    let scratch = Scratch::new();
    let (whole, file) = shaped(&scratch);
    std::fs::write(&file, member(DEFAULT, "table_depth", "7")).unwrap();
    let shape = ("SHAPE", file.to_str().unwrap());
    assert_eq!(
        refusal(&whole, &[shape]),
        Some(format!("{REFUSED}: BurstAboveDepth"))
    );
    let from = "\"population_objects\":8";
    assert_eq!(super::measure_tests::WORKLOAD.matches(from).count(), 1);
    let heavy = super::measure_tests::WORKLOAD.replacen(from, "\"population_objects\":2000", 1);
    let workload = scratch.path().join("heavy.json");
    std::fs::write(&workload, heavy).unwrap();
    let workload = ("WORKLOAD", workload.to_str().unwrap());
    let broken = scratch.path().join("broken.json");
    std::fs::write(&broken, "[]").unwrap();
    let broken = ("SHAPE", broken.to_str().unwrap());
    let parsed = refusal(&whole, &[broken]).unwrap_or_default();
    assert!(parsed.starts_with(VARIABLE), "{parsed}");
    let unheld = "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 2000 objects";
    for changes in [
        &[workload][..],
        &[workload, shape][..],
        &[workload, broken][..],
    ] {
        let refused = refusal(&whole, changes).unwrap_or_default();
        assert!(refused.starts_with(unheld), "{refused}");
    }
}

#[test]
fn a_malformed_record_is_refused_by_the_variable_s_name_and_its_member() {
    let scratch = Scratch::new();
    let (whole, file) = shaped(&scratch);
    let at = |name: &str| scratch.path().join(name).to_str().unwrap().to_owned();
    let unread = |path: &str, kind: &str| super::inputs_tests::unread("SHAPE", path, kind);
    let relative = Some(format!("{VARIABLE}: shape.json: an absolute path"));
    assert_eq!(refusal(&whole, &[("SHAPE", "shape.json")]), relative);
    let absent = at("absent.json");
    assert_eq!(
        refusal(&whole, &[("SHAPE", &absent)]),
        unread(&absent, "NotFound")
    );
    let dot = at(".");
    assert_eq!(
        refusal(&whole, &[("SHAPE", &dot)]),
        unread(&dot, "InvalidData")
    );
    std::fs::write(&file, DEFAULT).unwrap();
    std::os::unix::fs::symlink(&file, at("link.json")).unwrap();
    let link = at("link.json");
    assert_eq!(
        refusal(&whole, &[("SHAPE", &link)]),
        unread(&link, "FilesystemLoop")
    );
    let padded = format!("{DEFAULT}{}", " ".repeat((1 << 20) + 1 - DEFAULT.len()));
    assert_eq!(
        refused_as(&scratch, &padded),
        unread(file.to_str().unwrap(), "InvalidData")
    );
    let edge = format!("{DEFAULT}{}", " ".repeat((1 << 20) - DEFAULT.len()));
    assert_eq!(refused_as(&scratch, &edge), None);

    let missing = DEFAULT.replace(r#","table_depth":8"#, "");
    let repeated = DEFAULT.replace('}', r#","read_ops":2}"#);
    let cases = [
        ("[]".to_owned(), "is not an object"),
        (
            "{".to_owned(),
            "byte 1: the input ends before a whole value",
        ),
        (missing, "table_depth: the key is missing"),
        (member(DEFAULT, "depth", "8"), "depth: the key is unknown"),
        (repeated, "the key \"read_ops\" repeats"),
        (
            member(DEFAULT, "read_ops", "2.0"),
            "read_ops: is not an integer from 0 to 4294967295",
        ),
        (
            member(DEFAULT, "read_commands", "\"4\""),
            "read_commands: is not an integer from 0 to 4294967295",
        ),
        (
            member(DEFAULT, "metadata_commands", "-1"),
            "metadata_commands: is not an integer from 0 to 4294967295",
        ),
        (
            member(DEFAULT, "read_ahead", "256"),
            "read_ahead: is not an integer from 0 to 255",
        ),
        (
            member(DEFAULT, "table_depth", "65536"),
            "table_depth: is not an integer from 0 to 65535",
        ),
        (
            member(DEFAULT, "buffer_bytes", "4294967296"),
            "buffer_bytes: is not an integer from 0 to 4294967295",
        ),
    ];
    for (text, why) in cases {
        let refused = refused_as(&scratch, &text).unwrap_or_default();
        let prefixed = refused.strip_prefix(&format!("{VARIABLE}: "));
        assert!(
            prefixed.is_some_and(|rest| rest.ends_with(why)),
            "{text}: {refused}"
        );
    }
    assert!(!scratch.path().join("state").exists());
    std::fs::create_dir(scratch.path().join("state")).unwrap();
    let inside = at("state/cell-record");
    std::fs::write(&inside, DEFAULT).unwrap();
    assert_eq!(
        refusal(&whole, &[("SHAPE", &inside)]),
        super::inputs_tests::kept("SHAPE", &inside)
    );
    assert_eq!(std::fs::read(&inside).unwrap(), DEFAULT.as_bytes());
    let plain = at("state/shape.json");
    std::fs::write(&plain, DEFAULT).unwrap();
    assert_eq!(refusal(&whole, &[("SHAPE", &plain)]), None);
    let empty = Some(format!("{VARIABLE}: : an absolute path"));
    assert_eq!(refusal(&whole, &[("SHAPE", "")]), empty);
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let odd = [scratch.path().as_os_str().as_bytes(), b"/odd-\xff.json"].concat();
    let odd = std::ffi::OsString::from_vec(odd);
    let lossy = odd.to_string_lossy().into_owned();
    for path in [std::path::Path::new(&odd), std::path::Path::new(&lossy)] {
        std::fs::write(path, DEFAULT).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), DEFAULT.as_bytes());
    }
    assert_eq!(refusal(&whole, &[("SHAPE", &lossy)]), None);
    let raw = |asked: &str| match asked == VARIABLE {
        true => Some(odd.clone()),
        false => whole.get(asked).cloned().map(Into::into),
    };
    let torn = Some(format!("{VARIABLE}: {lossy}: a value in UTF-8"));
    assert_eq!(on_low_cpus(|| cell_checked(&raw).err()), torn);
    for name in whole.keys() {
        let empty = |asked: &str| match asked == name {
            true => Some(std::ffi::OsString::new()),
            false => whole.get(asked).cloned().map(Into::into),
        };
        let short = name.strip_prefix("KESTRIKE_CELL_").unwrap();
        let row = EMPTIED.iter().find(|(listed, _)| *listed == short);
        let (_, rule) = row.expect("a variable of the usage text");
        let rule = rule.expect("a required variable's rule");
        let refused = format!("{name}: : {rule}");
        assert_eq!(on_low_cpus(|| cell_checked(&empty).err()), Some(refused));
    }
}

#[test]
fn every_record_of_the_command_states_the_shape_read_or_null() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let shape = recorded(WIDE).json();
    let expected = json!({
        "sha256": sha256_of(WIDE.as_bytes()),
        "read_ops": 5,
        "read_commands": 6,
        "read_ahead": 2,
        "buffer_bytes": 32768,
        "table_depth": 12,
        "metadata_commands": 2,
    });
    assert_eq!(shape, expected);
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let shaped = Provenance {
        shape: Some(shape.clone()),
        ..provenance()
    };
    let unbound = Err("bind: Posture".to_owned());
    let end = ended((&inputs, "made"), unbound, released(), judge, shaped);
    assert_eq!(
        (&end.record["shape"], &end.record["form"]),
        (&shape, &1.into())
    );
    assert_eq!(end.record.get("io"), Some(&serde_json::Value::Null));
    let tape = Err("tape".to_owned());
    let end = ended((&inputs, "made"), tape, released(), judge, provenance());
    assert_eq!(end.record.get("shape"), Some(&serde_json::Value::Null));
}

#[test]
fn the_record_line_with_a_shape_stays_within_4096_bytes_whatever_a_step_reports() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = super::measure_tests::whole(&scratch);
    let wide = with(&plan().shape, WIDE);
    let storage = wide.storage(false).unwrap();
    let arena = wide.arena(TestPlatform::heap(4096));
    let long = "\u{1}".repeat(40_000);
    let noted = Provenance {
        io: Some(io_shape(&storage, &arena, 12, 2)),
        shape: wide.record.as_ref().map(Record::json),
        limit_reached: true,
        unstopped: true,
        teardown: Some(long.clone()),
        ..provenance()
    };
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let cut = Err(long.clone());
    let end = ended(
        (&inputs, "made"),
        cut,
        Err(long.clone()),
        unstarted,
        noted.clone(),
    );
    let line = format!("RECORD {}", end.record);
    assert!(line.len() <= 4096, "{}", line.len());
    let judged = Provenance {
        limit_reached: false,
        unstopped: false,
        teardown: None,
        ..noted
    };
    let judge = || Err(super::measure_tests::unjudged(long.clone()));
    let end = ended((&inputs, "made"), Ok(&ran), Ok(long.clone()), judge, judged);
    assert!(end.record["shape"].is_object() && end.record["judge"].is_string());
    let line = format!("RECORD {}", end.record);
    assert!(line.len() <= 4096, "{}", line.len());
}

#[test]
fn the_usage_text_names_the_variable_its_members_the_refusal_and_the_key() {
    let words = [
        VARIABLE,
        REFUSED,
        "read_ops",
        "read_commands",
        "read_ahead",
        "buffer_bytes",
        "table_depth",
        "metadata_commands",
        "under shape",
        "a command table of 8",
        "an absolute path in UTF-8",
        "refuses pool backing over 32 GiB before creating storage or the heap arena",
        "before calling the product's attach checks.",
        "records take more than 2^28 bytes",
        "charges the warm attach of the restart",
        "again behind each turn's deliveries",
        "The get asks once more for each chunk whose grant merged into a kept grant, up to read_ahead grants ahead.",
        "A shape has a warm guard where the bitmaps a\nwarm load keeps take at most 2^26 bytes: 8 bytes for each 64 key slots, one more than the keys, and 8 for each 64\nof the payload's 4096-byte units, the payload being KESTRIKE_CELL_BYTES less its metadata prefix, each count rounded up\nto a multiple of 64; a tenure of such a shape can open warm.",
        "The input check runs the build's attach checks on the selected shape, the default one included, with this\nharness's reservation limits, a heap arena and no device.",
        "a shape those checks refuse (a table_depth below 8",
        "above the 192 commands that the pinned driver's default\nI/O queue of 256 entries holds (Table)",
        "for this and each other KESTRIKE_CELL variable",
        "Zeroing checks the live driver's grant against the shape's table depth ahead of its first write, a\ngrant below it cut as `table DepthExceedsDevice`, then its own four-command table, the device transfer limit for\nits writes, and the persistence profile and prefix area. Each volume attach checks that depth against the live\ngrant again and checks the plan against the device's transfer and atomic-write geometry, starting with the\nload's first open after zeroing. A\nrefusal at zeroing before the load ends the run with exit 1 and its cut but no open entry; a refusal at open\nends it with exit 1, its cut and that open's entry.",
        "a dry\ncharge that leaves under one hundredth of a tenure's attach budget (Envelope",
    ];
    for word in words {
        assert!(USAGE.contains(word), "{word}");
    }
    let folded = USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(ENGINE_BUDGET.is_power_of_two());
    let budget = format!("2^{} bytes", ENGINE_BUDGET.trailing_zeros());
    for sentence in [
        format!("The attach budget is {budget}, and 2^30 bytes for a workload of the kind nvme; a build of the start commit's form holds {budget} for every kind."),
        "The clean stop charges the checkpoint it wrote, by the function the input check charges with, ahead of the restart, against that attach budget, before the stop writes or publishes anything".to_owned(),
        "cuts the run at that stop with `warm-envelope` and the refusal named, ahead of the restart's first reading, and emits no MEASURE line".to_owned(),
        "A clean stop publishes cell-owner-scope, one line that holds the run, the cycle, KESTRIKE_CELL_BYTES and the SHA-256 of the owner line, ahead of the owner file cell-owner.".to_owned(),
        "For an owner file that is not canonical or names another device, an open goes on to a cold attach and removes the file ahead of it.".to_owned(),
        "An open refuses a canonical owner file naming this device whose cell-owner-scope is absent or not canonical (owner-unbound), cannot be read (owner-file) or names another digest, run, cycle or byte count (owner-scope), with nothing attached, the owner file kept and cell-owner-scope kept where it stands.".to_owned(),
        "The run zeroes ahead of its serve stretch and its refill, and each zeroing removes the owner file, so a measured run meets no such file.".to_owned(),
        "No exercise command zeroes: there such a file stands until the operator empties the state directory.".to_owned(),
        "A run whose RECORD holds `unstopped` ended with a driver's stop unproven, an arena registration that failed with its error retained or a registration's undo that failed, or found the stop mark of such a run of this boot".to_owned(),
    ] {
        assert!(folded.contains(&sentence), "{sentence}");
    }
    let first = folded.find("warm guard").unwrap();
    assert!(folded[first..].starts_with("warm guard where the bitmaps"));
    let sized = |keys: u64, units: u64| {
        let keyed = Shape {
            keys,
            ..plan().shape
        };
        let prefix = keyed.layout().unwrap().units;
        assert!(prefix > 0);
        Shape {
            bytes: (prefix + units) * IO_UNIT as u64,
            ..keyed
        }
    };
    for (keys, slot_words) in [(63, 1), (64, 2), ((1 << 20) - 1, 1 << 14)] {
        let edge = ((1 << 23) - slot_words) * 64;
        assert_eq!(sized(keys, edge).guard(), Ok(Some(1 << 26)), "{keys}");
        assert_eq!(sized(keys, edge + 1).guard(), Ok(None), "{keys}");
        let off = |shape: Shape| Shape {
            bytes: shape.bytes + IO_UNIT as u64 - 1,
            ..shape
        };
        let refused = Err("bytes: off the unit".to_owned());
        assert_eq!(off(sized(keys, edge)).guard(), refused, "{keys}");
        assert_eq!(off(sized(keys, edge - 1)).guard(), refused, "{keys}");
    }
    let owner = include_str!("owner.rs");
    assert_eq!(
        owner
            .matches("const GUARD_LIMIT: usize = 1 << 26;\n")
            .count(),
        1
    );
    let body = &owner[owner.find("    pub(crate) fn guard(&self)").unwrap()..];
    let body = &body[..body.find("\n    }\n").unwrap()];
    let guard = [
        "        let slots = self.keys.checked_add(1).ok_or(\"keys: past u64\")?;\n",
        "        let words = slots.div_ceil(64) + (payload / IO_UNIT).div_ceil(64) as u64;\n",
        "            .and_then(|words| words.checked_mul(8));\n",
        "        Ok(guard.filter(|&guard| guard <= GUARD_LIMIT))",
    ];
    for line in guard {
        assert_eq!(body.matches(line).count(), 1, "{line}");
    }
    let ops = include_str!("ops.rs");
    let merged = "if let (Ok(Grant::Merged), Some(reading)) = (granted, reading) {\n                        reading.ahead =\n                            (reading.ahead.saturating_add(1)).min(self.storage.read_ahead);\n";
    assert_eq!(ops.matches(merged).count(), 1);
}

#[test]
fn the_device_rig_takes_the_shape_s_depth_for_its_queue_its_attach_and_io() {
    let (measure, device) = (include_str!("measure.rs"), include_str!("device.rs"));
    let carried = [
        (
            measure,
            "        depth: of.shape.values().table_depth,\n        tick: of.shape.tick(),\n        bounded: of.shape.bounded(),\n        budget: ENGINE_BUDGET,\n",
        ),
        (
            measure,
            "                        bench.under(budget).bounded(),\n",
        ),
        (
            measure,
            "        shape,\n        cpus,\n        generator: serde_json::Value::Null,\n        hugepages,\n    };\n    let mut now",
        ),
        (
            device,
            "            depth: self.depth,\n            tick: self.tick,\n            bounded: self.bounded,\n            budget: self.budget,\n",
        ),
        (
            device,
            "    pub(crate) fn under(&mut self, budget: usize) -> &mut Self {\n        self.budget = budget;\n        self\n",
        ),
        (
            device,
            "            table_depth: self.depth,\n            tick: self.tick,\n            budget: self.budget,\n",
        ),
        (
            device,
            "            run: self.run.clone(),\n            cycle: self.cycle,\n",
        ),
        (device, "        (&self.run, self.cycle)\n"),
        (
            measure,
            "        run: of.scope.0.to_owned(),\n        cycle: of.scope.1,\n",
        ),
        (
            measure,
            "                    scope: (&inputs.run, inputs.cycle),\n",
        ),
        (
            include_str!("commands.rs"),
            "        run: base.run.clone(),\n        cycle: base.cycle,\n",
        ),
        (
            device,
            "        let config = asked(self.depth, self.lock);\n",
        ),
        (
            device,
            "        let Planner {\n            table_depth,\n            tick,\n            budget,\n        } = self.planner();\n",
        ),
        (
            device,
            "io_shape(storage, self.arena, table_depth, reserved)",
        ),
        (
            device,
            "            authority,\n            table_depth,\n            tick,\n            &mut budget,",
        ),
    ];
    for (source, line) in carried {
        assert_eq!(source.matches(line).count(), 1, "{line}");
    }
}

#[test]
fn the_dry_charge_of_a_shape_with_a_warm_guard_holds_the_warm_plan_s_recovery_limits() {
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::{ServingAuthority, Volume};
    let big = Shape {
        bytes: 1 << 30,
        ..with(&plan().shape, DEFAULT)
    };
    let guard = big.guard().unwrap().unwrap();
    assert!(guard > recovery(&big).0, "{guard}");
    let (values, limits) = (big.values(), super::device::limits().unwrap());
    let arena = big.arena(TestPlatform::heap(4096));
    let cold = Volume::attach_charge(
        &big.storage(false).unwrap(),
        &arena,
        &Dry::new(big.bytes, &values, limits).unwrap(),
        &*ScriptedClock::trusted(),
        &ServingAuthority::fixture_limits(limits),
        values.table_depth,
        super::super::TICK,
    );
    let units = stop_units(&big).unwrap();
    let (cold, bare, warm) = (
        cold.unwrap(),
        charge_of(&big, None),
        charge_of(&big, Some(units)),
    );
    assert!(cold < bare && bare < warm, "{cold} {bare} {warm}");
    assert_eq!(charged(&big, Arena::Cell), Ok(warm));
    assert_eq!(held(&big, warm, Arena::Cell), Ok(()));
    assert_eq!(
        held(&big, warm - 1, Arena::Cell),
        Err(format!("{REFUSED}: Envelope"))
    );
    let vast = Shape {
        bytes: 1 << 42,
        ..with(&plan().shape, DEFAULT)
    };
    assert_eq!(vast.guard(), Ok(None));
    let (values, arena) = (vast.values(), vast.cell_arena(TestPlatform::heap(4096)));
    let cold = Volume::attach_charge(
        &vast.storage(false).unwrap(),
        &arena,
        &Dry::new(vast.bytes, &values, limits).unwrap(),
        &*ScriptedClock::trusted(),
        &ServingAuthority::fixture_limits(limits),
        values.table_depth,
        super::super::TICK,
    );
    assert_eq!(charged(&vast, Arena::Cell).ok(), cold.ok());
    assert!(charged(&vast, Arena::Cell).is_ok());
}

fn charges_of(shape: &Shape, units: &[Option<u32>]) -> Vec<usize> {
    charges_over(shape, &shape.cell_arena(TestPlatform::heap(4096)), units)
}

fn charges_over(
    shape: &Shape,
    arena: &crate::storage::BufferArena<TestPlatform>,
    units: &[Option<u32>],
) -> Vec<usize> {
    use crate::failover::records::{Ancestry, NamedCheckpoint, ShardRecord};
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::volume_fixture::fenced;
    use crate::storage::warm_cycle::warmed;
    use crate::storage::{ServingAuthority, Volume, WarmSource};
    let (values, limits) = (shape.values(), super::device::limits().unwrap());
    let storage = shape.storage(true).unwrap();
    let disk = Dry::new(shape.bytes, &values, limits).unwrap();
    let charge = |units: &Option<u32>| {
        let mut authority = ServingAuthority::fixture_limits(limits);
        if let Some(units) = *units {
            let record = ShardRecord {
                shard: authority.session().shard(),
                generation: authority.session().generation(),
                checkpoint: Some(NamedCheckpoint {
                    units,
                    ..NamedCheckpoint::default()
                }),
                cut: 0,
                ancestry: Ancestry::default(),
                ..crate::storage::store_tests::record()
            };
            let layout = shape.admitted().unwrap();
            let source = WarmSource::new(&record, layout, authority.session(), &fenced(&[]));
            authority = warmed(authority, source.unwrap());
        }
        let charge = Volume::attach_charge(
            &storage,
            arena,
            &disk,
            &*ScriptedClock::trusted(),
            &authority,
            values.table_depth,
            super::super::TICK,
        );
        charge.unwrap()
    };
    units.iter().map(charge).collect()
}

fn charge_of(shape: &Shape, units: Option<u32>) -> usize {
    charges_of(shape, &[units])[0]
}

#[test]
fn the_dry_charge_is_the_attach_charge_over_the_arena_its_run_builds() {
    let big = Shape {
        bytes: 1 << 30,
        ..with(&plan().shape, DEFAULT)
    };
    assert!(big.guard().unwrap().is_some());
    let units = Some(stop_units(&big).unwrap());
    let cell = charge_of(&big, units);
    let stand = big.arena(TestPlatform::heap(4096));
    let stand = charges_over(&big, &stand, &[units])[0];
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    assert!(stand <= cell, "{stand} and {cell}");
    assert_eq!(stand < cell, head_form, "premise: {stand} and {cell}");
    assert_eq!(charged(&big, Arena::Cell), Ok(cell));
    assert_eq!(charged(&big, Arena::Stand), Ok(stand));
    assert_eq!(held(&big, stand, Arena::Stand), Ok(()));
    let over = Err(format!("{REFUSED}: Envelope"));
    assert_eq!(held(&big, stand - 1, Arena::Stand), over);
    assert_eq!(held(&big, cell - 1, Arena::Cell), over);
    assert_eq!(held(&big, stand, Arena::Cell).is_err(), head_form);
}

#[test]
fn the_dry_charge_of_a_shape_with_a_warm_guard_holds_the_warm_source_of_its_clean_stop() {
    let default = with(&plan().shape, DEFAULT);
    let wide = Shape {
        bytes: 1 << 30,
        keys: 4096,
        ..with(&plan().shape, WIDE)
    };
    let record = |ops: usize| member(DEFAULT, "read_ops", &ops.to_string());
    let scratch = Scratch::new();
    let built = checked_as(&scratch, DEFAULT);
    assert!(built.guard().unwrap().is_some());
    let bare = |ops: usize| charge_of(&with(&built, &record(ops)), None);
    let envelope = charge_of(&built, Some(1)) - charge_of(&built, None);
    // The slot sets charge whole words of 64 bits. Sample whole words and keep the
    // fractional bytes per operation until the final division, before probing adjacent counts.
    const STEP: usize = 1024;
    let base = bare(STEP);
    let growth = bare(2 * STEP) - base;
    let band_middle = ENGINE_BUDGET - envelope / 2;
    let mut ops = STEP + (band_middle - base) * STEP / growth;
    while bare(ops) > band_middle {
        ops -= 1;
    }
    while bare(ops + 1) <= band_middle {
        ops += 1;
    }
    let candidate = with(&built, &record(ops));
    let (cold, warm) = (charge_of(&candidate, None), charge_of(&candidate, Some(1)));
    assert!(
        cold <= ENGINE_BUDGET && warm > ENGINE_BUDGET,
        "{cold} {warm}"
    );
    let (units, over) = enveloped(refused_as(&scratch, &record(ops)));
    assert_eq!(units, Some(stop_units(&candidate).unwrap()));
    assert!(over >= warm, "{over} {warm}");
    assert!(!scratch.path().join("state").exists());
    for shape in [&default, &wide] {
        assert!(shape.guard().unwrap().is_some());
        let slot = shape.admitted().unwrap().slot_units;
        let units: Vec<Option<u32>> = (1..=slot).map(Some).collect();
        let charges = charges_of(shape, &units);
        assert!(slot > 1 && charges.is_sorted(), "{charges:?}");
        let stop = stop_units(shape).unwrap();
        let modeled = u64::from(stop) == crate::failover::records::slot_units(shape.keys);
        assert!(modeled && (1..=slot).contains(&stop), "{stop} of {slot}");
        assert_eq!(charged(shape, Arena::Cell), Ok(charges[stop as usize - 1]));
        assert!(charge_of(shape, None) < charges[0]);
    }
    let stop = stop_units(&wide).unwrap() as usize;
    let charges = charges_of(&wide, &[Some(1), Some(stop as u32)]);
    assert!(stop > 1 && charges[0] < charges[1], "{stop}: {charges:?}");
}

pub(crate) fn enveloped(refusal: Option<String>) -> (Option<u32>, usize) {
    let refusal = refusal.expect("a refusal");
    let admitted = ENGINE_BUDGET - ENGINE_BUDGET.div_ceil(100);
    let head = format!("{REFUSED}: Envelope: ");
    let tail = format!(
        " bytes, and the input check admits {admitted} of the attach budget's {ENGINE_BUDGET}"
    );
    let figures = (refusal.strip_prefix(&head)).and_then(|rest| rest.strip_suffix(&tail));
    let (attach, charge) = figures
        .and_then(|figures| figures.split_once(" charges "))
        .unwrap_or_else(|| panic!("{refusal}"));
    let warm = "the warm attach behind a clean stop's checkpoint of ";
    let units = match attach {
        "the cold attach" => None,
        attach => {
            let units = (attach.strip_prefix(warm)).and_then(|rest| rest.strip_suffix(" units"));
            let units = units.unwrap_or_else(|| panic!("{refusal}"));
            Some(units.parse().unwrap_or_else(|_| panic!("{refusal}")))
        }
    };
    let charge: usize = charge.parse().unwrap_or_else(|_| panic!("{refusal}"));
    assert!(charge > admitted, "{refusal}");
    (units, charge)
}

fn committed(kind: &str) -> Option<Shape> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let targets = root.join("verification/measurement/targets");
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        let absent = std::fs::symlink_metadata(&targets)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        assert!(absent, "the start tree holds no targets directory");
        return None;
    }
    let path = targets.join(format!("workload-{kind}.json"));
    let workload = Workload::parse(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(workload.kind, kind);
    Some(workload.plan(kind, workload.volume_bytes(), 1).shape)
}

#[test]
fn the_input_check_refuses_a_record_where_its_clean_stop_leaves_under_a_hundredth_of_the_budget() {
    let (Some(nvme), Some(ebs), Some(hdd)) =
        (committed("nvme"), committed("ebs"), committed("hdd"))
    else {
        return;
    };
    let admitted = ENGINE_BUDGET - ENGINE_BUDGET.div_ceil(100);
    let stop = |shape: &Shape| charge_of(shape, Some(stop_units(shape).unwrap()));
    for (kind, shape) in [("nvme", &nvme), ("ebs", &ebs)] {
        assert_eq!(shape.record, None, "{kind}");
        assert_eq!(
            dry_checked(shape, ENGINE_BUDGET, Arena::Cell),
            Ok(()),
            "{kind}"
        );
        let added = Shape {
            keys: shape.keys + 22_500,
            ..shape.clone()
        };
        assert!(stop_units(&added) > stop_units(shape), "{kind}");
        assert!(stop(&added) > stop(shape), "{kind}");
        assert_eq!(
            dry_checked(&added, ENGINE_BUDGET, Arena::Cell),
            Ok(()),
            "{kind}"
        );
    }
    let narrow = r#"{"read_ops":8,"read_commands":16,"read_ahead":1,"buffer_bytes":131072,"table_depth":24,"metadata_commands":1}"#;
    let narrow = with(&nvme, narrow);
    assert_eq!(narrow.keys, 600_000);
    assert_eq!(dry_checked(&narrow, ENGINE_BUDGET, Arena::Cell), Ok(()));
    let narrow = (1..=16)
        .map(|steps| Shape {
            keys: narrow.keys + steps * 50_000,
            ..narrow.clone()
        })
        .find(|shape| stop(shape) > admitted)
        .expect("a population whose clean stop passes the admitted bytes");
    assert!(charge_of(&narrow, Some(1)) <= admitted);
    let (units, charge) = enveloped(dry_checked(&narrow, ENGINE_BUDGET, Arena::Cell).err());
    assert_eq!((units, charge), (stop_units(&narrow).ok(), stop(&narrow)));
    let wide = r#"{"read_ops":8,"read_commands":4,"read_ahead":0,"buffer_bytes":262144,"table_depth":8,"metadata_commands":1}"#;
    let keyed = |keys: u64| Shape {
        keys,
        ..with(&hdd, wide)
    };
    let issued = keyed(420_000);
    let fits = stop(&issued) <= admitted;
    assert_eq!(
        dry_checked(&issued, ENGINE_BUDGET, Arena::Cell).is_ok(),
        fits
    );
    let step = 2_000;
    let first = (1..=400)
        .map(|steps| keyed(420_000 + steps * step))
        .find(|shape| stop(shape) > admitted)
        .expect("a population whose clean stop passes the admitted bytes");
    let charge = stop(&first);
    assert!(
        charge <= ENGINE_BUDGET,
        "premise: {charge} is inside the budget"
    );
    assert!(charge_of(&first, Some(1)) <= admitted);
    assert_eq!(held(&first, ENGINE_BUDGET, Arena::Cell), Ok(()));
    let refused = enveloped(dry_checked(&first, ENGINE_BUDGET, Arena::Cell).err());
    assert_eq!(refused, (stop_units(&first).ok(), charge));
    let below = keyed(first.keys - step);
    assert!(stop(&below) <= admitted);
    assert_eq!(dry_checked(&below, ENGINE_BUDGET, Arena::Cell), Ok(()));
}

#[test]
fn nvme_and_hdd_admit_the_record_of_131072_byte_buffers_that_each_other_kind_refuses() {
    let Some(nvme) = committed("nvme") else {
        return;
    };
    let record = r#"{"read_ops":8,"read_commands":16,"read_ahead":1,"buffer_bytes":131072,"table_depth":24,"metadata_commands":1}"#;
    let at_population = with(&nvme, record);
    let sized = Shape {
        keys: at_population.keys + 22_500,
        ..at_population.clone()
    };
    assert_eq!(
        (at_population.keys, stop_units(&at_population)),
        (600_000, Ok(14_636))
    );
    let stop = |shape: &Shape| charge_of(shape, Some(stop_units(shape).unwrap()));
    let own = super::binding::attach_budget("nvme");
    assert_eq!((own, super::binding::attach_budget("hdd")), (1 << 30, own));
    let others = ["ebs", "io2", "io2-served"];
    for shape in [&at_population, &sized] {
        let keys = shape.keys;
        assert_eq!(dry_checked(shape, own, Arena::Cell), Ok(()), "{keys}");
        for kind in others {
            let budget = super::binding::attach_budget(kind);
            let checked = dry_checked(shape, budget, Arena::Cell);
            assert_eq!(checked, Ok(()), "{kind} at {keys}");
        }
    }
    let lesser = ENGINE_BUDGET - ENGINE_BUDGET.div_ceil(100);
    let populous = (1..=16)
        .map(|steps| Shape {
            keys: at_population.keys + steps * 50_000,
            ..at_population.clone()
        })
        .find(|shape| stop(shape) > lesser)
        .expect("a population whose clean stop passes the bytes admitted of 2^28");
    let sized = Shape {
        keys: populous.keys + 22_500,
        ..populous.clone()
    };
    let figures = " bytes, and the input check admits 265751101 of the attach budget's 268435456";
    for shape in [&populous, &sized] {
        let keys = shape.keys;
        assert_eq!(dry_checked(shape, own, Arena::Cell), Ok(()), "{keys}");
        for kind in others {
            let budget = super::binding::attach_budget(kind);
            let refusal = dry_checked(shape, budget, Arena::Cell).unwrap_err();
            assert!(refusal.ends_with(figures), "{kind} at {keys}: {refusal}");
            let read = enveloped(Some(refusal));
            let charged = (stop_units(shape).ok(), stop(shape));
            assert_eq!(read, charged, "{kind} at {keys}");
        }
    }
    let charge = stop(&sized);
    let fitting = (charge..)
        .find(|budget| budget - budget.div_ceil(100) >= charge)
        .unwrap();
    assert_eq!(dry_checked(&sized, fitting, Arena::Cell), Ok(()));
    let short = fitting - 1;
    let refusal = dry_checked(&sized, short, Arena::Cell).unwrap_err();
    let admitted = short - short.div_ceil(100);
    assert_eq!(admitted, charge - 1, "{short}");
    let figures = format!(
        " charges {charge} bytes, and the input check admits {admitted} of the attach budget's {short}"
    );
    assert!(refusal.ends_with(&figures), "{refusal}");
}

/// The start and head configurations use the same `ebs` shape for the budget check.
fn ebs_shape() -> Shape {
    let classes = [(48, 8192), (48, 15_743), (48, 241_011), (0, 8076)];
    let stated = Shape {
        bytes: 64 << 30,
        keys: 600_000,
        classes: classes
            .map(|(metadata, body)| super::ops::Class { metadata, body })
            .to_vec(),
        concurrency: 8,
        record: None,
        cpus: None,
    };
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return stated;
    }
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../verification/measurement/targets/workload-ebs.json"
    );
    let workload = Workload::parse(&std::fs::read(path).unwrap()).unwrap();
    let planned = workload.plan("ebs", workload.volume_bytes(), 1).shape;
    assert_eq!(planned, stated, "the workload file plans the stated shape");
    planned
}

/// What the input check answers a record with at one count of keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Admitted,
    Away,
}

/// The variables that state one record that the measure command lays.
type Stated = &'static [(&'static str, &'static str)];

/// The records that the measure command lays for a run of the tracked `ebs` workload that names no shape file, each by the variables that state it, with the answers that the input check gives it at the population and at a sized plan under the kind's attach budget as it stands. Each record's charge at a sized plan is above what the check admits of that budget, so the kind has no run that passes until the budget or the records change.
const EBS_LAID: [(Stated, [Answer; 2]); 5] = [
    (&[("CLASS", "baseline")], [Answer::Admitted, Answer::Away]),
    (
        &[("CLASS", "characterization")],
        [Answer::Admitted, Answer::Away],
    ),
    (
        &[
            ("VOLUME_IOPS", "7500"),
            ("VOLUME_BYTES_PER_SEC", "23855104"),
        ],
        [Answer::Admitted, Answer::Away],
    ),
    (
        &[
            ("VOLUME_IOPS", "16000"),
            ("VOLUME_BYTES_PER_SEC", "4194304000"),
        ],
        [Answer::Admitted, Answer::Away],
    ),
    (
        &[
            ("VOLUME_IOPS", "64000"),
            ("VOLUME_BYTES_PER_SEC", "4194304000"),
        ],
        [Answer::Away, Answer::Away],
    ),
];

/// For the kind's tracked workload, each record that the measure command lays is answered at the population and at the sized plan of each of the five seeds as [`EBS_LAID`] states, by the charge that the command's own check computes under `attach_budget("ebs")`, and the command ends its input check with the check's line for the first count of keys that is turned away. The case states no charge and no budget by hand: a change of the kind's attach budget, or of what the product charges, that turns an answer fails it.
#[test]
fn the_ebs_workload_s_warm_charge_of_each_record_the_measure_lays_is_answered_at_the_population_and_at_each_seed_s_sized_plan()
 {
    let shape = ebs_shape();
    let layout = shape.admitted().unwrap();
    let population = shape.keys;
    let units = crate::failover::records::slot_units(population);
    let units = u32::try_from(units).unwrap();
    assert!(units < layout.slot_units, "{layout:?}");
    let Some(bytes) = tracked("ebs") else {
        // The start commit's crate selects no shape, so its measure lays the plan's own shape for a run that names no record.
        let charge = charge_of(&shape, Some(units));
        assert!(
            charge <= ENGINE_BUDGET,
            "{charge} bytes charged for {population} objects"
        );
        assert_eq!(
            charge, 249_382_188,
            "the start commit's charge for {population} objects"
        );
        return;
    };
    // Each record is read from a run on fewer keys, where the check admits every one, and charged at the tracked counts of keys.
    let fewer = populated(&bytes, 400_000);
    let (_few, small, _) = taped_run(fewer.as_bytes(), FRESH[0].0, 0);
    let records = EBS_LAID.map(|(stated, _)| {
        let read = laid(&small, stated).unwrap_or_else(|refused| panic!("{stated:?}: {refused}"));
        Shape {
            keys: population,
            ..read.plan.storing()
        }
    });
    let answered = |record: &Shape, keys: u64| match checked_at(record, keys) {
        Ok(()) => Answer::Admitted,
        Err(refused) => {
            assert!(refused.starts_with("shape-record: Envelope: "), "{refused}");
            Answer::Away
        }
    };
    for (seed, fresh) in FRESH {
        let (_scratch, whole, _) = taped_run(&bytes, seed, fresh);
        let grown = population + fresh;
        for ((stated, today), record) in EBS_LAID.iter().zip(&records) {
            let named = format!("seed {seed}, {stated:?}");
            let answers = [population, grown].map(|keys| answered(record, keys));
            assert_eq!(&answers, today, "{named}");
            let said = match answers {
                [Answer::Away, _] => checked_at(record, population),
                [Answer::Admitted, Answer::Away] => Err(away_at(record, grown)),
                [Answer::Admitted, Answer::Admitted] => Ok(()),
            };
            assert_eq!(laid(&whole, stated).map(drop), said, "{named}");
        }
    }
    // Charges from `main` at `ebe317850439` set the regression ceiling for each tested population on the default shape.
    let shape = with(&shape, DEFAULT);
    let base = [
        (1, 179_571_278),
        (256_000, 209_352_108),
        (420_000, 228_433_108),
        (600_000, 249_378_796),
        (763_789, 268_431_495),
    ];
    let units = base.map(|(objects, _)| {
        Some(u32::try_from(crate::failover::records::slot_units(objects)).unwrap())
    });
    for ((objects, base), charge) in base.into_iter().zip(charges_of(&shape, &units)) {
        assert!(
            charge <= base && charge <= ENGINE_BUDGET,
            "{charge} bytes charged for {objects} objects beside {base} on main at ebe317850439"
        );
    }
}

#[test]
fn a_slot_of_3_to_10_named_units_on_the_ebs_layout_is_charged_within_main_s_figure() {
    let shape = with(&ebs_shape(), DEFAULT);
    let named: Vec<Option<u32>> = (3..=10).map(Some).collect();
    let charges = charges_of(&shape, &named);
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        let start = [
            179_574_136,
            179_578_746,
            179_583_996,
            179_588_607,
            179_593_217,
            179_597_827,
            179_603_077,
            179_607_688,
        ];
        assert_eq!(
            charges, start,
            "the start commit's charges for 3 to 10 named units"
        );
        return;
    }
    let main = [
        179_575_888,
        179_580_498,
        179_585_748,
        179_590_359,
        179_594_969,
        179_599_579,
        179_604_829,
        179_609_440,
    ];
    for ((units, main), charge) in (3..).zip(main).zip(charges) {
        assert!(
            charge <= main,
            "{charge} bytes charged for {units} named units beside {main} on main at ebe317850439"
        );
    }
}

/// The bytes of the tracked workload file of `kind`, and `None` in a tree of the start form, which holds no targets.
fn tracked(kind: &str) -> Option<Vec<u8>> {
    committed(kind)?;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join(format!(
        "verification/measurement/targets/workload-{kind}.json"
    ));
    Some(std::fs::read(path).unwrap())
}

/// The text of a tape of the workload `bytes` for `seed`: each load row fills its key in class 0, the first `fresh` rows of the open section read the next new key each and its other rows key 0, and each row of the saturation reads key 0.
fn tape_of(bytes: &[u8], seed: u64, fresh: u64) -> String {
    use std::fmt::Write as _;
    let workload = Workload::parse(bytes).unwrap();
    let [population, open, _] = workload.tape_rows();
    let rate = workload.plan("tape", workload.volume_bytes(), 1).rate;
    assert!(fresh <= open, "premise: a new key takes an open row");
    let (kind, digest) = (&workload.kind, sha256_of(bytes));
    let mut tape = String::new();
    let header = format!(
        "{{\"form\":1,\"kind\":\"{kind}\",\"seed\":{seed},\"workload_sha256\":\"{digest}\"}}"
    );
    writeln!(
        tape,
        "{header}\n{{\"section\":\"load\",\"rows\":{population}}}"
    )
    .unwrap();
    for key in 0..population {
        writeln!(tape, "[null,\"fill\",{key},0,1]").unwrap();
    }
    writeln!(
        tape,
        "{{\"section\":\"open\",\"rows\":{open},\"rate\":{rate}}}"
    )
    .unwrap();
    for row in 0..open {
        let due = u128::from(row) * 1_000_000 / u128::from(rate);
        let key = if row < fresh { population + row } else { 0 };
        writeln!(tape, "[{due},\"get\",{key},0,1]").unwrap();
    }
    writeln!(tape, "{{\"section\":\"saturation\",\"rows\":{population}}}").unwrap();
    for _ in 0..population {
        writeln!(tape, "[null,\"get\",0,0,1]").unwrap();
    }
    tape
}

/// The variables of a run of the workload `bytes` at `seed` whose tools are a stand-in that runs `body`, which a case gives as the shell text that prints the tape, and the log of the stand-in's calls.
fn standing_in(
    scratch: &Scratch,
    bytes: &[u8],
    seed: u64,
    body: &str,
) -> (HashMap<String, String>, std::path::PathBuf) {
    let mut whole = variables_of(scratch);
    let workload = Workload::parse(bytes).unwrap();
    std::fs::write(scratch.path().join("workload.json"), bytes).unwrap();
    let set = |whole: &mut HashMap<String, String>, name: &str, value: String| {
        whole.insert(format!("KESTRIKE_CELL_{name}"), value);
    };
    set(&mut whole, "BYTES", workload.volume_bytes().to_string());
    set(&mut whole, "SEED", seed.to_string());
    let top = std::path::PathBuf::from(&whole["KESTRIKE_CELL_TOP"]);
    std::fs::create_dir_all(top.parent().unwrap()).unwrap();
    let words = scratch.path().join("words");
    let logged = super::measure_tests::shell_word(&words);
    let script = format!("#!/bin/sh\nprintf '%s\\000' \"$#\" \"$@\" >> {logged}\n{body}\n");
    std::fs::write(&top, script).unwrap();
    (whole, words)
}

/// The input check's answer for `whole` with `changes` laid over it.
fn laid(
    whole: &HashMap<String, String>,
    changes: &[(&str, &str)],
) -> Result<super::measure::Checked, String> {
    let changed = super::inputs_tests::given(whole, changes);
    on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)))
}

/// The new keys that the tape of each seed of the tracked `ebs` workload reads in its open section, as the tree's tools draw them for that file's rate, steady span and miss share. A run's sized plan holds the population and its seed's new keys.
const FRESH: [(u64, u64); 5] = [
    (1, 17_860),
    (2, 18_050),
    (3, 18_311),
    (4, 18_014),
    (5, 17_616),
];

/// The scratch, the variables and the stand-in's log of a run of the workload `bytes` whose tools print a tape of `fresh` new keys for `seed`.
fn taped_run(
    bytes: &[u8],
    seed: u64,
    fresh: u64,
) -> (Scratch, HashMap<String, String>, std::path::PathBuf) {
    let scratch = Scratch::new();
    let tape = scratch.path().join("tape");
    std::fs::write(&tape, tape_of(bytes, seed, fresh)).unwrap();
    let printed = format!("cat {}", super::measure_tests::shell_word(&tape));
    let (whole, words) = standing_in(&scratch, bytes, seed, &printed);
    (scratch, whole, words)
}

/// The words that the input check hands the tools for the tape of `whole`'s run, once.
fn asked_once(whole: &HashMap<String, String>, words: &std::path::Path) {
    let calls = super::measure_tests::invocations(words);
    let (workload, seed) = (
        &whole["KESTRIKE_CELL_WORKLOAD"],
        &whole["KESTRIKE_CELL_SEED"],
    );
    let handed = [
        "measure-tape",
        "tape",
        "--workload",
        workload,
        "--seed",
        seed,
    ];
    assert_eq!(calls, [handed.map(str::to_owned).to_vec()]);
}

/// The input check's answer for `shape` at `keys` keys under the attach budget of the kind `ebs`.
fn checked_at(shape: &Shape, keys: u64) -> Result<(), String> {
    let budget = super::binding::attach_budget("ebs");
    dry_checked(
        &Shape {
            keys,
            ..shape.clone()
        },
        budget,
        Arena::Cell,
    )
}

/// The line by which the input check turns `shape` away at `sized` keys: the charge at the sized plan, the charge at the shape's own keys and the bytes that the check admits of the attach budget of the kind `ebs`, the budget less a hundredth.
fn away_at(shape: &Shape, sized: u64) -> String {
    let budget = super::binding::attach_budget("ebs");
    let admitted = budget - budget.div_ceil(100);
    let said = |keys: u64| {
        let shape = Shape {
            keys,
            ..shape.clone()
        };
        let units = stop_units(&shape).unwrap();
        let charge = charged(&shape, Arena::Cell).unwrap();
        format!(
            "the warm attach behind a clean stop's checkpoint of {units} units charges {charge} bytes"
        )
    };
    format!(
        "shape-record: Envelope: at the sized plan's {sized} keys {}, at the population's {} keys {}, and the input check admits {admitted} of the attach budget's {budget}",
        said(sized),
        shape.keys,
        said(shape.keys)
    )
}

/// The text of the workload `bytes` with a population of `objects` in the place of the tracked 600,000.
fn populated(bytes: &[u8], objects: u64) -> String {
    let text = std::str::from_utf8(bytes).unwrap();
    let tracked = "\"population_objects\": 600000";
    assert_eq!(text.matches(tracked).count(), 1, "premise");
    text.replace(tracked, &format!("\"population_objects\": {objects}"))
}

/// The input check reads the sized plan of a run of the kind `ebs` that names no shape file from the tape that the tools print for the run's seed. A record that it admits at the population and turns away at the sized plan ends the check there, ahead of the bind, in one line with both charges and the bytes admitted, for the record of no stated rate and for one of stated rates alike. On fewer keys the check admits the same record at both and the run goes on. A check that read the population alone would pass each run on to a bind that the check behind it ends.
#[test]
fn a_run_of_the_kind_ebs_that_the_check_turns_away_at_its_sized_plan_ends_the_input_check_with_both_charges()
 {
    let Some(bytes) = tracked("ebs") else {
        return;
    };
    let (seed, fresh) = FRESH[0];
    let four = [("CLASS", "characterization")];
    let rates = [
        ("VOLUME_IOPS", "7500"),
        ("VOLUME_BYTES_PER_SEC", "23855104"),
    ];
    let fewer = populated(&bytes, 400_000);
    let (_few, small, asked) = taped_run(fewer.as_bytes(), seed, fresh);
    let (_scratch, whole, words) = taped_run(&bytes, seed, fresh);
    for stated in [&four[..], &rates[..]] {
        let read = laid(&small, stated).unwrap_or_else(|refused| panic!("{refused}"));
        let stored = read.plan.storing();
        assert_eq!(stored.keys, 400_000, "premise");
        assert_eq!(checked_at(&stored, 400_000 + fresh), Ok(()));
        let tracked = Shape {
            keys: 600_000,
            ..stored
        };
        assert_eq!(checked_at(&tracked, 600_000), Ok(()), "premise");
        let refused = laid(&whole, stated).err();
        assert_eq!(refused, Some(away_at(&tracked, 600_000 + fresh)));
    }
    let calls = super::measure_tests::invocations(&asked);
    assert_eq!(calls.len(), 2, "one tape for each run on fewer keys");
    let calls = super::measure_tests::invocations(&words);
    assert_eq!(calls.len(), 2, "one tape for each run on the tracked keys");
    std::fs::remove_file(&words).unwrap();
    assert!(laid(&whole, &four).is_err());
    asked_once(&whole, &words);
}

/// The record that the product selects for an `ebs` volume of no stated rate states as many receive buffers as a sealed class holds fills in flight, and the attach asks one more. The command lays that record with a receive buffer for each fill in flight and one more, so a `baseline` run that names no shape file and states no rates passes the input check; it changes no other member, and a class that holds fewer fills keeps the plan's count.
#[test]
fn a_baseline_run_of_the_kind_ebs_with_no_rates_holds_a_receive_buffer_for_each_fill_in_flight_and_one_more()
 {
    let Some(bytes) = tracked("ebs") else {
        return;
    };
    let product = Record::selected("ebs", None).unwrap().unwrap().values();
    let (_scratch, whole, _) = taped_run(&bytes, 1, 0);
    let sealed = [("CLASS", "baseline")];
    let read = laid(&whole, &sealed).unwrap_or_else(|refused| panic!("{refused}"));
    let fills = read.plan.fills.unwrap_or(read.plan.shape.concurrency);
    let values = read.plan.storing().values();
    assert_eq!((fills, product.write_buffers), (8, Some(8)), "premise");
    assert_eq!(values.write_buffers, Some(fills + 1));
    let kept = Values {
        write_buffers: product.write_buffers,
        ..values
    };
    assert_eq!(kept, product, "no other member of the record changes");
    let four = laid(&whole, &[("CLASS", "characterization")]).unwrap();
    assert_eq!(four.plan.fills, Some(4), "premise: the plan's PUTs");
    let values = four.plan.shape.record.as_ref().unwrap().values();
    assert_eq!(values, product, "the product's record, whole");
}

/// A named shape file is laid as the file states it and the input check asks the tools for no tape on its account: it reads such a record at the population alone, as it did, and the check behind the bind reads the sized plan. The same run with no file is turned away in the input check.
#[test]
fn a_named_shape_file_is_laid_as_it_is_and_asks_the_tools_for_no_tape() {
    let Some(bytes) = tracked("ebs") else {
        return;
    };
    let named = r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1}"#;
    let (seed, fresh) = FRESH[0];
    let (scratch, whole, words) = taped_run(&bytes, seed, fresh);
    let file = scratch.path().join("shape.json");
    std::fs::write(&file, named).unwrap();
    let read = laid(&whole, &[("SHAPE", file.to_str().unwrap())]).unwrap();
    assert_eq!(read.plan.shape.record, Some(recorded(named)));
    assert_eq!(read.shape, Some(recorded(named).json()));
    assert!(!words.exists(), "a named record asks the tools for no tape");
    let sized = checked_at(&read.plan.storing(), 600_000 + fresh);
    assert!(
        sized.is_err_and(|refused| refused.starts_with("shape-record: Envelope: ")),
        "premise: the file's record is away at the sized plan"
    );
    let own = laid(&whole, &[("CLASS", "characterization")]).err();
    let own = own.expect("the selected record is away at the sized plan");
    let sizing = format!(
        "shape-record: Envelope: at the sized plan's {} keys ",
        600_000 + fresh
    );
    assert!(own.starts_with(&sizing), "{own}");
}

/// The tape of the input check is held to the checks of the tape behind the bind. Where the tools end above 0, or print a tape of another seed, the input check sizes nothing: it lays the record as the product selects it and reads it at the population, as it did, and the run meets the tape's refusal behind the bind.
#[test]
fn a_tape_that_the_tools_refuse_leaves_the_input_check_at_the_population_and_the_record_as_the_product_selects_it()
 {
    let Some(bytes) = tracked("ebs") else {
        return;
    };
    let product = Record::selected("ebs", None).unwrap().unwrap().values();
    let four = [("CLASS", "characterization")];
    let (seed, fresh) = FRESH[0];
    let scratch = Scratch::new();
    let other = scratch.path().join("other");
    std::fs::write(&other, tape_of(&bytes, seed + 1, fresh)).unwrap();
    let printed = format!("cat {}", super::measure_tests::shell_word(&other));
    for body in ["exit 1", printed.as_str()] {
        let (whole, words) = standing_in(&scratch, &bytes, seed, body);
        let read = laid(&whole, &four).unwrap_or_else(|refused| panic!("{body}: {refused}"));
        asked_once(&whole, &words);
        std::fs::remove_file(&words).unwrap();
        let record = read.plan.shape.record.as_ref().unwrap();
        assert_eq!(record.values(), product, "{body}");
        assert_eq!(checked_at(&read.plan.storing(), 600_000), Ok(()), "{body}");
    }
}

/// A run of another kind is laid what it was laid: the record that the product selects for `nvme` and for `hdd`, and none for `io2`. Its input check asks the tools for no tape.
#[test]
fn a_run_of_the_kinds_nvme_hdd_and_io2_is_laid_the_record_that_the_product_selects_and_asks_for_no_tape()
 {
    for kind in ["nvme", "hdd", "io2"] {
        let Some(bytes) = tracked(kind) else {
            return;
        };
        let seed = Workload::parse(&bytes).unwrap().seeds[0];
        let scratch = Scratch::new();
        let (whole, words) = standing_in(&scratch, &bytes, seed, "exit 1");
        let read = laid(&whole, &[]).unwrap_or_else(|refused| panic!("{kind}: {refused}"));
        let selected = Record::selected(kind, None).unwrap();
        let values = |record: &Record| record.values();
        assert_eq!(
            read.plan.shape.record.as_ref().map(values),
            selected.as_ref().map(values),
            "{kind}"
        );
        assert_eq!(selected.is_some(), kind != "io2", "{kind}");
        assert!(!words.exists(), "{kind}: no tape is asked for");
    }
}
