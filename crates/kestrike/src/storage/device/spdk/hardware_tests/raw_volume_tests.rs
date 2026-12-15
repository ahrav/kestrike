//! The ordinary-lane cases of the raw volume case: its plan and tape readers, the length and offset rules, the row
//! writer, its refusals, and every part run over the scripted driver, whose submits the cases read back.

use std::cell::{Cell, RefCell};

use super::super::super::disk_tests::{SCRIPT, Scripted, facts};
use super::super::super::limits::NamespaceFacts;
use super::{
    PLAN, Plan, Request, Rig, Shape, Stamp, Tape, arena, created, length, names_a_commit, part,
    placed, read_start, run, write_start,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, DeviceGeometry, Disk, PoolKind, SpdkDisk};

/// The plan `measure-raw-pair plan` prints for the fixture workload, byte for byte.
const PLAN_TEXT: &str = "object_bytes 8192 15743 241011 8076
metadata_bytes 48 48 48 0
population_objects 4
volume_gib 1
concurrency 2
steady_s 1
saturation_s 1
raw_flush false
";

/// The tape `measure-tape tape` prints for the fixture workload and its seed 1.
const TAPE_TEXT: &str = r#"{"form":1,"kind":"io2","seed":1,"workload_sha256":"7cd2d8c110261125ac8ec3a340dcc12fca6ec9ec5b0f0d93872228d0a3903759"}
{"section":"load","rows":4}
[null,"fill",0,2,1]
[null,"fill",1,1,1]
[null,"fill",2,1,1]
[null,"fill",3,0,1]
{"section":"open","rows":8,"rate":8}
[0,"get",2,1,1]
[125000,"get",4,3,1]
[250000,"get",2,1,1]
[375000,"get",5,0,1]
[500000,"get",3,0,1]
[625000,"get",3,0,1]
[750000,"get",0,2,1]
[875000,"get",1,1,1]
{"section":"saturation","rows":4}
[null,"get",0,2,1]
[null,"get",3,0,1]
[null,"get",2,1,1]
[null,"get",0,2,1]
"#;

const MEMBERS: &str = r#""kind":"io2","seed":1,"workload_sha256":"7cd2d8c110261125ac8ec3a340dcc12fca6ec9ec5b0f0d93872228d0a3903759""#;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const GIB: u64 = 1 << 30;

fn plan() -> Plan {
    Plan::read(PLAN_TEXT).unwrap()
}

fn tape() -> Tape {
    Tape::read(TAPE_TEXT, 1_000_000).unwrap()
}

fn row(offset_us: u64, key: u64, class: usize) -> Request {
    Request {
        offset_us,
        key,
        class,
    }
}

/// The plan's eight lines read into its figures, and a plan with a line missing, misnamed, doubled or added, a
/// value that is no number, a concurrency of zero or metadata sizes of another count is refused.
#[test]
fn the_plan_reads_its_eight_lines_and_refuses_another_form() {
    let read = plan();
    assert_eq!(read.object_bytes, [8192, 15743, 241_011, 8076]);
    assert_eq!(read.metadata_bytes, [48, 48, 48, 0]);
    assert_eq!(
        (read.population_objects, read.volume_gib, read.concurrency),
        (4, 1, 2)
    );
    assert_eq!(
        (read.steady_s, read.saturation_s, read.raw_flush),
        (1, 1, false)
    );
    let flushed = PLAN_TEXT.replace("raw_flush false", "raw_flush true");
    assert!(Plan::read(&flushed).unwrap().raw_flush);
    let spans = PLAN_TEXT.replace("steady_s 1", "steady_s 7");
    let spans = Plan::read(&spans.replace("saturation_s 1", "saturation_s 9")).unwrap();
    assert_eq!((spans.steady_s, spans.saturation_s), (7, 9));
    let lines: Vec<&str> = PLAN_TEXT.lines().collect();
    for (at, name) in PLAN.iter().enumerate() {
        let mut short = lines.clone();
        short.remove(at);
        assert!(Plan::read(&short.join("\n")).is_err(), "without {name}");
    }
    for (from, to) in [
        ("volume_gib 1", "volume 1"),
        ("concurrency 2", "concurrency 2 2"),
        ("concurrency 2", "concurrency 0"),
        ("steady_s 1", "steady_s one"),
        ("steady_s 1", "steady_s  1"),
        ("raw_flush false", "raw_flush no"),
        ("raw_flush false\n", "raw_flush false\nseeds 1\n"),
        ("metadata_bytes 48 48 48 0", "metadata_bytes 48 48 48"),
        (
            "population_objects 4\nvolume_gib 1",
            "volume_gib 1\npopulation_objects 4",
        ),
    ] {
        assert!(PLAN_TEXT.contains(from), "{from}");
        let changed = PLAN_TEXT.replace(from, to);
        assert!(Plan::read(&changed).is_err(), "{to:?}");
    }
}

/// The tape's three sections read in the tape's order with the header's members kept as written, the open
/// section holds the rows below the steady span alone, and a tape whose header, section opening, row or row count
/// has another form is refused.
#[test]
fn the_tape_keeps_the_open_rows_below_the_steady_span_and_refuses_another_form() {
    let read = tape();
    assert_eq!(read.members, MEMBERS);
    assert_eq!(
        read.load,
        [row(0, 0, 2), row(0, 1, 1), row(0, 2, 1), row(0, 3, 0)]
    );
    assert_eq!(read.open.len(), 8);
    assert_eq!(read.open[1], row(125_000, 4, 3));
    assert_eq!(read.open[7], row(875_000, 1, 1));
    assert_eq!(
        read.saturation,
        [row(0, 0, 2), row(0, 3, 0), row(0, 2, 1), row(0, 0, 2)]
    );
    let half = Tape::read(TAPE_TEXT, 500_000).unwrap();
    assert_eq!(
        half.open,
        [
            row(0, 2, 1),
            row(125_000, 4, 3),
            row(250_000, 2, 1),
            row(375_000, 5, 0)
        ],
        "the rows whose offset lies below half a second"
    );
    assert_eq!((half.load.len(), half.saturation.len()), (4, 4));
    let none = Tape::read(TAPE_TEXT, 0).unwrap();
    assert_eq!(
        (none.load.len(), none.open.len(), none.saturation.len()),
        (4, 0, 4),
        "a steady span of no length keeps the other sections whole"
    );
    let trailed = format!("{TAPE_TEXT}[null,\"get\",0,2,1]\n");
    assert_eq!(
        Tape::read(&trailed, 1_000_000).unwrap_err(),
        "a line stands behind the tape's last section"
    );
    for (from, to) in [
        ("{\"form\":1,", "{\"form\":2,"),
        (
            "{\"section\":\"load\",\"rows\":4}",
            "{\"section\":\"load\",\"rows\":5}",
        ),
        ("{\"section\":\"open\",", "{\"section\":\"steady\","),
        ("[125000,\"get\",4,3,1]", "[125000,\"get\",4]"),
        ("[125000,\"get\",4,3,1]", "[125000,\"get\",four,3,1]"),
        ("[null,\"get\",2,1,1]\n", ""),
    ] {
        assert!(TAPE_TEXT.contains(from), "{from}");
        let changed = TAPE_TEXT.replacen(from, to, 1);
        assert!(Tape::read(&changed, 1_000_000).is_err(), "{to:?}");
    }
}

/// LENGTH: an object's range is its body and metadata bytes rounded up to the device's block, 512 bytes on the
/// scripted volume and 4,096 on a device of that block, and an empty object and a length above `u32` have none.
#[test]
fn an_object_s_range_is_its_bytes_and_metadata_rounded_up_to_the_device_s_block() {
    let read = plan();
    let lengths = |sector: u32| {
        let sizes = read.object_bytes.iter().zip(&read.metadata_bytes);
        sizes
            .map(|(body, metadata)| length(*body, *metadata, sector))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        lengths(512),
        [Some(8704), Some(15_872), Some(241_152), Some(8192)],
        "8,240, 15,791, 241,059 and 8,076 bytes in 512-byte blocks"
    );
    assert_eq!(
        lengths(4096),
        [Some(12_288), Some(16_384), Some(241_664), Some(8192)]
    );
    assert_eq!(
        length(512, 0, 512),
        Some(512),
        "a whole block stays as it is"
    );
    assert_eq!(length(1, 0, 512), Some(512));
    assert_eq!(
        length(511, 1, 512),
        Some(512),
        "the metadata fills the block"
    );
    assert_eq!(length(512, 1, 512), Some(1024));
    assert_eq!(length(0, 0, 512), None, "an empty object has no range");
    assert_eq!(length(u64::from(u32::MAX), 2, 512), None);
    assert_eq!(length(u64::MAX - 600, 2, 512), None);
    assert_eq!(length(u64::MAX, 2, 512), None);
    assert_eq!(length(4096, 0, 0), None, "a device of no block");
}

/// OFFSET: a read starts at the unit its key draws, the same for every read of the key, on a 4,096-byte start that
/// leaves its range inside the span, and the draws reach every start; a write starts at the next free unit and
/// returns to the span's start once its range would pass the span's end.
#[test]
fn a_read_starts_at_its_key_s_unit_inside_the_span_and_a_write_at_the_next_free_start() {
    assert_eq!(read_start(0, 241_152, GIB), 782_897_152);
    assert_eq!(read_start(1, 15_872, GIB), 464_023_552);
    assert_eq!(read_start(2, 15_872, GIB), 1_017_524_224);
    assert_eq!(read_start(3, 8704, GIB), 744_779_776);
    for key in 0..4096 {
        for len in [512, 8704, 241_152, 262_144] {
            let start = read_start(key, len, GIB);
            assert_eq!(start % 4096, 0, "key {key}");
            assert!(start + u64::from(len) <= GIB, "key {key} of {len} bytes");
            assert_eq!(start, read_start(key, len, GIB));
        }
    }
    let mut reached: Vec<u64> = (0..64).map(|key| read_start(key, 4096, 3 * 4096)).collect();
    reached.sort_unstable();
    reached.dedup();
    assert_eq!(reached, [0, 4096, 8192], "every start of a three-unit span");
    assert_eq!(read_start(7, 8192, 8192), 0, "a range of the whole span");
    let mut free = 0;
    let span = 5 * 4096;
    assert_eq!(write_start(&mut free, 8704, span), 0);
    assert_eq!(free, 12_288, "the unit behind 8,704 bytes");
    assert_eq!(write_start(&mut free, 8192, span), 12_288);
    assert_eq!(free, 20_480);
    assert_eq!(write_start(&mut free, 512, span), 0, "the span is used up");
    assert_eq!(write_start(&mut free, 16_384, span), 4096);
    assert_eq!(
        write_start(&mut free, 4096, span),
        0,
        "the span is used up again"
    );
}

fn stamp(start_us: u64, span_us: u32, class: u8, write: bool, failed: bool) -> Stamp {
    Stamp {
        start_us,
        span_us,
        left: 0,
        class,
        write,
        failed,
    }
}

/// The row writer prints a part in the raw samples form byte for byte: an open row is intended at the part's
/// begin plus its tape offset, a rate row at its start, and a failed row reads `error`.
#[test]
fn a_part_is_written_in_the_raw_samples_form_byte_for_byte() {
    let rows = [
        stamp(103, 337, 1, false, false),
        stamp(125_100, 900, 3, true, true),
    ];
    let mut out = Vec::new();
    let open = tape().open;
    part(&mut out, ("open", 0), (100, 126_050), &rows, Some(&open)).unwrap();
    part(&mut out, ("read", 2), (126_060, 126_300), &rows[..1], None).unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":100}
[100,103,440,"read",1,"ok"]
[125100,125100,126000,"write",3,"error"]
{"part":"open","end_us":126050}
{"part":"read","depth":2,"begin_us":126060}
[103,103,440,"read",1,"ok"]
{"part":"read","end_us":126300}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

fn geometry(max_transfer: u32, queue_depth: u32) -> DeviceGeometry {
    DeviceGeometry {
        capacity: GIB,
        max_transfer,
        block_size: 512,
        queue_depth,
    }
}

/// The shape holds each class's range length and the commands of the longest: one where the transfer takes the
/// large object, two at half that transfer, and one for an object of exactly the transfer. FLUSH and the other
/// refusals name their cause before any command: a flushed plan, a geometry the device layer's own check refuses
/// (a block that is no power of two from 512 to 4,096 bytes, a capacity or a transfer below one unit, a queue of
/// no command), named ahead of the shape's own refusals and in that check's words, a span above the validated
/// capacity, a queue below the concurrency's commands, an object of more commands than a row counts, an object
/// that does not fit the span, and a tape row of no class.
#[test]
fn the_shape_counts_the_large_object_s_commands_and_refuses_what_the_driver_cannot_run() {
    let (read, rows) = (plan(), tape());
    let whole = Shape::of(&read, &rows, geometry(256 << 10, 8)).unwrap();
    assert_eq!(whole.lengths, [8704, 15_872, 241_152, 8192]);
    assert_eq!(
        (
            whole.sector,
            whole.transfer,
            whole.span,
            whole.large_commands
        ),
        (512, 256 << 10, GIB, 1)
    );
    let above = Shape::of(&read, &rows, geometry(1 << 20, 8)).unwrap();
    assert_eq!(above.transfer, 256 << 10, "the buffer bounds a command");
    let wider = DeviceGeometry {
        capacity: 2 * GIB,
        ..geometry(256 << 10, 8)
    };
    let wider = Shape::of(&read, &rows, wider).unwrap();
    assert_eq!(wider.span, GIB, "the plan's span of a wider device");
    let split = Shape::of(&read, &rows, geometry(128 << 10, 8)).unwrap();
    assert_eq!((split.transfer, split.large_commands), (128 << 10, 2));
    assert_eq!(
        Shape::of(&read, &rows, geometry(4096, 118))
            .unwrap()
            .large_commands,
        59
    );
    let edged = Plan {
        object_bytes: vec![512, 513, 262_144, 262_145],
        metadata_bytes: vec![0; 4],
        ..plan()
    };
    let edge = Shape::of(&edged, &rows, geometry(256 << 10, 8)).unwrap();
    assert_eq!(edge.lengths, [512, 1024, 262_144, 262_656]);
    assert_eq!(edge.large_commands, 2, "one block above the transfer");
    let exact = Plan {
        object_bytes: vec![512, 513, 262_144, 8192],
        ..edged
    };
    let exact = Shape::of(&exact, &rows, geometry(256 << 10, 8)).unwrap();
    assert_eq!(exact.large_commands, 1, "an object of the transfer");
    let blocks = DeviceGeometry {
        block_size: 4096,
        ..geometry(256 << 10, 8)
    };
    let coarse = Shape::of(&read, &rows, blocks).unwrap();
    assert_eq!(
        (coarse.sector, &coarse.lengths[..]),
        (4096, &[12_288, 16_384, 241_664, 8192][..])
    );
    let refused = |plan: &Plan, tape: &Tape, geometry| Shape::of(plan, tape, geometry).unwrap_err();
    let flushed = Plan {
        raw_flush: true,
        ..plan()
    };
    assert_eq!(
        refused(&flushed, &rows, geometry(256 << 10, 8)),
        "the plan sets raw_flush, and the driver holds no flush command"
    );
    let wide = Plan {
        volume_gib: 2,
        ..plan()
    };
    assert!(refused(&wide, &rows, geometry(256 << 10, 8)).contains("fewer than the plan's 2 GiB"));
    let geometry_refused =
        |refusal: &str| format!("the device layer refuses the volume's geometry: {refusal}");
    for block_size in [0, 256, 520, 8192] {
        let odd = DeviceGeometry {
            block_size,
            ..geometry(256 << 10, 8)
        };
        let named = geometry_refused(&format!("BlockSize {{ block_size: {block_size} }}"));
        assert_eq!(refused(&read, &rows, odd), named);
        // The device layer's refusal stands ahead of the shape's own: the span is above this device as well.
        assert_eq!(refused(&wide, &rows, odd), named);
    }
    assert_eq!(
        refused(&read, &rows, geometry(4095, 8)),
        geometry_refused("ZeroMaxTransfer { max_transfer: 4095 }")
    );
    assert_eq!(
        refused(&read, &rows, geometry(256 << 10, 0)),
        geometry_refused("ZeroQueueDepth")
    );
    let tiny = DeviceGeometry {
        capacity: 4095,
        ..geometry(256 << 10, 8)
    };
    assert_eq!(
        refused(&read, &rows, tiny),
        geometry_refused("ZeroCapacity { capacity: 4095 }")
    );
    let short = DeviceGeometry {
        capacity: GIB - 1,
        ..geometry(256 << 10, 8)
    };
    assert_eq!(
        refused(&read, &rows, short),
        "the device holds 1073737728 bytes, fewer than the plan's 1 GiB",
        "the capacity is the validated one, in whole units"
    );
    let uneven = Shape::of(&read, &rows, geometry(8191, 118)).unwrap();
    assert_eq!(
        uneven.transfer, 4096,
        "the validated transfer, in whole units"
    );
    assert_eq!(
        refused(&read, &rows, geometry(128 << 10, 3)),
        "the driver holds 3 commands, fewer than 2 objects of 2 commands take"
    );
    assert_eq!(
        refused(&read, &rows, geometry(256 << 10, 1)),
        "the driver holds 1 commands, fewer than 2 objects of 1 commands take"
    );
    let long = Plan {
        object_bytes: vec![255 * 4096 + 1, 8192, 8192, 8192],
        metadata_bytes: vec![0; 4],
        ..plan()
    };
    assert_eq!(
        refused(&long, &rows, geometry(4096, 1024)),
        "an object takes 256 commands, more than the 255 a row counts"
    );
    let longest = Plan {
        object_bytes: vec![255 * 4096, 8192, 8192, 8192],
        ..long
    };
    let longest = Shape::of(&longest, &rows, geometry(4096, 1024)).unwrap();
    assert_eq!(longest.large_commands, 255);
    let huge = Plan {
        object_bytes: vec![GIB],
        metadata_bytes: vec![1],
        ..plan()
    };
    assert!(refused(&huge, &rows, geometry(256 << 10, 8)).contains("does not fit the span"));
    let narrow = Plan {
        object_bytes: vec![8192],
        metadata_bytes: vec![48],
        ..plan()
    };
    assert!(refused(&narrow, &rows, geometry(256 << 10, 8)).contains("a row of no class"));
}

/// A clock that reads one millisecond further at each read.
fn stepped() -> impl Fn() -> u64 {
    let now = Cell::new(0);
    move || now.replace(now.get() + 1000)
}

/// A [`stepped`] clock that notes in `seen`, at each read, how many submits the scripted driver has taken and how
/// many callbacks it has run: read `n` returns `n` milliseconds, so entry `n` is what stood at that stamp.
fn witnessed(seen: &RefCell<Vec<(usize, usize)>>) -> impl Fn() -> u64 + '_ {
    let clock = stepped();
    move || {
        let stood = SCRIPT.with_borrow(|script| (script.submits.len(), script.origins.len()));
        seen.borrow_mut().push(stood);
        clock()
    }
}

/// A scripted volume of 1 GiB in 512-byte blocks whose largest transfer is `max_transfer` and whose queue holds
/// eight commands, with the arena of its eight buffers. `case` names the volume's address, one for each case.
fn scripted(
    case: &str,
    max_transfer: u32,
) -> (BufferArena<TestPlatform>, SpdkDisk<'static, Scripted>) {
    SCRIPT.take();
    let arena = arena(TestPlatform::heap(4096), 8);
    let limits = NamespaceFacts {
        max_transfer,
        ..facts()
    };
    let address = format!("scripted:raw-volume-{case}-{max_transfer}");
    let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits.limits(8).unwrap());
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(4096).unwrap());
    drop(probe);
    assert_eq!(disk.geometry().queue_depth, 8);
    (arena, disk)
}

/// Each submit the scripted driver took: its direction, first block and block count.
fn submitted() -> Vec<(bool, u64, u32)> {
    SCRIPT.with_borrow(|script| {
        let command = |submit: &super::super::super::disk_tests::Submitted| {
            (submit.write, submit.lba, submit.count)
        };
        script.submits.iter().map(command).collect()
    })
}

/// Runs the case over the [`scripted`] volume and returns the samples text with each submit.
fn scripted_run(max_transfer: u32) -> (String, Vec<(bool, u64, u32)>) {
    let (arena, mut disk) = scripted("parts", max_transfer);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let mut out = Vec::new();
    // A steady span of another length than the rate parts' second: the tape is read for its own span.
    let longer = Plan {
        steady_s: 3,
        ..plan()
    };
    let inputs = (&longer, &tape(), COMMIT);
    run(&mut disk, &arena, shape, inputs, &stepped(), &mut out).unwrap();
    (String::from_utf8(out).unwrap(), submitted())
}

/// One part of a samples text: its depth, begin and end, and each row as written.
struct Part {
    name: String,
    depth: u64,
    begin_us: u64,
    end_us: u64,
    rows: Vec<(u64, u64, u64, String, u64, String)>,
}

/// Reads the parts behind the header of `text`.
fn parts(text: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for line in text.lines().skip(1) {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        let number = |value: &serde_json::Value| value.as_u64().unwrap();
        let word = |value: &serde_json::Value| value.as_str().unwrap().to_owned();
        if let Some(row) = value.as_array() {
            let open = parts.last_mut().unwrap();
            assert_eq!(
                (row.len(), open.end_us),
                (6, 0),
                "a row stands inside an open part"
            );
            let row = (
                number(&row[0]),
                number(&row[1]),
                number(&row[2]),
                word(&row[3]),
                number(&row[4]),
                word(&row[5]),
            );
            open.rows.push(row);
        } else if value.get("begin_us").is_some() {
            parts.push(Part {
                name: word(&value["part"]),
                depth: number(&value["depth"]),
                begin_us: number(&value["begin_us"]),
                end_us: 0,
                rows: Vec::new(),
            });
        } else {
            let open = parts.last_mut().unwrap();
            assert_eq!(word(&value["part"]), open.name);
            open.end_us = number(&value["end_us"]);
        }
    }
    parts
}

/// Over the scripted driver at a transfer that takes the large object whole and at half of it: the header states
/// the block, the transfer and the large object's commands; the prefill writes the span once in order; the open
/// part submits each tape row's range, a read at its key's start and a write at the next free start, the large
/// object as one command or as two submitted together; the five parts stand in the file's order at their depths;
/// and each rate part holds its section's classes in order for its second, every submit a command of one row.
#[test]
fn the_case_submits_each_object_s_range_and_writes_every_part_over_the_scripted_driver() {
    for (transfer, large) in [(256u32 << 10, 1usize), (128 << 10, 2)] {
        let (text, submits) = scripted_run(transfer);
        let header = format!(
            "{{\"raw\":\"volume\",{MEMBERS},\"built_from\":\"{COMMIT}\",\"facts\":{{\"sector_bytes\":512,\"transfer_bytes\":{transfer},\"large_commands\":{large}}}}}"
        );
        assert_eq!(text.lines().next(), Some(header.as_str()));
        let blocks = transfer / 512;
        let prefill = (GIB / u64::from(transfer)) as usize;
        for (at, submit) in submits[..prefill].iter().enumerate() {
            let first = at as u64 * u64::from(blocks);
            assert_eq!(*submit, (true, first, blocks), "prefill write {at}");
        }
        let large_read: &[(bool, u64, u32)] = match large {
            1 => &[(false, 1_529_096, 471)],
            _ => &[(false, 1_529_096, 256), (false, 1_529_352, 215)],
        };
        let mut opened = vec![
            (false, 1_987_352, 31),
            (true, 0, 16),
            (false, 1_987_352, 31),
            (true, 16, 17),
            (false, 1_454_648, 17),
            (false, 1_454_648, 17),
        ];
        opened.extend_from_slice(large_read);
        opened.push((false, 906_296, 31));
        let mut at = prefill + opened.len();
        assert_eq!(submits[prefill..at], opened[..], "transfer {transfer}");
        let read = parts(&text);
        let named: Vec<_> = read
            .iter()
            .map(|part| (part.name.as_str(), part.depth))
            .collect();
        let order = [
            ("open", 0),
            ("read-1", 1),
            ("read", 2),
            ("write-1", 1),
            ("write", 2),
        ];
        assert_eq!(named, order);
        let mut before = 0;
        for part in &read {
            assert!(
                before <= part.begin_us && part.begin_us < part.end_us,
                "{}",
                part.name
            );
            before = part.end_us;
            for row in &part.rows {
                let ordered = part.begin_us <= row.0 && row.0 <= row.1 && row.1 < row.2;
                assert!(ordered && row.2 <= part.end_us, "{} {row:?}", part.name);
            }
        }
        let open = &read[0];
        let rows: Vec<_> = open
            .rows
            .iter()
            .map(|row| (row.0 - open.begin_us, row.3.as_str(), row.4, row.5.as_str()))
            .collect();
        let taped = [
            (0, "read", 1, "ok"),
            (125_000, "write", 3, "ok"),
            (250_000, "read", 1, "ok"),
            (375_000, "write", 0, "ok"),
            (500_000, "read", 0, "ok"),
            (625_000, "read", 0, "ok"),
            (750_000, "read", 2, "ok"),
            (875_000, "read", 1, "ok"),
        ];
        assert_eq!(rows, taped);
        let sections = [
            ("read", [2, 0, 1, 2]),
            ("read", [2, 0, 1, 2]),
            ("write", [2, 1, 1, 0]),
            ("write", [2, 1, 1, 0]),
        ];
        let mut firsts = Vec::new();
        for (part, (op, classes)) in read[1..].iter().zip(sections) {
            firsts.push(at);
            let lasted = part.end_us - part.begin_us;
            assert!(
                (1_000_000..1_010_000).contains(&lasted),
                "{} lasts saturation_s and the last rows' ends",
                part.name
            );
            assert!(
                part.rows.len() > 100,
                "{} holds {} rows",
                part.name,
                part.rows.len()
            );
            for (n, row) in part.rows.iter().enumerate() {
                let written = (row.0, row.3.as_str(), row.4, row.5.as_str());
                assert_eq!(
                    written,
                    (row.1, op, classes[n % 4], "ok"),
                    "{} row {n}",
                    part.name
                );
                let commands = if row.4 == 2 { large } else { 1 };
                let own = &submits[at..at + commands];
                assert!(
                    own.iter().all(|submit| submit.0 == (op == "write")),
                    "{} row {n}",
                    part.name
                );
                at += commands;
            }
            let together = part.rows[1].1 < part.rows[0].2;
            assert_eq!(
                together,
                part.depth == 2,
                "{} keeps its depth in flight",
                part.name
            );
        }
        assert_eq!(at, submits.len(), "every submit is a command of one row");
        let reads = [
            large_read,
            &[(false, 1_454_648, 17)],
            &[(false, 1_987_352, 31)],
            large_read,
        ]
        .concat();
        assert_eq!(
            submits[firsts[0]..firsts[0] + reads.len()],
            reads[..],
            "the saturation section's keys"
        );
        let large_write: &[(bool, u64, u32)] = match large {
            1 => &[(true, 40, 471)],
            _ => &[(true, 40, 256), (true, 296, 215)],
        };
        let writes = [large_write, &[(true, 512, 31)]].concat();
        assert_eq!(
            submits[firsts[2]..firsts[2] + writes.len()],
            writes[..],
            "the next free starts"
        );
    }
}

/// SPAN and OFFSET over the scripted driver at a transfer of half the large object. Five writes of the large
/// object, intended at the part's begin, take two commands each: four fill the queue of eight, and the fifth waits
/// for free entries and keeps its intended send. A row's start is read before its first command is submitted and
/// its end behind the pick that returned its last command, the first row's two commands in two picks. Commands
/// in flight together hold buffers of their own, and the fifth write, which would pass the span's end, starts at
/// the span's start again.
#[test]
fn a_row_the_queue_cannot_take_waits_with_its_intended_send_and_ends_at_its_last_command() {
    let (arena, mut disk) = scripted("waits", 128 << 10);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let shape = Shape {
        span: 4 * 241_664,
        ..shape
    };
    let mut rig = Rig::new(&mut disk, &arena, shape, 8).unwrap();
    // The first pick returns one command, the first row's first, and the next pick the seven others.
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(1));
    let base = SCRIPT.with_borrow(|script| (script.submits.len(), script.origins.len()));
    let seen = RefCell::new(Vec::new());
    let rows = [row(0, 9, 2); 5];
    let span = rig.open(0, &rows, &witnessed(&seen));
    let mut out = Vec::new();
    part(&mut out, ("open", 0), span, &rig.rows, Some(&rows)).unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":0}
[0,2000,8000,"write",2,"ok"]
[0,3000,8000,"write",2,"ok"]
[0,4000,8000,"write",2,"ok"]
[0,5000,8000,"write",2,"ok"]
[0,10000,11000,"write",2,"ok"]
{"part":"open","end_us":12000}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
    let stood = |read: usize| {
        let (submits, callbacks) = seen.borrow()[read];
        (submits - base.0, callbacks - base.1)
    };
    assert_eq!(
        [stood(2), stood(3), stood(4), stood(5)],
        [(0, 0), (2, 0), (4, 0), (6, 0)],
        "each start is read before the row's first command is submitted"
    );
    assert_eq!(
        [stood(6), stood(8)],
        [(8, 1), (8, 8)],
        "an end is read behind the pick: the first returned one command, the second ended the four rows"
    );
    assert_eq!(
        [stood(10), stood(11)],
        [(8, 8), (10, 10)],
        "the fifth row started behind the others' end"
    );
    let object = |at: u64| [(true, at * 472, 256), (true, at * 472 + 256, 215)];
    let writes = [object(0), object(1), object(2), object(3), object(0)].concat();
    assert_eq!(submitted()[base.0..], writes[..], "472 blocks apart");
    let mut held = SCRIPT.with_borrow(|script| {
        let first = &script.submits[base.0..base.0 + 8];
        first
            .iter()
            .map(|submit| submit.payload)
            .collect::<Vec<_>>()
    });
    held.sort_unstable();
    held.dedup();
    assert_eq!(held.len(), 8, "eight commands in flight hold eight buffers");
}

/// A command that completes with another status than success makes its row an `error` row, whichever of the row's
/// commands it is, and the rows beside it stay `ok`. A failed write of the prefill ends the run with nothing
/// written.
#[test]
fn a_failed_command_makes_its_row_an_error_row_and_a_failed_prefill_write_ends_the_run() {
    let internal_error = 0x0006u16 << 1;
    let (arena, mut disk) = scripted("failed", 128 << 10);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let mut rig = Rig::new(&mut disk, &arena, shape, 8).unwrap();
    // Three reads of the large object are six commands, completed in the order of their submits: the third, the
    // second row's first, fails and its second succeeds.
    SCRIPT.with_borrow_mut(|script| script.status.extend([0, 0, internal_error]));
    let rows = [row(0, 0, 2); 3];
    let span = rig.open(4, &rows, &stepped());
    let mut out = Vec::new();
    part(&mut out, ("open", 0), span, &rig.rows, Some(&rows)).unwrap();
    let text = String::from_utf8(out).unwrap();
    let outcomes: Vec<&str> = text.lines().filter(|line| line.starts_with('[')).collect();
    let expected = [
        r#"[0,2000,5000,"read",2,"ok"]"#,
        r#"[0,3000,5000,"read",2,"error"]"#,
        r#"[0,4000,5000,"read",2,"ok"]"#,
    ];
    assert_eq!(outcomes, expected);
    drop(rig);
    // The prefill's first queue is eight writes of 128 KiB, and the second of them fails.
    SCRIPT.with_borrow_mut(|script| script.status.extend([0, internal_error]));
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let refused = run(&mut disk, &arena, shape, inputs, &stepped(), &mut out).unwrap_err();
    assert_eq!(refused, "a write of the prefill failed below byte 1048576");
    assert!(out.is_empty(), "no header stands ahead of a failed prefill");
}

/// SPAN: a part ends the case once a minute has passed with a command outstanding and no completion. The clock
/// steps a millisecond at each turn, and no pick of the 61,000 turns returns the read's completion.
#[test]
#[should_panic(expected = "a minute passed with a command outstanding and no completion")]
fn a_part_ends_the_case_when_a_minute_passes_with_a_command_outstanding() {
    let (arena, mut disk) = scripted("patience", 256 << 10);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let mut rig = Rig::new(&mut disk, &arena, shape, 8).unwrap();
    SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 61_000]));
    rig.open(4, &[row(0, 0, 0)], &stepped());
}

/// SPAN: the minute of patience runs from the last completion. Two reads start together; the first completes
/// 59.9 seconds behind its submit and the second 59.9 seconds behind that, each inside its minute, so the part
/// ends with both rows complete.
#[test]
fn the_minute_of_patience_runs_from_the_last_completion() {
    let (arena, mut disk) = scripted("patient", 256 << 10);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let mut rig = Rig::new(&mut disk, &arena, shape, 8).unwrap();
    SCRIPT.with_borrow_mut(|script| {
        script.finished.extend([0; 59_900]);
        script.finished.push_back(1);
        script.finished.extend([0; 59_900]);
    });
    rig.open(4, &[row(0, 0, 0), row(0, 3, 0)], &stepped());
    let rows: Vec<_> = rig
        .rows
        .iter()
        .map(|row| (row.start_us, row.span_us, row.failed))
        .collect();
    assert_eq!(
        rows,
        [(2000, 59_902_000, false), (3000, 119_803_000, false)]
    );
}

/// SPAN: a row's end is the clock read behind its last completion, so a row whose span its stamp's `u32` of
/// microseconds does not hold ends the case and is not written with an earlier end. The clock's fourth read,
/// behind the pick that returned the read's completion, stands 2^32 microseconds behind the row's start.
#[test]
#[should_panic(expected = "a row lasted longer than the microseconds its stamp holds")]
fn a_row_longer_than_its_stamp_holds_ends_the_case() {
    let (arena, mut disk) = scripted("long", 256 << 10);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let mut rig = Rig::new(&mut disk, &arena, shape, 8).unwrap();
    let reads = Cell::new(0u64);
    // The part's begin, the turn and the row's start read 0, 1 and 2 ms.
    let clock = || match reads.replace(reads.get() + 1) {
        read @ 0..=2 => read * 1000,
        _ => 2000 + (1 << 32),
    };
    rig.open(4, &[row(0, 0, 0)], &clock);
}

/// SPAN: the refusal of a row longer than its stamp holds does not rest on the minute of patience. A rate part
/// keeps two reads in flight. The first read's completion is held back while one read after another takes the
/// second place, each completing 59.6 seconds behind the one before it with an empty pick between, so no wait
/// reaches the minute. The first read's completion is picked more than 2^32 microseconds behind its start, and
/// the case ends there.
#[test]
#[should_panic(expected = "a row lasted longer than the microseconds its stamp holds")]
fn a_row_longer_than_its_stamp_holds_ends_the_case_while_other_rows_complete() {
    const STEP_US: u64 = 14_900_000;
    let (arena, mut disk) = scripted("outlasted", 256 << 10);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let mut rig = Rig::new(&mut disk, &arena, shape, 128).unwrap();
    // The picks return no completion and one completion in turn.
    SCRIPT.with_borrow_mut(|script| script.finished.extend((0..400).map(|pick| pick % 2)));
    let (reads, held) = (Cell::new(0u64), Cell::new(None));
    // Read `n` returns `n` steps. Reads 0 to 2 are the part's begin, its first turn and the first row's start.
    // At read 3, the second row's start, the first row's command leaves the scripted queue, and it returns to the
    // queue's front at the first read that stands 2^32 microseconds behind the first row's start.
    let clock = || {
        let read = reads.replace(reads.get() + 1);
        SCRIPT.with_borrow_mut(|script| {
            if read == 3 {
                held.set(script.queued.pop_front());
            }
            if read.saturating_sub(2) * STEP_US >= 1 << 32
                && let Some(first) = held.take()
            {
                script.queued.push_front(first);
            }
        });
        read * STEP_US
    };
    // The part's 5,000 seconds end behind the first read's completion.
    rig.closed(&[row(0, 0, 0)], false, 2, 5_000_000_000, &clock);
}

/// The samples path is refused where it is relative, where its directory is one others can write, at that
/// directory, and where it holds an entry; a free name in a private directory is taken.
#[test]
fn the_samples_path_is_absolute_in_a_private_directory_and_holds_no_entry() {
    use std::os::unix::fs::PermissionsExt;
    let relative = placed(std::path::Path::new("volume.samples"));
    assert_eq!(
        relative.unwrap_err(),
        "KESTRIKE_RAW_SAMPLES is no absolute path"
    );
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "raw-volume-placed", 0o700);
    let held = dir.join("held.samples");
    std::fs::write(&held, "kept").unwrap();
    assert!(placed(&held).is_err(), "a path that holds an entry");
    // SAFETY: reads the effective user ID.
    let private = crate::bind::private_state_dir(&dir, unsafe { libc::geteuid() });
    if private.is_ok() {
        // Where the temporary directory is private, the path's own checks are reached.
        assert_eq!(placed(&dir.join("free.samples")), Ok(()));
        let entry = "KESTRIKE_RAW_SAMPLES names a path that holds an entry";
        assert_eq!(placed(&held).unwrap_err(), entry);
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    let refused = placed(&dir.join("volume.samples")).unwrap_err();
    let shared = format!(
        "KESTRIKE_RAW_SAMPLES lies under {dir:?}, which is unread or another user can write"
    );
    assert_eq!(refused, shared);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The samples file is created only where no entry stands: a second creation and a link at the path are refused
/// and the link's target keeps its bytes. A commit is 40 lowercase hexadecimal digits.
#[test]
fn the_samples_file_is_created_new_and_the_commit_is_forty_hexadecimal_digits() {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "raw-volume-samples", 0o700);
    let path = dir.join("volume.samples");
    drop(created(&path).expect("a path with no entry is created"));
    assert!(created(&path).is_err(), "an existing file is refused");
    let (target, link) = (dir.join("target"), dir.join("link.samples"));
    std::fs::write(&target, "kept").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(created(&link).is_err(), "a link is refused");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "kept");
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(names_a_commit(COMMIT));
    for other in [
        "",
        "0123456789abcdef0123456789abcdef0123456",
        "0123456789abcdef0123456789abcdef012345678",
        "0123456789ABCDEF0123456789abcdef01234567",
        "0123456789abcdef0123456789abcdef0123456g",
    ] {
        assert!(!names_a_commit(other), "{other:?}");
    }
}

/// The `use` items of `text` that open with `crate` or `super`, at any depth, each with its whitespace dropped.
fn crate_uses(text: &str) -> Vec<String> {
    let (mut items, mut item) = (Vec::new(), String::new());
    for line in text.lines() {
        let begun = line.trim_start();
        let opens = begun.starts_with("use crate::") || begun.starts_with("use super::");
        if item.is_empty() && !opens {
            continue;
        }
        item.extend(line.split_whitespace());
        if line.ends_with(';') {
            items.push(std::mem::take(&mut item).replace(",}", "}"));
        }
    }
    items
}

/// RAW-NO-CACHE: the case's file reaches the crate through its `use` items alone, which name the parent's attach
/// and teardown, the private-directory check, the seeded generator and the driver's own types: no type of the
/// cache's volume, storage, owner, client or session, and no command table, stands between the case and the
/// driver.
#[test]
fn the_case_s_file_names_no_type_of_the_cache() {
    let text = include_str!("raw_volume.rs");
    let named = "use super::{AbortOnUnwind, CONFIG, TestPlatform, bound, start_with, stop, teardown};
use crate::bind::private_state_dir;
use crate::storage::seeded::SplitMix64;
use crate::storage::{Buffer, BufferArena, BufferConfig, Classification, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange, Disk, EngineBudget, HugepageSize, NodeMask, PoolKind, PoolSpec, SpdkConfig, completion_is_durable};
";
    assert_eq!(crate_uses(text), crate_uses(named));
    // An item of the file's top level opens its line; an indented `use` is read as code.
    let code = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//") && !line.starts_with("use "));
    for line in code {
        let reaches = ["crate::", "super::", "::*"];
        assert!(
            !reaches.iter().any(|path| line.contains(path)),
            "raw_volume.rs reaches the crate outside its use items: {line}"
        );
    }
    for word in [
        "Volume",
        "Storage",
        "Owner",
        "Client",
        "Session",
        "CommandTable",
    ] {
        assert!(!text.contains(word), "raw_volume.rs names {word}");
    }
    assert!(text.contains("submit_read") && text.contains("submit_write"));
}
