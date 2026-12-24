use std::collections::HashMap;

use serde_json::json;

use super::device::{io_shape, requested};
use super::inputs::{USAGE, Workload};
use super::inputs_tests::{admitted as variables_of, refusal};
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
    dry_checked, held,
};
use super::sim::Sim;
use super::tape::Tape;
use super::tools::sha256_of;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{Disk, IO_UNIT, MAX_READ_AHEAD, PoolKind, QuiesceStatus};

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
    assert_eq!(requested(TABLE_DEPTH).queue_depth, 10);
    let arena = absent.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, absent.bytes);
    assert_eq!((rig.depth, driven(&mut rig)), (8, (8, 16384)));
    assert_eq!(
        (
            dry_checked(&absent, Arena::Cell),
            dry_checked(&filed, Arena::Cell),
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
    assert_eq!(dry_checked(&wide, Arena::Cell), Ok(()));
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
        assert_eq!(dry_checked(&sized.shape, Arena::Cell), Ok(()));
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
    assert_eq!(refused(&record(over)), named("Envelope"));
    let default = &built;
    let exact = charged(default, Arena::Cell).unwrap();
    assert_eq!(held(default, exact, Arena::Cell), Ok(()));
    assert_eq!(
        held(default, exact - 1, Arena::Cell),
        Err(format!("{REFUSED}: Envelope"))
    );
    assert!(include_str!("shape.rs").contains("    held(shape, shape.attach_budget(), arena)\n"));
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
    assert_eq!(unfiled(600_000), named("Envelope"));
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
        "    let storage = shape.storage(warm)?;\n",
        "    let arena = unbudgeted_arena(&pools, TestPlatform::heap(PAGE))?;\n",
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
    assert_eq!(dry_checked(&held, Arena::Cell).is_ok(), MAX_READ_AHEAD >= 4);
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
        assert_eq!(dry_checked(&joined, Arena::Cell), Ok(()));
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
    let named = Some(VARIABLE.to_owned());
    assert_eq!(refusal(&whole, &[("SHAPE", "shape.json")]), named);
    assert_eq!(refusal(&whole, &[("SHAPE", &at("absent.json"))]), named);
    assert_eq!(refusal(&whole, &[("SHAPE", &at("."))]), named);
    std::fs::write(&file, DEFAULT).unwrap();
    std::os::unix::fs::symlink(&file, at("link.json")).unwrap();
    assert_eq!(refusal(&whole, &[("SHAPE", &at("link.json"))]), named);
    let padded = format!("{DEFAULT}{}", " ".repeat((1 << 20) + 1 - DEFAULT.len()));
    assert_eq!(refused_as(&scratch, &padded), named);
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
    assert_eq!(refusal(&whole, &[("SHAPE", &inside)]), named);
    assert_eq!(std::fs::read(&inside).unwrap(), DEFAULT.as_bytes());
    let plain = at("state/shape.json");
    std::fs::write(&plain, DEFAULT).unwrap();
    assert_eq!(refusal(&whole, &[("SHAPE", &plain)]), None);
    assert_eq!(refusal(&whole, &[("SHAPE", "")]), named);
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
    assert_eq!(on_low_cpus(|| cell_checked(&raw).err()), named);
    for name in whole.keys() {
        let empty = |asked: &str| match asked == name {
            true => Some(std::ffi::OsString::new()),
            false => whole.get(asked).cloned().map(Into::into),
        };
        assert_eq!(
            on_low_cpus(|| cell_checked(&empty).err()).as_ref(),
            Some(name)
        );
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
        "charges the warm attach at a checkpoint of one unit",
        "again behind each turn's deliveries",
        "The get asks once more for each chunk whose grant merged into a kept grant, up to read_ahead grants ahead.",
        "A shape has a warm guard where the bitmaps a\nwarm load keeps take at most 2^26 bytes: 8 bytes for each 64 key slots, one more than the keys, and 8 for each 64\nof the payload's 4096-byte units, the payload being KESTRIKE_CELL_BYTES less its metadata prefix, each count rounded up\nto a multiple of 64; a tenure of such a shape can open warm.",
        "The input check runs the build's attach checks on the selected shape, the default one included, with this\nharness's reservation limits, a heap arena and no device.",
        "a shape those checks refuse (a table_depth below 8",
        "above the 192 commands that the pinned driver's default\nI/O queue of 256 entries holds (Table)",
        "for this and each other KESTRIKE_CELL variable",
        "Zeroing checks the live driver's grant against the shape's table depth ahead of its first write, a\ngrant below it cut as `table DepthExceedsDevice`, then its own four-command table, the device transfer limit for\nits writes, and the persistence profile and prefix area. Each volume attach checks that depth against the live\ngrant again and checks the plan against the device's transfer and atomic-write geometry, starting with the\nload's first open after zeroing. A\nrefusal at zeroing before the load ends the run with exit 1 and its cut but no open entry; a refusal at open\nends it with exit 1, its cut and that open's entry.",
        "a dry\ncharge above a tenure's attach budget (Envelope): 2^28 bytes, or composition.attach_budget_bytes where the\nworkload file holds a composition.",
    ];
    for word in words {
        assert!(USAGE.contains(word), "{word}");
    }
    let folded = USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(ENGINE_BUDGET.is_power_of_two());
    let budget = format!("2^{} bytes", ENGINE_BUDGET.trailing_zeros());
    for sentence in [
        format!("a dry charge above a tenure's attach budget (Envelope): {budget}, or composition.attach_budget_bytes where the workload file holds a composition."),
        "the checkpoint's further units are charged at the clean stop ahead of the restart, against that attach budget, before the stop writes or publishes anything".to_owned(),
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
        (measure, "        depth: of.shape.values().table_depth,\n"),
        (
            measure,
            "        shape,\n        cpus,\n        generator: serde_json::Value::Null,\n        hugepages,\n    };\n    let mut now",
        ),
        (device, "            depth: self.depth,\n"),
        (
            measure,
            "        depth: of.shape.values().table_depth,\n        budget: of.shape.attach_budget(),\n",
        ),
        (
            device,
            "            depth: self.depth,\n            budget: self.budget,\n",
        ),
        (
            device,
            "            table_depth: self.depth,\n            tick: TICK,\n            budget: self.budget,\n",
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
        (device, "            requested(self.depth),\n"),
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
    let (cold, bare, warm) = (
        cold.unwrap(),
        charge_of(&big, None),
        charge_of(&big, Some(1)),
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
    let (values, arena) = (vast.values(), vast.arena(TestPlatform::heap(4096)));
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
    charges_under(
        shape,
        arena,
        units,
        &crate::storage::volume_fixture::fenced(&[]),
    )
}

fn charges_under(
    shape: &Shape,
    arena: &crate::storage::BufferArena<TestPlatform>,
    units: &[Option<u32>],
    coverage: &crate::storage::cache::coverage::Coverage,
) -> Vec<usize> {
    use crate::failover::records::{Ancestry, NamedCheckpoint, ShardRecord};
    use crate::storage::portable::scripted::ScriptedClock;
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
            let source = WarmSource::new(&record, layout, authority.session(), coverage);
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
    let cell = charge_of(&big, Some(1));
    let stand = big.arena(TestPlatform::heap(4096));
    let stand = charges_over(&big, &stand, &[Some(1)])[0];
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

/// For a shape with a warm guard, the dry charge equals the one-unit warm attach charge, the minimum over `1..=slot_units`. The input check refuses the record with `Envelope` if the bare charge fits `ENGINE_BUDGET` but the one-unit charge exceeds it.
#[test]
fn the_dry_charge_of_a_shape_with_a_warm_guard_holds_a_warm_source_of_one_unit() {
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
    let each = (bare(2000) - bare(1000)) / 1000;
    let ops = 1000 + (ENGINE_BUDGET - envelope / 2 - bare(1000)) / each;
    let candidate = with(&built, &record(ops));
    let (cold, warm) = (charge_of(&candidate, None), charge_of(&candidate, Some(1)));
    assert!(
        cold <= ENGINE_BUDGET && warm > ENGINE_BUDGET,
        "{cold} {warm}"
    );
    let refused = refused_as(&scratch, &record(ops));
    assert_eq!(refused, Some(format!("{REFUSED}: Envelope")));
    assert!(!scratch.path().join("state").exists());
    for shape in [&default, &wide] {
        assert!(shape.guard().unwrap().is_some());
        let slot = shape.admitted().unwrap().slot_units;
        let units: Vec<Option<u32>> = (1..=slot).map(Some).collect();
        let charges = charges_of(shape, &units);
        assert!(slot > 1 && charges.is_sorted(), "{charges:?}");
        assert_eq!(charged(shape, Arena::Cell), Ok(charges[0]));
        assert!(charge_of(shape, None) < charges[0]);
    }
}

#[test]
fn the_ebs_workload_s_warm_charge_at_its_population_holds_within_the_engine_budget() {
    // Matching `binding.rs` and `binding_start.rs` contents identify the start configuration; the `ebs` budget check
    // applies only to the head configuration.
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../verification/measurement/targets/workload-ebs.json"
    );
    let workload = Workload::parse(&std::fs::read(path).unwrap()).unwrap();
    let shape = workload.plan("ebs", workload.volume_bytes(), 1).shape;
    let layout = shape.admitted().unwrap();
    let population = shape.keys;
    let units = crate::failover::records::slot_units(population);
    let units = u32::try_from(units).unwrap();
    assert!(units < layout.slot_units, "{layout:?}");
    let charge = charge_of(&shape, Some(units));
    assert!(
        charge <= ENGINE_BUDGET,
        "{charge} bytes charged for {population} objects"
    );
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
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../verification/measurement/targets/workload-ebs.json"
    );
    let workload = Workload::parse(&std::fs::read(path).unwrap()).unwrap();
    let shape = with(
        &workload.plan("ebs", workload.volume_bytes(), 1).shape,
        DEFAULT,
    );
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
    let named: Vec<Option<u32>> = (3..=10).map(Some).collect();
    for ((units, main), charge) in (3..).zip(main).zip(charges_of(&shape, &named)) {
        assert!(
            charge <= main,
            "{charge} bytes charged for {units} named units beside {main} on main at ebe317850439"
        );
    }
}

const FULL_POPULATION: u64 = 978_469;

fn full(population: u64, composition: Option<(u64, u64)>) -> Shape {
    let text = super::phases_tests::made_full((64, population), 8, composition);
    let workload = Workload::parse(text.as_bytes()).unwrap();
    workload
        .plan("full", workload.volume_bytes(), u64::MAX)
        .shape
}

#[test]
fn a_composition_s_plan_validates_at_the_placeable_ceiling_and_then_at_the_floor_of_its_fills() {
    use super::owner::{Composition, watermarked};
    use crate::storage::{ConfigError, StorageConfig, VolumeWatermarks};
    let shape = full(FULL_POPULATION, Some((531, 1 << 29)));
    let bare = Shape {
        composition: None,
        ..shape.clone()
    };
    let largest = bare.plan(false).unwrap().1.largest_geometry().total_units();
    assert_eq!(largest, 59);
    let marks = VolumeWatermarks {
        low_units: 1 + 8 * largest + 531,
        min_free_slots: 1,
        retired_units: 531,
    };
    for warm in [false, true] {
        let (_, marked, _) = shape.plan(warm).unwrap();
        let (_, unmarked, _) = bare.plan(warm).unwrap();
        assert_eq!(unmarked.volume().maintenance, None, "{warm}");
        assert_eq!(marked.volume().maintenance, Some(marks), "{warm}");
        let mut volume = *marked.volume();
        volume.maintenance = None;
        assert_eq!(volume, *unmarked.volume(), "{warm}");
        assert_eq!(marked.structural_floor(8), Ok(marks.low_units), "{warm}");
    }
    let (_, unmarked, _) = bare.plan(false).unwrap();
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: ENGINE_BUDGET,
        body_cap: 241_011,
        metadata_cap: Some(48),
        lease_limit: 32,
        object_rights: 9,
        reader_limit: 2,
        volume: *unmarked.volume(),
    };
    let ([ceiling, floor], validated) = watermarked(config, 531, 8).unwrap();
    assert_eq!(ceiling, unmarked.placeable_ceiling());
    assert_eq!(floor, marks.low_units);
    assert!(floor < ceiling, "{floor} {ceiling}");
    assert_eq!(validated.volume().maintenance, Some(marks));
    let below = watermarked(config, largest - 1, 8).unwrap_err();
    assert!(
        matches!(below, ConfigError::RetiredUnitsBelowLargest { .. }),
        "{below:?}"
    );
    assert!(watermarked(config, largest, 8).is_ok());
    assert!(watermarked(config, ceiling, 8).is_err());
    let low = Shape {
        composition: Some(Composition {
            retired_units: largest - 1,
            attach_budget: 1 << 29,
        }),
        ..shape
    };
    let refused = low.plan(false).unwrap_err();
    let named = "storage config: RetiredUnitsBelowLargest";
    assert!(refused.starts_with(named), "{refused}");
}

fn stop_charge(shape: &Shape, rows: u64, budget: usize) -> Result<usize, String> {
    use super::owner::OwnerFile;
    use super::shape::{Planner, planned};
    use crate::failover::records::{NamedCheckpoint, slot_units};
    let limits = super::device::limits().unwrap();
    let disk = Dry::new(shape.bytes, &shape.values(), limits)?;
    let named = NamedCheckpoint {
        units: u32::try_from(slot_units(rows)).unwrap(),
        ..NamedCheckpoint::default()
    };
    let file = OwnerFile {
        serial: String::new(),
        session: super::binding::session_at(1, 0).get(),
        captured: crate::storage::warm_cycle::Captured {
            named,
            entries: rows as usize,
        },
        nonce: 0,
    };
    let planner = Planner {
        table_depth: shape.values().table_depth,
        tick: super::super::TICK,
        budget,
    };
    let (pools, layout) = (Arena::Cell.pools(shape)?, shape.admitted()?);
    let session = super::binding::session_at(2, 0);
    planned((planner, &pools), &disk, (shape, layout), &file, session)
}

#[test]
fn a_full_volume_of_978469_objects_is_refused_at_2_to_the_28_and_held_at_the_composition_s_2_to_the_29()
 {
    use super::owner::CellRig;
    let budgets = [1usize << 28, 1 << 29];
    let [small, large] = budgets.map(|budget| full(FULL_POPULATION, Some((531, budget as u64))));
    let bare = Shape {
        composition: None,
        ..large.clone()
    };
    let stated = [&bare, &small, &large].map(Shape::attach_budget);
    assert_eq!(stated, [ENGINE_BUDGET, 1 << 28, 1 << 29]);
    let envelope = Err(format!("{REFUSED}: Envelope"));
    assert_eq!(dry_checked(&bare, Arena::Cell), envelope);
    assert_eq!(dry_checked(&small, Arena::Cell), envelope);
    assert_eq!(dry_checked(&large, Arena::Cell), Ok(()));
    let dry = charged(&large, Arena::Cell).unwrap();
    assert!(dry > 1 << 28 && dry < 1 << 29, "{dry}");
    assert_eq!(charged(&bare, Arena::Cell), Ok(dry));

    let stopped = budgets.map(|budget| stop_charge(&large, FULL_POPULATION, budget));
    assert_eq!(stopped[0], Err("Envelope".to_owned()));
    let whole = stopped[1].clone().unwrap();
    assert!(whole > dry && whole < 1 << 29, "{whole}");

    let text = super::phases_tests::made_full((1, 952), 8, Some((531, 1 << 29)));
    let workload = Workload::parse(text.as_bytes()).unwrap();
    let made = workload.plan("full", 64 << 20, u64::MAX).shape;
    let arena = made.cell_arena(TestPlatform::heap(4096));
    assert_eq!(Sim::shaped(&arena, &made).planner().budget, 1 << 29);
    let plain = Shape {
        composition: None,
        ..made.clone()
    };
    assert_eq!(Sim::shaped(&arena, &plain).planner().budget, ENGINE_BUDGET);
    assert_eq!(Sim::new(&arena, made.bytes).planner().budget, ENGINE_BUDGET);
}

fn history(entries: u64) -> crate::storage::cache::coverage::Coverage {
    use crate::storage::CacheVersion;
    use crate::storage::cache::coverage::{Coverage, Interval, encode_entries};
    let interval = Interval::new(CacheVersion(1), CacheVersion(1)).unwrap();
    let held: Vec<_> = (0..entries)
        .map(|key| (super::ops::key_bytes(key), interval))
        .collect();
    let page = crate::failover::records::CoveragePage {
        entries: encode_entries(&held),
        ..Default::default()
    };
    Coverage::of_pages(std::num::NonZeroU16::MIN, &[page])
}

#[test]
fn a_history_of_one_interval_for_each_key_fits_the_composition_s_budget_beside_the_full_checkpoint()
{
    use crate::failover::records::slot_units;
    let keys = FULL_POPULATION + 18_000;
    let shape = full(keys, Some((531, 1 << 29)));
    let units = [Some(u32::try_from(slot_units(keys)).unwrap())];
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let none = crate::storage::volume_fixture::fenced(&[]);
    let bare = charges_under(&shape, &arena, &units, &none)[0];
    assert_eq!(stop_charge(&shape, keys, 1 << 29), Ok(bare));
    let mut sizes = Vec::new();
    for entries in [3_420, keys] {
        let history = history(entries);
        let heap = history.heap_bytes();
        assert!(heap as u64 >= entries * 48, "{entries}: {heap}");
        let charge = charges_under(&shape, &arena, &units, &history)[0];
        assert_eq!(charge - bare, heap - none.heap_bytes(), "{entries}");
        assert!(charge > 1 << 28 && charge <= 1 << 29, "{entries}: {charge}");
        sizes.push((heap, charge));
    }
    if include_str!("binding.rs") != include_str!("binding_start.rs") {
        assert_eq!(sizes, [(200_713, 403_938_018), (102_760_457, 506_497_762)]);
    }
}
