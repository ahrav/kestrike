use std::collections::HashMap;

use serde_json::json;

use super::device::{io_shape, requested};
use super::inputs::{USAGE, Workload};
use super::inputs_tests::{admitted as variables_of, refusal};
use super::measure::checked;
use super::measure_tests::{inputs, provenance, released};
use super::owner::Shape;
use super::owner_tests::Scratch;
use super::phases::{Plan, five_phases};
use super::phases_tests::{TAPE, plan};
use super::record::{Provenance, Unjudged, ended};
use super::shape::{Dry, REFUSED, Record, TABLE_DEPTH, VARIABLE, Values, admitted};
use super::sim::Sim;
use super::tape::Tape;
use super::tools::sha256_of;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{Disk, MAX_READ_AHEAD, PoolKind, QuiesceStatus};

const DEFAULT: &str = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
const WIDE: &str = r#"{"read_ops":5,"read_commands":6,"read_ahead":2,"buffer_bytes":32768,"table_depth":12,"metadata_commands":2}"#;
const GOLDEN_WORKLOAD: &[u8] =
    include_bytes!("../../../../../../../kestrike-tools/tests/measure/workload.json");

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

fn driven(rig: &mut Sim<'_>) -> (u32, u32) {
    use super::owner::CellRig;
    let disk = rig.driver().unwrap();
    let geometry = disk.geometry();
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
    };
    assert_eq!((absent.values(), filed.values()), (default, default));
    for warm in [false, true] {
        assert_eq!(planned(&absent, warm), [2, 4, 0, 1]);
        assert_eq!(absent.plan(warm).unwrap(), filed.plan(warm).unwrap());
    }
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
    let shape = filed.record.as_ref().map(Record::json);
    assert_eq!(shape.unwrap()["sha256"], sha256_of(DEFAULT.as_bytes()));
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
    let held = [(19, 32768), (38, 32768), (2, 32768), (2, 4096)];
    assert_eq!(pools(&wide), held);
    let storage = wide.storage(false).unwrap();
    let arena = wide.arena(TestPlatform::heap(4096));
    let io = io_shape(&storage, &arena, read.table_depth).unwrap();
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
    let mut rig = Sim::new(&arena, wide.bytes);
    rig.depth = read.table_depth;
    assert_eq!(driven(&mut rig), (12, 32768));
    assert_eq!(admitted(&wide), Ok(()));
}

#[test]
fn five_phases_over_the_simulated_rig_at_a_read_ahead_of_2_and_6_read_commands_end_whole_and_unrefused()
 {
    let workload = Workload::parse(GOLDEN_WORKLOAD).unwrap();
    let tape = Tape::parse(TAPE).unwrap();
    let plan = workload.plan("made-run-1", 67108864, u64::MAX);
    let mut sized = workload.sized(&plan, &tape).unwrap();
    let text = member(&member(DEFAULT, "read_commands", "6"), "read_ahead", "2");
    let text = member(&text, "table_depth", "12");
    sized.shape.record = Some(recorded(&text));
    assert_eq!(admitted(&sized.shape), Ok(()));
    let ran = run(&sized, &tape);
    assert_eq!(ran.cut, None);
    assert!(ran.samples.whole());
    let rows = (ran.samples.text().lines()).filter(|line| line.starts_with('['));
    let rows: Vec<serde_json::Value> = rows.map(|row| serde_json::from_str(row).unwrap()).collect();
    let gets = rows.iter().filter(|row| row[3] == "get");
    let hits = gets
        .filter(|row| row[6] == "hit" && row[5] == 1048576)
        .count();
    assert!(hits > 0, "{}", ran.samples.text());
    assert!(
        rows.iter().all(|row| row[6] != "refused"),
        "{}",
        ran.samples.text()
    );
}

fn run(plan: &Plan, tape: &Tape) -> super::phases::Ran {
    let scratch = Scratch::new();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.depth = plan.shape.values().table_depth;
    let mut now = 1_000_000u64;
    five_phases(&mut rig, scratch.path(), plan, tape, || {
        now += 250;
        Some(now)
    })
}

#[test]
fn the_dry_driver_refuses_each_submit_and_reads_as_stopped() {
    use crate::storage::{CommandToken, CompletionSink, DeviceRange, DmaRange};
    let values = plan().shape.values();
    let limits = super::device::limits().unwrap();
    let mut disk = Dry::new(64 << 20, &values, limits);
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
    let device = DeviceRange::new(0, 4096).unwrap();
    let memory = DmaRange::new(std::ptr::NonNull::dangling(), 0, 4096);
    // SAFETY: `Dry` reads neither range and refuses the command, so the call leaves no obligation on `memory`.
    let read = unsafe { disk.submit_read(CommandToken::from_raw(1), device, memory) };
    // SAFETY: As for the read above.
    let write = unsafe { disk.submit_write(CommandToken::from_raw(2), device, memory) };
    assert!(read.is_err() && write.is_err());
    let mut out = Vec::new();
    disk.pick_completions(&mut CompletionSink::new(&mut out, 4));
    assert!(out.is_empty());
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(admitted(&plan().shape), Ok(()));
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

#[test]
fn the_input_check_reads_the_record_onto_the_plan_s_shape() {
    let scratch = Scratch::new();
    let (mut whole, file) = shaped(&scratch);
    let read = checked(&|name| whole.get(name).cloned()).ok().unwrap();
    assert_eq!(read.plan.shape.record, None);
    std::fs::write(&file, WIDE).unwrap();
    whole.insert(VARIABLE.to_owned(), file.to_str().unwrap().to_owned());
    let read = checked(&|name| whole.get(name).cloned()).ok().unwrap();
    assert_eq!(read.plan.shape.record, Some(recorded(WIDE)));
    assert_eq!(read.plan.shape.values().table_depth, 12);
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_record_the_attach_refuses_ends_the_input_check_with_the_product_s_variant() {
    let scratch = Scratch::new();
    let refused = |text: &str| refused_as(&scratch, text);
    let named = |variant: &str| Some(format!("{REFUSED}: {variant}"));
    assert_eq!(refused(DEFAULT), None);
    let crowded = member(DEFAULT, "metadata_commands", "2");
    assert_eq!(refused(&crowded), named("MetadataCommandsOutOfRange"));
    let over = (MAX_READ_AHEAD + 1).to_string();
    let ahead = member(DEFAULT, "read_ahead", &over);
    assert_eq!(refused(&ahead), named("ReadAheadOutOfRange"));
    let shallow = member(DEFAULT, "table_depth", "7");
    assert_eq!(refused(&shallow), named("BurstAboveDepth"));
    let split = member(DEFAULT, "buffer_bytes", "4096");
    assert_eq!(refused(&split), named("ChunkLenNotDividingBuffer"));
    let few = member(DEFAULT, "read_ops", "1");
    let below = format!("{REFUSED}: read_ops 1 is below rates.concurrency 2");
    assert_eq!(refused(&few), Some(below));
    for name in [
        "read_ops",
        "read_commands",
        "buffer_bytes",
        "table_depth",
        "metadata_commands",
    ] {
        let zero = refused(&member(DEFAULT, name, "0")).unwrap_or_default();
        assert!(zero.starts_with(&format!("{REFUSED}: ")), "{name}: {zero}");
    }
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
    assert_eq!(admitted(&held).is_ok(), MAX_READ_AHEAD >= 4);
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
    let state = at("state/cell-record");
    assert_eq!(refusal(&whole, &[("SHAPE", &state)]), named);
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
    assert!(end.record["io"].is_null());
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
        io: io_shape(&storage, &arena, 12).ok(),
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
    ];
    for word in words {
        assert!(USAGE.contains(word), "{word}");
    }
}
