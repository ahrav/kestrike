//! The ordinary-lane cases of the raw volume case: its plan and tape readers, the length and offset rules, the row
//! writer, its refusals, and every part run over the scripted driver, whose submits the cases read back.

use std::cell::Cell;

use super::super::super::disk_tests::{SCRIPT, Scripted, facts};
use super::super::super::limits::NamespaceFacts;
use super::{
    PLAN, Plan, Request, Shape, Stamp, Tape, arena, created, length, names_a_commit, part,
    read_start, run, write_start,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{DeviceGeometry, Disk, PoolKind, SpdkDisk};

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
    assert_eq!(length(0, 0, 512), None, "an empty object has no range");
    assert_eq!(length(u64::from(u32::MAX), 1, 512), None);
    assert_eq!(length(u64::MAX, 1, 512), None);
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
/// large object, two at half that transfer. FLUSH and the other refusals name their cause before any command: a
/// flushed plan, a span above the device, a queue below the concurrency's commands, a transfer below one unit, an
/// object that does not fit the span, and a tape row of no class.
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
    let split = Shape::of(&read, &rows, geometry(128 << 10, 8)).unwrap();
    assert_eq!((split.transfer, split.large_commands), (128 << 10, 2));
    assert_eq!(
        Shape::of(&read, &rows, geometry(4096, 118))
            .unwrap()
            .large_commands,
        59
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
    assert!(
        refused(&read, &rows, geometry(128 << 10, 3))
            .contains("fewer than 2 objects of 2 commands")
    );
    assert!(
        refused(&read, &rows, geometry(256 << 10, 1))
            .contains("fewer than 2 objects of 1 commands")
    );
    assert!(refused(&read, &rows, geometry(4095, 8)).contains("no whole unit"));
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

/// Runs the case over a scripted volume of 1 GiB in 512-byte blocks whose largest transfer is `max_transfer` and
/// whose queue holds eight commands, and returns the samples text with each submit's direction, first block and
/// block count.
fn scripted_run(max_transfer: u32) -> (String, Vec<(bool, u64, u32)>) {
    SCRIPT.take();
    let arena = arena(TestPlatform::heap(4096), 8);
    let limits = NamespaceFacts {
        max_transfer,
        ..facts()
    };
    let address = format!("scripted:raw-volume-{max_transfer}");
    let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits.limits(8).unwrap());
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(4096).unwrap());
    drop(probe);
    assert_eq!(disk.geometry().queue_depth, 8);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    run(&mut disk, &arena, shape, inputs, &stepped(), &mut out).unwrap();
    let submits = SCRIPT.with_borrow(|script| {
        let command = |submit: &super::super::super::disk_tests::Submitted| {
            (submit.write, submit.lba, submit.count)
        };
        script.submits.iter().map(command).collect()
    });
    (String::from_utf8(out).unwrap(), submits)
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
            assert!(part.end_us - part.begin_us >= 1_000_000, "{}", part.name);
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
        let mut writes: Vec<_> = large_read
            .iter()
            .map(|read| (true, read.1 - 1_529_096 + 40, read.2))
            .collect();
        writes.push((true, 512, 31));
        assert_eq!(
            submits[firsts[2]..firsts[2] + writes.len()],
            writes[..],
            "the next free starts"
        );
    }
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

/// RAW-NO-CACHE: the case's file names no type of the cache's volume, storage, owner, client or session, and no
/// command table, so nothing of the cache stands between the case and the driver.
#[test]
fn the_case_s_file_names_no_type_of_the_cache() {
    let text = include_str!("raw_volume.rs");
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
