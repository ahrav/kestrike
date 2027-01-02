//! The ordinary-lane cases of the raw volume case: its plan and tape readers, the length and offset rules, the row
//! writer, the rows' storage, its refusals, and every part run over the scripted driver, whose submits the cases
//! read back.

use std::cell::{Cell, RefCell};

use super::super::super::connect;
use super::super::super::disk::attached;
use super::super::super::disk_tests::{
    ABORTED_BY_REQUEST, Call, SCRIPT, Scripted, admin_callbacks, calls, facts, identify_pages,
    script_accepted,
};
use super::super::super::limits::NamespaceFacts;
use super::super::super::stop_tests::unproven_registers;
use super::{
    Arm, CLASSES, Held, PAGE_BOUND_US, PART_ROWS_MAX, PLAN, PLAN_BYTES, Pages, Plan, Request, Rig,
    Rising, Settled, Shape, Stamp, Tape, admitted, arena, concluded, created, durable, hexadecimal,
    identity, length, loaded, named, opened, part, part_rows, patch_sets, placed, placed_below,
    queue, read_start, request, reserved, run, sha256, stopped, tape_bytes, timed, vacant,
    write_start,
};
use crate::native::{Environment, Unregistered, registration_tests};
use crate::net::host_pair_tests::{TAPE_LINES_BYTES, TAPE_ROW_BYTES};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    AttachFacts, BufferArena, CommandToken, CompletionSink, DeviceGeometry, DeviceRange, Disk,
    DmaRange, IdentifyRaw, IdentifySnapshot, PoolKind, QuiesceStatus, RefusalReason, SpdkDisk,
    StatisticsFailure, StatisticsHandle, StatisticsReceipt, SubmitRefusal,
};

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
const TAPE_TEXT: &str = r#"{"form":1,"kind":"io2-served","seed":1,"workload_sha256":"af8cd29b68a598848d9e3ed496b0a72b5037732450f1092fc53af75c2bdaf7c8"}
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

const MEMBERS: &str = r#""kind":"io2-served","seed":1,"workload_sha256":"af8cd29b68a598848d9e3ed496b0a72b5037732450f1092fc53af75c2bdaf7c8""#;
/// The SHA-256 of [`PLAN_TEXT`], as `sha256sum` prints it for a file of those bytes.
const PLAN_SHA256: &str = "e2771978a7d91a5909b8013f2eeda99e77858f5bd1736a5f5c7d5076721886b5";
/// The SHA-256 of [`TAPE_TEXT`], as `sha256sum` prints it for a file of those bytes.
const TAPE_SHA256: &str = "f97fa1e13ce1cb544b0c9b17ad03fc85a3e875b998031a300ef51b4e0448a32a";
/// The SHA-256 of [`PLAN_TEXT`] with a `steady_s` of 3, as `sha256sum` prints it for a file of those bytes.
const LONGER_PLAN_SHA256: &str = "bcab410d88174097379bb17f80ad35c99b85eb23f83dbe03211be6b468860cf5";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
/// The refusal of a plan whose bytes are not its figures written again.
const UNWRITTEN: &str =
    "the plan's bytes are not the lines measure-raw-pair plan writes for its figures";
const GIB: u64 = 1 << 30;
/// The bytes of the cases' volume: the fixture plan's span of 1 GiB and one 4,096-byte unit above it, the least a
/// device holds above a span the shape takes.
const VOLUME: u64 = GIB + 4096;

fn plan() -> Plan {
    Plan::read(PLAN_TEXT).unwrap()
}

fn tape() -> Tape {
    Tape::of(TAPE_TEXT, &plan()).unwrap()
}

fn row(offset_us: u64, key: u64, class: usize) -> Request {
    Request {
        offset_us,
        key,
        class,
    }
}

/// The two patch sets as a header of this test build states them: the constants of the binding crate's
/// library, the install's digest, or `null` where the install gave none, ahead of the commit's.
fn patches() -> String {
    let installed = match spdk_sys::INSTALL_PATCHES {
        Some(digest) => format!("\"{digest}\""),
        None => "null".to_owned(),
    };
    let committed = spdk_sys::COMMIT_PATCHES;
    format!("\"install_patches\":{installed},\"commit_patches\":\"{committed}\"")
}

/// The samples header of a run of the fixture's tape header and commit on the scripted volume's 512-byte blocks,
/// byte for byte, with the members a case varies: the transfer, the commands of the longest object and the two
/// digests, the plan's ahead of the tape's, which ends the `facts`. Ahead of the plan's digest stand the two
/// patch sets, as [`patches`] gives them.
fn header(transfer: u32, large: usize, plan_sha256: &str, tape_sha256: &str) -> String {
    let patches = patches();
    format!(
        "{{\"raw\":\"volume\",{MEMBERS},\"built_from\":\"{COMMIT}\",\"facts\":{{\"sector_bytes\":512,\"transfer_bytes\":{transfer},\"large_commands\":{large},{patches},\"plan_sha256\":\"{plan_sha256}\",\"tape_sha256\":\"{tape_sha256}\"}}}}"
    )
}

/// The header states the install's patch set as its digest in quotes, and as `null` with no quotes where the
/// install gave none, ahead of the commit's digest: the two members in the form the tool `measure-raw-pair`
/// reads, so a file of an install that gave no patch set is refused for its `null` and for no other form.
/// The writer hands those members the binding crate's two constants, the install's first: the code of its
/// file defines the line once, calls it once with the two and names them nowhere else, so a header that
/// stated the commit's digest as the install's, or `null` for every install, fails here on a build whose
/// two digests are one.
#[test]
fn the_header_states_the_install_s_patch_set_or_null_ahead_of_the_commit_s() {
    let (linked, built) = ("0f".repeat(32), "a5".repeat(32));
    assert_eq!(
        patch_sets(Some(&linked), &built),
        format!(r#""install_patches":"{linked}","commit_patches":"{built}""#)
    );
    assert_eq!(
        patch_sets(None, &built),
        format!(r#""install_patches":null,"commit_patches":"{built}""#)
    );
    let named: Vec<&str> = include_str!("raw_volume.rs")
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter(|line| line.contains("patch_sets(") || line.contains("_PATCHES"))
        .collect();
    assert_eq!(
        named,
        [
            "fn patch_sets(installed: Option<&str>, committed: &str) -> String {",
            "patch_sets(spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES),",
        ]
    );
}

/// The plan's eight lines read into its figures, and a plan with a line missing, misnamed, doubled or added, a
/// value that is no number or metadata sizes of another count is refused. The concurrency is 1 to 1,024 and each
/// duration 1 to 86,400 seconds, the workload form's ranges: a value at either end is read, and the next value
/// outside is refused by its name. A plan is read only in the bytes `measure-raw-pair plan` writes for its
/// figures, which the header's digest is taken of: a number with a sign or a leading zero, a carriage return
/// ahead of one line feed or of each, and a last line without its line feed are refused.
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
    assert_eq!(read.sha256, PLAN_SHA256);
    let flushed = PLAN_TEXT.replace("raw_flush false", "raw_flush true");
    assert!(Plan::read(&flushed).unwrap().raw_flush);
    let spans = PLAN_TEXT.replace("steady_s 1", "steady_s 7");
    let spans = Plan::read(&spans.replace("saturation_s 1", "saturation_s 9")).unwrap();
    assert_eq!((spans.steady_s, spans.saturation_s), (7, 9));
    let lines: Vec<&str> = PLAN_TEXT.lines().collect();
    for (at, name) in PLAN.iter().enumerate() {
        let mut short = lines.clone();
        short.remove(at);
        let short = short.join("\n") + "\n";
        assert!(Plan::read(&short).is_err(), "without {name}");
    }
    for (from, to) in [
        ("volume_gib 1", "volume 1"),
        ("concurrency 2", "concurrency 2 2"),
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
    for (from, to) in [
        ("concurrency 2", "concurrency +2"),
        ("concurrency 2", "concurrency 02"),
        ("object_bytes 8192 ", "object_bytes +8192 "),
        ("metadata_bytes 48 48 48 0", "metadata_bytes 48 048 48 0"),
        ("metadata_bytes 48 48 48 0", "metadata_bytes 48 48 48 00"),
        ("volume_gib 1\n", "volume_gib 1\r\n"),
        ("raw_flush false\n", "raw_flush false"),
        ("\n", "\r\n"),
    ] {
        assert!(PLAN_TEXT.contains(from), "{from}");
        let changed = PLAN_TEXT.replace(from, to);
        assert_eq!(Plan::read(&changed).unwrap_err(), UNWRITTEN, "{to:?}");
    }
    let ranged = |name: &str, value: u64| {
        let line = PLAN_TEXT.lines().find(|line| line.starts_with(name));
        Plan::read(&PLAN_TEXT.replace(line.unwrap(), &format!("{name} {value}")))
    };
    for (name, most) in [
        ("concurrency", 1024),
        ("steady_s", 86_400),
        ("saturation_s", 86_400),
    ] {
        let outside = format!("the plan's {name} is outside 1 to {most}");
        assert_eq!(ranged(name, 0).unwrap_err(), outside);
        assert_eq!(ranged(name, most + 1).unwrap_err(), outside);
        assert_eq!(ranged(name, u64::MAX).unwrap_err(), outside);
        assert!(
            ranged(name, 1).is_ok() && ranged(name, most).is_ok(),
            "{name}"
        );
    }
    assert_eq!(ranged("concurrency", 1024).unwrap().concurrency, 1024);
    assert_eq!(ranged("steady_s", 86_400).unwrap().steady_s, 86_400);
    assert_eq!(ranged("saturation_s", 86_400).unwrap().saturation_s, 86_400);
    let sizes = |count: usize| {
        let (objects, metadata) = (" 8192".repeat(count), " 48".repeat(count));
        let text = PLAN_TEXT.replace(" 8192 15743 241011 8076", &objects);
        Plan::read(&text.replace(" 48 48 48 0", &metadata))
    };
    assert_eq!(sizes(255).unwrap().object_bytes.len(), 255);
    assert_eq!(
        sizes(256).unwrap_err(),
        "the plan's lines or classes are outside its form",
        "more than 255 classes"
    );
    // A text of more sizes or of more lines than a plan's form holds is refused with none of the further ones
    // read or kept: its refusal allocates as often as the refusal of the text one size, or one line, over.
    let refusal = |text: &str| {
        let before = crate::instrument::allocations();
        let refused = Plan::read(text).unwrap_err();
        (refused, crate::instrument::allocations() - before)
    };
    let wide = |count: usize| {
        let (objects, metadata) = (" 8192".repeat(count), " 48".repeat(count));
        let text = PLAN_TEXT.replace(" 8192 15743 241011 8076", &objects);
        text.replace(" 48 48 48 0", &metadata)
    };
    assert_eq!(refusal(&wide(100_000)), refusal(&wide(256)));
    let long = |count: usize| format!("{PLAN_TEXT}{}", "seeds 1\n".repeat(count));
    assert_eq!(refusal(&long(100_000)), refusal(&long(1)));
    assert_eq!(
        refusal(&long(1)).0,
        "the plan's lines or classes are outside its form"
    );
    // A value behind the 256th of a line is not read, so the count of the classes refuses the line whatever
    // that value holds.
    assert_eq!(
        Plan::read(&wide(256).replace(" 8192\n", " 8192 x\n")).unwrap_err(),
        "the plan's lines or classes are outside its form"
    );
}

/// The tape's three sections read in the tape's order with the header's members kept as written, and the open
/// section holds the rows below the steady span alone, at most the rows a part holds. A line is read only as the
/// tape's writer writes it and ends with one line feed: a header member, a section opening or a row field that
/// is written otherwise or breaks its section's rule is refused, by the sentence of the line. The reader holds
/// the tape to its form and not to a workload: a tape of another seed, key or class that is written as the
/// writer writes it reads, and the tool's comparison with the tape of the workload, which the header's
/// `tape_sha256` serves, is what tells it apart. The open section's opening line fixes the rows it keeps, so a
/// section of more rows inside the steady span than a part holds is refused at that line with none of its rows
/// read, and a section whose rows have no memory is refused by that name.
#[test]
fn the_tape_keeps_the_open_rows_below_the_steady_span_and_refuses_another_form() {
    let read = tape();
    assert_eq!(read.members, MEMBERS);
    assert_eq!(read.sha256, TAPE_SHA256);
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
    let half = Tape::read(TAPE_TEXT, 500_000, 4).unwrap();
    assert_eq!(
        half.open,
        [
            row(0, 2, 1),
            row(125_000, 4, 3),
            row(250_000, 2, 1),
            row(375_000, 5, 0)
        ],
        "the rows whose offset lies below half a second, which are as many as a part of four rows holds"
    );
    assert_eq!((half.load.len(), half.saturation.len()), (4, 4));
    assert_eq!(
        half.sha256, TAPE_SHA256,
        "the digest is of the whole text, ahead of the cut"
    );
    let none = Tape::read(TAPE_TEXT, 0, 0).unwrap();
    assert_eq!(
        (none.load.len(), none.open.len(), none.saturation.len()),
        (4, 0, 4),
        "a steady span of no length keeps the other sections whole"
    );
    assert_eq!(Tape::read(TAPE_TEXT, 1_000_000, 8).unwrap(), read);
    assert_eq!(
        Tape::read(TAPE_TEXT, 1_000_000, 7).unwrap_err(),
        "the tape's open section holds more than 7 rows inside steady_s"
    );
    assert_eq!(
        Tape::read(TAPE_TEXT, 500_000, 3).unwrap_err(),
        "the tape's open section holds more than 3 rows inside steady_s"
    );
    let trailed = format!("{TAPE_TEXT}[null,\"get\",0,2,1]\n");
    assert_eq!(
        Tape::read(&trailed, 1_000_000, 8).unwrap_err(),
        "a line stands behind the tape's last section"
    );
    assert_eq!(
        Tape::read(&format!("{TAPE_TEXT}\n"), 1_000_000, 8).unwrap_err(),
        "a line stands behind the tape's last section",
        "an empty line behind the last line feed"
    );
    assert_eq!(
        Tape::read(TAPE_TEXT.trim_end(), 1_000_000, 8).unwrap_err(),
        "the tape does not end with a line feed"
    );
    // The opening line of the open section fixes the rows it keeps, so the refusal stands there: the texts end
    // with that line, and a section inside the limit is refused by its first missing row.
    let (ahead, _) = TAPE_TEXT.split_once("{\"section\":\"open\"").unwrap();
    let opening = |rows: u64, rate: u64| {
        format!("{ahead}{{\"section\":\"open\",\"rows\":{rows},\"rate\":{rate}}}\n")
    };
    let over = |rows: usize| {
        format!("the tape's open section holds more than {rows} rows inside steady_s")
    };
    let first = "row 0 of the tape's section open does not read";
    assert_eq!(
        Tape::read(&opening(9, 8), 2_000_000, 8).unwrap_err(),
        over(8)
    );
    assert_eq!(
        Tape::read(&opening(9, 8), 1_000_000, 8).unwrap_err(),
        first,
        "eight of the nine rows lie inside one second"
    );
    assert_eq!(
        Tape::read(&opening(u64::MAX, u64::MAX), u64::MAX, 8).unwrap_err(),
        over(8),
        "the greatest count, rate and span"
    );
    // `Tape::of` hands the reader the 2^25 rows a part holds: a section of one row more inside the plan's second
    // is refused, and one of exactly as many is taken, up to its first missing row. The reader reserves the
    // rows a section keeps, 768 MiB here that no row is written into; on a host that grants no such
    // reservation the section is taken all the same and refused for its memory.
    let most = PART_ROWS_MAX as u64;
    assert_eq!(
        Tape::of(&opening(most + 1, most + 1), &plan()).unwrap_err(),
        over(PART_ROWS_MAX)
    );
    let unreserved = "no memory for the 33554432 rows of the tape's section open";
    for (rows, kept) in [
        (most, "as many rows as a part holds"),
        (most + 1, "a row beyond the plan's second is not kept"),
    ] {
        let taken = Tape::of(&opening(rows, most), &plan()).unwrap_err();
        assert!(taken == first || taken == unreserved, "{kept}: {taken}");
    }
    let unheld = TAPE_TEXT.replacen("\"rows\":4}", "\"rows\":18446744073709551615}", 1);
    assert_eq!(
        Tape::read(&unheld, 1_000_000, 8).unwrap_err(),
        "no memory for the 18446744073709551615 rows of the tape's section load"
    );
    // A kind is 1 to 32 lowercase letters, digits and hyphens.
    let kind = format!("io2-served-{}", "a".repeat(21));
    let named = TAPE_TEXT.replacen(
        "\"kind\":\"io2-served\"",
        &format!("\"kind\":\"{kind}\""),
        1,
    );
    let named = Tape::read(&named, 1_000_000, 8).unwrap();
    assert_eq!(named.members, MEMBERS.replacen("io2-served", &kind, 1));
    let header = "line 1 of the tape is no header of form 1";
    let unopened = |name: &str| format!("the tape's section {name} does not open");
    let unread =
        |name: &str, index: u64| format!("row {index} of the tape's section {name} does not read");
    let digest = "af8cd29b68a598848d9e3ed496b0a72b5037732450f1092fc53af75c2bdaf7c8";
    let upper = digest.to_uppercase();
    let changes = [
        ("{\"form\":1,", "{\"form\":2,", header.to_owned()),
        (MEMBERS, "", header.to_owned()),
        ("\"kind\":\"io2-served\",", "", header.to_owned()),
        ("\"seed\":1,", "", header.to_owned()),
        (
            ",\"workload_sha256\":\"af8cd29b68a598848d9e3ed496b0a72b5037732450f1092fc53af75c2bdaf7c8\"",
            "",
            header.to_owned(),
        ),
        ("\"seed\":1,", "\"seed\":1,\"run\":2,", header.to_owned()),
        ("\"seed\":1,", "\"seed\":01,", header.to_owned()),
        ("\"seed\":1,", "\"seed\":-1,", header.to_owned()),
        (
            "\"kind\":\"io2-served\"",
            "\"kind\":\"IO2\"",
            header.to_owned(),
        ),
        (
            "\"kind\":\"io2-served\"",
            "\"kind\":\"\"",
            header.to_owned(),
        ),
        (
            "\"kind\":\"io2-served\"",
            "\"kind\":\"io2-served-aaaaaaaaaaaaaaaaaaaaaa\"",
            header.to_owned(),
        ),
        ("bdaf7c8\"}\n", "bdaf7c8\"}\r\n", header.to_owned()),
        (
            "{\"section\":\"open\",\"rows\":8,\"rate\":8}\n",
            "{\"section\":\"open\",\"rows\":8,\"rate\":8}\r\n",
            unopened("open"),
        ),
        (
            "[null,\"fill\",1,1,1]\n",
            "[null,\"fill\",1,1,1]\r\n",
            unread("load", 1),
        ),
        (
            "\"kind\":\"io2-served\"",
            "\"kind\":\"io\\\"2\"",
            header.to_owned(),
        ),
        (digest, &digest[1..], header.to_owned()),
        (digest, upper.as_str(), header.to_owned()),
        ("bdaf7c8\"}", "bdaf7c8\"} ", header.to_owned()),
        (
            "{\"section\":\"load\",\"rows\":4}",
            "{\"section\":\"load\",\"rows\":5}",
            unread("load", 4),
        ),
        (
            "{\"section\":\"load\",\"rows\":4}",
            "{\"section\":\"load\",\"rows\":4,\"rate\":8}",
            unopened("load"),
        ),
        (
            "{\"section\":\"load\",\"rows\":4}",
            "{\"section\":\"load\",\"rows\":04}",
            unopened("load"),
        ),
        (
            "{\"section\":\"open\",",
            "{\"section\":\"steady\",",
            unopened("open"),
        ),
        (",\"rate\":8}", "}", unopened("open")),
        (",\"rate\":8}", ",\"rate\":0}", unopened("open")),
        (",\"rate\":8}", ",\"rate\":8,\"seed\":1}", unopened("open")),
        (",\"rate\":8}", ",\"rate\":16}", unread("open", 1)),
        (
            "{\"section\":\"saturation\",\"rows\":4}",
            "{\"section\":\"saturation\",\"rows\":4} ",
            unopened("saturation"),
        ),
        (
            "{\"section\":\"saturation\",\"rows\":4}\n[null,\"get\",0,2,1]\n",
            "{\"section\":\"saturation\",\"rows\":3}\n",
            "the tape's section saturation holds 3 rows, and its load section 4".to_owned(),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125000,\"get\",4]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125000,\"get\",4,3]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125000,\"get\",4,3,1,1]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125000,\"get\",4,3,2]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125000,\"get\",four,3,1]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125000,\"get\",04,3,1]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125000, \"get\",4,3,1]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125000,\"fill\",4,3,1]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[null,\"get\",4,3,1]",
            unread("open", 1),
        ),
        (
            "[125000,\"get\",4,3,1]",
            "[125001,\"get\",4,3,1]",
            unread("open", 1),
        ),
        (
            "[null,\"fill\",1,1,1]",
            "[null,\"get\",1,1,1]",
            unread("load", 1),
        ),
        (
            "[null,\"fill\",1,1,1]",
            "[0,\"fill\",1,1,1]",
            unread("load", 1),
        ),
        (
            "[null,\"fill\",1,1,1]",
            "[null,\"fill\",2,1,1]",
            unread("load", 1),
        ),
        (
            "[null,\"get\",3,0,1]",
            "[null,\"fill\",3,0,1]",
            unread("saturation", 1),
        ),
        (
            "[null,\"get\",3,0,1]",
            "[0,\"get\",3,0,1]",
            unread("saturation", 1),
        ),
        (
            "[null,\"get\",3,0,1]",
            "[null,\"get\",4,0,1]",
            unread("saturation", 1),
        ),
        ("[null,\"get\",2,1,1]\n", "", unread("saturation", 3)),
    ];
    for (from, to, refusal) in changes {
        assert!(TAPE_TEXT.contains(from), "{from}");
        let changed = TAPE_TEXT.replacen(from, to, 1);
        assert_eq!(
            Tape::read(&changed, 1_000_000, 8).unwrap_err(),
            refusal,
            "{to:?}"
        );
    }
}

/// The tape header's reader judges the kind and the digest where it reads them, ahead of writing the members
/// again for the comparison with the header's bytes. A header whose kind holds 33 bytes, one byte more than a
/// kind may, or 100,000 bytes, and one whose digest holds 65 or 100,000 digits, is refused with no allocation:
/// no field out of the form's lengths is written again. The fixture's header and one with a kind of 32 bytes
/// are read, and their reading allocates the members' second writing.
#[test]
fn a_tape_header_with_a_field_out_of_form_is_refused_with_no_allocation() {
    let header = TAPE_TEXT.lines().next().unwrap();
    let read = |header: &str| {
        let before = crate::instrument::allocations();
        let members = identity(header).map(str::len);
        (members, crate::instrument::allocations() - before)
    };
    let kind = |bytes: usize| {
        let long = format!("\"kind\":\"{}\"", "k".repeat(bytes));
        header.replacen("\"kind\":\"io2-served\"", &long, 1)
    };
    let digest = |digits: usize| {
        let (ahead, _) = header.split_at(header.len() - 66);
        format!("{ahead}{}\"}}", "0".repeat(digits))
    };
    assert_eq!(identity(header), Some(MEMBERS));
    assert_eq!(identity(&digest(64)).map(str::len), Some(MEMBERS.len()));
    for refused in [kind(33), kind(100_000), digest(65), digest(100_000)] {
        assert_eq!(
            read(&refused),
            (None, 0),
            "a header of {} bytes",
            refused.len()
        );
    }
    let (members, allocations) = read(&kind(32));
    assert_eq!(members, Some(MEMBERS.len() + 22));
    assert!(allocations > 0, "a header in the form is written again");
}

/// The tape a plan runs holds the open rows inside the plan's `steady_s`, not inside its `saturation_s` and not
/// inside another unit of it: of three seconds of rows at eight a second, a plan of two steady seconds keeps the
/// first sixteen, and one of three keeps them all.
#[test]
fn the_tape_of_a_plan_holds_the_open_rows_inside_its_steady_seconds() {
    let opening = "{\"section\":\"open\",\"rows\":8,\"rate\":8}\n";
    let (ahead, behind) = TAPE_TEXT.split_once(opening).unwrap();
    let (_, behind) = behind.split_once("{\"section\":\"saturation\"").unwrap();
    let mut long = format!("{ahead}{{\"section\":\"open\",\"rows\":24,\"rate\":8}}\n");
    for index in 0..24 {
        long += &format!("[{},\"get\",{},0,1]\n", index * 125_000, index % 4);
    }
    long += &format!("{{\"section\":\"saturation\"{behind}");
    let spans = |steady_s: u64, saturation_s: u64| Plan {
        steady_s,
        saturation_s,
        ..plan()
    };
    let two = Tape::of(&long, &spans(2, 1)).unwrap();
    let offsets: Vec<u64> = two.open.iter().map(|row| row.offset_us).collect();
    let expected: Vec<u64> = (0..16).map(|index| index * 125_000).collect();
    assert_eq!(offsets, expected, "the rows below two seconds");
    assert_eq!((two.load.len(), two.saturation.len()), (4, 4));
    assert_eq!(Tape::of(&long, &spans(3, 1)).unwrap().open.len(), 24);
    assert_eq!(Tape::of(&long, &spans(1, 3)).unwrap().open.len(), 8);
    assert_eq!(
        Tape::of(&long, &spans(86_400, 1)).unwrap().open.len(),
        24,
        "the longest span of a plan"
    );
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
/// begin plus its tape offset, a rate row at its start, and a failed row reads `error`. The lines of the part's
/// two readings of the statistics page stand as they are given, the open reading's ahead of the opening line
/// and the close reading's behind the closing line, and a part given none holds its own lines alone.
#[test]
fn a_part_is_written_in_the_raw_samples_form_byte_for_byte() {
    let (unpaged, paged) = (
        ("", ""),
        ("the open reading's lines\n", "the close reading's lines\n"),
    );
    let rows = [
        stamp(103, 337, 1, false, false),
        stamp(125_100, 900, 3, true, true),
    ];
    let mut out = Vec::new();
    let open = tape().open;
    part(
        &mut out,
        ("open", 0),
        (100, 126_050),
        &rows,
        Some(&open),
        unpaged,
    )
    .unwrap();
    part(
        &mut out,
        ("read", 2),
        (126_060, 126_300),
        &rows[..1],
        None,
        paged,
    )
    .unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":100}
[100,103,440,"read",1,"ok"]
[125100,125100,126000,"write",3,"error"]
{"part":"open","end_us":126050}
the open reading's lines
{"part":"read","depth":2,"begin_us":126060}
[103,103,440,"read",1,"ok"]
{"part":"read","end_us":126300}
the close reading's lines
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

fn geometry(max_transfer: u32, queue_depth: u32) -> DeviceGeometry {
    DeviceGeometry {
        capacity: VOLUME,
        max_transfer,
        block_size: 512,
        queue_depth,
    }
}

/// The shape holds each class's range length and the commands of the longest: one where the transfer takes the
/// large object, two at half that transfer, and one for an object of exactly the transfer. FLUSH and the other
/// refusals name their cause before any command. A geometry the device layer's own check refuses (a block that is
/// no power of two from 512 to 4,096 bytes, a capacity or a transfer below one unit, a queue of no command) is
/// named first, ahead of every refusal of the shape's own, a flushed plan's among them, and in that check's
/// words. Behind it stand a flushed plan, a span above the validated capacity, a queue below the concurrency's
/// commands, an object of more commands than a row counts, an object that does not fit the span, and a tape row
/// of no class.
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
        // The device layer's refusal stands ahead of the shape's own: the span is above this device as well, and
        // the flushed plan is one the shape refuses on any device.
        assert_eq!(refused(&wide, &rows, odd), named);
        assert_eq!(refused(&flushed, &rows, odd), named);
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
    // A rate part draws its keys from the load or the saturation section, so either of them without a row is
    // refused; the open section may hold none.
    let empty = "the tape holds an empty section or a row of no class of the plan";
    // A row of the first class the plan lacks is refused in each section alone. The fixture's open section holds
    // the one row of class 3, which a plan of three classes lacks, and its load and saturation sections take a
    // row of class 4 in turn.
    let three = Plan {
        object_bytes: vec![8192, 15_743, 241_011],
        metadata_bytes: vec![48; 3],
        ..plan()
    };
    assert_eq!(refused(&three, &rows, geometry(256 << 10, 8)), empty);
    let mut loaded = tape();
    loaded.load[3].class = 4;
    assert_eq!(refused(&read, &loaded, geometry(256 << 10, 8)), empty);
    let mut saturated = tape();
    saturated.saturation[3].class = 4;
    assert_eq!(refused(&read, &saturated, geometry(256 << 10, 8)), empty);
    let unloaded = Tape {
        load: Vec::new(),
        ..tape()
    };
    assert_eq!(refused(&read, &unloaded, geometry(256 << 10, 8)), empty);
    let unsaturated = Tape {
        saturation: Vec::new(),
        ..tape()
    };
    assert_eq!(refused(&read, &unsaturated, geometry(256 << 10, 8)), empty);
    let unopened = Tape {
        open: Vec::new(),
        ..tape()
    };
    assert!(Shape::of(&read, &unopened, geometry(256 << 10, 8)).is_ok());
}

/// EXTENT: the prefill writes every byte of the span, so the shape holds the span below the blocks a run must not
/// write. A span of 95 GiB is taken and one of 96 GiB refused, on a device that holds both, and any greater count
/// of GiB is refused by the same sentence. A span is taken where it leaves the device's last whole block and
/// refused where it covers it. At a block of 4,096 bytes a device of the span and one block takes the span. At a
/// block of 512 bytes the device layer counts a capacity in whole 4,096-byte units: a device of the span and one
/// block holds no whole unit above the span and is refused as a device of the span is, and a device of the span
/// and one unit takes it. A device below the span keeps its own sentence.
#[test]
fn a_span_above_95_gib_or_over_the_device_s_last_whole_block_is_refused() {
    let rows = tape();
    let shaped = |volume_gib: u64, capacity: u64, block_size: u32| {
        let spanned = Plan {
            volume_gib,
            ..plan()
        };
        let device = DeviceGeometry {
            capacity,
            block_size,
            ..geometry(256 << 10, 8)
        };
        Shape::of(&spanned, &rows, device).map(|shape| shape.span)
    };
    for block in [512, 4096] {
        assert_eq!(shaped(95, 128 * GIB, block), Ok(95 * GIB));
        for above in [96, 127, 128, 1 << 34, u64::MAX] {
            assert_eq!(
                shaped(above, 128 * GIB, block).unwrap_err(),
                format!("the plan's span of {above} GiB is above the 95 GiB a run may prefill")
            );
        }
        let covered = |gib: u64, capacity: u64| {
            format!(
                "the plan's span of {gib} GiB covers the last {block}-byte block of the device's {capacity} bytes"
            )
        };
        for gib in [1, 95] {
            let span = gib * GIB;
            assert_eq!(
                shaped(gib, span + 4096, block),
                Ok(span),
                "a device of the span and one unit, at a block of {block} bytes"
            );
            assert_eq!(shaped(gib, span, block).unwrap_err(), covered(gib, span));
            assert_eq!(
                shaped(gib, span - 4096, block).unwrap_err(),
                format!(
                    "the device holds {} bytes, fewer than the plan's {gib} GiB",
                    span - 4096
                )
            );
        }
        // A capacity that ends inside a unit is validated down to its whole units, the span's own here.
        for inside in [512, 4095] {
            assert_eq!(
                shaped(1, GIB + inside, block).unwrap_err(),
                covered(1, GIB),
                "{inside} bytes above the span"
            );
        }
    }
}

/// ROWS: the case asks the driver for four commands an object of the concurrency and for 64 at least, and
/// reserves for every part the most of the open section's rows, a rate part's 300,000 rows a second up to the
/// 2^25 rows a part holds, and a queue's commands; above 111 seconds of a rate part the 2^25 rows are the bound,
/// 512 MiB of stamps. The storage holds no row yet and has room for the rows it was reserved for, and a rig takes
/// neither a storage of no row nor an arena of fewer buffers than the queue holds commands.
#[test]
fn the_rows_storage_holds_the_open_rows_and_a_rate_part_s_reserve_up_to_a_part_s_rows() {
    assert_eq!(
        [queue(1), queue(16), queue(17), queue(1024)],
        [64, 64, 68, 4096]
    );
    assert_eq!(PART_ROWS_MAX, 33_554_432);
    assert_eq!(part_rows(8, 1, 8), 300_000);
    assert_eq!(part_rows(400_000, 1, 8), 400_000, "the open section's rows");
    assert_eq!(part_rows(8, 0, 4096), 4096, "a queue's commands");
    assert_eq!(part_rows(8, 111, 64), 33_300_000);
    assert_eq!(
        part_rows(8, 112, 64),
        PART_ROWS_MAX,
        "33,600,000 rows are more than a part holds"
    );
    assert_eq!(part_rows(PART_ROWS_MAX, 86_400, 4096), PART_ROWS_MAX);
    assert_eq!(part_rows(8, u64::MAX, 64), PART_ROWS_MAX);
    assert_eq!(size_of::<Stamp>() * PART_ROWS_MAX, 512 << 20);
    let storage = reserved(24).unwrap();
    assert_eq!((storage.len(), storage.capacity()), (0, 24));
    assert_eq!(
        reserved(usize::MAX).unwrap_err(),
        format!("no memory for the {} rows of a part", usize::MAX),
        "a count of rows whose bytes no allocation holds"
    );
    let (arena, mut disk) = scripted("unstored", 256 << 10);
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    // SAFETY: the shape is of this driver's geometry, and the scripted driver holds no command and reaches no
    // command's memory behind its submit call: the cases below submit none.
    let unstored = unsafe { Rig::new(&mut disk, &arena, shape, Vec::new()) };
    assert_eq!(
        unstored.err().as_deref(),
        Some("the rows' storage holds no row")
    );
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    let taken = arena.acquire(PoolKind::ReadResponse).unwrap();
    // SAFETY: as above.
    let short = unsafe { Rig::new(&mut disk, &arena, shape, reserved(8).unwrap()) };
    assert_eq!(
        short.err().as_deref(),
        Some("the arena holds fewer buffers than the queue")
    );
    drop(taken);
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

/// A [`stepped`] clock that notes in `seen`, at each read, the length of the scripted driver's call log: read
/// `n` returns `n` milliseconds, so entry `n` is the log's length at that stamp, and the calls the driver had
/// taken by then are the log's first entries of that count. A tick copies and scans no log.
fn logging(seen: &RefCell<Vec<usize>>) -> impl Fn() -> u64 + '_ {
    let clock = stepped();
    move || {
        let logged = SCRIPT.with_borrow(|script| script.handles.len());
        seen.borrow_mut().push(logged);
        clock()
    }
}

/// The scripted driver of the cases.
type ScriptedDisk = SpdkDisk<'static, Scripted>;

/// A scripted volume of [`VOLUME`] bytes in 512-byte blocks, the plan's 1 GiB and eight blocks above it, whose
/// largest transfer is `max_transfer` and whose queue holds eight commands, with the arena of its eight buffers.
/// `case` names the volume's address, one for each case.
fn scripted(case: &str, max_transfer: u32) -> (BufferArena<TestPlatform>, ScriptedDisk) {
    scripted_sized(case, max_transfer, VOLUME / 512)
}

/// A [`scripted`] volume of `sectors` blocks of 512 bytes.
fn scripted_sized(
    case: &str,
    max_transfer: u32,
    sectors: u64,
) -> (BufferArena<TestPlatform>, ScriptedDisk) {
    scripted_queued(case, max_transfer, sectors, 8)
}

/// A statistics page as the device writes it, 4,096 little-endian bytes: the magic `0x3C23B510` in its first
/// four bytes, the eleven counters as eight bytes each from byte 8 on, in the page's order (the operations,
/// bytes and microseconds of the reads and of the writes, read ahead of write in each pair, the four times an
/// allowance was exceeded, the device's ahead of the instance's and operations ahead of throughput in each,
/// and the queue length), and the two histograms, the reads' at byte 512 and the writes' at byte 2,056: a count
/// of bins in eight bytes and behind it, for each bin, its two bounds in eight bytes each and its count in four,
/// 24 bytes a bin.
fn page_bytes(
    counters: [u64; 11],
    read: &[(u64, u64, u32)],
    write: &[(u64, u64, u32)],
) -> [u8; 4096] {
    let mut page = [0u8; 4096];
    page[..4].copy_from_slice(&0x3C23_B510u32.to_le_bytes());
    for (at, counter) in counters.iter().enumerate() {
        page[8 + 8 * at..16 + 8 * at].copy_from_slice(&counter.to_le_bytes());
    }
    for (start, bins) in [(512, read), (2056, write)] {
        page[start..start + 8].copy_from_slice(&(bins.len() as u64).to_le_bytes());
        for (at, (lower, upper, count)) in bins.iter().enumerate() {
            let bin = start + 8 + 24 * at;
            page[bin..bin + 8].copy_from_slice(&lower.to_le_bytes());
            page[bin + 8..bin + 16].copy_from_slice(&upper.to_le_bytes());
            page[bin + 16..bin + 20].copy_from_slice(&count.to_le_bytes());
        }
    }
    page
}

/// The page the scripted volume of the cases answers each page command with: eleven counters that differ from
/// each other, the queue length 1,111 last, two bins in the reads' histogram and one in the writes'.
fn fixture_page() -> [u8; 4096] {
    numbered_page(1)
}

/// The page of a run's reading `sequence` in the cases that tell one reading from another: [`fixture_page`]
/// with `100 + sequence` read operations, so no two readings of a run hold one page.
fn numbered_page(sequence: u64) -> [u8; 4096] {
    let reads = 100 + sequence;
    let counters = [reads, 202, 303, 404, 505, 606, 707, 808, 909, 1010, 1111];
    page_bytes(counters, &[(0, 128, 5), (128, 256, 7)], &[(256, 512, 9)])
}

/// `clock` as a clock that has the scripted volume answer each page command with a page of its reading's own:
/// at each read it scripts [`numbered_page`] of the number the driver publishes next through `handle`, its
/// statistics handle. The made pages so differ between a part's open and its close, and a reading written
/// with another reading's page, or under another's stamps, is not the one a case expects.
fn numbering(handle: StatisticsHandle, clock: impl Fn() -> u64) -> impl Fn() -> u64 {
    let scripted = Cell::new(0);
    move || {
        let next = handle.latest().map_or(0, |reading| reading.sequence) + 1;
        if scripted.replace(next) != next {
            let page = Box::new(numbered_page(next));
            SCRIPT.with_borrow_mut(|script| script.page = Some(page));
        }
        clock()
    }
}

/// What a reading that returned [`fixture_page`] writes behind its clocks and its sequence number, byte for
/// byte: the rest of its first line, and its two lines of bins. No member holds the queue length's 1,111.
const PAGE_COUNTERS: &str = r#""read":{"ops":101,"bytes":303,"time_us":505},"write":{"ops":202,"bytes":404,"time_us":606},"exceeded":{"volume_iops_us":707,"volume_throughput_us":808,"instance_iops_us":909,"instance_throughput_us":1010}}"#;
const PAGE_BINS: [&str; 2] = [
    r#"{"page_read_latency":[[0,128,5],[128,256,7]]}"#,
    r#"{"page_write_latency":[[256,512,9]]}"#,
];

/// A scripted volume of `sectors` blocks of 512 bytes whose queue holds `queue` commands, with the arena of
/// as many buffers. It answers each page command with [`fixture_page`]. The script's cache states the
/// namespace as the driver accepted it: behind each poll of a page command the driver reads that cache again
/// and turns gone where it holds another namespace.
fn scripted_queued(
    case: &str,
    max_transfer: u32,
    sectors: u64,
    queue: u32,
) -> (BufferArena<TestPlatform>, ScriptedDisk) {
    SCRIPT.take();
    SCRIPT.with_borrow_mut(|script| script.page = Some(Box::new(fixture_page())));
    let arena = arena(TestPlatform::heap(4096), queue);
    // A native queue of twice the commands and of 256 entries at least, the fixture's own, leaves the driver
    // an entry for each command asked for.
    let limits = NamespaceFacts {
        max_transfer,
        sectors,
        max_queue_size: (2 * queue).max(256),
        ..facts()
    };
    let address = format!("scripted:raw-volume-{case}-{max_transfer}");
    let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits.limits(queue).unwrap());
    // The accepted namespace: zeroed Identify pages, namespace 1 alone, and the case's facts with the transfer
    // as the driver's limits kept it.
    script_accepted();
    let kept = NamespaceFacts {
        max_transfer: disk.geometry().max_transfer,
        ..limits
    };
    SCRIPT.with_borrow_mut(|script| script.facts = Some(kept));
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(4096).unwrap());
    drop(probe);
    assert_eq!(disk.geometry().queue_depth, queue);
    (arena, disk)
}

/// A scratch directory of the case's own, of mode 0700 and with `prefix` in its name, below `base`, where the
/// crate's check of a scratch base, [`crate::scratch::checked`], accepts `base` for the running user: from the
/// base up to `/` each directory is root's or the user's with no write bit for its group or for others, or
/// sticky and root's, and a directory directly below a sticky one that its group or others can write stands on
/// that one's mount, by the two mount IDs that `statx` reports. A case writes, changes modes and removes by path,
/// and below such a base no other account can put another entry on the way to one of those paths.
///
/// # Panics
///
/// Before any entry is made, when the check refuses `base`, with the entry it refuses.
fn scratch_below(base: &std::path::Path, prefix: &str) -> std::path::PathBuf {
    let checked = crate::scratch::checked(base, crate::bind::fixture::euid());
    let checked = checked.unwrap_or_else(|entry| {
        panic!(
            "the scratch base {} is refused at {}",
            base.display(),
            entry.display()
        )
    });
    crate::scratch::own_dir(&checked, prefix, 0o700)
}

/// [`scratch_below`] the crate's scratch base, which [`crate::scratch::temp_base`] selects for the running user.
fn scratch(prefix: &str) -> std::path::PathBuf {
    scratch_below(&crate::bind::fixture::temp_base(), prefix)
}

/// A base that another account can write and that is not sticky is refused before any entry is made below it,
/// and the same directory closed to other accounts is taken. The case makes that base below its own directory,
/// which no other user can enter. Where the case's own directory stands directly below a sticky directory that
/// its group or others can write, the check takes the closed base only where `statx` reports the mount IDs of
/// those two and they name one mount.
#[test]
fn a_scratch_base_another_account_can_write_is_refused_before_any_entry_is_made() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("raw-volume-scratch");
    let shared = dir.join("shared");
    std::fs::create_dir(&shared).unwrap();
    let moded = |mode: u32| {
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    moded(0o777);
    let refused = std::panic::catch_unwind(|| scratch_below(&shared, "raw-volume-refused"));
    let refused = refused.unwrap_err().downcast::<String>().unwrap();
    let named = shared.display();
    assert_eq!(
        *refused,
        format!("the scratch base {named} is refused at {named}")
    );
    let entries = std::fs::read_dir(&shared).unwrap().count();
    assert_eq!(entries, 0, "no entry is made below the refused base");
    moded(0o700);
    let taken = scratch_below(&shared, "raw-volume-taken");
    assert_eq!(taken.parent(), Some(shared.as_path()));
    cleared(&[], &[&taken, &shared, &dir]).unwrap();
}

/// Removes what a case made in its scratch directory, each entry by its name: the files and links of `files`,
/// then the directories of `dirs`, which stand in the order of their removal, a directory behind what it held.
/// An entry the case did not make stays, with whatever it holds.
///
/// # Errors
///
/// The first removal that fails, as that of a directory which holds an entry the case did not name.
fn cleared(files: &[&std::path::Path], dirs: &[&std::path::Path]) -> std::io::Result<()> {
    for file in files {
        std::fs::remove_file(file)?;
    }
    for dir in dirs {
        std::fs::remove_dir(dir)?;
    }
    Ok(())
}

/// The cases remove what they made by name and nothing else. A directory that holds an entry the case did not
/// name is not removed and the removal says so, and that entry and what it holds stay as they were.
#[test]
fn a_case_removes_the_entries_it_made_and_leaves_any_other() {
    let dir = scratch("raw-volume-cleared");
    let made = dir.join("volume.samples");
    std::fs::write(&made, "made").unwrap();
    let other = dir.join("other");
    std::fs::create_dir(&other).unwrap();
    let kept = other.join("kept");
    std::fs::write(&kept, "kept").unwrap();
    let refused = cleared(&[&made], &[&dir]).unwrap_err();
    assert_eq!(
        refused.kind(),
        std::io::ErrorKind::DirectoryNotEmpty,
        "{refused}"
    );
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "kept");
    assert!(
        made.symlink_metadata().is_err(),
        "the case's own file is removed"
    );
    cleared(&[&kept], &[&other, &dir]).unwrap();
    assert!(dir.symlink_metadata().is_err());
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

/// Whether the scripted driver holds no command whose completion it has yet to deliver: each command it
/// accepted has had its callback run, and it holds no callback queued.
fn idle() -> bool {
    SCRIPT.with_borrow(|script| {
        let mut delivered = vec![false; script.submits.len()];
        for ran in script.origins.iter().filter_map(|ran| ran.submission) {
            delivered[ran] = true;
        }
        let accepted = script.submits.iter().map(|submit| submit.rc == 0);
        let owed = accepted
            .zip(delivered)
            .any(|(accepted, ran)| accepted && !ran);
        script.queued.is_empty() && !owed
    })
}

/// `idle` holds each command the scripted driver accepted to a completion it delivered. A driver that took a
/// write and holds its callback queued is not idle. Neither is one whose queue was emptied with the callback
/// unrun, which a reading of the queue alone takes for idle. Once the rig picked the completion the driver
/// is idle.
#[test]
fn a_command_the_scripted_driver_accepted_is_outstanding_until_its_completion_is_delivered() {
    let (arena, mut disk) = scripted("outstanding", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    let clock = stepped();
    rig.submit(true, 0, 0, 4096, &clock).unwrap();
    assert!(!idle(), "the write's callback is queued");
    let queued = SCRIPT.with_borrow_mut(|script| std::mem::take(&mut script.queued));
    assert!(
        !idle(),
        "the queue is empty and the write's completion was not delivered"
    );
    SCRIPT.with_borrow_mut(|script| script.queued = queued);
    while rig.live > 0 {
        rig.poll(clock(), &clock);
    }
    assert!(idle());
}

/// A rig over the scripted driver, with the fixture's shape on the driver's geometry and a storage of `rows` rows.
fn rigged<'d, 'a>(
    disk: &'d mut ScriptedDisk,
    arena: &'a BufferArena<TestPlatform>,
    rows: usize,
) -> Rig<'d, 'a, ScriptedDisk> {
    let shape = Shape::of(&plan(), &tape(), disk.geometry()).unwrap();
    assert!(
        idle(),
        "a rig starts on a driver with no command outstanding"
    );
    // SAFETY: the shape is of this driver's geometry, and the driver holds no command, as asserted here and again
    // where another rig or run starts on it. It is the scripted driver, which reaches no command's memory behind
    // its submit call, so a rig dropped or unwound with a command outstanding hands back no memory a command
    // still uses, and the cases need no abort.
    unsafe { Rig::new(disk, arena, shape, reserved(rows).unwrap()) }.unwrap()
}

/// Runs the fixture's tape, as `plan` cuts it, by `plan` over the scripted driver, with a storage of `rows` rows.
fn ran(
    scripted: (&mut ScriptedDisk, &BufferArena<TestPlatform>),
    plan: &Plan,
    rows: usize,
    clock: &impl Fn() -> u64,
    out: &mut impl std::io::Write,
) -> Result<(), String> {
    let tape = Tape::of(TAPE_TEXT, plan).unwrap();
    ran_tape(scripted, (plan, &tape), rows, clock, out)
}

/// Runs `tape` by `plan` over the scripted driver, with a storage of `rows` rows: the default run.
fn ran_tape(
    scripted: (&mut ScriptedDisk, &BufferArena<TestPlatform>),
    (plan, tape): (&Plan, &Tape),
    rows: usize,
    clock: &impl Fn() -> u64,
    out: &mut impl std::io::Write,
) -> Result<(), String> {
    ran_arm(scripted, (plan, tape, Arm::default()), rows, clock, out)
}

/// Runs `tape` by `plan` in the run's `arm` over the scripted driver, with a storage of `rows` rows.
fn ran_arm(
    (disk, arena): (&mut ScriptedDisk, &BufferArena<TestPlatform>),
    (plan, tape, arm): (&Plan, &Tape, Arm),
    rows: usize,
    clock: &impl Fn() -> u64,
    out: &mut impl std::io::Write,
) -> Result<(), String> {
    let shape = Shape::of(plan, tape, disk.geometry()).unwrap();
    assert!(
        idle(),
        "a run starts on a driver with no command outstanding"
    );
    let rows = reserved(rows).unwrap();
    let inputs = (plan, tape, COMMIT, arm);
    let pages = disk.statistics();
    // SAFETY: as for the rig of `rigged`, which lives inside the call.
    unsafe { run((disk, &pages), arena, shape, inputs, rows, clock, out) }
}

/// Runs the case over the [`scripted`] volume and returns the samples text with each submit: the default run.
fn scripted_run(max_transfer: u32) -> (String, Vec<(bool, u64, u32)>) {
    arm_run("parts", max_transfer, Arm::default())
}

/// Runs the case in `arm` over the [`scripted`] volume named for `case` and returns the samples text with each
/// submit. A run that writes nothing takes the tape as the case cuts it for that arm ahead of its attach.
fn arm_run(case: &str, max_transfer: u32, arm: Arm) -> (String, Vec<(bool, u64, u32)>) {
    arm_run_by(case, max_transfer, arm, |_| stepped())
}

/// [`arm_run`] on the clock that `clock` makes of the driver's statistics handle.
fn arm_run_by<C: Fn() -> u64>(
    case: &str,
    max_transfer: u32,
    arm: Arm,
    clock: impl FnOnce(StatisticsHandle) -> C,
) -> (String, Vec<(bool, u64, u32)>) {
    let (arena, mut disk) = scripted(case, max_transfer);
    let mut out = Vec::new();
    // A plan of three steady seconds beside its one second of each rate part, read from its own text: the tape
    // holds one second of open rows, all inside the plan's three, and a rate part lasts `saturation_s`, not
    // `steady_s`.
    let longer = Plan::read(&PLAN_TEXT.replace("steady_s 1", "steady_s 3")).unwrap();
    assert_eq!((longer.steady_s, longer.saturation_s), (3, 1));
    let tape = Tape::of(TAPE_TEXT, &longer).unwrap();
    let tape = match arm.reads_only {
        true => tape.without_writes(longer.population_objects),
        false => tape,
    };
    let rows = part_rows(tape.open.len(), longer.saturation_s, 8);
    let clock = clock(disk.statistics());
    let scripted = (&mut disk, &arena);
    ran_arm(scripted, (&longer, &tape, arm), rows, &clock, &mut out).unwrap();
    assert!(idle(), "the run returns with no command outstanding");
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

/// Reads the parts behind the header of `text`. A line of a reading of the statistics page is none of a
/// part's own lines and is passed.
fn parts(text: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for line in text.lines().skip(1) {
        if line.starts_with("{\"page") {
            continue;
        }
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
/// object as one command or as two submitted together, each row on the first turn at or behind its intended send;
/// the five parts stand in the file's order at their depths; and each rate part holds its section's keys in order
/// for its second: every read is its key's range, every write starts at the next free start, which moves on from
/// the open part's writes through both write parts, and every submit is a command of one row.
#[test]
fn the_case_submits_each_object_s_range_and_writes_every_part_over_the_scripted_driver() {
    for (transfer, large) in [(256u32 << 10, 1usize), (128 << 10, 2)] {
        let (text, submits) = scripted_run(transfer);
        let stated = header(transfer, large, LONGER_PLAN_SHA256, TAPE_SHA256);
        assert_eq!(text.lines().next(), Some(stated.as_str()));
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
        // On the stepped clock a row is due on a turn of its own, whose next read is its start; the first row's
        // turn stands one read behind the part's begin.
        let lags: Vec<u64> = open.rows.iter().map(|row| row.1 - row.0).collect();
        assert_eq!(
            lags,
            [2000, 1000, 1000, 1000, 1000, 1000, 1000, 1000],
            "each row starts on the first turn at or behind its intended send"
        );
        // The commands of a range of `count` blocks at `lba`, cut at the transfer.
        let commands = |write: bool, lba: u64, count: u64| -> Vec<(bool, u64, u32)> {
            let per = u64::from(blocks);
            let cut = (0..count).step_by(per as usize);
            cut.map(|at| (write, lba + at, (count - at).min(per) as u32))
                .collect()
        };
        // Each class's range in blocks, and the blocks of the whole units a write of it takes.
        let lengths: [(u64, u64); 4] = [(17, 24), (31, 32), (471, 472), (16, 16)];
        // The saturation section's keys 0, 3, 2 and 0: each key's class and the first block its read draws.
        let keyed: [(usize, u64); 4] = [
            (2, 1_529_096),
            (0, 1_454_648),
            (1, 1_987_352),
            (2, 1_529_096),
        ];
        // The load section's classes, in the order of its keys.
        let loaded: [usize; 4] = [2, 1, 1, 0];
        // The next free block of a write, behind the open part's writes of 16 and of 24 blocks.
        let mut free = 40;
        for part in &read[1..] {
            let write = part.name.starts_with("write");
            let op = if write { "write" } else { "read" };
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
                let (class, lba) = match write {
                    true => {
                        let class = loaded[n % 4];
                        let taken = lengths[class].1;
                        if free + taken > GIB / 512 {
                            free = 0;
                        }
                        free += taken;
                        (class, free - taken)
                    }
                    false => keyed[n % 4],
                };
                let written = (row.0, row.3.as_str(), row.4, row.5.as_str());
                assert_eq!(
                    written,
                    (row.1, op, class as u64, "ok"),
                    "{} row {n}",
                    part.name
                );
                let own = commands(write, lba, lengths[class].0);
                assert_eq!(
                    submits[at..at + own.len()],
                    own[..],
                    "{} row {n}",
                    part.name
                );
                at += own.len();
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
    let mut rig = rigged(&mut disk, &arena, 8);
    // A shorter span of 236 whole units inside the device, which takes every class of the plan.
    rig.shape.span = 4 * 241_664;
    // The first pick returns one command, the first row's first, and the next pick the seven others.
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(1));
    let base = SCRIPT.with_borrow(|script| (script.submits.len(), script.origins.len()));
    let seen = RefCell::new(Vec::new());
    let rows = [row(0, 9, 2); 5];
    let span = rig.open(0, &rows, &witnessed(&seen)).unwrap();
    let mut out = Vec::new();
    part(
        &mut out,
        ("open", 0),
        span,
        &rig.rows,
        Some(&rows),
        ("", ""),
    )
    .unwrap();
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
/// commands it is and however many of them fail, and the rows beside it stay `ok`, a row behind a failed one
/// among them. A failed write of the prefill ends the run with nothing written, behind the last completion of
/// its queue: the failing pick returns two of the queue's eight writes, the next none and a later one the rest.
#[test]
fn a_failed_command_makes_its_row_an_error_row_and_a_failed_prefill_write_ends_the_run() {
    let internal_error = 0x0006u16 << 1;
    let (arena, mut disk) = scripted("failed", 128 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    // Four reads of the large object are eight commands, completed in the order of their submits. The first
    // row's first command fails, the third row's second, and both of the fourth row's; the second row, between
    // them, completes whole.
    let failed = [1, 0, 0, 0, 0, 1, 1, 1].map(|failed| failed * internal_error);
    SCRIPT.with_borrow_mut(|script| script.status.extend(failed));
    let rows = [row(0, 0, 2); 4];
    let span = rig.open(4, &rows, &stepped()).unwrap();
    let mut out = Vec::new();
    part(
        &mut out,
        ("open", 0),
        span,
        &rig.rows,
        Some(&rows),
        ("", ""),
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let outcomes: Vec<&str> = text.lines().filter(|line| line.starts_with('[')).collect();
    let expected = [
        r#"[0,2000,6000,"read",2,"error"]"#,
        r#"[0,3000,6000,"read",2,"ok"]"#,
        r#"[0,4000,6000,"read",2,"error"]"#,
        r#"[0,5000,6000,"read",2,"error"]"#,
    ];
    assert_eq!(outcomes, expected);
    assert!(SCRIPT.with_borrow(|script| script.status.is_empty()));
    drop(rig);
    // The prefill's first queue is eight writes of 128 KiB, and the second of them fails. The pick that returns
    // it returns two writes, the next pick none and the third the six others.
    SCRIPT.with_borrow_mut(|script| {
        script.status.extend([0, internal_error]);
        script.finished.extend([2, 0, 6]);
    });
    let mut out = Vec::new();
    let refused = ran((&mut disk, &arena), &plan(), 300_000, &stepped(), &mut out).unwrap_err();
    assert_eq!(refused, "a write of the prefill failed below byte 1048576");
    assert!(out.is_empty(), "no header stands ahead of a failed prefill");
    assert!(
        idle() && SCRIPT.with_borrow(|script| script.finished.is_empty()),
        "the refusal stands behind the queue's last completion, three picks on"
    );
}

/// ROWS: an open section of more rows than the storage holds ends the case before the part's begin: before the
/// clock is read for it and before a row is started. A row without room in the storage would never start, and
/// with nothing in flight no patience would end the part. The clock of the case ends it on its first read, by
/// another sentence than the refusal's.
#[test]
#[should_panic(expected = "the rows' storage holds fewer rows than the open section")]
fn an_open_section_the_rows_storage_cannot_hold_ends_the_case_before_its_begin() {
    let (arena, mut disk) = scripted("unheld", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 2);
    let clock = || -> u64 { panic!("the clock is read ahead of the refusal") };
    rig.open(4, &[row(0, 0, 0); 3], &clock).unwrap();
}

/// ROWS: a rate part that fills the rows' storage starts no further object, picks the completions of the objects
/// in flight and returns behind the last of them, long before its second ends, with the storage full and where
/// it was reserved. Eight reads of one command each fill a storage of eight rows at depth 1 and at depth 2; at
/// depth 2 the pick behind the last two starts returns nothing, and the part picks again.
#[test]
fn a_rate_part_that_fills_the_rows_storage_stops_and_returns_at_its_last_completion() {
    let (arena, mut disk) = scripted("filled", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    let base = submitted().len();
    let storage = (rig.rows.as_ptr(), rig.rows.capacity());
    let section = [row(0, 3, 0)];
    let serial = rig
        .closed(&section, false, 1, 1_000_000, &stepped())
        .unwrap();
    assert_eq!(
        serial,
        (0, 26_000),
        "three reads of the clock a row, a turn that starts none and the part's end"
    );
    assert!(rig.full() && rig.live == 0);
    let spans: Vec<_> = rig
        .rows
        .iter()
        .map(|row| (row.start_us, row.span_us, row.left))
        .collect();
    let expected: Vec<_> = (0..8).map(|n| (2000 + 3000 * n, 1000, 0)).collect();
    assert_eq!(spans, expected);
    assert_eq!(submitted().len() - base, 8, "no object beyond the storage");
    // The fourth pick of the second part, behind the starts of its last two rows, returns no completion.
    SCRIPT.with_borrow_mut(|script| {
        script
            .finished
            .extend([usize::MAX, usize::MAX, usize::MAX, 0])
    });
    let paired = rig
        .closed(&section, false, 2, 1_000_000, &stepped())
        .unwrap();
    assert_eq!(paired, (0, 19_000));
    assert!(rig.full() && rig.live == 0);
    let last: Vec<_> = rig.rows[6..]
        .iter()
        .map(|row| (row.start_us, row.span_us, row.left))
        .collect();
    assert_eq!(last, [(14_000, 3000, 0), (15_000, 2000, 0)]);
    assert_eq!(submitted().len() - base, 16);
    assert_eq!(
        (rig.rows.as_ptr(), rig.rows.capacity()),
        storage,
        "the rows stand in the storage reserved for them"
    );
    assert!(idle());
}

/// ROWS: a rate part that filled the rows' storage ends the run by its name. The header and the open part are
/// written, no line of the filled part is, and no command is outstanding. A storage that holds fewer rows than
/// the tape's open section ends the run before the prefill's first write.
#[test]
fn a_rate_part_that_filled_its_rows_ends_the_run_with_no_line_of_the_part() {
    let (arena, mut disk) = scripted("truncated", 256 << 10);
    let mut out = Vec::new();
    let refused = ran((&mut disk, &arena), &plan(), 100, &stepped(), &mut out).unwrap_err();
    assert_eq!(
        refused,
        "the part read-1 filled the storage of its 100 rows"
    );
    let text = String::from_utf8(out).unwrap();
    let written = parts(&text);
    let named: Vec<_> = written
        .iter()
        .map(|part| (part.name.as_str(), part.rows.len()))
        .collect();
    assert_eq!(named, [("open", 8)]);
    assert!(text.ends_with("}\n") && !text.contains("read-1"));
    assert!(
        idle(),
        "the refusal stands behind the part's last completion"
    );
    let (base, mut out) = (submitted().len(), Vec::new());
    let refused = ran((&mut disk, &arena), &plan(), 7, &stepped(), &mut out).unwrap_err();
    assert_eq!(
        refused,
        "the rows' storage holds 7 rows, fewer than the tape's open section"
    );
    assert!(out.is_empty() && submitted().len() == base);
    // A storage of exactly the open section's eight rows takes it: the open part is written whole, and the
    // first rate part then fills the storage.
    let mut out = Vec::new();
    let refused = ran((&mut disk, &arena), &plan(), 8, &stepped(), &mut out).unwrap_err();
    assert_eq!(refused, "the part read-1 filled the storage of its 8 rows");
    let text = String::from_utf8(out).unwrap();
    let written = parts(&text);
    let named: Vec<_> = written
        .iter()
        .map(|part| (part.name.as_str(), part.rows.len(), part.end_us > 0))
        .collect();
    assert_eq!(named, [("open", 8, true)]);
    assert!(!text.contains("read-1") && idle());
}

/// A sink that takes `room` bytes and refuses every write behind them.
struct Short {
    room: usize,
}

impl std::io::Write for Short {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let taken = self.room.checked_sub(bytes.len());
        self.room = taken.ok_or_else(|| std::io::Error::other("the sink is full"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A samples file that is not written ends the run by that name with no command outstanding, wherever the write
/// fails: at the header behind the prefill, at the open part's lines and at a rate part's. A refusal of the run
/// stands between the prefill and the parts, each of which returns behind its last completion, so the case can
/// stop the controller behind any of them.
#[test]
fn a_samples_file_that_is_not_written_ends_the_run_with_no_command_outstanding() {
    let (arena, mut disk) = scripted("unwritten", 256 << 10);
    // The header is over 400 bytes and under 600, the open part's eight rows take 400 more, and a rate part's
    // rows over ten thousand: the three sinks refuse the header, the open part and the first rate part.
    let mut submits = Vec::new();
    for room in [0, 600, 4000] {
        let (base, mut out) = (submitted().len(), Short { room });
        let refused = ran((&mut disk, &arena), &plan(), 300_000, &stepped(), &mut out).unwrap_err();
        assert_eq!(refused, "the samples file is not written: the sink is full");
        assert!(idle(), "a sink of {room} bytes");
        submits.push(submitted().len() - base);
    }
    assert_eq!(
        submits[..2],
        [4096, 4104],
        "the prefill's writes, and the open part's eight commands behind them"
    );
    assert!(submits[2] > 4204, "a rate part ran: {}", submits[2]);
}

/// A sink that takes every write and refuses the flush at the place `fails`, counted from 0.
struct Unsettled {
    flushes: usize,
    fails: usize,
}

impl std::io::Write for Unsettled {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes += 1;
        if self.flushes - 1 == self.fails {
            return Err(std::io::Error::other("the device takes no sync"));
        }
        Ok(())
    }
}

/// A flush that fails ends the run by the file's name with no command outstanding and no later part started,
/// while every write is taken: the flush behind the header, behind the open part and behind the first rate part.
/// The samples file reports a sync that failed through its flush, so a part whose lines did not settle is the
/// run's last.
#[test]
fn a_flush_that_fails_ends_the_run_before_the_next_part_begins() {
    let (arena, mut disk) = scripted("unsettled", 256 << 10);
    let mut submits = Vec::new();
    for fails in [0, 1, 2, usize::MAX] {
        let (base, mut out) = (submitted().len(), Unsettled { flushes: 0, fails });
        let ended = ran((&mut disk, &arena), &plan(), 300_000, &stepped(), &mut out);
        let refused = "the samples file is not written: the device takes no sync";
        match fails {
            usize::MAX => assert_eq!((ended, out.flushes), (Ok(()), 6)),
            _ => assert_eq!((ended, out.flushes), (Err(refused.to_owned()), fails + 1)),
        }
        assert!(idle(), "the flush at {fails}");
        submits.push(submitted().len() - base);
    }
    assert_eq!(
        submits[..2],
        [4096, 4104],
        "the prefill's writes, and the open part's eight commands behind them"
    );
    assert!(
        4204 < submits[2] && submits[2] + 300 < submits[3],
        "the first rate part ran and the three behind it did not: {submits:?}"
    );
}

/// EXTENT: the prefill writes the plan's span and nothing above it. On the narrowest volume that takes the span,
/// one unit above the plan's 1 GiB, and on a volume of 2 GiB, the span is 5,461 writes of the transfer of 192 KiB
/// and one of the 64 KiB that end the span, in order, and no write reaches a block above the span, the volume's
/// last whole block among them.
#[test]
fn the_prefill_writes_the_plan_s_span_alone_on_a_wider_volume() {
    for (case, sectors) in [("narrowest", VOLUME / 512), ("wider", 1 << 22)] {
        let (arena, mut disk) = scripted_sized(case, 192 << 10, sectors);
        assert_eq!(disk.geometry().capacity, sectors * 512);
        let mut rig = rigged(&mut disk, &arena, 8);
        assert_eq!((rig.shape.span, rig.shape.transfer), (GIB, 192 << 10));
        let base = submitted().len();
        rig.prefill(&stepped()).unwrap();
        let writes = &submitted()[base..];
        assert_eq!(writes.len(), 5462, "{case}");
        for (at, write) in writes[..5461].iter().enumerate() {
            assert_eq!(*write, (true, at as u64 * 384, 384), "prefill write {at}");
        }
        assert_eq!(
            writes[5461],
            (true, 2_097_024, 128),
            "the last write ends at the span's last block"
        );
        let reached = writes.iter().map(|write| write.1 + u64::from(write.2));
        assert_eq!(
            reached.max(),
            Some(GIB / 512),
            "{case}: no block above the span is written"
        );
        assert!(idle());
    }
}

/// A rate part keeps its depth in flight behind every completion, not on its first turn alone. The picks return
/// one completion each. At depth 2 and at depth 4 every read or write behind the part's first rows starts while
/// exactly one object fewer than the depth is in flight ahead of it, turn after turn, and at depth 1 each starts
/// behind the end of the one ahead. The run hands the plan's concurrency to its rate parts: by a plan of
/// concurrency 4 the parts `read` and `write` state depth 4 and hold four objects in flight, and the parts of
/// depth 1 hold one.
#[test]
fn a_rate_part_keeps_its_depth_in_flight_behind_every_completion() {
    let (arena, mut disk) = scripted("depth", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 64);
    let section = [row(0, 3, 0)];
    for (write, depth) in [
        (false, 1),
        (false, 2),
        (true, 1),
        (true, 2),
        (false, 4),
        (true, 4),
    ] {
        SCRIPT.with_borrow_mut(|script| {
            script.finished.clear();
            script.finished.extend(std::iter::repeat_n(1, 64));
        });
        rig.closed(&section, write, depth, 40_000, &stepped())
            .unwrap();
        let spans: Vec<(u64, u64)> = rig
            .rows
            .iter()
            .map(|row| (row.start_us, row.start_us + u64::from(row.span_us)))
            .collect();
        assert!(spans.len() >= 12, "{} rows", spans.len());
        for (n, (start_us, _)) in spans.iter().enumerate().skip(1) {
            let ahead = spans[..n].iter().filter(|(_, end_us)| end_us > start_us);
            // The part's first rows find fewer in flight: the rows ahead of them.
            assert_eq!(
                ahead.count(),
                n.min(depth - 1),
                "row {n} at depth {depth}, write {write}"
            );
        }
        assert!(
            rig.rows
                .iter()
                .all(|row| row.write == write && row.left == 0)
        );
        assert!(idle());
    }
    drop(rig);
    SCRIPT.with_borrow_mut(|script| script.finished.clear());
    let four = Plan {
        concurrency: 4,
        ..plan()
    };
    let mut out = Vec::new();
    ran((&mut disk, &arena), &four, 300_000, &stepped(), &mut out).unwrap();
    let written = parts(&String::from_utf8(out).unwrap());
    let flown: Vec<(&str, u64, usize)> = written[1..]
        .iter()
        .map(|part| {
            // The most rows in flight at a row's start, among the eight rows ahead of it.
            let ahead = |n: usize| {
                let near = &part.rows[n.saturating_sub(8)..n];
                near.iter().filter(|row| row.2 > part.rows[n].1).count()
            };
            let most = (0..part.rows.len()).map(ahead).max().unwrap();
            (part.name.as_str(), part.depth, most + 1)
        })
        .collect();
    let expected = [
        ("read-1", 1, 1),
        ("read", 4, 4),
        ("write-1", 1, 1),
        ("write", 4, 4),
    ];
    assert_eq!(flown, expected);
}

/// A completion ends the row its token names, in whatever order the completions arrive. A read of two commands
/// and a read of one are in flight. The second read's command completes first, in a pick of its own, and fails;
/// the first read's two commands complete in the next pick. The second row ends at the first pick as a failed row
/// and hands back its one queue entry, and the first row ends at the second pick.
#[test]
fn a_completion_ends_the_row_its_token_names_in_any_order() {
    let (arena, mut disk) = scripted("reordered", 128 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    let clock = stepped();
    assert!(
        rig.start(row(0, 0, 2), false, &clock).unwrap()
            && rig.start(row(0, 3, 0), false, &clock).unwrap()
    );
    SCRIPT.with_borrow_mut(|script| {
        // The scripted queue holds the three commands in the order of their submits; the last moves to its front.
        assert_eq!(script.queued.len(), 3);
        script.queued.rotate_right(1);
        script.finished.extend([1, 2]);
        script.status.push_back(0x0006u16 << 1);
    });
    let stamps = |rig: &Rig<'_, '_, ScriptedDisk>| {
        let stamp = |row: &Stamp| (row.start_us, row.span_us, row.left, row.failed);
        (
            rig.rows.iter().map(stamp).collect::<Vec<_>>(),
            rig.live,
            rig.free.len(),
        )
    };
    // The queue entries no command holds, in their order. The first read took the entries 0 and 1 and the second
    // the entry 2.
    let free = |rig: &Rig<'_, '_, ScriptedDisk>| {
        let mut free = rig.free.clone();
        free.sort_unstable();
        free
    };
    rig.poll(clock(), &clock);
    assert_eq!(
        stamps(&rig),
        (vec![(0, 0, 2, false), (1000, 2000, 0, true)], 1, 6),
        "the second row ended, and the first holds its two commands and their queue entries"
    );
    assert_eq!(
        free(&rig),
        [2, 3, 4, 5, 6, 7],
        "the entry that returned is the second read's own"
    );
    rig.poll(clock(), &clock);
    assert_eq!(
        stamps(&rig),
        (vec![(0, 5000, 0, false), (1000, 2000, 0, true)], 0, 8)
    );
    assert_eq!(free(&rig), [0, 1, 2, 3, 4, 5, 6, 7], "each entry once");
    assert!(idle());
}

/// A sink that keeps what the run wrote and notes, at each flush, the bytes it held and the reads the clock had
/// made.
struct Recorded<'c> {
    text: Vec<u8>,
    flushes: Vec<(usize, u64)>,
    reads: &'c Cell<u64>,
}

impl std::io::Write for Recorded<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes.push((self.text.len(), self.reads.get()));
        Ok(())
    }
}

/// The run flushes its sink behind the header and behind each part's lines, which end with those of its close
/// reading of the statistics page, and reads the clock for the next part's open reading, which its begin
/// follows, only behind that flush: read `n` of the clock returns `n` milliseconds, so the reads made at
/// a flush are the milliseconds of the request of the next part's open reading. A sink that settles its bytes
/// on a flush therefore holds
/// a part's lines before the next part is timed. The samples file is such a sink: its flush hands the buffered
/// bytes to the file.
#[test]
fn the_run_flushes_each_part_ahead_of_the_next_part_s_begin() {
    let (arena, mut disk) = scripted("flushed", 256 << 10);
    let reads = Cell::new(0u64);
    let clock = || 1000 * reads.replace(reads.get() + 1);
    let mut out = Recorded {
        text: Vec::new(),
        flushes: Vec::new(),
        reads: &reads,
    };
    ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out).unwrap();
    let text = String::from_utf8(out.text).unwrap();
    let written = parts(&text);
    // Where the header and each part's lines end in the text: a part's behind the three lines of its close
    // reading, which follow its closing line.
    let mut ends = vec![text.find('\n').unwrap() + 1];
    for part in &written {
        let closing = format!(
            "{{\"part\":\"{}\",\"end_us\":{}}}\n",
            part.name, part.end_us
        );
        let closed = text.find(&closing).unwrap() + closing.len();
        let reading = text[closed..].lines().take(3);
        ends.push(closed + reading.map(|line| line.len() + 1).sum::<usize>());
    }
    assert_eq!(ends[5], text.len());
    // The request of each part's open reading, and the part's begin behind it.
    let asked: Vec<u64> = readings(&text)
        .iter()
        .step_by(2)
        .map(|page| page["asked_us"].as_u64().unwrap())
        .collect();
    let begins = written.iter().map(|part| part.begin_us);
    assert!(
        asked
            .iter()
            .zip(begins)
            .all(|(asked, begin)| *asked < begin)
    );
    let expected: Vec<(usize, u64)> = ends[..5].iter().copied().zip(asked).collect();
    let flushed: Vec<(usize, u64)> = out
        .flushes
        .iter()
        .map(|(bytes, reads)| (*bytes, reads * 1000))
        .collect();
    assert_eq!(flushed[..5], expected[..]);
    assert_eq!(flushed.len(), 6, "the header and five parts");
    assert_eq!(flushed[5].0, text.len());
    let dir = scratch("raw-volume-settled");
    let path = dir.join("volume.samples");
    let mut settled = Settled(std::io::BufWriter::new(created(&path).unwrap()));
    std::io::Write::write_all(&mut settled, b"a part's lines\n").unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"",
        "the lines stand in the buffer"
    );
    std::io::Write::flush(&mut settled).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"a part's lines\n");
    cleared(&[&path], &[&dir]).unwrap();
}

/// A sink that keeps what the run wrote and counts its flushes where the run's clock can read the count.
struct Counted<'c> {
    text: Vec<u8>,
    flushes: &'c Cell<usize>,
}

impl std::io::Write for Counted<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes.set(self.flushes.get() + 1);
        Ok(())
    }
}

/// The samples text that a run of the fixture's tape by the fixture's plan had written at its `flushes`-th
/// flush, and no text at none, over the scripted driver named for `case` and under a clock of which no read
/// falls: read `n` returns `from_us` and `n` milliseconds. A case whose clock falls behind that flush reads
/// the same clock up to it, so its run had written these bytes there. [`parts`] and [`readings`] parse this
/// reference text where it is cut at the second flush, and its names are held here to words written out in
/// this function, apart from the byte comparison with the run whose clock falls: one part, named `open`,
/// and two readings, that part's `open` and its `close`. A writer that named the open part otherwise, or
/// left its lines out and kept its flush, writes the same bytes in both runs and fails on this check. One
/// that left the lines and the flush out moves the second flush to the part `read-1`: a case whose run
/// names the part of its fall fails ahead of its call of this function, on that name, and a case whose run
/// ends by an unwind, which names no part, fails on this check. No such writer passes.
fn written(case: &str, flushes: usize, from_us: u64) -> String {
    /// A sink that notes the length of its text at each flush.
    struct Marked {
        text: Vec<u8>,
        ends: Vec<usize>,
    }
    impl std::io::Write for Marked {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.text.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.ends.push(self.text.len());
            Ok(())
        }
    }
    let (arena, mut disk) = scripted(case, 256 << 10);
    let reads = Cell::new(0_u64);
    let clock = || from_us + 1000 * reads.replace(reads.get() + 1);
    let mut out = Marked {
        text: Vec::new(),
        ends: vec![0],
    };
    ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out).unwrap();
    out.text.truncate(out.ends[flushes]);
    let text = String::from_utf8(out.text).unwrap();
    if flushes == 2 {
        let named: Vec<String> = parts(&text).into_iter().map(|part| part.name).collect();
        let read: Vec<serde_json::Value> = readings(&text)
            .iter()
            .map(|page| page["page"].clone())
            .collect();
        assert_eq!(named, ["open"], "the parts at the second flush");
        assert_eq!(read, ["open", "close"], "the readings at the second flush");
    }
    text
}

/// Runs the fixture's tape by the fixture's plan over the scripted driver named for `case`, under a clock that
/// rises a millisecond a read and stands at zero for the three reads behind the first submit that follows the
/// run's `after`-th flush, or for as many of them as the run still makes: the header's is the first, behind
/// the prefill, and the open part's the second. Returns the run's end, the flushes it made, the samples it
/// wrote, and two counts from the first of those reads on: the reads that stood at zero and the reads the
/// run made, with no command outstanding.
fn fallen(case: &str, after: usize) -> (Result<(), String>, usize, String, [u64; 2]) {
    let (arena, mut disk) = scripted(case, 256 << 10);
    let (reads, flushes) = (Cell::new(0_u64), Cell::new(0_usize));
    let (stood, low, behind) = (Cell::new(None), Cell::new(0), Cell::new(0));
    let clock = || {
        let submits = SCRIPT.with_borrow(|script| script.submits.len());
        // The submits that stand at the first read behind that flush are those of what the run wrote and
        // ran before it, and a submit above them is the first of the part that follows.
        if flushes.get() == after && stood.get().is_none() {
            stood.set(Some(submits));
        }
        let read = 1000 * reads.replace(reads.get() + 1);
        if !stood.get().is_some_and(|stood| submits > stood) {
            return read;
        }
        behind.set(behind.get() + 1);
        if low.get() < 3 {
            low.set(low.get() + 1);
            return 0;
        }
        read
    };
    let mut out = Counted {
        text: Vec::new(),
        flushes: &flushes,
    };
    let ended = ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out);
    assert!(idle(), "no command is outstanding");
    let text = String::from_utf8(out.text).unwrap();
    (ended, flushes.get(), text, [low.get(), behind.get()])
}

/// SPAN: the run holds each clock read to the read before it. The clock rises a millisecond a read through the
/// prefill, the open part and the begin of the part `read-1`. The reads behind the first submit of that
/// part stand at zero, below the part's begin, three of them before the clock would rise again. The part
/// ends at the first of them, the read behind the pick of its one object: it starts no further object and
/// returns with no command left outstanding, and the run ends with that part's name. The run reads its
/// clock three times from that read on, each at zero: behind the pick, at the part's next turn and at its
/// end. The samples are, byte for byte, what a run had written at the open part's flush: the header and the
/// open part with its two readings, and no line of `read-1`. A rig that took the pick's read below the
/// row's start, or a turn's read below the part's begin, would count a span or the part's time from the
/// later read to the earlier one, and would read its clock on, above the three.
#[test]
fn a_clock_read_below_the_read_before_it_in_a_rate_part_ends_the_run_with_that_part() {
    let (ended, flushes, text, behind) = fallen("fallen", 2);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part read-1 or ahead of it"
    );
    assert_eq!(behind, [3, 3], "the reads at zero, and the reads in all");
    assert_eq!(flushes, 2);
    assert_eq!(text, written("fallen-whole", 2, 0));
}

/// SPAN: a clock read that falls in the open part ends the run with that part's name and none of its rows
/// written. The reads behind the open part's first submit stand at zero. The part ends at the first of
/// them, the read behind the pick of its first row, with its later rows unstarted, and the run ends there:
/// it reads its clock twice from that read on, each at zero, behind the pick and at the part's end, and the
/// samples are the header's line and no byte more. A run that held the rate parts to the guard and not the
/// open part would write the open part's lines and end at the part `read-1`.
#[test]
fn a_clock_read_below_the_read_before_it_in_the_open_part_ends_the_run_with_no_part_written() {
    let (ended, flushes, text, behind) = fallen("fallen-open", 1);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part open or ahead of it"
    );
    assert_eq!(behind, [2, 2], "the reads at zero, and the reads in all");
    assert_eq!(flushes, 1);
    let header = header(256 << 10, 1, PLAN_SHA256, TAPE_SHA256);
    assert_eq!(text, header + "\n");
}

/// The clock reads a run makes at the most from a read that fell on, in the cases of a clock that stays
/// below its old mark.
const SUNK_READS: u64 = 64;

/// How a run under a clock that fell ended: by its return, or by an unwind, with the panic's words.
#[derive(Debug, PartialEq)]
enum Ended {
    Returned(Result<(), String>),
    Unwound(String),
}

/// The end of a run that returned the fall's sentence at the part `name`.
fn fell_at(name: &str) -> Ended {
    Ended::Returned(Err(format!(
        "a clock read stood below the read before it, at the part {name} or ahead of it"
    )))
}

/// Runs the fixture's tape by the fixture's plan over the scripted driver named for `case`, under a clock that
/// rises a millisecond a read, from one millisecond, up to the first submit that follows the run's `after`-th
/// flush and, from its first read behind that submit on, ticks a microsecond a read from one: it falls and
/// goes on far below its old mark for the rest of the run. The pick behind that submit returns nothing, so
/// the submit's command is outstanding at the read that falls; where `stuck` is set, the driver finishes
/// that command only behind 2,048 further picks that return nothing, twice the count at which a part
/// behind a fall ends the case, so a run that kept no count of its picks would come to the completion and
/// return. Returns how the run ended, the flushes it made, the samples it wrote, and the clock reads and
/// the picks it made from the read that fell on.
///
/// # Panics
///
/// When the run submits a command behind the read that fell. A run that reads its clock [`SUNK_READS`]
/// times from that read on, as one does that goes on by a value the fall froze, is unwound there and
/// returned as such, with those words.
fn sunk(case: &str, after: usize, stuck: bool) -> (Ended, usize, String, [u64; 2]) {
    let (arena, mut disk) = scripted(case, 256 << 10);
    let (reads, flushes) = (Cell::new(0_u64), Cell::new(0_usize));
    // The submits and the picks that stood at the first read behind that flush, and at the read that fell.
    let (stood, fell) = (Cell::new(None), Cell::new(None));
    let low = Cell::new(0_u64);
    let taken = || SCRIPT.with_borrow(|script| (script.submits.len(), script.poll_returns.len()));
    let clock = || {
        let (submits, picks) = taken();
        if flushes.get() == after && stood.get().is_none() {
            stood.set(Some(submits));
            SCRIPT.with_borrow_mut(|script| script.finished.push_back(0));
        }
        if !stood.get().is_some_and(|stood| submits > stood) {
            return 1000 * (1 + reads.replace(reads.get() + 1));
        }
        if fell.get().is_none() {
            if stuck {
                let quiet = std::iter::repeat_n(0, 2048);
                SCRIPT.with_borrow_mut(|script| script.finished.extend(quiet));
            }
            fell.set(Some((submits, picks)));
        }
        low.set(low.get() + 1);
        assert!(
            low.get() < SUNK_READS,
            "the run read its clock {SUNK_READS} times from the read that fell on"
        );
        low.get()
    };
    let mut out = Counted {
        text: Vec::new(),
        flushes: &flushes,
    };
    let run = || ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out);
    let ended = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(returned) => Ended::Returned(returned),
        Err(panic) => {
            let words = panic.downcast_ref::<String>().cloned();
            let words = words.or_else(|| {
                panic
                    .downcast_ref::<&str>()
                    .map(|words| (*words).to_owned())
            });
            Ended::Unwound(words.expect("a panic of the run holds its words"))
        }
    };
    let (submits, picks) = taken();
    let (submitted, picked) = fell.get().expect("a read fell");
    assert_eq!(submits, submitted, "no submit behind the read that fell");
    // The command a stuck run left outstanding leaves the scripted queue ahead of the driver's drop.
    if stuck {
        SCRIPT.with_borrow_mut(|script| script.queued.clear());
    }
    let text = String::from_utf8(out.text).unwrap();
    let behind = [low.get(), (picks - picked) as u64];
    (ended, flushes.get(), text, behind)
}

/// SPAN: a rate part in which a clock read fell starts nothing more, whatever is left of its time, and ends
/// by the completions of what it issued. The clock falls at the second turn of the part `read-1`, with the
/// part's one object outstanding, and ticks on far below its old mark: by the value the run holds its reads
/// to, the part's second never passes. The part starts no further object and picks the object's completion
/// by no clock, and the run ends with the fall's sentence and that part's name, two clock reads and one pick
/// from the read that fell: the turn's read and the part's end. Every command the driver accepted was
/// delivered, and the samples are, byte for byte, what a run had written at the open part's flush: the
/// header and the open part with its two readings, and no line of `read-1`. A part that went on by the held
/// reads would start its next object behind the pick, and fill its rows.
#[test]
fn a_rate_part_in_which_the_clock_fell_and_stays_below_its_mark_starts_nothing_more_and_ends() {
    let (ended, flushes, text, behind) = sunk("sunk", 2, false);
    assert_eq!(ended, fell_at("read-1"));
    assert!(idle(), "no command is outstanding");
    assert_eq!(behind, [2, 1], "the reads and the picks from the fall on");
    assert_eq!(flushes, 2);
    assert_eq!(text, written("sunk-whole", 2, 1000));
}

/// SPAN: an open part in which a clock read fell starts none of the rows still to come. The clock falls at
/// the part's second turn, with its first row outstanding and seven rows due at later offsets, and ticks on
/// far below its old mark: by the value the run holds its reads to, no further row ever comes due. The part
/// picks the first row's completion by no clock and ends, and the run ends with the fall's sentence at the
/// part `open`, two clock reads and one pick from the read that fell: the turn's read and the part's end.
/// The samples are the header's line and no byte more. A part that waited for its next row's time would
/// take turns without end.
#[test]
fn an_open_part_in_which_the_clock_fell_and_stays_below_its_mark_leaves_its_later_rows_unstarted() {
    let (ended, flushes, text, behind) = sunk("sunk-open", 1, false);
    assert_eq!(ended, fell_at("open"));
    assert!(idle(), "no command is outstanding");
    assert_eq!(behind, [2, 1], "the reads and the picks from the fall on");
    assert_eq!(flushes, 1);
    let header = header(256 << 10, 1, PLAN_SHA256, TAPE_SHA256);
    assert_eq!(text, header + "\n");
}

/// SPAN: behind a clock read that fell, a part's patience for a command that does not complete is a count
/// of picks. The clock falls at the second turn of the part `read-1` and ticks on far below its old mark,
/// and the part's one object completes only behind 2,048 picks that return nothing: the minute, judged at
/// the held reads, would never pass. The part submits nothing, reads its clock no more and ends the case
/// by an unwind at the 1,024th pick in a row that returned no completion, with the fall's words, as it
/// ends it at the minute under a clock that rises: one clock read and 1,024 picks from the read that fell,
/// and the samples as they stood at the open part's flush. A part that returned a refusal with those
/// words, or one that unwound at an earlier pick, ends otherwise; a part that kept to the minute alone
/// would take turns until the case's clock unwinds it at its 64th read from the fall on, with other words;
/// and a part that kept no count would pick on to the object's completion and return.
#[test]
fn a_command_that_does_not_complete_behind_a_fallen_clock_ends_the_case_at_a_count_of_picks() {
    let (ended, flushes, text, behind) = sunk("sunk-stuck", 2, true);
    let words = "a clock read stood below the read before it, and 1024 picks in a row returned no \
                 completion with a command outstanding";
    assert_eq!(ended, Ended::Unwound(words.to_owned()));
    assert_eq!(
        behind,
        [1, 1024],
        "the reads and the picks from the fall on"
    );
    assert_eq!(flushes, 2);
    assert_eq!(text, written("sunk-stuck-whole", 2, 1000));
}

/// SPAN: the count of picks behind a fall starts anew at each pick that returns a completion, and the drain
/// reads no clock. Two reads start on a rate part's first turn, and the clock falls at its second, far
/// below its old mark. The first read completes behind 600 picks of the drain that return nothing and the
/// second behind 600 more: 1,200 in all, above the 1,024 in a row at which the part ends the case, and no
/// 1,024 of them in a row. The part ends with both complete, 1,203 picks behind its begin. Of them 1,201
/// returned nothing: one ahead of the fall, the pick of the first turn's ordinary poll, which makes no
/// park, and the 1,200 behind it, each with a park. The part read its clock six times: at its begin, at
/// its first turn, at the two starts, at the turn that fell and at its end. A drain that counted every
/// pick that returned nothing would end the case at the 1,024th of them.
#[test]
fn the_count_of_picks_behind_a_fallen_clock_starts_anew_at_each_completion() {
    let (arena, mut disk) = scripted("sunk-anew", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    SCRIPT.with_borrow_mut(|script| {
        script.finished.extend(std::iter::repeat_n(0, 601));
        script.finished.push_back(1);
        script.finished.extend(std::iter::repeat_n(0, 600));
    });
    let reads = Cell::new(0_u64);
    let ticks = || match reads.replace(reads.get() + 1) {
        read @ 0..=3 => 1000 * (read + 1),
        read => {
            assert!(read < SUNK_READS, "the part reads its clock on");
            read
        }
    };
    let clock = Rising {
        clock: &ticks,
        last_us: Cell::new(0),
        fell: Cell::new(false),
    };
    let picks = || SCRIPT.with_borrow(|script| script.poll_returns.len());
    let before = picks();
    let section = [row(0, 0, 0), row(0, 3, 0)];
    let span = rig.closed(&section, false, 2, 1_000_000, &clock).unwrap();
    assert_eq!(span, (1000, 4000), "the begin, and an end at the held read");
    assert!(idle() && rig.live == 0, "no command is outstanding");
    assert_eq!((picks() - before, reads.get()), (1203, 6));
    assert_eq!(
        rig.parks, 1200,
        "a park behind each pick that returned nothing"
    );
}

/// SPAN: a prefill in which a clock read fell writes no further queue. The clock falls behind the prefill's
/// first submit, at the read of its second, and ticks on far below its old mark. The prefill submits
/// nothing more, picks its one write by no clock, at the second pick behind the fall, and the run ends with
/// the fall's sentence at the part `open`, ahead of the samples header: one clock read from the fall on,
/// no flush and no byte of the samples. A prefill that went on would submit the rest of its queue behind
/// that read.
#[test]
fn a_prefill_in_which_the_clock_fell_writes_no_further_queue_and_the_run_ends_ahead_of_its_header()
{
    let (ended, flushes, text, behind) = sunk("sunk-prefill", 0, false);
    assert_eq!(ended, fell_at("open"));
    assert!(idle(), "no command is outstanding");
    assert_eq!(behind, [1, 2], "the reads and the picks from the fall on");
    assert_eq!((flushes, text.as_str()), (0, ""));
}

/// SPAN and PAGE: a reading's wait ends at a clock read that fell, and the run ends there. The driver holds
/// the page command of the open part's open reading unanswered, and the clock falls at the first read of
/// that reading's wait and ticks on far below its old mark: by the value the run holds its reads to, the
/// wait's second never passes. The run ends with the fall's sentence at the part `open`, one clock read
/// from the fall on, with no command of the part submitted, and the samples are the header's line and no
/// byte more: no line of the reading stands behind it. A wait that went on by the held reads would make
/// service calls without end.
#[test]
fn a_reading_s_wait_ends_at_a_clock_read_that_fell_and_the_run_ends_there() {
    let (arena, mut disk) = scripted("sunk-page", 256 << 10);
    let (reads, flushes) = (Cell::new(0_u64), Cell::new(0_usize));
    // The reads behind the header's flush, of which the first is the reading's request and the second the
    // first of its wait, the reads from that one on, and the submits that stood at the request.
    let (asked, low, stood) = (Cell::new(0_u64), Cell::new(0_u64), Cell::new(0));
    let submits = || SCRIPT.with_borrow(|script| script.submits.len());
    let clock = || {
        if flushes.get() == 1 {
            if asked.get() == 0 {
                SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
                stood.set(submits());
            }
            asked.set(asked.get() + 1);
        }
        if asked.get() < 2 {
            return 1000 * reads.replace(reads.get() + 1);
        }
        assert_eq!(
            submits(),
            stood.get(),
            "the run submitted a command behind the read that fell"
        );
        low.set(low.get() + 1);
        assert!(
            low.get() < SUNK_READS,
            "the run read its clock {SUNK_READS} times from the read that fell on"
        );
        low.get()
    };
    let mut out = Counted {
        text: Vec::new(),
        flushes: &flushes,
    };
    let ended = ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part open or ahead of it"
    );
    assert_eq!((low.get(), submits()), (1, stood.get()));
    let header = header(256 << 10, 1, PLAN_SHA256, TAPE_SHA256);
    assert_eq!(String::from_utf8(out.text).unwrap(), header + "\n");
    assert_eq!(flushes.get(), 1);
}

/// HELD and SPAN: the held read is submitted no more behind a clock read that fell. The part holds a read
/// and one row, and the clock falls at the part's second turn, with both outstanding, far below its old
/// mark. The drain's pick returns both completions, and the part ends with no command outstanding and no
/// park: the driver took the two submits of the part's first turn and no third, and the held read counts
/// its one completion at its submit's read, since the drain reads no clock. The part read its clock six
/// times: at the held read's submit, at its begin, at its first turn, at the row's start, at the turn that
/// fell and at its end. A part that kept its read in flight behind the fall would submit it again.
#[test]
fn a_held_read_is_submitted_no_more_behind_a_fallen_clock() {
    let (arena, mut disk) = scripted("sunk-held", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(0));
    let reads = Cell::new(0_u64);
    let ticks = || match reads.replace(reads.get() + 1) {
        read @ 0..=3 => 1000 * (read + 1),
        read => {
            assert!(read < SUNK_READS, "the part reads its clock on");
            read
        }
    };
    let clock = Rising {
        clock: &ticks,
        last_us: Cell::new(0),
        fell: Cell::new(false),
    };
    let before = submitted().len();
    let span = rig.open(4, &[row(0, 0, 0)], &clock).unwrap();
    assert_eq!(span, (2000, 4000), "the begin, and an end at the held read");
    assert_eq!(submitted().len() - before, 2, "the held read and the row");
    assert!(idle() && rig.live == 0, "no command is outstanding");
    let counted = Held {
        flying: false,
        heard_us: 1000,
        ok: 1,
        failed: 0,
    };
    assert_eq!((rig.held, reads.get(), rig.parks), (Some(counted), 6, 0));
}

/// SPAN: a turn of the wait for a part's last completions whose own clock read fell picks by no clock. The
/// part holds a read and no row, so its loop ends at once with the held read outstanding, and the read of
/// the first turn that waits for it falls, far below its old mark. That turn makes no pick of its own: the
/// drain picks the held read's completion, which counts at the read's submit and no later, and the part
/// read its clock four times: at the held read's submit, at its begin, at its end and at the turn that
/// fell. A wait that judged the fall ahead of its turn's read alone would pick by that turn and read the
/// clock a fifth time, behind the pick. The completion would still count at the read's submit, since a
/// pick whose own read fell ends what it returned untimed: it would count at the held value of that fifth
/// read only where the pick's own guard were gone as well.
#[test]
fn a_wait_whose_turn_s_read_fell_picks_by_no_clock() {
    let (arena, mut disk) = scripted("sunk-settle", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    let reads = Cell::new(0_u64);
    let ticks = || match reads.replace(reads.get() + 1) {
        read @ 0..=2 => 1000 * (read + 1),
        read => {
            assert!(read < SUNK_READS, "the part reads its clock on");
            read
        }
    };
    let clock = Rising {
        clock: &ticks,
        last_us: Cell::new(0),
        fell: Cell::new(false),
    };
    let span = rig.open(4, &[], &clock).unwrap();
    assert_eq!(span, (2000, 3000));
    assert!(idle(), "no command is outstanding");
    let counted = Held {
        flying: false,
        heard_us: 1000,
        ok: 1,
        failed: 0,
    };
    assert_eq!((rig.held, reads.get()), (Some(counted), 4));
}

/// SPAN: a pick whose own clock read fell ends what it returned untimed. The part holds a read and two
/// rows, both started at its first turn, and that turn's pick returns the three completions. The read
/// behind the pick falls, far below its old mark. Each row is complete with no span, the held read counts
/// its completion at its submit's read and no later, and the part ends with no command outstanding, seven
/// clock reads in: at the held read's submit, at its begin, at its turn, at the two starts, behind the
/// pick and at its end. A pick that ended its completions at the held value of that read would give the
/// first row a span of a millisecond, up to the second row's start, and the held read that mark.
#[test]
fn a_pick_whose_own_read_fell_ends_what_it_returned_untimed() {
    let (arena, mut disk) = scripted("sunk-pick", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    let reads = Cell::new(0_u64);
    let ticks = || match reads.replace(reads.get() + 1) {
        read @ 0..=4 => 1000 * (read + 1),
        read => {
            assert!(read < SUNK_READS, "the part reads its clock on");
            read
        }
    };
    let clock = Rising {
        clock: &ticks,
        last_us: Cell::new(0),
        fell: Cell::new(false),
    };
    let rows = [row(0, 0, 0), row(0, 1, 0)];
    let span = rig.open(4, &rows, &clock).unwrap();
    assert_eq!(span, (2000, 5000), "the begin, and an end at the held read");
    assert!(idle() && rig.live == 0, "no command is outstanding");
    let spans: Vec<_> = rig
        .rows
        .iter()
        .map(|row| (row.start_us, row.span_us))
        .collect();
    assert_eq!(spans, [(4000, 0), (5000, 0)]);
    let counted = Held {
        flying: false,
        heard_us: 1000,
        ok: 1,
        failed: 0,
    };
    assert_eq!((rig.held, reads.get(), rig.parks), (Some(counted), 7, 0));
}

/// SPAN: the fall is told ahead of a failed write of the prefill. The prefill's first write fails, and the
/// clock falls at the read of the prefill's second submit, far below its old mark. The prefill submits no
/// second write, picks the failed one by no clock and returns its own refusal of a failed write. The run
/// ends with the fall's sentence at the part `open`, ahead of the samples header, with the failed status
/// taken and two clock reads made: a step that met a read that fell is judged by the fall. A run that told
/// the step's result first would end with the refusal of the failed write.
#[test]
fn a_fall_is_told_ahead_of_a_failed_write_of_the_prefill() {
    let (arena, mut disk) = scripted("sunk-failed", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.status.push_back(0x0006u16 << 1));
    let reads = Cell::new(0_u64);
    let clock = || match reads.replace(reads.get() + 1) {
        0 => 1000,
        read => {
            assert!(read < SUNK_READS, "the run reads its clock on");
            read
        }
    };
    let mut out = Vec::new();
    let ended = ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part open or ahead of it"
    );
    assert!(
        out.is_empty() && idle(),
        "no header and no command outstanding"
    );
    assert!(SCRIPT.with_borrow(|script| script.status.is_empty()));
    assert_eq!((submitted().len(), reads.get()), (1, 2));
}

/// SPAN and PAGE: the fall is told ahead of a device lost at a reading. The driver's first poll of the
/// admin queue for the open part's open reading fails. The first service call of that reading's wait
/// submits the page command with no poll of that queue, so the driver loses its device inside the second service
/// call, and the clock read behind that call falls, far below its old mark. The wait ends at that read
/// and the reading finds the device lost. The run ends with the fall's sentence at the part `open`, one
/// clock read from the fall on, with the failed poll taken, the prefill's writes submitted and no other
/// data command, and the samples are the header's line and no byte more. A run that told the reading's
/// result first would end with the refusal of a device lost behind that reading.
#[test]
fn a_fall_is_told_ahead_of_a_device_lost_at_a_reading() {
    let (arena, mut disk) = scripted("sunk-lost", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    let (reads, flushes) = (Cell::new(0_u64), Cell::new(0_usize));
    // The polls of the admin queue that stood at the first read behind the header's flush, the reading's
    // request, and the reads from the first one behind a further poll on.
    let (stood, low) = (Cell::new(None), Cell::new(0_u64));
    let polls = || calls().iter().filter(|call| **call == Call::Admin).count();
    let clock = || {
        if flushes.get() == 1 && stood.get().is_none() {
            stood.set(Some(polls()));
        }
        if !stood.get().is_some_and(|stood| polls() > stood) {
            return 1000 * (1 + reads.replace(reads.get() + 1));
        }
        low.set(low.get() + 1);
        assert!(
            low.get() < SUNK_READS,
            "the run read its clock {SUNK_READS} times from the read that fell on"
        );
        low.get()
    };
    let mut out = Counted {
        text: Vec::new(),
        flushes: &flushes,
    };
    let ended = ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part open or ahead of it"
    );
    assert_eq!(low.get(), 1, "the reads from the fall on");
    assert!(SCRIPT.with_borrow(|script| script.admin_rc.is_empty()));
    assert_eq!(submitted().len(), 4096, "the prefill's writes and no row");
    assert!(idle(), "no command is outstanding");
    let header = header(256 << 10, 1, PLAN_SHA256, TAPE_SHA256);
    assert_eq!(String::from_utf8(out.text).unwrap(), header + "\n");
    assert_eq!(flushes.get(), 1);
}

/// SPAN: the count of picks stands behind a fall alone, and the drain's park with it. Under a clock of
/// which no read fell, a part whose one read completes behind 30,000 picks that return nothing, far above
/// the 1,024 at which a part behind a fall ends the case, runs to its end with the row complete, 30,001
/// milliseconds behind its start by its clock and inside its minute, and the drain made no park: the rig
/// counts the parks of its drain, and the count stands at none. A park made anywhere else, in the
/// ordinary poll among them, is none the case sees.
#[test]
fn a_part_of_whose_clock_no_read_fell_counts_no_pick_and_the_drain_makes_no_park() {
    let (arena, mut disk) = scripted("unparked", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    SCRIPT.with_borrow_mut(|script| script.finished.extend(std::iter::repeat_n(0, 30_000)));
    rig.open(4, &[row(0, 0, 0)], &stepped()).unwrap();
    let row = rig.rows[0];
    assert_eq!(
        (row.start_us, row.span_us, row.failed),
        (2000, 30_001_000, false)
    );
    assert_eq!(rig.parks, 0, "the rig parked behind a pick");
}

/// The header's `facts` hold, ahead of the tape's digest that ends them, the SHA-256 of the plan's text as the
/// case read it. Two plans that give the same block, transfer and commands of the longest object, the fixture's
/// and one whose first class holds 8,000 bytes, give two headers, which differ in that digest alone; each digest
/// is the one `sha256sum` prints for a file of the plan's bytes. A plan of the same figures in other bytes, here
/// without its last line feed, is refused: its digest is one the tool's reader prints for no workload.
#[test]
fn the_header_states_the_digest_of_the_plan_the_case_read() {
    let other_sha256 = "b90e100db5a38e8b44ed941b009b62272f4d876dc8969c9cfd93b03590bdf2c4";
    let other = PLAN_TEXT.replace("object_bytes 8192 ", "object_bytes 8000 ");
    let other = Plan::read(&other).unwrap();
    assert_eq!(
        (plan().sha256.as_str(), other.sha256.as_str()),
        (PLAN_SHA256, other_sha256)
    );
    assert_eq!(Plan::read(PLAN_TEXT.trim_end()).unwrap_err(), UNWRITTEN);
    let (arena, mut disk) = scripted("digest", 256 << 10);
    let written = |plan: &Plan| {
        let mut out = Vec::new();
        ran((&mut disk, &arena), plan, 300_000, &stepped(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        text.lines().next().unwrap().to_owned()
    };
    let headers = [&plan(), &other].map(written);
    let stated = |digest: &str| header(256 << 10, 1, digest, TAPE_SHA256);
    assert_eq!(headers, [stated(PLAN_SHA256), stated(other_sha256)]);
}

/// The header's `facts` end with the SHA-256 of the tape's text as the case read it, whole. A key sets the device
/// offset of its read and no row of the samples file carries the key. A tape in which one open row reads key 1 in
/// the place of key 2, a key of the same class, holds the fixture's operations, classes, offsets and counts; its
/// run reads another range of the device and writes the fixture's rows byte for byte. Its header differs from the
/// fixture's in that digest alone, and each digest is the one `sha256sum` prints for a file of the tape's bytes.
#[test]
fn the_header_states_the_digest_of_the_tape_the_case_read() {
    let other_sha256 = "179171e585aa5eca71a84c88993180553ef76ab3915a44fdf8c5335b2437f5ac";
    let exchanged = TAPE_TEXT.replace("[250000,\"get\",2,1,1]", "[250000,\"get\",1,1,1]");
    let other = Tape::of(&exchanged, &plan()).unwrap();
    assert_eq!(
        (tape().sha256.as_str(), other.sha256.as_str()),
        (TAPE_SHA256, other_sha256)
    );
    assert_eq!(
        (tape().open[2], other.open[2]),
        (row(250_000, 2, 1), row(250_000, 1, 1))
    );
    let (mut texts, mut reads) = (Vec::new(), Vec::new());
    // A volume of its own for each run: a run's last reading leaves the driver's list read outstanding, and
    // the first reading of a next run on that driver would take a service call more than this one's.
    for (case, read) in [("keys", &tape()), ("keys-other", &other)] {
        let (arena, mut disk) = scripted(case, 256 << 10);
        let (base, mut out) = (submitted().len(), Vec::new());
        let inputs = (&plan(), read);
        ran_tape((&mut disk, &arena), inputs, 300_000, &stepped(), &mut out).unwrap();
        // The prefill is 4,096 writes of 256 KiB, and the open part's third row is its third command.
        reads.push(submitted()[base + 4096 + 2]);
        texts.push(String::from_utf8(out).unwrap());
    }
    assert_eq!(
        reads,
        [(false, 1_987_352, 31), (false, 906_296, 31)],
        "the range key 2 draws, and the range key 1 draws"
    );
    let stated = |digest: &str| header(256 << 10, 1, PLAN_SHA256, digest);
    let split: Vec<(&str, &str)> = texts
        .iter()
        .map(|text| text.split_once('\n').unwrap())
        .collect();
    assert_eq!(
        [split[0].0, split[1].0],
        [stated(TAPE_SHA256), stated(other_sha256)]
    );
    assert_eq!(
        own_lines(split[0].1),
        own_lines(split[1].1),
        "no row carries its key"
    );
}

/// FLUSH: a driver that captured no facts of its volume is refused by that name, since the case reads from the
/// volume's Identify data whether its completions are durable. The check takes the facts the driver captured,
/// and the case hands it none.
#[test]
fn a_driver_that_captured_no_facts_of_the_volume_is_refused() {
    assert_eq!(
        durable(None).unwrap_err(),
        "the driver captured no facts of the volume"
    );
}

/// The attach facts of the scripted volume with decodable Identify data of its own serial, block and capacity,
/// reporting a volatile write cache where `cached` is set and none where it is not.
fn identified(disk: &ScriptedDisk, cached: bool) -> AttachFacts {
    let geometry = disk.geometry();
    let facts = crate::storage::volume_fixture::facts_for(geometry.capacity, geometry.max_transfer);
    let raw = facts.identify.raw();
    let mut controller = Box::new(*raw.controller());
    // Bit 0 of the controller's VWC byte reports a volatile write cache present.
    controller[std::mem::offset_of!(spdk_sys::spdk_nvme_ctrlr_data, vwc)] |= u8::from(cached);
    let raw = IdentifyRaw::from_parts(raw.record().nsid, controller, Box::new(*raw.namespace()));
    AttachFacts {
        identify: IdentifySnapshot::new(raw, facts.identify.transfer()),
        ..facts
    }
}

/// Gives the scripted volume the facts [`identified`] with no volatile write cache, and scripts SPDK's cache
/// with the same two Identify pages, so the driver's read of that cache behind a page command's poll finds
/// the pages its facts hold.
fn identify_durable(disk: &mut ScriptedDisk) {
    let facts = identified(disk, false);
    let (controller, namespace) = identify_pages(facts.identify.raw());
    SCRIPT.with_borrow_mut(|script| {
        script.controller = Some(controller);
        script.namespace_data = Some(namespace);
    });
    disk.set_facts(facts);
}

/// What the case does between its attach and its stop, over the scripted driver. FLUSH: a volume whose Identify
/// data does not decode or reports a volatile write cache is refused by name, and so is a plan the queue cannot
/// hold; each of these refusals leaves no entry at the samples path and submits no command. On the volume with
/// the cache bit clear the samples file is created for its owner alone and holds the header and the five parts.
/// A failed prefill write ends the call behind the file's creation with no byte written to it. Every return
/// leaves no command outstanding, so the case stops the controller and tears the attach down behind any of them.
#[test]
fn a_refusal_behind_the_attach_leaves_no_samples_file_and_no_command_outstanding() {
    use std::os::unix::fs::PermissionsExt;
    let (arena, mut disk) = scripted("timed", 256 << 10);
    let dir = scratch("raw-volume-timed");
    let samples = dir.join("volume.samples");
    let base = submitted().len();
    let attempt = |disk: &mut ScriptedDisk, plan: &Plan| {
        let rows = reserved(part_rows(8, plan.saturation_s, 8)).unwrap();
        assert!(idle());
        let pages = disk.statistics();
        // SAFETY: the scripted driver holds no command, as asserted, and reaches no command's memory behind its
        // submit call, so the call needs no abort on an unwind.
        let ended = unsafe {
            timed(
                (disk, &pages),
                &arena,
                (plan, &tape(), COMMIT, Arm::default()),
                rows,
                &samples,
                &stepped(),
            )
        };
        assert!(idle(), "no command is outstanding behind the call");
        ended
    };
    // No entry stands at the path, read without following a link there: any other answer than "not found" is no
    // proof of that.
    let unmade = || {
        let absent = match samples.symlink_metadata() {
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            Ok(_) => false,
        };
        absent && submitted().len() == base
    };
    let undecoded = attempt(&mut disk, &plan()).unwrap_err();
    assert!(
        undecoded.starts_with("the volume's completions are not durable (Malformed("),
        "{undecoded}"
    );
    assert!(unmade(), "Identify data that does not decode");
    let cached = identified(&disk, true);
    disk.set_facts(cached);
    assert_eq!(
        attempt(&mut disk, &plan()).unwrap_err(),
        "the volume's completions are not durable (VolatileWriteCache), and the driver holds no flush command"
    );
    assert!(unmade(), "a volatile write cache");
    identify_durable(&mut disk);
    assert_eq!(durable(disk.attach_facts()), Ok(()));
    let crowded = Plan {
        concurrency: 9,
        ..plan()
    };
    assert_eq!(
        attempt(&mut disk, &crowded).unwrap_err(),
        "the driver holds 8 commands, fewer than 9 objects of 1 commands take"
    );
    assert!(unmade(), "a plan the queue cannot hold");
    // The prefill's first queue is eight writes of 256 KiB, and the second of them fails. The pick that returns
    // it returns two writes, the next pick none and the third the six others.
    SCRIPT.with_borrow_mut(|script| {
        script.status.extend([0, 0x0006u16 << 1]);
        script.finished.extend([2, 0, 6]);
    });
    assert_eq!(
        attempt(&mut disk, &plan()).unwrap_err(),
        "a write of the prefill failed below byte 2097152"
    );
    assert!(SCRIPT.with_borrow(|script| script.finished.is_empty()));
    assert_eq!(
        std::fs::read(&samples).unwrap(),
        b"",
        "the file stands, created ahead of the prefill"
    );
    let occupied = attempt(&mut disk, &plan()).unwrap_err();
    assert!(
        occupied.starts_with("the samples file is not created"),
        "an earlier run's file keeps its place: {occupied}"
    );
    std::fs::remove_file(&samples).unwrap();
    assert!(attempt(&mut disk, &plan()).is_ok());
    let mode = std::fs::metadata(&samples).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let text = std::fs::read_to_string(&samples).unwrap();
    let stated = header(256 << 10, 1, PLAN_SHA256, TAPE_SHA256);
    assert_eq!(text.lines().next(), Some(stated.as_str()));
    let written = parts(&text);
    let named: Vec<_> = written.iter().map(|part| part.name.as_str()).collect();
    assert_eq!(named, ["open", "read-1", "read", "write-1", "write"]);
    assert!(written.iter().all(|part| part.end_us > part.begin_us));
    assert!(own_lines(&text).ends_with(&format!(
        "{{\"part\":\"write\",\"end_us\":{}}}\n",
        written[4].end_us
    )));
    cleared(&[&samples], &[&dir]).unwrap();
}

/// A samples file takes its final name only behind a verdict that passed. The case writes the file under its
/// second name, the samples path with the suffix `.pending`. A run that ends with a refusal behind the file's
/// creation, here a failed write of the prefill, leaves the file under the second name and no entry at the
/// samples path: the case's last act returns the run's refusal and touches nothing. A run that ends whole
/// leaves, behind that act, the file with its five parts at the samples path and no entry at the second name.
/// A further run that ends whole while an entry stands at the samples path gives its file no name there: the
/// link replaces nothing, the standing file keeps its bytes and the run's file its second name.
#[test]
fn a_samples_file_takes_its_final_name_only_behind_a_verdict_that_passed() {
    let (arena, mut disk) = scripted("named", 256 << 10);
    identify_durable(&mut disk);
    let dir = scratch("raw-volume-named");
    let samples = dir.join("volume.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    assert_eq!(second, dir.join("volume.samples.pending"));
    let ran = |disk: &mut ScriptedDisk| {
        let rows = reserved(part_rows(8, 1, 8)).unwrap();
        assert!(idle());
        let inputs = (&plan(), &tape(), COMMIT, Arm::default());
        let pages = disk.statistics();
        // SAFETY: the scripted driver holds no command, as asserted, and reaches no command's memory behind its
        // submit call, so the call needs no abort on an unwind.
        let ended = unsafe { timed((disk, &pages), &arena, inputs, rows, &second, &stepped()) };
        assert!(idle(), "no command is outstanding behind the call");
        ended
    };
    let absent = |path: &std::path::Path| {
        let read = path.symlink_metadata();
        read.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    // The prefill's second write fails, behind the file's creation.
    SCRIPT.with_borrow_mut(|script| {
        script.status.extend([0, 0x0006u16 << 1]);
        script.finished.extend([2, 0, 6]);
    });
    let failed = ran(&mut disk);
    assert_eq!(
        concluded(failed, &second, &samples).unwrap_err(),
        "a write of the prefill failed below byte 2097152"
    );
    assert!(absent(&samples), "a run that failed has no file there");
    assert_eq!(
        std::fs::read(&second).unwrap(),
        b"",
        "the failed run's file keeps its second name"
    );
    std::fs::remove_file(&second).unwrap();
    let passed = ran(&mut disk);
    assert!(passed.is_ok(), "{passed:?}");
    assert!(absent(&samples), "the run's end gives the file no name");
    assert_eq!(concluded(passed, &second, &samples), Ok(()));
    assert!(absent(&second), "the second name is removed");
    let text = std::fs::read_to_string(&samples).unwrap();
    let stated = header(256 << 10, 1, PLAN_SHA256, TAPE_SHA256);
    assert_eq!(text.lines().next(), Some(stated.as_str()));
    assert_eq!(parts(&text).len(), 5);
    let again = ran(&mut disk);
    let refused = concluded(again, &second, &samples).unwrap_err();
    let unnamed = "the samples file does not take its final name: ";
    assert!(refused.starts_with(unnamed), "{refused}");
    assert_eq!(
        std::fs::read_to_string(&samples).unwrap(),
        text,
        "the standing file keeps its bytes"
    );
    assert!(!std::fs::read(&second).unwrap().is_empty());
    cleared(&[&samples, &second], &[&dir]).unwrap();
}

/// The directory of the samples path is opened ahead of the link that gives the file its final name: a
/// directory that is not opened ends the case's last act with the file under its second name, whole, and no
/// entry at the samples path. The directory here lets the running user enter it and make and remove its
/// entries and not read it, so its open fails where the link and the second name's removal pass. An open
/// behind the link and the removal that fails leaves the file under neither name. An account that opens a
/// directory without its read bit, as root does, has no such directory: the case then holds that the file
/// takes its final name and writes that the refusal did not run.
#[test]
fn a_samples_directory_that_is_not_opened_leaves_the_file_under_its_second_name() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("raw-volume-unopened");
    let closed = dir.join("closed");
    std::fs::create_dir(&closed).unwrap();
    let samples = closed.join("volume.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    let mut file = created(&second).unwrap();
    file.write_all(b"a run's lines\n").unwrap();
    let moded = |mode: u32| {
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    moded(0o300);
    let unread = std::fs::File::open(&closed).is_err();
    let ended = concluded(Ok(file), &second, &samples);
    moded(0o700);
    if !unread {
        eprintln!("not run: this account opens a directory without its read bit");
        assert_eq!(ended, Ok(()));
        assert_eq!(std::fs::read(&samples).unwrap(), b"a run's lines\n");
        cleared(&[&samples], &[&closed, &dir]).unwrap();
        return;
    }
    assert_eq!(
        std::fs::read(&second).ok().as_deref(),
        Some(&b"a run's lines\n"[..]),
        "the file keeps its second name"
    );
    let named = samples.symlink_metadata();
    assert!(
        named.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
        "no entry is made at the samples path"
    );
    let refused = ended.unwrap_err();
    let unnamed = "the samples file does not take its final name: ";
    assert!(refused.starts_with(unnamed), "{refused}");
    cleared(&[&second], &[&closed, &dir]).unwrap();
}

/// A step that fails behind the link takes the final name back, and the refusal says what became of it. The
/// second name's removal is refused here, behind a link that was made: the final name is removed again, the
/// file stands whole under its second name, and the sentence says that the name is removed and its directory
/// synced. So it does for the longest name that the directory takes with the second one's suffix. Where an entry holds the
/// removal's own name, which the file's inode and this process give, the final name stands and the sentence says that it
/// may. Where the directory's sync behind that removal fails, the sentence says that the removal is not
/// settled. It says the same where the unlink itself fails: the final name is free by then, and the file stands at the
/// removal's own name and at its second one.
/// Another file that takes the final name while the second name's removal is refused stays there with its
/// bytes, and a final name that is gone by then is not said to be removed, and its directory is synced as well. Where the
/// second name no longer holds the
/// file, the final name is its last one and is not withdrawn. The second name's removal is the case's own. It asks that it is
/// given the second name, and refuses. The link, the final name's removal and its syncs are the run's, but for one unlink
/// and one sync that fail.
#[test]
fn a_step_that_fails_behind_the_link_takes_the_final_name_back_and_says_what_became_of_it() {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    const LINES: &[u8] = b"a run's lines\n";
    const OTHER: &[u8] = b"another writer's lines\n";
    let longest = |dir: &Path| {
        let directory = std::fs::File::open(dir).unwrap();
        // SAFETY: `__errno_location` returns this thread's own errno cell, and `directory` keeps its file descriptor
        // open throughout the call.
        let limit = unsafe {
            *libc::__errno_location() = 0;
            libc::fpathconf(directory.as_raw_fd(), libc::_PC_NAME_MAX)
        };
        let error = std::io::Error::last_os_error();
        let limit = usize::try_from(limit).unwrap_or_else(|_| {
            let why = match error.raw_os_error() {
                Some(0) | None => String::new(),
                Some(_) => format!(": {error}"),
            };
            panic!("premise: the scratch directory states how long a name may be{why}")
        });
        // The path's last byte is the NUL that ends it, which `PATH_MAX` counts.
        let whole = (dir.as_os_str().len().checked_add("/".len()))
            .and_then(|ahead| ahead.checked_add(limit))
            .filter(|whole| *whole < libc::PATH_MAX as usize);
        let name = whole.and_then(|_| limit.checked_sub(super::PENDING.len()));
        "v".repeat(name.expect("premise: the scratch path leaves room for the longest name"))
    };
    // The long name comes first: its premise names a scratch path that leaves it no room, and a path with too little room
    // for the short name's second one would else fail with no word of it.
    for long in [true, false] {
        let dir = scratch("raw-volume-settled");
        let name = match long {
            true => longest(&dir),
            false => "volume.samples".to_owned(),
        };
        let samples = dir.join(name);
        let second = placed_below(&samples, |_| Ok(())).unwrap();
        let mut file = created(&second).unwrap();
        file.write_all(LINES).unwrap();
        let inode = |path: &Path| match std::fs::symlink_metadata(path) {
            Ok(meta) => Some(meta.ino()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("{}: {error}", path.display()),
        };
        let own = inode(&second);
        let held = || std::io::Error::other("the second name is held");
        // The refusal behind a second name's removal that runs `act` and then fails, with the directory's sync `synced`.
        let refused_by = |act: &dyn Fn(), synced: fn(&std::fs::File) -> std::io::Result<()>| {
            let removed = |entry: &Path| {
                assert_eq!(entry, second.as_path());
                act();
                Err(held())
            };
            let refused = named((&second, &file), &samples, removed, synced).unwrap_err();
            let said = "the samples file's final name is not settled: the second name is held; ";
            refused.strip_prefix(said).expect(&refused).to_owned()
        };
        let refused = |act: &dyn Fn()| refused_by(act, std::fs::File::sync_all);
        let again = "the name is removed again and its directory synced";
        assert_eq!(refused(&|| {}), again);
        assert_eq!((inode(&samples), inode(&second)), (None, own), "{again}");
        assert_eq!(std::fs::read(&second).unwrap(), LINES);

        SCRIPT.set(Some(Script {
            outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let unsynced = refused(&|| {});
        SCRIPT.take();
        let eio = std::io::Error::from_raw_os_error(libc::EIO);
        let unsettled = "the name may still stand, since its removal is not settled either: ";
        assert_eq!(unsynced, format!("{unsettled}{eio}"));

        let way = format!(
            ".raw-samples.{}.{}.pending.pending",
            own.unwrap(),
            std::process::id()
        );
        let way = dir.join(way);
        let unlink = (RecordStep::Unlink, Scripted::Errno(libc::EIO));
        SCRIPT.set(Some(Script {
            outcomes: vec![unlink],
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let kept = refused(&|| {});
        let reached = SCRIPT.take().unwrap().reached;
        let failed = reached.contains(&(unlink.0, Some(unlink.1)));
        assert!(failed, "premise: the unlink failed: {reached:?}");
        assert_eq!(kept, format!("{unsettled}{eio}"));
        assert_eq!(
            (inode(&samples), inode(&way), inode(&second)),
            (None, own, own),
            "{kept}"
        );
        for stands in [&way, &second] {
            assert_eq!(std::fs::read(stands).unwrap(), LINES, "{stands:?}");
        }
        std::fs::remove_file(&way).unwrap();

        let planted = std::cell::Cell::new(None);
        let take = |at: &Path| {
            let side = dir.join("side");
            std::fs::write(&side, OTHER).unwrap();
            std::fs::rename(&side, at).unwrap();
            planted.set(inode(at));
        };
        let stays = "another file stands at that name and stays, and the samples file keeps its second name";
        assert_eq!(refused(&|| take(&samples)), stays);
        assert_eq!(std::fs::read(&samples).unwrap(), OTHER, "the other file");
        assert_eq!((inode(&samples), inode(&second)), (planted.get(), own));
        assert_eq!(std::fs::read(&second).unwrap(), LINES, "{stays}");
        std::fs::remove_file(&samples).unwrap();

        let gone = "that name had gone already, its directory is synced, and the file keeps its second name";
        let removes = || std::fs::remove_file(&samples).unwrap();
        assert_eq!(refused(&removes), gone);
        assert_eq!((inode(&samples), inode(&second)), (None, own), "{gone}");
        let unsynced = refused_by(&removes, |_| Err(std::io::Error::other("no sync")));
        let failed = "that name had gone already, and the sync of the directory failed: no sync";
        assert_eq!(unsynced, failed);

        assert!(placed_below(&way, |_| Ok(())).is_err(), "no output's name");
        std::fs::create_dir(&way).unwrap();
        let blocked = refused(&|| {});
        let stands = std::io::Error::from_raw_os_error(libc::EEXIST);
        assert_eq!(blocked, format!("{unsettled}{stands}"));
        assert_eq!((inode(&samples), inode(&second)), (own, own), "{blocked}");
        assert_eq!(std::fs::read(&samples).unwrap(), LINES, "{blocked}");
        std::fs::remove_dir(&way).unwrap();
        std::fs::remove_file(&samples).unwrap();

        let last = "the final name was not withdrawn, since the second name was not seen to hold the file, and its directory is synced";
        assert_eq!(refused(&|| take(&second)), last);
        assert_eq!(inode(&samples), own, "the file's last name");
        assert_eq!(std::fs::read(&samples).unwrap(), LINES, "{last}");
        assert_eq!(std::fs::read(&second).unwrap(), OTHER);
        cleared(&[&samples, &second], &[&dir]).unwrap();
    }
}

/// A sync that fails behind the second name's removal leaves the samples file under its final name, its one
/// name: a run that passed keeps its samples. The removal is the file system's, and the directory's sync is the
/// case's own, which fails. The refusal says that the second name is gone, that the final name was not withdrawn and
/// that the sync failed. The file holds its bytes there, and its second name is gone. A step that took the final name
/// back there would remove the file's only name.
#[test]
fn a_sync_that_fails_behind_the_removal_keeps_the_samples_file_under_its_final_name() {
    use std::io::Write;
    let dir = scratch("raw-volume-unsynced");
    let samples = dir.join("volume.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    let mut file = created(&second).unwrap();
    file.write_all(b"a run's lines\n").unwrap();
    let removed = |entry: &std::path::Path| std::fs::remove_file(entry);
    let unsynced = |_: &std::fs::File| Err(std::io::Error::other("the directory takes no sync"));
    let refused = named((&second, &file), &samples, removed, unsynced).unwrap_err();
    assert_eq!(
        refused,
        "the samples file's final name is not settled: the second name is gone, the final name was not \
         withdrawn, and the sync of the directory failed: the directory takes no sync"
    );
    assert_eq!(
        std::fs::read(&samples).unwrap(),
        b"a run's lines\n",
        "the file keeps its one name"
    );
    let gone = second.symlink_metadata();
    assert!(
        gone.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
        "the second name is removed"
    );
    cleared(&[&samples], &[&dir]).unwrap();
}

/// A second name that is no entry at its removal, as behind another process that removed it between the link
/// and that step, leaves the final name the file's one name: the step goes on to the sync and passes, and the
/// file holds its bytes under the final name. The removal here is the case's own: it removes the entry and
/// reports that it found none. A step that took the final name back for that error would remove the file's
/// only name.
#[test]
fn a_second_name_that_is_gone_at_its_removal_leaves_the_final_name_standing() {
    use std::io::Write;
    let dir = scratch("raw-volume-gone");
    let samples = dir.join("volume.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    let mut file = created(&second).unwrap();
    file.write_all(b"a run's lines\n").unwrap();
    let gone = |entry: &std::path::Path| {
        std::fs::remove_file(entry)?;
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    };
    let synced = std::fs::File::sync_all;
    let settled = named((&second, &file), &samples, gone, synced);
    assert_eq!(settled, Ok(()));
    assert_eq!(std::fs::read(&samples).unwrap(), b"a run's lines\n");
    cleared(&[&samples], &[&dir]).unwrap();
}

/// The sentence by which the rig refuses the range of `len` bytes of the class `class`: it ends the case ahead of
/// the clock's read, with no submit recorded, no row opened and no queue entry taken.
fn refused_range(rig: &mut Rig<'_, '_, ScriptedDisk>, class: usize, len: u32) -> String {
    refused_at(rig, (false, class), 0, len)
}

/// [`refused_range`] for the read, or the write where `write` is set, of the range at `start`.
fn refused_at(
    rig: &mut Rig<'_, '_, ScriptedDisk>,
    (write, class): (bool, usize),
    start: u64,
    len: u32,
) -> String {
    let (base, free) = (submitted().len(), rig.free.len());
    let clock = || -> u64 { panic!("the clock is read for a range outside the form") };
    let submit = std::panic::AssertUnwindSafe(|| rig.submit(write, class, start, len, &clock));
    let ended = std::panic::catch_unwind(submit).unwrap_err();
    assert_eq!(submitted().len(), base, "a range of {len} bytes");
    assert_eq!((rig.rows.len(), rig.live, rig.free.len()), (0, 0, free));
    *ended.downcast::<String>().unwrap()
}

/// EXTENT at the submit: the rig holds a range's end to the shape's span ahead of the clock's read and of the
/// first command, whatever its caller derived the start from. The scripted volume holds eight blocks above the
/// plan's span, so the device itself would take a write there. A write that ends one block behind the span is
/// refused with no command submitted, as is a range whose end passes the last byte a start counts, and the
/// write that ends at the span is taken.
#[test]
fn a_range_that_ends_behind_the_span_is_refused_ahead_of_its_first_command() {
    let (arena, mut disk) = scripted("spanned", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    let span = rig.shape.span;
    assert_eq!((span, rig.shape.sector), (GIB, 512));
    assert!(
        span + 512 <= VOLUME,
        "the device holds the block behind the span"
    );
    assert_eq!(
        refused_at(&mut rig, (true, 0), span - 4096 + 512, 4096),
        format!(
            "a range of 4096 bytes at {} ends behind the span of {span} bytes",
            span - 4096 + 512
        )
    );
    assert_eq!(
        refused_at(&mut rig, (true, 0), span, 512),
        format!("a range of 512 bytes at {span} ends behind the span of {span} bytes")
    );
    assert_eq!(
        refused_at(&mut rig, (false, 0), u64::MAX - 511, 1024),
        format!(
            "a range of 1024 bytes at {} ends behind the span of {span} bytes",
            u64::MAX - 511
        )
    );
    let clock = stepped();
    rig.submit(true, 0, span - 4096, 4096, &clock).unwrap();
    assert_eq!(submitted(), [(true, (span - 4096) / 512, 8)]);
    assert_eq!((rig.rows.len(), rig.live, rig.free.len()), (1, 1, 7));
    while rig.live > 0 {
        rig.poll(clock(), &clock);
    }
    assert!(idle() && !rig.rows[0].failed);
}

/// The rig submits a range only in its form, and judges it ahead of the clock's read and of the first command, so
/// a range outside it opens no row and leaves no command outstanding: a length of no byte, a length that is no
/// multiple of the device's block, here 512 bytes on a shape of 4,096-byte blocks, a range of 256 commands, one
/// more than a row counts, a class above the 255 a row names, and a range of nine commands on a queue with eight
/// free entries.
#[test]
fn a_range_outside_the_rig_s_form_is_refused_ahead_of_its_first_command() {
    let (arena, mut disk) = scripted("formed", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    assert_eq!(
        refused_range(&mut rig, 0, 0),
        "a range of 0 bytes is no positive multiple of the device's 512-byte block"
    );
    assert_eq!(
        refused_range(&mut rig, 256, 512),
        "the class 256 is above the 255 a row names"
    );
    rig.shape.sector = 4096;
    assert_eq!(
        refused_range(&mut rig, 0, 512),
        "a range of 512 bytes is no positive multiple of the device's 4096-byte block"
    );
    assert_eq!(
        refused_range(&mut rig, 0, 4096 + 512),
        "a range of 4608 bytes is no positive multiple of the device's 4096-byte block"
    );
    rig.shape.transfer = 4096;
    assert_eq!(
        refused_range(&mut rig, 0, 256 * 4096),
        "a range of 1048576 bytes takes more commands than the 255 a row counts"
    );
    assert_eq!(
        refused_range(&mut rig, 0, 9 * 4096),
        "the queue has no free entry for each command of a range of 36864 bytes"
    );
    // A range in the form is taken: eight commands of one block each, on the eight free entries, of the last
    // class a row names.
    let clock = stepped();
    rig.submit(false, 255, 0, 8 * 4096, &clock).unwrap();
    assert_eq!(
        (
            rig.rows[0].left,
            rig.rows[0].class,
            rig.live,
            rig.free.len()
        ),
        (8, 255, 1, 0)
    );
    while rig.live > 0 {
        rig.poll(clock(), &clock);
    }
    assert!(idle());
}

/// A row counts each of its commands and stays in flight until the last of them completed. On a queue of 264
/// entries at a transfer of one unit, a range of 256 commands is refused although the queue has an entry for
/// each, and a read of 255 commands is taken: the picks return one completion each, the row counts one command
/// fewer behind each, and it ends at the 255th.
#[test]
fn a_row_of_255_commands_ends_at_its_last_completion() {
    let (arena, mut disk) = scripted_queued("counted", 4096, VOLUME / 512, 264);
    let mut rig = rigged(&mut disk, &arena, 8);
    assert_eq!((rig.shape.transfer, rig.free.len()), (4096, 264));
    assert_eq!(
        refused_range(&mut rig, 0, 256 * 4096),
        "a range of 1048576 bytes takes more commands than the 255 a row counts"
    );
    SCRIPT.with_borrow_mut(|script| script.finished.extend(std::iter::repeat_n(1, 255)));
    let clock = stepped();
    rig.submit(false, 0, 0, 255 * 4096, &clock).unwrap();
    assert_eq!((rig.rows[0].left, rig.live, rig.free.len()), (255, 1, 9));
    for done in 1..=255usize {
        rig.poll(clock(), &clock);
        let row = rig.rows[0];
        assert_eq!(usize::from(row.left), 255 - done, "behind pick {done}");
        assert_eq!(
            (rig.live, rig.free.len()),
            (usize::from(done < 255), 9 + done),
            "behind pick {done}"
        );
    }
    // The clock's first read is the row's start, and the 255th read behind it its end.
    assert_eq!((rig.rows[0].start_us, rig.rows[0].span_us), (0, 510_000));
    assert!(idle() && SCRIPT.with_borrow(|script| script.finished.is_empty()));
}

/// A part begins on a rig with no command outstanding: the rows' storage is emptied for the part's rows, and a
/// completion of an earlier row would name a row the storage no longer holds, or the row that took its place.
/// A read is started and the open part is entered with its command outstanding.
#[test]
#[should_panic(expected = "a part begins while a command of an earlier row is outstanding")]
fn a_part_that_begins_with_a_command_outstanding_ends_the_case() {
    let (arena, mut disk) = scripted("begun", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    let clock = stepped();
    assert!(rig.start(row(0, 0, 0), false, &clock).unwrap());
    rig.open(4, &[], &clock).unwrap();
}

/// A refusal of the driver behind an accepted command of the same row ends the case there: the submit does not
/// return with that command's queue entry held and no row to count it. A read of the large object is two
/// commands, and the driver takes the first and refuses the second for lack of memory.
#[test]
#[should_panic(expected = "the driver refused a command it had a free entry for")]
fn a_refused_command_behind_an_accepted_one_of_its_row_ends_the_case() {
    let (arena, mut disk) = scripted("refused", 128 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.extend([0, -libc::ENOMEM]));
    rig.start(row(0, 0, 2), false, &stepped()).unwrap();
}

/// GONE: a refusal for a lost device ends the case as any other where a command is outstanding, and the rig
/// judges that by its queue entries. The driver takes the first command of the large object's read and
/// refuses the second as for a removed queue: the row is counted only behind its submits, so no row is
/// outstanding by the count while the first command's entry is held.
#[test]
#[should_panic(expected = "the driver refused a command it had a free entry for")]
fn a_command_refused_for_a_lost_device_behind_an_accepted_one_of_its_row_ends_the_case() {
    let (arena, mut disk) = scripted("gone-split", 128 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.extend([0, -libc::ENXIO]));
    rig.start(row(0, 0, 2), false, &stepped()).unwrap();
}

/// GONE: the held read is a command outstanding, though it counts for no row. With the read in flight the
/// driver refuses a row's one command as for a removed queue, and the case ends there.
#[test]
#[should_panic(expected = "the driver refused a command it had a free entry for")]
fn a_command_refused_for_a_lost_device_beside_the_held_read_ends_the_case() {
    let (arena, mut disk) = scripted("gone-held", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    rig.hold().unwrap();
    assert_eq!(rig.live, 0, "the held read is no row's command");
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
    rig.start(row(0, 0, 0), false, &stepped()).unwrap();
}

/// An open row's offset is `floor(index * 1,000,000 / rate)`, the row's place multiplied before the division:
/// at three rows a second the offsets are 0, 333,333, 666,666, 1,000,000, 1,333,333 and 1,666,666 microseconds,
/// where a period cut to 333,333 microseconds would put the fourth row at 999,999. The rows below one second are
/// the first three, and a row behind the cut is still read as the row of its place.
#[test]
fn an_open_row_s_offset_is_its_place_over_the_rate_cut_once() {
    let (ahead, behind) = TAPE_TEXT.split_once("{\"section\":\"open\"").unwrap();
    let (_, behind) = behind.split_once("{\"section\":\"saturation\"").unwrap();
    let thirds = format!(
        "{ahead}{{\"section\":\"open\",\"rows\":6,\"rate\":3}}
[0,\"get\",2,1,1]
[333333,\"get\",4,3,1]
[666666,\"get\",2,1,1]
[1000000,\"get\",5,0,1]
[1333333,\"get\",3,0,1]
[1666666,\"get\",3,0,1]
{{\"section\":\"saturation\"{behind}"
    );
    let offsets = |steady_us: u64| {
        let read = Tape::read(&thirds, steady_us, 8).unwrap();
        assert_eq!((read.load.len(), read.saturation.len()), (4, 4));
        read.open
            .iter()
            .map(|row| row.offset_us)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        offsets(2_000_000),
        [0, 333_333, 666_666, 1_000_000, 1_333_333, 1_666_666]
    );
    assert_eq!(offsets(1_000_000), [0, 333_333, 666_666]);
    assert_eq!(offsets(1_000_001), [0, 333_333, 666_666, 1_000_000]);
    let cut = thirds.replacen("[1000000,", "[999999,", 1);
    assert_eq!(
        Tape::read(&cut, 1_000_000, 8).unwrap_err(),
        "row 3 of the tape's section open does not read",
        "the first row behind the cut"
    );
    let late = thirds.replacen("[1666666,", "[1666665,", 1);
    assert_eq!(
        Tape::read(&late, 1_000_000, 8).unwrap_err(),
        "row 5 of the tape's section open does not read"
    );
}

/// [`admitted`] for texts a case holds, in the default run: each loader hands over a copy of its text.
fn admitted_of(
    plan: &str,
    tape: &str,
    commit: &str,
) -> Result<(Plan, Tape, u32, Vec<Stamp>), String> {
    let arm = Arm::default();
    admitted(|| Ok(plan.to_owned()), |_| Ok(tape.to_owned()), commit, arm)
}

/// What the case fixes ahead of the attach, beside the samples path: it reads the plan and the tape the plan
/// runs, asks the driver for four commands an object of the plan's concurrency and 64 at least, and reserves the
/// rows of a part for that tape and plan. Each input it refuses is refused by its own sentence, one bad input at
/// a time and in this order: the plan, the tape, the commit, a plan that sets `raw_flush`.
#[test]
fn the_inputs_are_read_checked_and_reserved_ahead_of_the_attach() {
    let (read, rows, depth, storage) = admitted_of(PLAN_TEXT, TAPE_TEXT, COMMIT).unwrap();
    assert_eq!((read, rows), (plan(), tape()));
    assert_eq!((depth, storage.len(), storage.capacity()), (64, 0, 300_000));
    let crowded = PLAN_TEXT.replace("concurrency 2", "concurrency 17");
    let crowded = crowded.replace("saturation_s 1", "saturation_s 2");
    let (read, _, depth, storage) = admitted_of(&crowded, TAPE_TEXT, COMMIT).unwrap();
    assert_eq!((read.concurrency, read.saturation_s), (17, 2));
    assert_eq!(
        (depth, storage.capacity()),
        (68, 600_000),
        "the queue and the rows follow the plan"
    );
    let refused = |plan: &str, tape: &str, commit: &str| {
        admitted_of(plan, tape, commit).map(drop).unwrap_err()
    };
    let unbounded = PLAN_TEXT.replace("concurrency 2", "concurrency 0");
    let flushed = PLAN_TEXT.replace("raw_flush false", "raw_flush true");
    let (ahead, _) = TAPE_TEXT.split_once("{\"section\":\"open\"").unwrap();
    let most = PART_ROWS_MAX as u64 + 1;
    let long = format!("{ahead}{{\"section\":\"open\",\"rows\":{most},\"rate\":{most}}}\n");
    let short = &COMMIT[1..];
    let concurrency = "the plan's concurrency is outside 1 to 1024";
    let open = "the tape's open section holds more than 33554432 rows inside steady_s";
    let commit = "KESTRIKE_RAW_COMMIT is not 40 lowercase hexadecimal digits";
    let flush = "the plan sets raw_flush, and the driver holds no flush command";
    assert_eq!(refused(&unbounded, TAPE_TEXT, COMMIT), concurrency);
    assert_eq!(refused(PLAN_TEXT, &long, COMMIT), open);
    assert_eq!(refused(PLAN_TEXT, TAPE_TEXT, short), commit);
    assert_eq!(
        refused(PLAN_TEXT, TAPE_TEXT, &COMMIT.to_uppercase()),
        commit
    );
    assert_eq!(refused(&flushed, TAPE_TEXT, COMMIT), flush);
    assert_eq!(refused(&unbounded, &long, short), concurrency);
    assert_eq!(refused(&flushed, &long, short), open);
    assert_eq!(refused(&flushed, TAPE_TEXT, short), commit);
}

/// The plan is loaded, read and judged ahead of the tape's load. A plan out of form beside a tape path that
/// names no file is refused with the plan's reason, and the tape's loader is not called; the plan that reads
/// beside that path is refused with the tape's path's error, and a plan path that names no file with the
/// plan's.
#[test]
fn a_plan_out_of_form_is_refused_ahead_of_the_tape_s_load() {
    let dir = scratch("raw-volume-loaded");
    let absent = dir.join("absent.tape");
    let unbounded = PLAN_TEXT.replace("concurrency 2", "concurrency 0");
    let called = Cell::new(0);
    let tape = |bound| {
        called.set(called.get() + 1);
        loaded("KESTRIKE_RAW_TAPE", &absent, bound)
    };
    let refused = admitted(|| Ok(unbounded), tape, COMMIT, Arm::default()).map(drop);
    assert_eq!(
        refused.unwrap_err(),
        "the plan's concurrency is outside 1 to 1024"
    );
    assert_eq!(called.get(), 0, "the tape's path is not opened");
    let unloaded = "No such file or directory (os error 2)";
    let refused = admitted(|| Ok(PLAN_TEXT.to_owned()), tape, COMMIT, Arm::default()).map(drop);
    assert_eq!(
        refused.unwrap_err(),
        format!("KESTRIKE_RAW_TAPE: {unloaded}")
    );
    assert_eq!(called.get(), 1);
    let plan = || loaded("KESTRIKE_RAW_PLAN", &dir.join("absent.plan"), PLAN_BYTES);
    let refused = admitted(plan, tape, COMMIT, Arm::default()).map(drop);
    assert_eq!(
        refused.unwrap_err(),
        format!("KESTRIKE_RAW_PLAN: {unloaded}")
    );
    assert_eq!(called.get(), 1, "no tape behind a plan that is not loaded");
    cleared(&[], &[&dir]).unwrap();
}

/// The loader judges a plan's file ahead of the plan's reader and its digest, and opens no file to wait on it.
/// A file of the fixture plan and a ninth line is handed over whole at 16,384 bytes, where [`Plan::read`]
/// refuses its lines, and is refused by the loader at one byte more, with the bound in the loader's sentence
/// and the tape's loader not called: no byte of a file past the bound reaches the plan's reader. The longest
/// text a plan's form writes, 255 numbers of 20 digits in each of its two lists, holds 10,923 bytes and is
/// loaded whole. A file that yields more bytes than the length it reports is refused by the bytes the loader
/// reads, with fewer than 65,536 bytes live on the case's thread at the most where the file yields megabytes:
/// the kernel's table of symbols, which reports no byte, where the host gives it, and where not the case
/// writes that this part did not run. A FIFO with no writer, at the plan's path and at the tape's, is refused
/// by its type: each load runs on a thread of its own, and one that waited for a writer would stand past the
/// bound of the wait, behind which the case lets it go by a writer's open. A tape's file above the plan's
/// bound is loaded whole, byte for byte, at a bound of its own length.
#[test]
fn the_loader_refuses_a_plan_s_file_past_its_bound_and_a_fifo_ahead_of_the_plan_s_reader() {
    use std::os::unix::fs::OpenOptionsExt as _;
    let dir = scratch("raw-volume-bounded");
    let (plan, fifo, tape) = (dir.join("plan"), dir.join("fifo"), dir.join("tape"));
    let padded = |bytes: usize| format!("{PLAN_TEXT}{}", "9".repeat(bytes - PLAN_TEXT.len()));
    let called = Cell::new(0);
    let uncalled = |_| {
        called.set(called.get() + 1);
        Err("the tape's loader is called".to_owned())
    };
    let load = || loaded("KESTRIKE_RAW_PLAN", &plan, PLAN_BYTES);
    std::fs::write(&plan, padded(16_384)).unwrap();
    assert_eq!(load().map(|text| text.len()), Ok(16_384));
    let refused = admitted(load, uncalled, COMMIT, Arm::default()).map(drop);
    assert_eq!(
        refused.unwrap_err(),
        "the plan's lines or classes are outside its form"
    );
    std::fs::write(&plan, padded(16_385)).unwrap();
    let past = "KESTRIKE_RAW_PLAN: the file holds more than the 16384 bytes its text is read to";
    let refused = admitted(load, uncalled, COMMIT, Arm::default()).map(drop);
    assert_eq!(refused.unwrap_err(), past);
    assert_eq!(called.get(), 0, "no tape behind a plan that is not loaded");
    let numbers = vec![u64::MAX.to_string(); CLASSES].join(" ");
    let lines = PLAN.iter().enumerate().map(|(at, name)| match at {
        0 | 1 => format!("{name} {numbers}\n"),
        7 => format!("{name} false\n"),
        _ => format!("{name} {}\n", u64::MAX),
    });
    let longest: String = lines.collect();
    assert_eq!((PLAN.len(), longest.len()), (8, 10_923));
    std::fs::write(&plan, &longest).unwrap();
    assert_eq!(load().as_deref(), Ok(longest.as_str()));
    let symbols = std::path::Path::new("/proc/kallsyms");
    let reported = symbols.metadata().map(|meta| (meta.is_file(), meta.len()));
    let yielded = std::fs::read(symbols).map_or(0, |bytes| bytes.len());
    if matches!(reported, Ok((true, 0))) && yielded > 1 << 20 {
        crate::instrument::reset_peak();
        let before = crate::instrument::live_bytes();
        let refused = loaded("KESTRIKE_RAW_PLAN", symbols, PLAN_BYTES);
        let grown = crate::instrument::peak_bytes().wrapping_sub(before);
        assert_eq!(refused.unwrap_err(), past);
        assert!(
            grown < 65_536,
            "{grown} bytes live at the most for a file that yields {yielded}"
        );
    } else {
        eprintln!("not run: this host gives no file that yields more bytes than it reports");
    }

    let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `path` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    for (name, limit) in [
        ("KESTRIKE_RAW_PLAN", PLAN_BYTES),
        ("KESTRIKE_RAW_TAPE", u64::MAX),
    ] {
        let (sent, ended) = std::sync::mpsc::channel();
        let at = fifo.clone();
        let loader = std::thread::spawn(move || sent.send(loaded(name, &at, limit)));
        let read = ended.recv_timeout(std::time::Duration::from_secs(20));
        while read.is_err() && !loader.is_finished() {
            let mut writer = std::fs::OpenOptions::new();
            drop(
                writer
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&fifo),
            );
            std::thread::yield_now();
        }
        loader.join().unwrap().unwrap();
        assert_eq!(
            read,
            Ok(Err(format!("{name}: the opened file is no regular file"))),
            "the loader waits for no writer"
        );
    }

    let long = long_tape(1024);
    assert!(long.len() > 16_385, "{} bytes", long.len());
    std::fs::write(&tape, &long).unwrap();
    let whole = loaded("KESTRIKE_RAW_TAPE", &tape, long.len() as u64);
    assert_eq!(whole.as_deref(), Ok(long.as_str()));
    cleared(&[&plan, &fifo, &tape], &[&dir]).unwrap();
}

/// A tape of the fixture's sections whose open section holds `rows` rows at eight a second, of which a plan of
/// one steady second keeps the first eight: a text of many bytes that reads into few rows.
fn long_tape(rows: u64) -> String {
    let opening = "{\"section\":\"open\",\"rows\":8,\"rate\":8}\n";
    let (ahead, behind) = TAPE_TEXT.split_once(opening).unwrap();
    let (_, behind) = behind.split_once("{\"section\":\"saturation\"").unwrap();
    let mut text = format!("{ahead}{{\"section\":\"open\",\"rows\":{rows},\"rate\":8}}\n");
    for index in 0..rows {
        text.push_str(&format!("[{},\"get\",2,1,1]\n", index * 125_000));
    }
    text + "{\"section\":\"saturation\"" + behind
}

/// Each text is dropped where its reading ends, ahead of the reservation of the rows' storage. A tape of
/// 50,000 open rows, of which the plan's one steady second keeps eight, is a text above a megabyte that reads
/// into a few hundred bytes of rows. The most bytes live on the case's thread while the inputs are admitted,
/// above those live before, stay below the rows' storage and the tape's text together: the text is not live
/// while the storage is reserved and touched.
#[test]
fn the_tape_s_text_is_dropped_ahead_of_the_rows_reservation() {
    let tape = long_tape(50_000);
    let storage = 300_000 * size_of::<Stamp>();
    assert!(tape.len() > 1_000_000, "a tape of {} bytes", tape.len());
    crate::instrument::reset_peak();
    let before = crate::instrument::live_bytes();
    let inputs = admitted_of(PLAN_TEXT, &tape, COMMIT);
    let grown = crate::instrument::peak_bytes().wrapping_sub(before);
    let (_, read, _, rows) = inputs.unwrap();
    assert_eq!(
        (read.open.len(), rows.capacity() * size_of::<Stamp>()),
        (8, storage)
    );
    assert!(
        (storage..storage + tape.len()).contains(&grown),
        "{grown} bytes live at the most, with a storage of {storage} and a text of {}",
        tape.len()
    );
}

/// INPUTS: a file that reports more bytes than the bound its loader is handed is refused by its length, with
/// none of its bytes held, and a file at its bound is read whole. The case hands the loader bounds of its own.
/// A tape's file of 50,000 open rows, above a megabyte, is read byte for byte at a bound of its length, with
/// its bytes live on the case's thread, and is refused at a bound one byte below, with fewer than 4,096 bytes
/// live at the most: the loader's sentence and the path, and no byte of the file. A file one byte above a
/// plan's bound is refused the same way. A loader that judged the length only behind its read would refuse
/// each file as well, with the file's bytes live.
#[test]
fn a_file_above_its_bound_is_refused_by_its_length_with_none_of_its_bytes_held() {
    let dir = scratch("raw-volume-length");
    let path = dir.join("launched");
    let long = long_tape(50_000);
    let bytes = long.len() as u64;
    assert!(bytes > 1 << 20, "a tape of {bytes} bytes");
    std::fs::write(&path, &long).unwrap();
    let live = |name: &str, limit: u64| {
        crate::instrument::reset_peak();
        let before = crate::instrument::live_bytes();
        let text = loaded(name, &path, limit);
        let grown = crate::instrument::peak_bytes().wrapping_sub(before);
        (text, grown as u64)
    };
    let (whole, grown) = live("KESTRIKE_RAW_TAPE", bytes);
    assert_eq!(whole.as_deref(), Ok(long.as_str()));
    assert!(grown >= bytes, "{grown} bytes live for a file of {bytes}");
    drop(whole);
    let (refused, grown) = live("KESTRIKE_RAW_TAPE", bytes - 1);
    let past = |name: &str, limit: u64| {
        Err(format!(
            "{name}: the file holds more than the {limit} bytes its text is read to"
        ))
    };
    assert_eq!(refused, past("KESTRIKE_RAW_TAPE", bytes - 1));
    assert!(grown < 4096, "{grown} bytes live for a refused file");
    std::fs::write(&path, "9".repeat(16_385)).unwrap();
    let (refused, grown) = live("KESTRIKE_RAW_PLAN", PLAN_BYTES);
    assert_eq!(refused, past("KESTRIKE_RAW_PLAN", 16_384));
    assert!(grown < 4096, "{grown} bytes live for a refused file");
    cleared(&[&path], &[&dir]).unwrap();
}

/// INPUTS: a length whose bytes find no memory is refused by that name. The loader asks the allocator for
/// nothing ahead of the room of the file's length: a load of an empty file counts no allocation on the case's
/// thread, so the one refusal the case arms ahead of a load meets that reservation. The load is then refused
/// as no memory for the file's bytes, with the refusal counted once, and the same file is loaded whole behind
/// it. A loader that passed over the failed reservation would read the file and hand its text over. The
/// refusing allocator stands in a test build with debug assertions on, and so does the case.
#[cfg(debug_assertions)]
#[test]
fn a_length_whose_bytes_find_no_memory_is_refused_by_that_name() {
    let dir = scratch("raw-volume-roomless");
    let (empty, path) = (dir.join("empty"), dir.join("launched"));
    std::fs::write(&empty, "").unwrap();
    std::fs::write(&path, TAPE_TEXT).unwrap();
    let before = crate::instrument::allocations();
    let none = loaded("KESTRIKE_RAW_TAPE", &empty, 64);
    let asked = crate::instrument::allocations() - before;
    assert_eq!((none.as_deref(), asked), (Ok(""), 0));
    let fired = crate::instrument::refusals();
    crate::instrument::refuse_next();
    let refused = loaded("KESTRIKE_RAW_TAPE", &path, 1 << 20);
    assert_eq!(crate::instrument::refusals() - fired, 1);
    assert_eq!(
        refused.unwrap_err(),
        "KESTRIKE_RAW_TAPE: no memory for the file's bytes"
    );
    let whole = loaded("KESTRIKE_RAW_TAPE", &path, 1 << 20);
    assert_eq!(whole.as_deref(), Ok(TAPE_TEXT));
    cleared(&[&empty, &path], &[&dir]).unwrap();
}

/// INPUTS: a file of bytes that are no UTF-8 text is refused by that name, a plan's and a tape's alike, and no
/// text of it reaches a reader or a digest: the fixture plan's bytes with one byte of no UTF-8 sequence
/// behind them. A loader that replaced such a byte would hand the plan's reader a text.
#[test]
fn a_file_of_bytes_that_are_no_utf_8_text_is_refused_by_that_name() {
    let dir = scratch("raw-volume-bytes");
    let path = dir.join("launched");
    let bytes = [PLAN_TEXT.as_bytes(), &[0xff]].concat();
    std::fs::write(&path, &bytes).unwrap();
    for (name, limit) in [
        ("KESTRIKE_RAW_PLAN", PLAN_BYTES),
        ("KESTRIKE_RAW_TAPE", 1 << 20),
    ] {
        assert_eq!(
            loaded(name, &path, limit),
            Err(format!("{name}: the file's bytes are no UTF-8 text"))
        );
    }
    cleared(&[&path], &[&dir]).unwrap();
}

/// The body of `the_raw_volume_is_timed` keeps its order, which no case runs: the body runs on the cell's
/// volume alone, so the case reads it from the file's text and finds each statement by its words. The path's
/// check, the arm's read and the admission stand ahead of the attach; the guard that aborts on an unwind
/// stands ahead of the page handle and of the timed call, and is dropped behind that call; the refusal's line
/// is written without a panic ahead of the stop path, which stops the controller and tears the attach down;
/// and the last line and the file's final name stand behind it. So a body that takes the page handle ahead
/// of the guard, one that writes its last line ahead of the stop path, and one that names the file ahead of
/// that line each fail the case, and so does a refusal's line written through a macro that panics.
#[test]
fn the_hardware_case_keeps_the_order_of_its_body() {
    let text = include_str!("raw_volume.rs");
    let (_, body) = text.split_once("\nfn the_raw_volume_is_timed() {").unwrap();
    let (body, _) = body
        .split_once("\n#[path = \"raw_volume_tests.rs\"]")
        .unwrap();
    let steps = [
        "placed(samples)",
        "Arm::read(",
        "admitted(",
        "start_with(",
        "let guard = AbortOnUnwind;",
        "disk.statistics()",
        "timed(",
        "drop(guard);",
        "let _ = writeln!(std::io::stderr(), \"the raw volume case ends: {reason}\");",
        "stopped(disk, registration, PATIENCE)",
        "eprintln!(\"observe: raw-volume samples written\")",
        "concluded(",
    ];
    let places: Vec<usize> = steps
        .iter()
        .map(|step| {
            let place = body.find(step);
            place.unwrap_or_else(|| panic!("the body holds no {step}"))
        })
        .collect();
    assert!(places.is_sorted(), "{steps:?} stand at {places:?}");
    for once in ["disk.statistics()", "observe: raw-volume samples written"] {
        assert_eq!(body.matches(once).count(), 1, "the body holds {once} once");
    }
}

/// SPAN: the rig adds no allocation to a rate part. A rate part of reads and one of writes at depth 2 each run
/// twice, on two scripted disks made alike: once through the rig, and once with the rig's commands handed
/// straight to the driver by the case, a submit for each submit of the rig's log of native calls and a pick
/// for each of its polls, from buffers, a list of free entries and a list of completions made ahead. The case
/// holds the two logs of native calls equal, so the second run is the first with no rig between and asks the
/// driver for no less, and then holds the two counts of allocations equal. The count is held by difference:
/// the scripted driver allocates in a poll that delivers a completion, in both runs alike, so no count of a
/// part reads zero. Each count is the calling thread's own: [`crate::instrument::allocations`] reads a
/// counter of the thread that calls it, so an allocation of another case's thread enters neither. A rig that
/// allocated for a command, a completion or a row would count above the driver's own.
#[test]
fn the_rig_adds_no_allocation_to_a_rate_part_of_reads_or_of_writes() {
    for (write, cases) in [
        (false, ["heap-r1", "heap-r2"]),
        (true, ["heap-w1", "heap-w2"]),
    ] {
        let (arena, mut disk) = scripted(cases[0], 256 << 10);
        let mut rig = rigged(&mut disk, &arena, 4096);
        let section = tape().saturation;
        let (logged, taken) = (calls().len(), submitted().len());
        let before = crate::instrument::allocations();
        let ended = rig.closed(&section, write, 2, 40_000, &stepped());
        let by_rig = crate::instrument::allocations() - before;
        assert!(ended.is_ok() && rig.rows.len() > 8, "write {write}");
        let (log, commands) = (calls().split_off(logged), submitted().split_off(taken));
        drop(rig);
        drop(disk);
        drop(arena);
        // The same commands with no rig between, an entry of the queue for each as the rig gives it one.
        let (arena, mut disk) = scripted(cases[1], 256 << 10);
        let slots = disk.geometry().queue_depth;
        let taken = (0..slots).map(|_| arena.acquire(PoolKind::ReadResponse));
        let buffers: Vec<_> = taken.map(|buffer| buffer.unwrap()).collect();
        let mut free: Vec<u32> = (0..slots).rev().collect();
        let mut done = Vec::with_capacity(slots as usize);
        let mut next = commands.iter();
        let (logged, mut sent) = (calls().len(), 0);
        let before = crate::instrument::allocations();
        for call in &log {
            match call {
                Call::Submit => {
                    let (_, lba, count) = next.next().expect("a command for each submit");
                    let slot = free.pop().expect("a free entry, as the rig found one");
                    let range = DeviceRange::new(lba * 512, count * 512).unwrap();
                    let memory = buffers[slot as usize].range(count * 512).unwrap();
                    let token = CommandToken::from_raw(sent * u64::from(slots) + u64::from(slot));
                    sent += 1;
                    // SAFETY: the range and the memory hold the command's bytes, whole blocks of the
                    // device. The buffer is the entry's alone until the command's completion is picked,
                    // and the case holds every buffer to its end and forms no reference to a buffer's
                    // bytes; the scripted driver reaches no command's memory. The token names a submit
                    // and its entry, which no other outstanding command holds. The driver is the case's
                    // own, made with no command outstanding, and no other code submits through it.
                    let taken = unsafe {
                        match write {
                            true => disk.submit_write(token, range, memory),
                            false => disk.submit_read(token, range, memory),
                        }
                    };
                    taken.expect("the driver takes the command, as it took the rig's");
                }
                Call::Poll => {
                    done.clear();
                    disk.pick_completions(&mut CompletionSink::new(&mut done, slots as usize));
                    let picked = done.iter().map(|completion| completion.token.raw());
                    free.extend(picked.map(|token| (token % u64::from(slots)) as u32));
                }
                _ => {}
            }
        }
        let by_driver = crate::instrument::allocations() - before;
        assert_eq!(calls()[logged..], log[..], "one run twice, write {write}");
        assert!(next.next().is_none() && idle(), "write {write}");
        assert_eq!(by_rig, by_driver, "the rig's allocations, write {write}");
    }
}

/// INPUTS: the tape's bound is stated from the plan's population at the widest lines the case's readers take
/// of a plan's classes.
/// A header of a kind of 32 bytes and a seed of 20 digits is read, and so is each section's opening with
/// counts of 20 digits: 166, 47, 75 and 53 bytes with their line feeds, the 341 of the bound. A row of each
/// section with a key and an offset of 20 digits and the class 254, the last of a plan's 255, is read: 41, 56
/// and 40 bytes. For a population of 64 the bound is 1,879,053,717 bytes: the 341, 64 rows of 41 and of 40
/// bytes, and 33,554,432 open rows of 56. The arithmetic is checked at both of its steps: the greatest
/// population with a bound in 64 bits, 227,737,581,133,709,914, has one 48 bytes below the greatest number,
/// the next population is refused for the sum, and 227,737,581,156,908,045, the first whose rows alone pass
/// 64 bits, by 29 bytes, is refused where a product that wrapped would give it a bound of 1,879,048,562. The
/// case admits its inputs with the bound of the plan's population
/// handed to the tape's loader, and a plan whose population gives no bound in 64 bits is refused ahead of the
/// tape's load.
#[test]
fn the_tape_s_bound_is_stated_from_the_plan_s_population_at_the_widest_lines_read() {
    let most = u64::MAX;
    let (kind, digest) = ("k".repeat(32), "0".repeat(64));
    let header = format!(
        "{{\"form\":1,\"kind\":\"{kind}\",\"seed\":{most},\"workload_sha256\":\"{digest}\"}}"
    );
    assert!(identity(&header).is_some(), "{header}");
    let openings = [
        ("load", format!("{{\"section\":\"load\",\"rows\":{most}}}")),
        (
            "open",
            format!("{{\"section\":\"open\",\"rows\":{most},\"rate\":{most}}}"),
        ),
        (
            "saturation",
            format!("{{\"section\":\"saturation\",\"rows\":{most}}}"),
        ),
    ];
    for (name, line) in &openings {
        assert!(opened(line, name).is_some(), "{line}");
    }
    let lengths =
        [&header, &openings[0].1, &openings[1].1, &openings[2].1].map(|line| line.len() + 1);
    assert_eq!(lengths, [166, 47, 75, 53]);
    assert_eq!(TAPE_LINES_BYTES, 166 + 47 + 75 + 53);
    let rows = [
        (
            format!("[null,\"fill\",{most},254,1]"),
            ("load", most, 0, 0),
        ),
        (
            format!("[{most},\"get\",{most},254,1]"),
            ("open", most, 1_000_000, 0),
        ),
        (
            format!("[null,\"get\",{},254,1]", most - 1),
            ("saturation", 0, 0, most),
        ),
    ];
    let mut written = String::new();
    for ((line, place), bytes) in rows.iter().zip(TAPE_ROW_BYTES) {
        let row = request(line, *place, &mut written);
        assert_eq!(row.map(|row| row.class), Some(254), "{line}");
        assert_eq!(line.len() as u64 + 1, bytes, "{line}");
    }
    assert_eq!(TAPE_ROW_BYTES, [41, 56, 40]);
    assert_eq!(tape_bytes(64), Ok(341 + 64 * (41 + 40) + 33_554_432 * 56));
    assert_eq!(tape_bytes(64), Ok(1_879_053_717));
    let unbounded = "the plan's population_objects of 18446744073709551615 gives its tape's file no bound in 64 bits";
    assert_eq!(tape_bytes(most), Err(unbounded.to_owned()));
    assert_eq!(
        tape_bytes(227_737_581_133_709_914),
        Ok(18_446_744_073_709_551_567)
    );
    for population in [227_737_581_133_709_915, 227_737_581_156_908_045] {
        assert!(tape_bytes(population).is_err(), "{population}");
    }
    let handed = Cell::new(0);
    let tape = |bound| {
        handed.set(bound);
        Ok(TAPE_TEXT.to_owned())
    };
    admitted(|| Ok(PLAN_TEXT.to_owned()), tape, COMMIT, Arm::default()).unwrap();
    assert_eq!(handed.get(), 341 + 4 * (41 + 40) + 33_554_432 * 56);
    let crowded = PLAN_TEXT.replace(
        "population_objects 4",
        &format!("population_objects {most}"),
    );
    let refused = admitted(|| Ok(crowded), tape, COMMIT, Arm::default()).map(drop);
    assert_eq!(refused.unwrap_err(), unbounded);
    assert_eq!(handed.get(), 341 + 4 * (41 + 40) + 33_554_432 * 56);
}

/// The samples file's flush hands the buffered lines to the file and then syncs the file, and reports a sync that
/// fails. The file here is the writing end of a pipe, which takes the lines and takes no sync: the flush fails by
/// the sync's error, and the lines stand in the pipe.
#[test]
fn a_flush_of_the_samples_file_hands_its_lines_over_and_syncs_the_file() {
    use std::io::{Read, Write};
    let (mut reader, writer) = std::io::pipe().unwrap();
    let file = std::fs::File::from(std::os::fd::OwnedFd::from(writer));
    let mut settled = Settled(std::io::BufWriter::new(file));
    settled.write_all(b"a part's lines\n").unwrap();
    let unsynced = settled.flush().unwrap_err();
    assert_eq!(
        unsynced.raw_os_error(),
        Some(libc::EINVAL),
        "a pipe takes no sync: {unsynced}"
    );
    drop(settled);
    let mut handed = String::new();
    reader.read_to_string(&mut handed).unwrap();
    assert_eq!(handed, "a part's lines\n");
}

/// SPAN: a part ends the case once a minute has passed with a command outstanding and no completion. The clock
/// steps a millisecond at each turn, and no pick of the 61,000 turns returns the read's completion.
#[test]
#[should_panic(expected = "a minute passed with a command outstanding and no completion")]
fn a_part_ends_the_case_when_a_minute_passes_with_a_command_outstanding() {
    let (arena, mut disk) = scripted("patience", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    SCRIPT.with_borrow_mut(|script| script.finished.extend(std::iter::repeat_n(0, 61_000)));
    rig.open(4, &[row(0, 0, 0)], &stepped()).unwrap();
}

/// SPAN: the minute of patience runs from the last completion. Two reads start together; the first completes
/// 59.9 seconds behind its submit and the second 59.9 seconds behind that, each inside its minute, so the part
/// ends with both rows complete.
#[test]
fn the_minute_of_patience_runs_from_the_last_completion() {
    let (arena, mut disk) = scripted("patient", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    SCRIPT.with_borrow_mut(|script| {
        script.finished.extend(std::iter::repeat_n(0, 59_900));
        script.finished.push_back(1);
        script.finished.extend(std::iter::repeat_n(0, 59_900));
    });
    rig.open(4, &[row(0, 0, 0), row(0, 3, 0)], &stepped())
        .unwrap();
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

/// SPAN: the minute of patience counts one unbroken wait of a command. A read completes at once. The queue
/// then stands idle for 40 seconds, until the next row is due, and that row's read is outstanding for 40
/// seconds more. From the first read's completion to the second's, 80 seconds pass, and neither the idle
/// queue nor the second read's wait reaches the minute: the wait runs from the submit that ended the idle
/// queue, so the part ends with both rows complete. A minute counted from the last completion alone would
/// end the case 60 seconds behind the first read's completion, with the second read 20 seconds old.
#[test]
fn the_minute_of_patience_runs_from_the_submit_that_ends_an_idle_queue() {
    let (arena, mut disk) = scripted("idle", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    SCRIPT.with_borrow_mut(|script| {
        // The first turn's pick returns the first read. With no command outstanding the driver polls nothing,
        // so the 39,996 idle turns behind it take no entry. The pick of the second row's turn and the picks of
        // the 39,999 turns behind that one return nothing; the next returns the read.
        script.finished.push_back(1);
        script.finished.extend(std::iter::repeat_n(0, 1 + 39_999));
    });
    rig.open(4, &[row(0, 0, 0), row(40_000_000, 3, 0)], &stepped())
        .unwrap();
    let rows: Vec<_> = rig
        .rows
        .iter()
        .map(|row| (row.start_us, row.span_us, row.failed))
        .collect();
    assert_eq!(rows, [(2000, 1000, false), (40_001_000, 40_001_000, false)]);
}

/// SPAN: a row's end is the clock read behind its last completion, so a row whose span its stamp's `u32` of
/// microseconds does not hold ends the case and is not written with an earlier end. The clock's fourth read,
/// behind the pick that returned the read's completion, stands 2^32 microseconds behind the row's start.
#[test]
#[should_panic(expected = "a row lasted longer than the microseconds its stamp holds")]
fn a_row_longer_than_its_stamp_holds_ends_the_case() {
    let (arena, mut disk) = scripted("long", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    let reads = Cell::new(0u64);
    // The part's begin, the turn and the row's start read 0, 1 and 2 ms.
    let clock = || match reads.replace(reads.get() + 1) {
        read @ 0..=2 => read * 1000,
        _ => 2000 + (1 << 32),
    };
    rig.open(4, &[row(0, 0, 0)], &clock).unwrap();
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
    let mut rig = rigged(&mut disk, &arena, 128);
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
    rig.closed(&[row(0, 0, 0)], false, 2, 5_000_000_000, &clock)
        .unwrap();
}

/// The samples path is refused where it is relative, and where its directory or a directory above a private one
/// is one others can write, by that directory's name. Its own reading takes a path with no entry and refuses one
/// that goes on behind its file's name, one that holds an entry, a link without a target among them, and one
/// that is read as neither an entry nor the lack of one, below a file or under a name longer than a name may be.
/// The whole check is that reading behind the directories' check, on any host: a host's temporary directory may
/// lie below a directory that others own or can write, so the case hands the whole check a directories' check
/// of its own. One that passes every directory shows the reading's answer for each path, a free path taken among
/// them, and one that refuses shows its directory named ahead of any reading. The crate's own check is shown
/// on a directory others can write, which the case makes below its own, where no other user can enter.
#[test]
fn the_samples_path_is_absolute_below_private_directories_and_holds_no_entry() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    let relative = placed(Path::new("volume.samples"));
    assert_eq!(
        relative.unwrap_err(),
        "KESTRIKE_RAW_SAMPLES is no absolute path"
    );
    let passed = |_: &Path| Ok(());
    assert_eq!(
        placed_below(Path::new("volume.samples"), passed).unwrap_err(),
        "KESTRIKE_RAW_SAMPLES is no absolute path"
    );
    let dir = scratch("raw-volume-placed");
    let dir = std::fs::canonicalize(dir).unwrap();
    let shared_by = |shared: &Path| {
        format!(
            "KESTRIKE_RAW_SAMPLES lies under {shared:?}, which is unread or another user can write"
        )
    };
    // The whole check of `path`, which lies in the case's directory, by a directories' check that refuses that
    // directory: the refusal names it, whatever stands at the path.
    let refused_above = |path: &Path| {
        let above = placed_below(path, |parent: &Path| Err(parent.to_owned()));
        assert_eq!(above.unwrap_err(), shared_by(&dir), "{path:?}");
    };
    let entry = Err("KESTRIKE_RAW_SAMPLES names a path that holds an entry".to_owned());
    let held = dir.join("held.samples");
    std::fs::write(&held, "kept").unwrap();
    std::fs::set_permissions(&held, std::fs::Permissions::from_mode(0o600)).unwrap();
    let link = dir.join("link.samples");
    std::os::unix::fs::symlink(dir.join("absent"), &link).unwrap();
    for (path, read) in [
        (dir.join("free.samples"), Ok(())),
        (held.clone(), entry.clone()),
        (link, entry),
    ] {
        assert_eq!(vacant(&path), read, "{path:?}");
        assert_eq!(placed_below(&path, passed).map(drop), read, "{path:?}");
        refused_above(&path);
    }
    // The file's second name stands beside the path and is read as the path is: a path whose second name is
    // free gives that name, and an entry at the second name refuses the path by that name.
    let (free, second) = (dir.join("free.samples"), dir.join("free.samples.pending"));
    assert_eq!(placed_below(&free, passed), Ok(second.clone()));
    std::fs::write(&second, "kept").unwrap();
    assert_eq!(vacant(&free), Ok(()));
    assert_eq!(
        placed_below(&free, passed).unwrap_err(),
        format!(
            "KESTRIKE_RAW_SAMPLES names a path that holds an entry: {second:?}, the name the file holds until the case passed"
        )
    );
    refused_above(&free);
    for path in [held.join("volume.samples"), dir.join("s".repeat(300))] {
        let refused = vacant(&path).unwrap_err();
        let unread = "KESTRIKE_RAW_SAMPLES names a path that is not read: ";
        assert!(refused.starts_with(unread), "{path:?}: {refused}");
        assert_eq!(
            placed_below(&path, passed).map(drop),
            Err(refused),
            "{path:?}"
        );
    }
    // A path that goes on behind its file's name is refused ahead of its lstat, which would follow the link at
    // the name and find no entry behind a link without a target.
    let unnamed = Err("KESTRIKE_RAW_SAMPLES does not end in the name of a file".to_owned());
    for name in ["link.samples", "held.samples", "free.samples"] {
        for behind in ["/", "//", "/.", "/.."] {
            let path = PathBuf::from(format!("{}/{name}{behind}", dir.display()));
            assert_eq!(vacant(&path), unnamed, "{path:?}");
        }
        let path = PathBuf::from(format!("{}/{name}/", dir.display()));
        assert_eq!(placed_below(&path, passed).map(drop), unnamed, "{path:?}");
        refused_above(&path);
    }
    assert_eq!(vacant(Path::new("/")), unnamed);
    // The directory others can write stands below the case's own, which stays closed to them, so no other user
    // reaches an entry of the tree the case removes.
    let shared = dir.join("shared");
    let inner = shared.join("inner");
    for made in [&shared, &inner] {
        std::fs::DirBuilder::new().mode(0o700).create(made).unwrap();
    }
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(
        placed(&shared.join("volume.samples")).unwrap_err(),
        shared_by(&shared)
    );
    assert_eq!(
        placed(&inner.join("volume.samples")).unwrap_err(),
        shared_by(&shared),
        "a private directory below a shared one"
    );
    let mode = std::fs::symlink_metadata(&dir)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o777,
        0o700,
        "the case's own directory stays closed to other users"
    );
    let link = dir.join("link.samples");
    cleared(&[&held, &link, &second], &[&inner, &shared, &dir]).unwrap();
}

/// The samples path is itself no second name: a path whose file name ends in `.pending` is refused by that
/// suffix, so no passed run's file stands at a name that reads as the name of a run that failed or has not
/// ended, which `measure-raw-pair lines` refuses. The refusal stands ahead of the directories' check and of
/// every reading of the path: it is the answer where no entry stands at the path, where the file of a failed
/// run stands there, which keeps its bytes, and where the directories' check would refuse the directory, and it
/// is the crate's own check's answer as well. It goes by the file's name: a path below a directory of such a
/// name and a name that holds the suffix ahead of its end are taken, each with its second name.
#[test]
fn a_samples_path_that_is_itself_a_second_name_is_refused() {
    use std::path::{Path, PathBuf};
    let dir = scratch("raw-volume-second");
    let refused = "KESTRIKE_RAW_SAMPLES ends in .pending, the suffix of the name the file holds until the case \
                   passed";
    let passed = |_: &Path| Ok(());
    let unreached = |parent: &Path| -> Result<(), PathBuf> {
        panic!("the directories' check is not reached: {parent:?}")
    };
    let failed = dir.join("volume.samples.pending");
    std::fs::write(&failed, "a failed run's lines").unwrap();
    for path in [
        dir.join("free.samples.pending"),
        failed.clone(),
        dir.join(".pending"),
        dir.join("free.samples.pending.pending"),
        PathBuf::from(format!("{}/free.samples.pending/", dir.display())),
    ] {
        let whole = placed_below(&path, passed);
        assert_eq!(whole.unwrap_err(), refused, "{path:?}");
        let ahead = placed_below(&path, unreached);
        assert_eq!(ahead.unwrap_err(), refused, "{path:?}");
        assert_eq!(placed(&path).unwrap_err(), refused, "{path:?}");
    }
    assert_eq!(std::fs::read(&failed).unwrap(), b"a failed run's lines");
    let below = dir.join("cell.pending");
    std::fs::create_dir(&below).unwrap();
    for path in [
        below.join("volume.samples"),
        dir.join("volume.pending.samples"),
    ] {
        let mut second = path.clone().into_os_string();
        second.push(".pending");
        let taken = placed_below(&path, passed);
        assert_eq!(taken, Ok(PathBuf::from(second)), "{path:?}");
    }
    cleared(&[&failed], &[&below, &dir]).unwrap();
}

/// The samples file is created for its owner alone and only where no entry stands: a second creation and a link
/// at the path are refused and the link's target keeps its bytes. A commit is 40 lowercase hexadecimal digits.
#[test]
fn the_samples_file_is_created_new_and_the_commit_is_forty_hexadecimal_digits() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("raw-volume-samples");
    let path = dir.join("volume.samples");
    drop(created(&path).expect("a path with no entry is created"));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(created(&path).is_err(), "an existing file is refused");
    let (target, link) = (dir.join("target"), dir.join("link.samples"));
    std::fs::write(&target, "kept").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(created(&link).is_err(), "a link is refused");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "kept");
    cleared(&[&path, &target, &link], &[&dir]).unwrap();
    assert!(hexadecimal(COMMIT, 40));
    for other in [
        "",
        "0123456789abcdef0123456789abcdef0123456",
        "0123456789abcdef0123456789abcdef012345678",
        "0123456789ABCDEF0123456789abcdef01234567",
        "0123456789abcdef0123456789abcdef0123456g",
    ] {
        assert!(!hexadecimal(other, 40), "{other:?}");
    }
}

/// The `use` items of `text` that reach outside `std`, at any depth, each with its whitespace dropped.
fn outer_uses(text: &str) -> Vec<String> {
    let (mut items, mut item) = (Vec::new(), String::new());
    for line in text.lines() {
        let begun = line.trim_start();
        let opens = begun.starts_with("use ") && !begun.starts_with("use std::");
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

/// RAW-NO-CACHE: the case's file reaches the crate and the digest's crate through its `use` items alone, which
/// name the SHA-256 that digests the plan's and the tape's text, the driver's stop path, the parent's attach
/// and patience, the private-directory check, the cell's removal of a held file, the arena's registration, the bound of
/// a tape's file, which the raw wire case's file declares for both raw cases, the seeded generator, the driver's
/// own types and the writers of a reading's lines with their bound, which stand in the driver's module of the
/// page's reading: no type of the cache's volume,
/// storage, owner, client or session, and no command table, stands between the case and the driver. Beside them
/// the file names `libc` in place, for the effective user and the open flag that follows no link, and the binding
/// crate's two constants of a patch set, which the header states; the case reads
/// the file's `use` items and its paths into the crate, and is no list of every name the file reaches.
#[test]
fn the_case_s_file_names_no_type_of_the_cache() {
    let text = include_str!("raw_volume.rs");
    let named = "use sha2::{Digest, Sha256};
use super::super::connect;
use super::super::page_reading::{BOUND_US, out_of_sequence, paged, pageless, unanswered, unread};
use super::cell::state::{installed, replaced, unlinked_by_way};
use super::{AbortOnUnwind, CONFIG, PATIENCE, TestPlatform, bound, start_with};
use crate::bind::private_state_dir;
use crate::native::ArenaRegistration;
use crate::net::host_pair_tests::tape_bytes;
use crate::storage::seeded::SplitMix64;
use crate::storage::{AttachFacts, Buffer, BufferArena, BufferConfig, Classification, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange, Disk, EngineBudget, HugepageSize, Native, NodeMask, PoolKind, PoolSpec, RefusalReason, SpdkConfig, SpdkDisk, StatisticsHandle, StatisticsReceipt, SubmitRefusal, completion_is_durable};
";
    assert_eq!(outer_uses(text), outer_uses(named));
    // An item of the file's top level opens its line; an indented `use` is read as code.
    let code = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//") && !line.starts_with("use "));
    for line in code {
        let reaches = ["crate::", "super::", "sha2::", "::*"];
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

/// The first block above the fixture's span of 1 GiB, in the scripted volume's blocks of 512 bytes: the block
/// the held read reads, one block long.
const HELD: (bool, u64, u32) = (false, GIB / 512, 1);
/// The arm that holds a read and writes as the default run does.
const HOLDS: Arm = Arm {
    held_read: true,
    reads_only: false,
};
/// The arm that writes nothing and holds no read.
const READS: Arm = Arm {
    held_read: false,
    reads_only: true,
};

/// The driver's submits as lines of `write lba count`, the text a digest of a run's commands is taken of.
fn commands(submits: &[(bool, u64, u32)]) -> String {
    let line = |(write, lba, count): &(bool, u64, u32)| format!("{write} {lba} {count}\n");
    submits.iter().map(line).collect()
}

/// The default run, which sets neither value of an arm, over the scripted volume on the stepped clock, at a
/// transfer that takes the large object whole and at half of it. Its samples text is pinned whole, the header,
/// every line of the five parts and the three lines of each of their ten readings of the statistics page, and
/// so is every read and write the driver took, in order, each by its SHA-256
/// beside its count of lines; the run's page commands stand in neither digest, and another case holds their
/// count and their place. A change that moves one stamp of a row or of a reading, one member of the header
/// or of a reading, or one read or write
/// of the default run fails here. The text's digest is taken with the header's two patch sets cut out of it:
/// they differ from build to build, and the cases of the header hold them.
#[test]
fn the_default_run_s_samples_text_and_commands_are_pinned_whole() {
    for (transfer, counts, text_sha256, commands_sha256) in [
        (
            256u32 << 10,
            (1715, 5770),
            "2e989a4f080f9438876dbdc565e700226011070caf4fc11c764d489d7d52cdfa",
            "4757f5cdb01635468cac509b579c92bdc248310deabbc8ee01227a0f1b939c80",
        ),
        (
            128 << 10,
            (1715, 10_493),
            "4fc94e75eb2747e8d0b89c64fb14124a8b54ec2c44e42f4fd98a80a9fe565b37",
            "5ec3af1e0e752038329267b7e825affe28ffc554b71bd479ae103c993df78cd5",
        ),
    ] {
        let (text, submits) = arm_run("pinned", transfer, Arm::default());
        assert_eq!(
            (text.lines().count(), submits.len()),
            counts,
            "transfer {transfer}"
        );
        let stated = format!(",{}", patches());
        assert_eq!(text.matches(&stated).count(), 1, "the two patch sets");
        let text = text.replacen(&stated, "", 1);
        assert_eq!(sha256(&text), text_sha256, "the text at {transfer}");
        assert_eq!(
            sha256(&commands(&submits)),
            commands_sha256,
            "the commands at {transfer}"
        );
    }
}

/// The arm is read from the two values a run may set, each asked by its own name and no other name asked:
/// neither set is the default run, `1` sets a member, and any other spelling of either value is refused by the
/// value's name, the held read's first, so no run takes an arm by a value its caller wrote otherwise. The
/// default run adds no byte to the header's `facts`; a held read adds the byte its block starts at, the span's
/// end, and a run that writes nothing `reads_only`, in that order.
#[test]
fn the_arm_is_read_from_values_that_are_unset_or_one_and_adds_its_facts() {
    use std::ffi::OsString;
    let read = |held: Option<&str>, reads: Option<&str>| {
        Arm::read(|name| match name {
            "KESTRIKE_RAW_HELD_READ" => held.map(OsString::from),
            "KESTRIKE_RAW_READS_ONLY" => reads.map(OsString::from),
            other => panic!("the arm asks for {other}"),
        })
    };
    let one = Some("1");
    assert_eq!(read(None, None), Ok(Arm::default()));
    assert!(!Arm::default().held_read && !Arm::default().reads_only);
    assert_eq!(read(one, None), Ok(HOLDS));
    assert_eq!(read(None, one), Ok(READS));
    let both = Arm {
        held_read: true,
        reads_only: true,
    };
    assert_eq!(read(one, one), Ok(both));
    let held = "KESTRIKE_RAW_HELD_READ is set to another value than 1";
    let reads = "KESTRIKE_RAW_READS_ONLY is set to another value than 1";
    for other in ["", "0", "01", "1 ", " 1", "11", "true", "yes"] {
        let other = Some(other);
        assert_eq!(read(other, None).unwrap_err(), held, "{other:?}");
        assert_eq!(read(other, one).unwrap_err(), held, "{other:?}");
        assert_eq!(read(None, other).unwrap_err(), reads, "{other:?}");
        assert_eq!(read(one, other).unwrap_err(), reads, "{other:?}");
        assert_eq!(read(other, other).unwrap_err(), held, "{other:?}");
    }
    assert_eq!(Arm::default().facts(GIB), "");
    assert_eq!(HOLDS.facts(GIB), r#","held_read_offset_bytes":1073741824"#);
    assert_eq!(READS.facts(GIB), r#","reads_only":true"#);
    assert_eq!(
        both.facts(2 * GIB),
        r#","held_read_offset_bytes":2147483648,"reads_only":true"#
    );
}

/// HELD, turn by turn. The held read is one read of one block at the span's end, submitted ahead of the clock's
/// read for the part's begin. The first turn's pick returns nothing; the second returns the read, which is
/// submitted again on that turn, ahead of the next turn's first clock read; the third turn starts the part's
/// one row and its pick returns nothing; the fourth pick returns the read and the row together, and the read
/// is submitted once more. The part's end is read with the read outstanding, and the call returns behind the
/// pick of its last completion. The read opens no row: the storage holds the tape's one row, and the three
/// held reads are counted apart.
#[test]
fn a_held_read_is_submitted_ahead_of_the_part_and_again_on_the_turn_that_picked_it() {
    let (arena, mut disk) = scripted("held-turns", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    SCRIPT.with_borrow_mut(|script| script.finished.extend([0, 1, 0]));
    let base = SCRIPT.with_borrow(|script| (script.submits.len(), script.origins.len()));
    let seen = RefCell::new(Vec::new());
    let span = rig.open(4, &[row(3000, 3, 0)], &witnessed(&seen)).unwrap();
    assert_eq!(span, (1000, 9000));
    // What stood at each read of the clock: the commands submitted and the completions run since the part's
    // first read.
    let stood: Vec<_> = seen
        .borrow()
        .iter()
        .map(|(submits, callbacks)| (submits - base.0, callbacks - base.1))
        .collect();
    let expected = [
        (0, 0), // the read's submit, from which the minute of patience runs
        (1, 0), // the part's begin, with the read outstanding
        (1, 0), // the first turn, whose pick returns nothing
        (1, 0), // the second turn
        (1, 1), // behind its pick, which returned the read
        (2, 1), // the third turn: the read was submitted again on the second
        (2, 1), // the row's start, ahead of its command
        (3, 1), // the fourth turn
        (3, 3), // behind its pick, which returned the read and the row
        (4, 3), // the part's end, with the read outstanding again
        (4, 3), // the turn behind the part's end
        (4, 4), // behind the pick of the read's last completion
    ];
    assert_eq!(stood, expected);
    let row = (false, 1_454_648, 17);
    assert_eq!(submitted()[base.0..], [HELD, HELD, row, HELD]);
    assert_eq!(rig.rows[..], [stamp(6000, 2000, 0, false, false)]);
    let counted = Held {
        flying: false,
        heard_us: 11_000,
        ok: 3,
        failed: 0,
    };
    assert_eq!(rig.held, Some(counted));
    assert!(idle() && rig.live == 0 && rig.free.len() == 8);
}

/// HELD: a held read that completes with another status than success is counted apart as failed and is
/// submitted again, and the row beside it stays `ok`. The first completion the driver delivers is the first
/// held read's, with an internal error; the three held reads behind it and the row complete with success, so
/// the counts tell the failed read from the others.
#[test]
fn a_held_read_that_fails_is_counted_apart_and_fails_no_row() {
    let (arena, mut disk) = scripted("held-failed", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    SCRIPT.with_borrow_mut(|script| script.status.push_back(0x0006u16 << 1));
    let base = submitted().len();
    rig.open(4, &[row(5000, 3, 0)], &stepped()).unwrap();
    let row = (false, 1_454_648, 17);
    assert_eq!(submitted()[base..], [HELD, HELD, HELD, row, HELD]);
    assert_eq!(rig.rows[..], [stamp(7000, 1000, 0, false, false)]);
    let counted = Held {
        flying: false,
        heard_us: 11_000,
        ok: 3,
        failed: 1,
    };
    assert_eq!(rig.held, Some(counted));
    assert!(idle() && SCRIPT.with_borrow(|script| script.status.is_empty()));
}

/// HELD and SPAN: the minute of the held read's patience runs from the read's own submit. The clock reads above
/// a minute at that submit, and the part holds no row. The first pick returns nothing and ends no case, three
/// milliseconds behind the submit, and the next returns the read.
#[test]
fn the_minute_of_a_held_read_runs_from_its_submit() {
    let (arena, mut disk) = scripted("held-late", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(0));
    let late = stepped();
    let span = rig.open(4, &[], &|| 61_000_000 + late()).unwrap();
    assert_eq!(span, (61_001_000, 61_002_000));
    let counted = Held {
        flying: false,
        heard_us: 61_005_000,
        ok: 1,
        failed: 0,
    };
    assert_eq!(rig.held, Some(counted));
}

/// HELD and SPAN: the minute of patience holds for the held read as for a row's command. The part holds no
/// row, so the read alone is outstanding, and no pick of 61,000 turns returns its completion.
#[test]
#[should_panic(expected = "a minute passed with a command outstanding and no completion")]
fn a_held_read_that_does_not_complete_ends_the_case_behind_a_minute() {
    let (arena, mut disk) = scripted("held-patience", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    SCRIPT.with_borrow_mut(|script| script.finished.extend(std::iter::repeat_n(0, 61_000)));
    rig.open(4, &[], &stepped()).unwrap();
}

/// HELD and SPAN: a held read that completes turn after turn does not cover a row's command that does not.
/// The clock reads a second further at each read. The first pick returns the held read alone, and behind it
/// the row's command leaves the scripted queue for good; every later pick returns the held read, which is
/// submitted again, and the case ends a minute behind the row's start.
#[test]
#[should_panic(expected = "a minute passed with a command outstanding and no completion")]
fn a_row_that_does_not_complete_ends_the_case_while_the_held_read_completes() {
    let (arena, mut disk) = scripted("held-stuck-row", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(1));
    let reads = Cell::new(0u64);
    // Read 0 is the held read's submit, 1 the part's begin, 2 the first turn and 3 the row's start. Read 4
    // stands behind the first pick, with the row's command the one command the scripted queue holds.
    let clock = || {
        let read = reads.replace(reads.get() + 1);
        if read == 4 {
            let row = SCRIPT.with_borrow_mut(|script| script.queued.pop_front());
            let left = SCRIPT.with_borrow(|script| script.queued.len());
            assert!(
                row.is_some() && left == 0,
                "the row's command alone was queued"
            );
        }
        assert!(
            read < 100,
            "the case goes on a minute and a half behind the row's start"
        );
        read * 1_000_000
    };
    rig.open(4, &[row(0, 3, 0)], &clock).unwrap();
}

/// `text` without its line `at`, counted from 0, and that line.
fn without_line(text: &str, at: usize) -> (String, &str) {
    let kept = text.lines().enumerate().filter(|(index, _)| *index != at);
    let kept: String = kept.map(|(_, line)| format!("{line}\n")).collect();
    (kept, text.lines().nth(at).unwrap())
}

/// `text` without the lines of its readings of the statistics page: the header, the parts' own lines and the
/// line of a held read's counts.
fn own_lines(text: &str) -> String {
    let own = text.lines().filter(|line| !line.starts_with("{\"page"));
    own.map(|line| format!("{line}\n")).collect()
}

/// The first line of each reading of the statistics page in `text`, in the file's order: the line that names
/// the reading's place, with its counters or its reason.
fn readings(text: &str) -> Vec<serde_json::Value> {
    let first = text.lines().filter(|line| line.starts_with("{\"page\":"));
    first
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Holds the pair of readings around each part of `text`, the samples text of a run whose clock was
/// [`numbering`], and returns each part's six stamps: its open reading's request and return, its begin and
/// end, and its close reading's request and return. In the file's order reading `n` is three lines under the
/// driver's sequence number `n` with [`numbered_page`] `n`, reads and writes apart, its two histograms and no
/// queue length; a part's open reading stands ahead of its opening line and its close reading behind its
/// closing line; and the six stamps rise. The pairs' lines are all the file's page lines, three for each of a
/// part's two readings, so a reading that stands behind the last part fails the helper.
fn paired(text: &str) -> Vec<[u64; 6]> {
    let lines: Vec<&str> = text.lines().collect();
    let mut around = Vec::new();
    for (place, part) in parts(text).iter().enumerate() {
        let opening = format!("{{\"part\":\"{}\",\"depth\"", part.name);
        let opening = lines.iter().position(|line| line.starts_with(&opening));
        let opening = opening.unwrap();
        let mut stamps = Vec::new();
        let places = [
            ("open", opening - 3),
            ("close", opening + part.rows.len() + 2),
        ];
        for (at, (word, first)) in places.into_iter().enumerate() {
            let page: serde_json::Value = serde_json::from_str(lines[first]).unwrap();
            let asked_us = page["asked_us"].as_u64().unwrap();
            let returned_us = page["returned_us"].as_u64().unwrap();
            let sequence = 2 * place + at + 1;
            let reads = format!("\"ops\":{}", 100 + sequence);
            let counters = format!(
                "{{\"page\":\"{word}\",\"asked_us\":{asked_us},\"returned_us\":{returned_us},\"sequence\":{sequence},{}",
                PAGE_COUNTERS.replacen("\"ops\":101", &reads, 1)
            );
            assert_eq!(
                lines[first..first + 3],
                [counters.as_str(), PAGE_BINS[0], PAGE_BINS[1]],
                "the {word} reading of the part {}",
                part.name
            );
            stamps.extend([asked_us, returned_us]);
        }
        let six = [
            stamps[0],
            stamps[1],
            part.begin_us,
            part.end_us,
            stamps[2],
            stamps[3],
        ];
        assert!(
            six.is_sorted_by(|before, behind| before < behind),
            "the stamps around the part {}",
            part.name
        );
        around.push(six);
    }
    let paged = |line: &&&str| line.starts_with("{\"page");
    assert_eq!(
        lines.iter().filter(paged).count(),
        6 * around.len(),
        "the file's page lines beside its parts' pairs"
    );
    around
}

/// HELD over a whole run. The header's `facts` name the held read by the byte its block starts at, the span's
/// end, between the commands of the longest object and the plan's digest, and are the default run's beside
/// that. The line of the held read's counts stands behind the open part's closing line and its close reading
/// of the statistics page, and counts every held
/// read the driver took. The five parts stand as in the default run, and the open part's rows carry the
/// default run's operations and classes. With the held reads taken out, the commands of the run are the
/// default run's, command for command, and every held read lies between the prefill and the first rate part.
#[test]
fn a_run_that_holds_a_read_names_it_in_the_facts_and_counts_it_behind_the_open_part() {
    let (text, submits) = arm_run("held-run", 256 << 10, HOLDS);
    let default = header(256 << 10, 1, LONGER_PLAN_SHA256, TAPE_SHA256);
    let large = r#""large_commands":1,"#;
    let named = format!("{large}\"held_read_offset_bytes\":{GIB},");
    assert_eq!(
        text.lines().next(),
        Some(default.replace(large, &named).as_str())
    );
    // The header, the three lines of the open part's open reading, its opening line, its eight rows, its
    // closing line and the three lines of its close reading stand ahead of the line.
    let (text, counted) = without_line(&text, 17);
    let held = submits.iter().filter(|submit| **submit == HELD).count();
    assert!(
        held > 400,
        "a held read for each turn of the open part: {held}"
    );
    assert_eq!(
        counted,
        format!("{{\"held_read\":{{\"ok\":{held},\"error\":0}}}}")
    );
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
    let open: Vec<_> = read[0]
        .rows
        .iter()
        .map(|row| (row.3.as_str(), row.4))
        .collect();
    let taped = [
        "read", "write", "read", "write", "read", "read", "read", "read",
    ];
    assert_eq!(
        open,
        taped
            .into_iter()
            .zip([1, 3, 1, 0, 0, 0, 2, 1])
            .collect::<Vec<_>>()
    );
    let stream: Vec<_> = submits
        .iter()
        .copied()
        .filter(|submit| *submit != HELD)
        .collect();
    assert_eq!(
        sha256(&commands(&stream)),
        "4757f5cdb01635468cac509b579c92bdc248310deabbc8ee01227a0f1b939c80",
        "beside the held reads the run submits the default run's commands"
    );
    // The prefill is 4,096 writes of 256 KiB, and the open part eight commands.
    let (first, last) = (
        submits.iter().position(|submit| *submit == HELD).unwrap(),
        submits.iter().rposition(|submit| *submit == HELD).unwrap(),
    );
    assert_eq!(
        (first, last + 1),
        (4096, 4096 + 8 + held),
        "no rate part holds the read"
    );
}

/// READS-ONLY over a whole run, alone and beside a held read. The run submits no write: no prefill, no write
/// of the open part and no write part. Its commands are the default run's reads, command for command, with
/// the held reads between them in the arm that holds one. The header's `facts` state `reads_only` ahead of the
/// plan's digest, behind the held read's byte where the run holds one. The file holds the parts `open`,
/// `read-1` and `read` alone, and its open part the tape's six rows of a key of the population, each intended
/// at its tape row's offset. PAGE: the run's six readings stand in pairs around its three parts, as [`paired`]
/// holds them, each with the page of its own reading, in the run that holds a read as in the one that does
/// not.
#[test]
fn a_run_that_writes_nothing_submits_the_default_run_s_reads_alone() {
    let (_, default) = arm_run("default-reads", 256 << 10, Arm::default());
    let reads: Vec<_> = default.into_iter().filter(|submit| !submit.0).collect();
    let both = Arm {
        held_read: true,
        reads_only: true,
    };
    for (case, arm, facts) in [
        ("reads-only", READS, r#""reads_only":true,"#.to_owned()),
        (
            "reads-only-held",
            both,
            format!("\"held_read_offset_bytes\":{GIB},\"reads_only\":true,"),
        ),
    ] {
        let numbered = |pages| numbering(pages, stepped());
        let (text, submits) = arm_run_by(case, 256 << 10, arm, numbered);
        assert!(submits.iter().all(|submit| !submit.0), "{arm:?} writes");
        let stream: Vec<_> = submits
            .iter()
            .copied()
            .filter(|submit| *submit != HELD)
            .collect();
        assert_eq!(stream, reads, "{arm:?}");
        assert_eq!(submits.len() > stream.len(), arm.held_read, "{arm:?}");
        let default = header(256 << 10, 1, LONGER_PLAN_SHA256, TAPE_SHA256);
        let large = r#""large_commands":1,"#;
        let stated = default.replace(large, &format!("{large}{facts}"));
        assert_eq!(text.lines().next(), Some(stated.as_str()), "{arm:?}");
        // The header, the three lines of the open part's open reading, its opening line, its six rows, its
        // closing line and the three lines of its close reading stand ahead of the line of a held read's
        // counts.
        let text = match arm.held_read {
            true => {
                let (text, counted) = without_line(&text, 15);
                let held = submits.len() - stream.len();
                assert_eq!(
                    counted,
                    format!("{{\"held_read\":{{\"ok\":{held},\"error\":0}}}}")
                );
                text
            }
            false => text,
        };
        let read = parts(&text);
        let named: Vec<_> = read
            .iter()
            .map(|part| (part.name.as_str(), part.depth))
            .collect();
        assert_eq!(named, [("open", 0), ("read-1", 1), ("read", 2)], "{arm:?}");
        assert_eq!(paired(&text).len(), 3, "{arm:?}");
        let open = &read[0];
        let rows: Vec<_> = open
            .rows
            .iter()
            .map(|row| (row.0 - open.begin_us, row.3.as_str(), row.4, row.5.as_str()))
            .collect();
        let taped = [
            (0, "read", 1, "ok"),
            (250_000, "read", 1, "ok"),
            (500_000, "read", 0, "ok"),
            (625_000, "read", 0, "ok"),
            (750_000, "read", 2, "ok"),
            (875_000, "read", 1, "ok"),
        ];
        assert_eq!(rows, taped, "{arm:?}");
        assert!(
            read[1..].iter().all(|part| part.rows.len() > 100),
            "{arm:?}"
        );
        let closed = format!("{{\"part\":\"read\",\"end_us\":{}}}\n", read[2].end_us);
        assert!(own_lines(&text).ends_with(&closed), "{arm:?}");
    }
}

/// The refusals of an arm stand ahead of the run's first command and of the header. READS-ONLY: a tape whose
/// open section still holds a row of a key at or above the population, a write, is refused, so the run writes
/// nothing whatever tape it is handed: the fixture's tape, and one whose one open row holds the key that
/// equals the population. HELD: at a transfer of 32 KiB the large object takes eight commands, the whole queue
/// of eight, which the default run of a plan of concurrency 1 takes; beside the held read that object would
/// find no room, and the run is refused. Behind the attach the same plan is refused ahead of the samples
/// file's creation, with no entry made at its path.
#[test]
fn an_arm_s_refusals_stand_ahead_of_the_first_command() {
    let (arena, mut disk) = scripted("arm-refused", 32 << 10);
    let single = Plan {
        concurrency: 1,
        ..plan()
    };
    let shape = Shape::of(&single, &tape(), disk.geometry()).unwrap();
    assert_eq!((shape.large_commands, disk.geometry().queue_depth), (8, 8));
    let base = submitted().len();
    let mut refused = |tape: &Tape, arm: Arm| {
        let mut out = Vec::new();
        let scripted = (&mut disk, &arena);
        let ended = ran_arm(
            scripted,
            (&single, tape, arm),
            300_000,
            &stepped(),
            &mut out,
        );
        assert!(
            out.is_empty() && submitted().len() == base && idle(),
            "{arm:?}"
        );
        ended.unwrap_err()
    };
    let written = "the tape's open section holds a row of a key at or above the population, a write, and the run writes nothing";
    assert_eq!(refused(&tape(), READS), written);
    let edge = Tape {
        open: vec![row(0, single.population_objects, 3)],
        ..tape()
    };
    assert_eq!(refused(&edge, READS), written);
    let unheld =
        "the driver holds 8 commands, and the longest object's 8 leave none for the held read";
    assert_eq!(refused(&tape(), HOLDS), unheld);
    let reads = tape().without_writes(single.population_objects);
    let both = Arm {
        held_read: true,
        reads_only: true,
    };
    assert_eq!(refused(&reads, both), unheld);
    identify_durable(&mut disk);
    let dir = scratch("raw-volume-arm-refused");
    let samples = dir.join("volume.samples");
    let rows = reserved(8).unwrap();
    let inputs = (&single, &reads, COMMIT, both);
    let pages = disk.statistics();
    // SAFETY: the scripted driver holds no command, as the refusals above asserted, and reaches no command's
    // memory behind its submit call, so the call needs no abort on an unwind.
    let ended = unsafe {
        timed(
            (&mut disk, &pages),
            &arena,
            inputs,
            rows,
            &samples,
            &stepped(),
        )
    };
    assert_eq!(ended.unwrap_err(), unheld);
    let absent = samples.symlink_metadata().map_err(|error| error.kind());
    assert_eq!(absent.err(), Some(std::io::ErrorKind::NotFound));
    assert!(submitted().len() == base && idle());
    cleared(&[], &[&dir]).unwrap();
}

/// What the case does behind its attach, in a run of both arms on a queue of two commands: the held read
/// takes one entry and each row, of one command, the other, so an object that leaves the read one entry is
/// taken. The run submits the held read and no write, and its file holds the arm's `facts`, the line of the
/// held reads behind the open part, and the parts `open`, `read-1` and `read`.
#[test]
fn a_run_of_both_arms_behind_the_attach_holds_the_read_and_writes_nothing() {
    let (arena, mut disk) = scripted_queued("arm-timed", 256 << 10, VOLUME / 512, 2);
    identify_durable(&mut disk);
    let single = Plan {
        concurrency: 1,
        ..plan()
    };
    let reads = tape().without_writes(single.population_objects);
    let both = Arm {
        held_read: true,
        reads_only: true,
    };
    let dir = scratch("raw-volume-arm-timed");
    let samples = dir.join("volume.samples");
    let rows = reserved(part_rows(reads.open.len(), single.saturation_s, 2)).unwrap();
    let (base, inputs) = (submitted().len(), (&single, &reads, COMMIT, both));
    let pages = disk.statistics();
    // SAFETY: the scripted driver holds no command at the call and reaches no command's memory behind its
    // submit call, so the call needs no abort on an unwind.
    let ended = unsafe {
        timed(
            (&mut disk, &pages),
            &arena,
            inputs,
            rows,
            &samples,
            &stepped(),
        )
    };
    assert!(ended.is_ok(), "{ended:?}");
    let submits = &submitted()[base..];
    assert!(submits.iter().all(|submit| !submit.0) && submits.contains(&HELD) && idle());
    let text = std::fs::read_to_string(&samples).unwrap();
    let facts =
        format!("\"large_commands\":1,\"held_read_offset_bytes\":{GIB},\"reads_only\":true,");
    assert!(text.lines().next().unwrap().contains(&facts), "{text}");
    let (text, counted) = without_line(&text, 15);
    let held = submits.iter().filter(|submit| **submit == HELD).count();
    assert_eq!(
        counted,
        format!("{{\"held_read\":{{\"ok\":{held},\"error\":0}}}}")
    );
    let named: Vec<_> = parts(&text)
        .iter()
        .map(|part| (part.name.clone(), part.rows.len() > 6))
        .collect();
    let named: Vec<_> = named
        .iter()
        .map(|(name, rows)| (name.as_str(), *rows))
        .collect();
    assert_eq!(named, [("open", false), ("read-1", true), ("read", true)]);
    cleared(&[&samples], &[&dir]).unwrap();
}

/// READS-ONLY ahead of the attach: for the arm that writes nothing the case cuts the tape to the open
/// section's reads, the six rows of a key below the population of four, in the tape's order and with their
/// offsets, and leaves the two other sections and the digest of the whole tape as they were read. The arm that
/// holds a read takes the tape whole, as the default run does.
#[test]
fn a_run_that_writes_nothing_takes_the_open_section_s_reads_alone() {
    let texts = (
        || Ok(PLAN_TEXT.to_owned()),
        |_: u64| Ok(TAPE_TEXT.to_owned()),
    );
    let (read, cut, depth, storage) = admitted(texts.0, texts.1, COMMIT, READS).unwrap();
    assert_eq!((read, depth, storage.capacity()), (plan(), 64, 300_000));
    let kept = [
        row(0, 2, 1),
        row(250_000, 2, 1),
        row(500_000, 3, 0),
        row(625_000, 3, 0),
        row(750_000, 0, 2),
        row(875_000, 1, 1),
    ];
    assert_eq!(cut.open, kept);
    let whole = tape();
    assert_eq!(whole.open.len(), 8);
    assert_eq!(
        (&cut.load, &cut.saturation, &cut.members, &cut.sha256),
        (
            &whole.load,
            &whole.saturation,
            &whole.members,
            &whole.sha256
        )
    );
    assert_eq!(cut, whole.without_writes(4));
    let (_, held, ..) = admitted(texts.0, texts.1, COMMIT, HOLDS).unwrap();
    assert_eq!(held, tape());
}

/// The sentence by which [`Rig::command`] refuses the command of one block at `at` under the row `row`, with no
/// submit recorded and no queue entry taken.
fn refused_command(rig: &mut Rig<'_, '_, ScriptedDisk>, row: u64, write: bool, at: u64) -> String {
    let (base, free) = (submitted().len(), rig.free.len());
    // SAFETY: the method refuses the command ahead of its entry's take and of the driver, as its `# Panics`
    // section states, so nothing is submitted and nothing rests on the command's row or range.
    let command = std::panic::AssertUnwindSafe(|| unsafe { rig.command(row, write, at, 512) });
    let ended = std::panic::catch_unwind(command).unwrap_err();
    assert_eq!((submitted().len(), rig.free.len()), (base, free));
    *ended.downcast::<String>().unwrap()
}

/// EXTENT at the command: the rig holds each write to the shape's span once more where the command takes its
/// queue entry, whatever its caller checked of the range. The scripted volume holds eight blocks above the
/// plan's span, so the device itself would take a write of the held read's block. A write of that block and a
/// write whose end passes the last byte a start counts each end the case with no command submitted.
#[test]
fn a_write_command_that_ends_behind_the_span_is_refused_ahead_of_the_driver() {
    let (arena, mut disk) = scripted("command-extent", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    for at in [GIB, u64::MAX - 511] {
        let behind = format!("a write at {at} ends behind the span of {GIB} bytes");
        assert_eq!(refused_command(&mut rig, 0, true, at), behind);
    }
}

/// The token at the command: a command's row is a row of the storage or the storage's bound, which a
/// completion's token reads back as the held read's. A command of a row above that bound ends the case with no
/// command submitted: its token would read back as no row of the rig, or wrap.
#[test]
fn a_command_of_a_row_above_the_storage_s_bound_is_refused_ahead_of_the_driver() {
    let (arena, mut disk) = scripted("command-row", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    for row in [9, u64::MAX] {
        let above = format!("a command's row {row} lies above the storage's 8");
        assert_eq!(refused_command(&mut rig, row, false, 0), above);
    }
}

/// HELD: the held read counts for no row, so a part's begin asks every queue entry free beside the rows' count.
/// The held read is submitted and a rate part is entered with the read outstanding.
#[test]
#[should_panic(expected = "a part begins while the held read is outstanding")]
fn a_part_that_begins_with_the_held_read_outstanding_ends_the_case() {
    let (arena, mut disk) = scripted("held-begun", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    rig.hold().unwrap();
    rig.closed(&tape().saturation, false, 1, 1_000_000, &stepped())
        .unwrap();
}

/// HELD: the rig holds one read at a time. A second submit beside the first, which no pick returned, ends the
/// case.
#[test]
#[should_panic(expected = "a held read is submitted beside another")]
fn a_held_read_submitted_beside_one_outstanding_ends_the_case() {
    let (arena, mut disk) = scripted("held-twice", 256 << 10);
    let mut rig = rigged(&mut disk, &arena, 8);
    rig.held = Some(Held::default());
    rig.hold().unwrap();
    rig.hold().unwrap();
}

/// READS-ONLY ahead of the attach: the cut drops no row the shape would refuse the tape for. The fixture's one
/// open row of class 3 is the write of key 4, which the cut drops, so under a plan of three classes the shape
/// would see no row of that class. The arm that writes nothing is refused ahead of the cut, in the shape's
/// sentence; the default run admits the same texts whole and is refused by the shape.
#[test]
fn a_run_that_writes_nothing_is_refused_a_tape_row_of_no_class_of_the_plan() {
    let three = PLAN_TEXT
        .replace(" 8076\n", "\n")
        .replace(" 48 0\n", " 48\n");
    let texts = (|| Ok(three.clone()), |_: u64| Ok(TAPE_TEXT.to_owned()));
    let unclassed = "the tape holds an empty section or a row of no class of the plan";
    let refused = admitted(texts.0, texts.1, COMMIT, READS).map(drop);
    assert_eq!(refused.unwrap_err(), unclassed);
    let (plan, whole, ..) = admitted(texts.0, texts.1, COMMIT, Arm::default()).unwrap();
    assert_eq!((plan.object_bytes.len(), whole.open.len()), (3, 8));
    let shape = Shape::of(&plan, &whole, geometry(256 << 10, 8));
    assert_eq!(shape.unwrap_err(), unclassed);
    let cut = whole.without_writes(plan.population_objects);
    assert!(Shape::of(&plan, &cut, geometry(256 << 10, 8)).is_ok());
}

/// The calls of `log` that reach the driver's admin queue: its submit of a page command, its submit of its
/// own read of the Changed Namespace List, which it makes behind each page command that ended, and each poll
/// of the queue.
fn page_calls(log: &[Call]) -> usize {
    let paged = |call: &&Call| matches!(call, Call::LogPage | Call::ChangedList | Call::Admin);
    log.iter().filter(paged).count()
}

/// The page commands the scripted driver has taken.
fn asked() -> usize {
    let log = calls();
    log.iter().filter(|call| **call == Call::LogPage).count()
}

/// PAGE over the default run. Each of the five parts holds its two readings, as [`paired`] holds them: the
/// three lines of the open
/// reading stand ahead of its opening line and those of the close reading behind its closing line, each with
/// the page of its own reading, which differs from every other reading's, reads and writes apart, its two
/// histograms and no queue length, under the
/// driver's sequence numbers 1 to 10 in the file's order. Read `n` of the clock returns `n` milliseconds, and
/// the clock notes at each read the length of the driver's call log, by which the case counts the calls of
/// its admin queue the driver had taken at a stamp. The first reading is
/// three: the page command's submit, its poll, and the submit of the driver's read of the Changed Namespace
/// List, which the driver makes behind each page command that ended. Each later reading is four: the poll
/// of that list read, at the reading's first service call, ahead of the same three. All of them stand between
/// the reading's request's stamp and its return's, and the count stands still from an open reading's
/// return over the part's begin and end to the close reading's request: one list read stands outstanding
/// across each part, and nothing is submitted to the admin queue and nothing is polled inside a part. At
/// each of those calls the driver holds no data command: every submit taken before it had completed.
#[test]
fn a_run_reads_the_statistics_page_around_each_part_with_no_command_outstanding() {
    let (arena, mut disk) = scripted("paged", 256 << 10);
    let seen = RefCell::new(Vec::new());
    let clock = numbering(disk.statistics(), logging(&seen));
    let mut out = Vec::new();
    ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let written = parts(&text);
    let named: Vec<_> = written.iter().map(|part| part.name.as_str()).collect();
    assert_eq!(named, ["open", "read-1", "read", "write-1", "write"]);
    let (log, seen) = (calls(), seen.borrow());
    let stood = |stamp_us: u64| page_calls(&log[..seen[(stamp_us / 1000) as usize]]);
    for (place, around) in paired(&text).into_iter().enumerate() {
        // The first reading takes three calls of the admin queue and each later one four.
        let (before, open) = match place {
            0 => (0, 3),
            _ => (8 * place - 1, 4),
        };
        let counted = [0, open, open, open, open, open + 4].map(|calls| before + calls);
        assert_eq!(
            around.map(stood),
            counted,
            "the page calls at the stamps around the part {}",
            written[place].name
        );
    }
    let submits = |until: usize| log[..until].iter().filter(|call| **call == Call::Submit);
    let completed: Vec<usize> = SCRIPT.with_borrow(|script| {
        let data = script.origins.iter().filter(|ran| ran.submission.is_some());
        data.map(|ran| ran.call).collect()
    });
    let mut asked = 0;
    for (at, call) in log.iter().enumerate() {
        if matches!(call, Call::LogPage | Call::ChangedList | Call::Admin) {
            let ended = completed.iter().filter(|call| **call < at).count();
            assert_eq!(submits(at).count(), ended, "a data command at call {at}");
            asked += usize::from(*call == Call::LogPage);
        }
    }
    // Ten page commands and ten list reads, each polled but for the last list read: 10 + 10 + 19.
    assert_eq!((asked, page_calls(&log)), (10, 39));
    assert!(idle());
}

/// A rig over the scripted driver with the handle of the driver's statistics page, which no reading has left
/// unanswered.
fn paged_rig<'d, 'a>(
    disk: &'d mut ScriptedDisk,
    arena: &'a BufferArena<TestPlatform>,
) -> (Rig<'d, 'a, ScriptedDisk>, Pages) {
    let pages = Pages {
        handle: disk.statistics(),
        silent: None,
    };
    (rigged(disk, arena, 8), pages)
}

/// PAGE: the receipt of a request the case did not make. `other`, a second holder of the driver's statistics
/// handle, makes the request, and a consumption takes it at once, as a service call of the driver would, and
/// returns its receipt. A reading published with that receipt is a publication the case did not ask: it
/// answers that request and no request of the case. A case publishes such readings in the order of their
/// receipts, and with a receipt taken ahead of the case's own request while the case's command stands.
/// A case calls `unasked` only while no request of its own stands unconsumed: the consumption takes every
/// request that stands, so it would take the case's as well, and a reading published with that receipt
/// would end the case's request though the driver submitted no command for it.
fn unasked(other: &StatisticsHandle) -> StatisticsReceipt {
    other.request();
    let taken = other.0.take_request();
    taken.expect("the consumption of a request takes its receipt")
}

/// PAGE: a reading that gives no page is one line with its state and its reason in words, and the next
/// reading is asked as any other. Each reading is taken through the run's own `reading`, which hands the
/// lines on from a driver that still runs and refuses none of them. Four readings are `failed`, a failure
/// behind which the run goes on. The driver's submit that is refused, here for want of memory,
/// code -12; a page command that
/// completes with another status than success, here the invalid field's, the status word `0x0004`; a page
/// that opens with other bytes than the magic, here with zeros; and a page whose reads' histogram names 65
/// bins, one more than a page holds. The reading behind them returns the fixture's page under the driver's
/// number 5, asked at the clock's read 13 and returned at its read 16, behind its third service call: the
/// first polls the driver's read of the Changed Namespace List, which the driver makes behind each page
/// command that ended and which stands outstanding until the next reading's first service call, the second
/// submits the page command and the third polls it. The
/// last reading is published under another number than the next, by an injected control: the driver's own
/// publisher publishes two readings the case did not ask
/// between the case's read of the last number and its request, so the first reading it finds is number 7
/// behind number 5, which answers no request of the case, while the case's own request is no command yet:
/// the reading's one service call polled the list read. The reading is `out-of-sequence`. From there on the
/// case asks no page: the reading
/// behind it is written as `unasked` behind one look, whose service call submits the case's page command,
/// the sixth the driver took, and reads `not ended`; the look behind that finds the command answered, as
/// number 8 behind the 7 the case saw, and the driver has taken no seventh page command.
#[test]
fn a_reading_that_gives_no_page_is_written_with_its_reason() {
    type Script = super::super::super::disk_tests::Script;
    let (arena, mut disk) = scripted("unpaged", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, strays, stepped) = (pages.handle.clone(), Cell::new(0), stepped());
    let clock = || {
        for _ in 0..strays.take() {
            let stray = unasked(&other);
            other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
        }
        stepped()
    };
    let mut read = |at: &str, script: &dyn Fn(&mut Script)| {
        SCRIPT.with_borrow_mut(script);
        let lines = rig.reading(&mut pages, ("read", at), &clock);
        lines.unwrap_or_else(|refused| panic!("a reading on a running driver: {refused}"))
    };
    let failed = |at: &str, state: &str, reason: &str| {
        format!("{{\"page\":\"{at}\",\"state\":\"{state}\",\"failed\":\"{reason}\"}}\n")
    };
    assert_eq!(
        read("open", &|script| script
            .log_page_rc
            .push_back(-libc::ENOMEM)),
        failed(
            "open",
            "failed",
            "the driver's submit of the page command was refused with the code -12"
        )
    );
    assert_eq!(
        read("close", &|script| script
            .admin_status
            .push_back(0x0002 << 1)),
        failed(
            "close",
            "failed",
            "the page command completed with the status word 0x0004"
        )
    );
    assert_eq!(
        read("open", &|script| script.page = None),
        failed(
            "open",
            "failed",
            "the page opens with 0x00000000 and not with the statistics page's magic"
        )
    );
    let mut crowded = fixture_page();
    crowded[512..520].copy_from_slice(&65u64.to_le_bytes());
    assert_eq!(
        read("close", &|script| script.page = Some(Box::new(crowded))),
        failed(
            "close",
            "failed",
            "a histogram of the page names 65 bins, more than a page holds"
        )
    );
    let returned = read("open", &|script| {
        script.page = Some(Box::new(fixture_page()))
    });
    let counters = format!(
        "{{\"page\":\"open\",\"asked_us\":13000,\"returned_us\":16000,\"sequence\":5,{PAGE_COUNTERS}"
    );
    let lines: Vec<&str> = returned.lines().collect();
    assert_eq!(lines, [counters.as_str(), PAGE_BINS[0], PAGE_BINS[1]]);
    assert_eq!(
        read("close", &|_| strays.set(2)),
        failed(
            "close",
            "out-of-sequence",
            "the reading came out of sequence, as number 7 behind number 5"
        )
    );
    assert_eq!(asked(), 5, "the reading out of sequence is no command yet");
    let unasked = failed(
        "open",
        "unasked",
        "no page is asked behind a reading that did not return or came out of sequence",
    );
    // The out-of-sequence reading took the clock's reads 17 and 18, and each look reads it once more.
    assert_eq!(
        read("open", &|_| ()),
        format!("{{\"page_look\":{{\"at_us\":19000,\"command\":\"not ended\"}}}}\n{unasked}")
    );
    assert_eq!(
        asked(),
        6,
        "the look's service call submitted the case's command"
    );
    assert_eq!(
        read("open", &|_| ()),
        format!("{{\"page_look\":{{\"at_us\":20000,\"command\":\"ended\"}}}}\n{unasked}")
    );
    assert_eq!(asked(), 6, "none behind the reading out of sequence");
    drop(read);
    assert!(pages.silent.is_some());
    assert_eq!(
        pages.handle.latest().map(|reading| reading.sequence),
        Some(8)
    );
}

/// PAGE: the bound of a reading is judged at the clock's read behind each service call, ahead of the reading.
/// The driver publishes the first page at its second service call, and a later one at its third: the first
/// service call behind an earlier page polls the driver's read of the Changed Namespace List. Where the clock
/// reads 999,999 microseconds
/// behind the request there, the reading returned inside its bound and is written with both stamps. Where it
/// reads 1,000,000, the reading came late: it is written as one that did not return, `unanswered`, though
/// the driver has
/// published it, the case asks no further page, and the look ahead of the next part finds the command ended.
/// The script's record shows the late command's callback run at the call across the bound.
/// The driver takes one page command for each of the two readings and none behind the late one.
#[test]
fn a_reading_published_at_its_bound_is_written_as_one_that_did_not_return() {
    let (arena, mut disk) = scripted("bound", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let stamps = RefCell::new(vec![
        7, 8, 1_000_006, 2_000_000, 2_000_001, 2_000_002, 3_000_000, 3_000_050,
    ]);
    let clock = || stamps.borrow_mut().remove(0);
    let inside = rig.page(&mut pages, "close", &clock);
    let counters = format!(
        "{{\"page\":\"close\",\"asked_us\":7,\"returned_us\":1000006,\"sequence\":1,{PAGE_COUNTERS}"
    );
    assert_eq!(inside.lines().next(), Some(counters.as_str()));
    assert_eq!(pages.silent, None);
    let failed = |at: &str, state: &str, reason: &str| {
        format!("{{\"page\":\"{at}\",\"state\":\"{state}\",\"failed\":\"{reason}\"}}\n")
    };
    assert_eq!(
        rig.page(&mut pages, "open", &clock),
        failed(
            "open",
            "unanswered",
            "the reading asked at 2000000 did not return inside 1000000 microseconds"
        )
    );
    assert!(pages.silent.is_some());
    assert_eq!(
        pages.handle.latest().map(|reading| reading.sequence),
        Some(2)
    );
    assert_eq!(
        (asked(), admin_callbacks()),
        (2, 3),
        "the late page command ended at the call across the bound: its callback ran, behind the first \
         page command's and its list read's"
    );
    let unasked = failed(
        "open",
        "unasked",
        "no page is asked behind a reading that did not return or came out of sequence",
    );
    assert_eq!(
        rig.page(&mut pages, "open", &clock),
        format!("{{\"page_look\":{{\"at_us\":3000050,\"command\":\"ended\"}}}}\n{unasked}")
    );
    assert_eq!(asked(), 2);
    assert!(stamps.borrow().is_empty(), "each stamp was read once");
}

/// PAGE: one service call can latch the loss of the device and cross the bound. The poll of the page command
/// fails with the code 6, which turns the driver gone and publishes its failure for the request, and the
/// clock's read behind that call stands 1,000,000 microseconds behind the request. The bound is judged first:
/// the reading is one that did not return, and the case asks no further page. Its reason keeps the timeout
/// and states the driver's failure behind it, and the run's reading refuses with that line, the driver's
/// device being lost. A reason of the timeout alone would not say why the device is lost, and one of the
/// failure alone would hide the reading the bound judged.
#[test]
fn a_service_call_that_latches_the_loss_across_the_bound_keeps_both_in_the_refusal_s_line() {
    let (arena, mut disk) = scripted("lost-late", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let stamps = RefCell::new(vec![5, 6, 1_000_005]);
    let clock = || stamps.borrow_mut().remove(0);
    let line = "{\"page\":\"open\",\"state\":\"unanswered\",\"failed\":\"the reading asked at 5 did not return inside 1000000 microseconds, and the driver's device is gone with the code 6\"}";
    assert_eq!(
        rig.reading(&mut pages, ("read", "open"), &clock),
        Err(format!(
            "the driver's device is lost behind the open reading of the part read, which reads {line}"
        ))
    );
    assert!(pages.silent.is_some());
    assert!(stamps.borrow().is_empty(), "each stamp was read once");
}

/// PAGE: the reason of a reading that did not return holds a failure of the driver only where the driver
/// has latched the loss of its device, the receipt of the case's request reads ended and the driver's latest
/// reading stands under the next number, which is then the request's own.
/// A page command that ends across the bound with the status of an invalid field leaves the driver running:
/// the reason is the timeout alone, and the reading hands its line on. Where the lost driver's failure for
/// the request is followed, at the clock's read across the bound, by two readings the case did not ask, an
/// injected control, the latest reading is number 3 behind number 0 and answers no request of the case: the
/// reason is the timeout alone, and the run's reading refuses with that line.
#[test]
fn a_timeout_s_reason_holds_the_lost_driver_s_failure_for_the_request_alone() {
    let line = "{\"page\":\"open\",\"state\":\"unanswered\",\"failed\":\"the reading asked at 5 did not return inside 1000000 microseconds\"}";
    {
        let (arena, mut disk) = scripted("late-field", 256 << 10);
        SCRIPT.with_borrow_mut(|script| script.admin_status.push_back(0x0002 << 1));
        let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
        let stamps = RefCell::new(vec![5, 6, 1_000_005]);
        let clock = || stamps.borrow_mut().remove(0);
        let read = rig.reading(&mut pages, ("read", "open"), &clock);
        assert_eq!(read, Ok(format!("{line}\n")));
        let latest = pages.handle.latest().map(|reading| reading.sequence);
        assert_eq!((pages.silent.is_some(), latest), (true, Some(1)));
    }
    let (arena, mut disk) = scripted("late-stray", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, stamps) = (pages.handle.clone(), RefCell::new(vec![5, 6, 1_000_005]));
    let clock = || {
        let stamp = stamps.borrow_mut().remove(0);
        for _ in 0..if stamp > 6 { 2 } else { 0 } {
            let stray = unasked(&other);
            other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
        }
        stamp
    };
    assert_eq!(
        rig.reading(&mut pages, ("read", "open"), &clock),
        Err(format!(
            "the driver's device is lost behind the open reading of the part read, which reads {line}"
        ))
    );
    let latest = pages.handle.latest().map(|reading| reading.sequence);
    assert_eq!((pages.silent.is_some(), latest), (true, Some(3)));
}

/// PAGE: a reading or a look that finds the driver's device lost ends the run between two parts. The admin
/// poll of the first page command fails with the code 6, which turns the driver gone. On a rig the reading
/// is written with that reason, as `lost`, and the run's own reading of the same boundary refuses with the
/// part, the
/// place and the reading's line. A look finds the loss as a reading does: behind a reading that did not
/// return, the poll of the look's service call fails, and the refusal holds the line of the reading not
/// asked, a look having no reason of the driver's. That case ends its volume in order: the lost driver is
/// stopped and detached ahead of the script's reset, and the detach runs the callback of the page command
/// the first reading left unanswered. The reading follows the driver's latch and not its own
/// outcome. A page command that ends with the status of an invalid field, the status word `0x0004`, leaves
/// the driver running, and the reading hands its line on. One that ends with the status of a controller
/// event, an abort's `0x000e` or a deleted queue's `0x0010`, latches the loss in the driver while the
/// reading's own outcome is that status and no lost device: the refusal holds the line with that status
/// word, whose state is `failed`. A whole run ends at its first reading with the refusal:
/// behind its prefill of 4,096 writes the driver
/// takes no data command, the file holds the header alone, and no command is outstanding, so the case reaches
/// its stop and its teardown where the open part's first submit would have ended it in a panic.
#[test]
fn a_reading_that_finds_the_device_lost_ends_the_run_between_two_parts() {
    let lost = |place: &str, line: &str| {
        format!("the driver's device is lost behind the {place}, which reads {line}")
    };
    let failed = |at: &str, state: &str, reason: &str| {
        format!("{{\"page\":\"{at}\",\"state\":\"{state}\",\"failed\":\"{reason}\"}}")
    };
    let gone = |at: &str| failed(at, "lost", "the driver's device is gone with the code 6");
    {
        let (arena, mut disk) = scripted("lost", 256 << 10);
        SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
        let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
        let clock = stepped();
        assert_eq!(
            rig.page(&mut pages, "open", &clock),
            format!("{}\n", gone("open"))
        );
        assert_eq!(
            rig.reading(&mut pages, ("read", "close"), &clock),
            Err(lost("close reading of the part read", &gone("close")))
        );
    }
    {
        let (arena, mut disk) = scripted("lost-look", 256 << 10);
        SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
        let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
        let clock = stepped();
        assert!(rig.reading(&mut pages, ("open", "open"), &clock).is_ok());
        SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
        let unasked = failed(
            "open",
            "unasked",
            "no page is asked behind a reading that did not return or came out of sequence",
        );
        assert_eq!(
            rig.reading(&mut pages, ("read-1", "open"), &clock),
            Err(lost("open reading of the part read-1", &unasked))
        );
        // The first reading's page command is still the script's to answer. The case ends its volume in
        // order, ahead of the next volume's reset of the script: the lost driver stops, and its detach runs
        // the held command's callback, once, as aborted.
        drop(rig);
        let ran = || SCRIPT.with_borrow(|script| script.origins.len());
        let held = ran();
        assert!((0..4).any(|_| disk.quiesce() == QuiesceStatus::Stopped));
        assert_eq!(ran(), held, "the stop runs no callback");
        assert!(disk.detach(&Unregistered::scripted()).is_ok());
        let last = SCRIPT.with_borrow(|script| {
            let last = script.origins.last();
            last.map(|ran| (ran.inside, ran.submission, ran.status))
        });
        let aborted = (Call::Detach, None, Some(ABORTED_BY_REQUEST));
        assert_eq!((ran(), last), (held + 1, Some(aborted)));
    }
    for (case, status, latched) in [
        ("lost-field", 0x0002 << 1, false),
        ("lost-abort", 0x0007 << 1, true),
        ("lost-queue", 0x0008 << 1, true),
    ] {
        let (arena, mut disk) = scripted(case, 256 << 10);
        SCRIPT.with_borrow_mut(|script| script.admin_status.push_back(status));
        let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
        let line = failed(
            "open",
            "failed",
            &format!("the page command completed with the status word {status:#06x}"),
        );
        let expected = match latched {
            true => Err(lost("open reading of the part read", &line)),
            false => Ok(format!("{line}\n")),
        };
        assert_eq!(
            rig.reading(&mut pages, ("read", "open"), &stepped()),
            expected,
            "the status word {status:#06x}"
        );
    }
    let (arena, mut disk) = scripted("lost-run", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    let mut out = Vec::new();
    let ended = ran((&mut disk, &arena), &plan(), 300_000, &stepped(), &mut out);
    assert_eq!(
        ended,
        Err(lost("open reading of the part open", &gone("open")))
    );
    assert_eq!(submitted().len(), 4096, "the prefill's writes and no row");
    assert_eq!(String::from_utf8(out).unwrap().lines().count(), 1);
    assert!(idle());
}

/// PAGE: a whole run ends at whichever of its readings finds the device lost. The run polls the admin queue
/// once for its first reading and twice for each later one, the driver's read of the Changed Namespace List
/// ahead of the page command, so a driver whose poll fails behind a count of answered ones loses its device
/// at the reading that poll belongs to: behind one, at the open part's close reading, in the poll of the
/// list read; behind four, at the open reading of `read-1`, in the poll of its page command; behind
/// seventeen, at the close reading of the last part. Each run ends with the refusal that names
/// that part and that place, with the lines of the parts before it in the file and no line of the part whose
/// reading found the loss, takes no data command behind the failed poll and leaves none outstanding.
#[test]
fn a_run_ends_at_whichever_reading_finds_the_device_lost() {
    let order = ["open", "read-1", "read", "write-1", "write"];
    // A run's case, the admin polls answered ahead of the failed one, the part and the place of the reading
    // that finds the loss, and how many of the parts stand in the file.
    let runs = [
        ("lost-open-close", 1, ("open", "close"), 0),
        ("lost-read-1-open", 4, ("read-1", "open"), 1),
        ("lost-write-close", 17, ("write", "close"), 4),
    ];
    for (case, answered, (name, at), before) in runs {
        let (arena, mut disk) = scripted(case, 256 << 10);
        SCRIPT.with_borrow_mut(|script| {
            script.admin_rc.extend(vec![1; answered]);
            script.admin_rc.push_back(-libc::ENXIO);
        });
        let mut out = Vec::new();
        let ended = ran((&mut disk, &arena), &plan(), 300_000, &stepped(), &mut out);
        let refusal = format!(
            "the driver's device is lost behind the {at} reading of the part {name}, which reads \
             {{\"page\":\"{at}\",\"state\":\"lost\",\"failed\":\"the driver's device is gone with the code 6\"}}"
        );
        assert_eq!(ended, Err(refusal), "{case}");
        let text = String::from_utf8(out).unwrap();
        let written = parts(&text);
        let named: Vec<_> = written.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(named, order[..before], "{case}");
        let log = calls();
        let failed = log.iter().rposition(|call| *call == Call::Admin);
        let behind = &log[failed.expect("the run polled the admin queue")..];
        assert!(!behind.contains(&Call::Submit) && idle(), "{case}");
    }
}

/// The sentence by which the rig refuses a page asked at a part's open while a command is outstanding. The
/// refusal stands ahead of the clock's read, of every call of the driver and of the page's request: the
/// driver's call log is as long behind it as ahead of it, and the driver holds no request to serve. A
/// request makes no call of the driver, so the helper reads the driver's own request flag through the
/// handle. That read clears the flag, and it is the helper's last act on the handle.
fn refused_page(rig: &mut Rig<'_, '_, ScriptedDisk>, pages: &mut Pages) -> &'static str {
    let logged = || SCRIPT.with_borrow(|script| script.handles.len());
    let ahead = logged();
    let clock = || -> u64 { panic!("the clock is read for a page asked beside a command") };
    let asked = std::panic::AssertUnwindSafe(|| rig.page(pages, "open", &clock));
    let ended = std::panic::catch_unwind(asked).unwrap_err();
    assert_eq!(
        logged(),
        ahead,
        "no call of the driver ahead of the refusal"
    );
    assert!(
        pages.handle.0.take_request().is_none(),
        "no request of the driver ahead of the refusal"
    );
    *ended.downcast::<&str>().unwrap()
}

/// PAGE: [`refused_page`] tells a rig that sets the driver's request flag ahead of its refusal. Such a rig
/// makes no call of the driver and reads no clock, so neither the call log nor the clock shows it. The case
/// sets the flag through the handle ahead of the refused page, as that rig would, and the helper's read of
/// the flag ends the case.
#[test]
#[should_panic(expected = "no request of the driver ahead of the refusal")]
fn a_request_set_ahead_of_a_refused_page_ends_the_refused_page_s_case() {
    let (arena, mut disk) = scripted("page-flag", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    assert!(rig.start(row(0, 0, 0), false, &stepped()).unwrap());
    pages.handle.request();
    refused_page(&mut rig, &mut pages);
}

/// PAGE: no page is asked with a row's command outstanding. A read is started and a page asked beside it:
/// the rig refuses it with no call of the driver made.
#[test]
fn a_page_asked_beside_a_row_s_command_ends_the_case() {
    let (arena, mut disk) = scripted("page-row", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let clock = stepped();
    assert!(rig.start(row(0, 0, 0), false, &clock).unwrap());
    assert_eq!(
        refused_page(&mut rig, &mut pages),
        "a page is asked while a command is outstanding"
    );
}

/// PAGE: nothing is looked at with the held read outstanding, which counts for no row. The script holds the
/// first page command, so the rig's own reading does not return and leaves the rig asking no page. Behind
/// it the held read is submitted and the look of a part's open is taken beside it: the rig refuses the look
/// with no call of the driver made, the look's service call among them.
#[test]
fn a_look_beside_the_held_read_ends_the_case() {
    let (arena, mut disk) = scripted("page-held", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let unanswered = rig.page(&mut pages, "close", &stepped());
    assert!(unanswered.starts_with("{\"page\":\"close\",\"state\":\"unanswered\","));
    assert!(pages.silent.is_some());
    rig.held = Some(Held::default());
    rig.hold().unwrap();
    assert_eq!(rig.live, 0, "the held read is no row's command");
    assert_eq!(
        refused_page(&mut rig, &mut pages),
        "a page is asked while a command is outstanding"
    );
}

/// PAGE: a look reads the unanswered command as ended only once the driver has ended the case's request,
/// here by the reading of the held command. The first reading returns a page, number 1. The script then
/// holds the second page command: the second reading does not return. The look behind it finds number 1
/// still the latest, a reading the driver holds and the case had read, and reads `not ended`.
/// The script lets the command answer, and the next look finds number 2 and reads `ended`. A look that read
/// `ended` wherever the driver holds a reading reads it at the first look.
#[test]
fn a_look_reads_not_ended_at_the_unchanged_number_and_ended_behind_a_later_one() {
    let (arena, mut disk) = scripted("look-number", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let clock = stepped();
    let first = rig.page(&mut pages, "open", &clock);
    assert!(first.starts_with("{\"page\":\"open\",\"asked_us\":"));
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let late = rig.page(&mut pages, "close", &clock);
    assert!(late.starts_with("{\"page\":\"close\",\"state\":\"unanswered\","));
    let latest = |pages: &Pages| pages.handle.latest().map(|reading| reading.sequence);
    assert_eq!((pages.silent.is_some(), latest(&pages)), (true, Some(1)));
    let mut looked = |pages: &mut Pages| {
        let lines = rig.page(pages, "open", &clock);
        let look: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
        look["page_look"]["command"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        (looked(&mut pages).as_str(), latest(&pages)),
        ("not ended", Some(1))
    );
    SCRIPT.with_borrow_mut(|script| script.log_page_held = false);
    assert_eq!(
        (looked(&mut pages).as_str(), latest(&pages)),
        ("ended", Some(2))
    );
    assert_eq!(
        asked(),
        2,
        "no page command behind the one that did not return"
    );
}

/// PAGE: a look behind a reading that crossed its bound reads the receipt of the case's request, whatever the
/// driver published meanwhile. The script holds the one page command, and at the stamp across the bound the
/// driver's own publisher publishes two readings the case did not ask, an injected control, each the answer
/// to a request that a second holder made ahead of the case's: the latest reading is number 2 behind number
/// 0, the reading did not return and its reason is the timeout alone. The look behind it finds number 2 still
/// the latest and reads `not ended`, with the case's command held: the script's record shows the one page
/// command and no callback of the admin queue. A look that held the latest number against the number read
/// ahead of the request reads `ended` there, on a publication the case did not ask. The script lets the
/// command answer, and the next look finds number 3 and reads `ended`.
#[test]
fn a_look_behind_a_late_reading_reads_not_ended_on_a_publication_the_case_did_not_ask() {
    let (arena, mut disk) = scripted("look-stray", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, stamps) = (pages.handle.clone(), RefCell::new(vec![5, 6, 1_000_005]));
    let strays = RefCell::new(vec![unasked(&other), unasked(&other)]);
    let clock = || {
        let stamp = stamps.borrow_mut().remove(0);
        for stray in strays.borrow_mut().drain(..if stamp > 6 { 2 } else { 0 }) {
            other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
        }
        stamp
    };
    assert_eq!(
        rig.page(&mut pages, "close", &clock),
        "{\"page\":\"close\",\"state\":\"unanswered\",\"failed\":\"the reading asked at 5 did not return inside 1000000 microseconds\"}\n"
    );
    let latest = |pages: &Pages| pages.handle.latest().map(|reading| reading.sequence);
    assert_eq!(
        latest(&pages),
        Some(2),
        "the two readings the case did not ask"
    );
    let clock = stepped();
    let mut looked = |pages: &mut Pages| {
        let lines = rig.page(pages, "open", &clock);
        let look: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
        look["page_look"]["command"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        (looked(&mut pages).as_str(), latest(&pages)),
        ("not ended", Some(2))
    );
    assert_eq!(
        (asked(), admin_callbacks()),
        (1, 0),
        "the page command stands outstanding"
    );
    SCRIPT.with_borrow_mut(|script| script.log_page_held = false);
    assert_eq!(
        (looked(&mut pages).as_str(), latest(&pages)),
        ("ended", Some(3))
    );
    assert_eq!(asked(), 1, "the one page command, which the case asked");
}

/// PAGE: a look reads `ended` for the case's own command that ended, behind a reading the case did not ask.
/// The driver answers the case's page command at the service call across the bound and publishes it as
/// number 1, the next, and at that stamp the driver's own publisher publishes one reading the case did not
/// ask, an injected control, as number 2: the answer to a request that a second holder makes there. The
/// script's record shows that the page command ended: one callback of the admin queue has run, the one page
/// command's, ahead of every poll of the list read. Each later look finds number 2 still the latest and
/// reads `ended`, by the receipt of the case's request, which the page command's reading ended. A look that
/// held the latest number against number 2, the number seen at the bound, reads `not ended` for that
/// command until the driver published again.
#[test]
fn a_look_reads_ended_for_an_answered_command_behind_a_reading_the_case_did_not_ask() {
    let (arena, mut disk) = scripted("look-counted", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, stamps) = (pages.handle.clone(), RefCell::new(vec![5, 6, 1_000_005]));
    let clock = || {
        let stamp = stamps.borrow_mut().remove(0);
        if stamp > 6 {
            let stray = unasked(&other);
            other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
        }
        stamp
    };
    assert_eq!(
        rig.page(&mut pages, "close", &clock),
        "{\"page\":\"close\",\"state\":\"unanswered\",\"failed\":\"the reading asked at 5 did not return inside 1000000 microseconds\"}\n"
    );
    let answered = admin_callbacks();
    assert_eq!(
        (asked(), answered),
        (1, 1),
        "the page command ended: its callback ran"
    );
    let latest = |pages: &Pages| pages.handle.latest().map(|reading| reading.sequence);
    assert_eq!((pages.silent.is_some(), latest(&pages)), (true, Some(2)));
    let clock = stepped();
    for _ in 0..2 {
        let lines = rig.page(&mut pages, "open", &clock);
        let look: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
        assert_eq!(look["page_look"]["command"], "ended");
    }
    assert_eq!(
        (asked(), latest(&pages)),
        (1, Some(2)),
        "no page command and no reading behind the two"
    );
}

/// PAGE: a look reads `not ended` for the case's held command, behind one reading the case did not ask under
/// the next number. The script holds the one page command, and at the stamp across the bound the driver's
/// own publisher publishes one reading the case did not ask, an injected control, as number 1, the next: the
/// answer to a request that a second holder made ahead of the case's. The look behind it finds number 1 and
/// reads `not ended`, by the receipt of the case's request, which that reading did not end: the script's
/// record shows the command outstanding, the driver took the one page command and no callback of the admin
/// queue has run. A look that took a reading under the next number for the case's own reads `ended` there.
/// The script lets the command answer, and the next look reads `ended`.
#[test]
fn a_look_reads_not_ended_for_a_held_command_behind_one_reading_under_the_next_number() {
    let (arena, mut disk) = scripted("look-next", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, stamps) = (pages.handle.clone(), RefCell::new(vec![5, 6, 1_000_005]));
    let stray = unasked(&other);
    let clock = || {
        let stamp = stamps.borrow_mut().remove(0);
        if stamp > 6 {
            other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
        }
        stamp
    };
    assert_eq!(
        rig.page(&mut pages, "close", &clock),
        "{\"page\":\"close\",\"state\":\"unanswered\",\"failed\":\"the reading asked at 5 did not return inside 1000000 microseconds\"}\n"
    );
    let latest = |pages: &Pages| pages.handle.latest().map(|reading| reading.sequence);
    assert_eq!((pages.silent.is_some(), latest(&pages)), (true, Some(1)));
    let clock = stepped();
    let mut looked = |pages: &mut Pages| {
        let lines = rig.page(pages, "open", &clock);
        let look: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
        look["page_look"]["command"].as_str().unwrap().to_owned()
    };
    assert_eq!(looked(&mut pages), "not ended");
    assert_eq!(
        (asked(), admin_callbacks()),
        (1, 0),
        "the page command stands outstanding"
    );
    SCRIPT.with_borrow_mut(|script| script.log_page_held = false);
    assert_eq!(looked(&mut pages), "ended");
    assert_eq!(
        (asked(), admin_callbacks(), latest(&pages)),
        (1, 1, Some(2)),
        "the page command ended: its callback ran"
    );
}

/// PAGE: a look behind a reading out of sequence reads `ended` for the case's own command that ended ahead of
/// the reading the case did not ask. The driver publishes the case's reading in time, as number 1, and at the
/// clock's read behind that service call the driver's own publisher publishes one reading the case did not
/// ask, an injected control, as number 2: the first reading the case finds is number 2 behind number 0, and
/// the reading is `out-of-sequence`. The script's record shows the case's page command ended: the driver
/// took the one page command and its callback ran. The look behind it reads `ended`, by the receipt of the
/// case's request. A look that waited for a number behind the 2 the case saw reads `not ended` there.
#[test]
fn a_look_behind_a_reading_out_of_sequence_reads_ended_for_the_case_s_command_that_ended() {
    let (arena, mut disk) = scripted("look-ahead", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, reads) = (pages.handle.clone(), Cell::new(0));
    // Read 0 is the request's stamp, read 1 stands behind the submit and read 2 behind the poll that
    // published the case's reading.
    let clock = || {
        let read = reads.replace(reads.get() + 1);
        if read == 2 {
            let stray = unasked(&other);
            other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
        }
        1000 * read
    };
    assert_eq!(
        rig.page(&mut pages, "close", &clock),
        "{\"page\":\"close\",\"state\":\"out-of-sequence\",\"failed\":\"the reading came out of sequence, as number 2 behind number 0\"}\n"
    );
    assert_eq!(
        (asked(), admin_callbacks()),
        (1, 1),
        "the page command ended: its callback ran"
    );
    let lines = rig.page(&mut pages, "open", &clock);
    let look: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    assert_eq!(look["page_look"]["command"], "ended");
    let latest = pages.handle.latest().map(|reading| reading.sequence);
    assert_eq!((asked(), latest), (1, Some(2)), "no page command behind it");
}

/// PAGE: a reading under the next number that did not end the case's request is not taken for the case's
/// own. The script holds the one page command, and at the clock's read behind its submit the driver's own
/// publisher publishes one reading the case did not ask, an injected control, as number 1, the next: the
/// answer, with the loss of a device, to a request that a second holder made ahead of the case's. The case
/// writes no line of it and waits on: at that read the script's record shows no callback of the admin queue.
/// The script lets the command answer behind the next read, and the case finds its own reading as number 2
/// behind number 0 and writes it as `out-of-sequence`, inside its bound. A reading that took any reading
/// under the next number for its own writes the other request's loss as the case's reading.
#[test]
fn a_reading_under_the_next_number_that_left_the_request_open_is_not_the_case_s_own() {
    let (arena, mut disk) = scripted("next-open", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, reads) = (pages.handle.clone(), Cell::new(0));
    let stray = unasked(&other);
    let seen = RefCell::new(Vec::new());
    let clock = || {
        let read = reads.replace(reads.get() + 1);
        match read {
            1 => other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None))),
            2 => SCRIPT.with_borrow_mut(|script| script.log_page_held = false),
            _ => {}
        }
        seen.borrow_mut().push(admin_callbacks());
        1000 * read
    };
    assert_eq!(
        rig.reading(&mut pages, ("read", "open"), &clock),
        Ok(
            "{\"page\":\"open\",\"state\":\"out-of-sequence\",\"failed\":\"the reading came out of sequence, as number 2 behind number 0\"}\n"
                .to_owned()
        )
    );
    assert_eq!(
        *seen.borrow(),
        [0, 0, 0, 1],
        "the callbacks run at each read: the command stood through the read that published the other reading"
    );
    assert_eq!(asked(), 1);
    let lines = rig.page(&mut pages, "open", &clock);
    let look: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    assert_eq!(look["page_look"]["command"], "ended");
}

/// PAGE: the reason of a reading that did not return leaves out a failure that did not end the case's
/// request. The first reading returns a page, and the driver's read of the Changed Namespace List stands
/// outstanding behind it. The second reading's request waits behind that list read, which completes at the
/// service call across the bound with the status of a requested abort: the driver turns gone with the request
/// unanswered, since it publishes for a pending request at its next service call. At that stamp the driver's
/// own publisher publishes one reading the case did not ask, an injected control, as number 2, the next: the
/// loss of a device, in answer to a request that a second holder made ahead of the case's. The driver is
/// lost and its latest reading stands under the next number, and the receipt of the case's request reads
/// open: the reason is the timeout alone. A reason that took the reading under the next number for the
/// request's states the other request's loss behind the timeout. The script's record shows the one page
/// command, the first reading's, and two callbacks, that command's and the list read's.
#[test]
fn a_timeout_s_reason_leaves_out_a_failure_that_did_not_end_the_request() {
    let (arena, mut disk) = scripted("late-open", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, stamps) = (
        pages.handle.clone(),
        RefCell::new(vec![7, 8, 9, 2_000_000, 3_000_000]),
    );
    let stray = Cell::new(None);
    let clock = || {
        let stamp = stamps.borrow_mut().remove(0);
        if stamp == 3_000_000
            && let Some(stray) = stray.take()
        {
            other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
        }
        stamp
    };
    let first = rig.page(&mut pages, "close", &clock);
    assert!(
        first.starts_with("{\"page\":\"close\",\"asked_us\":7,\"returned_us\":9,\"sequence\":1,")
    );
    stray.set(Some(unasked(&other)));
    SCRIPT.with_borrow_mut(|script| script.list_status.push_back(0x0007 << 1));
    let line = "{\"page\":\"open\",\"state\":\"unanswered\",\"failed\":\"the reading asked at 2000000 did not return inside 1000000 microseconds\"}";
    assert_eq!(
        rig.reading(&mut pages, ("read", "open"), &clock),
        Err(format!(
            "the driver's device is lost behind the open reading of the part read, which reads {line}"
        ))
    );
    let latest = pages.handle.latest();
    assert_eq!(
        latest.map(|reading| (reading.sequence, reading.outcome)),
        Some((2, Err(StatisticsFailure::DeviceGone(None)))),
        "the latest reading is the one the case did not ask, under the next number"
    );
    assert_eq!((asked(), admin_callbacks()), (1, 2));
    assert!(stamps.borrow().is_empty(), "each stamp was read once");
}

/// PAGE: a look reads `ended` behind a submit the driver refused for the case's request. The first reading
/// returns a page. The second comes out of sequence by an injected control, two readings the case did not
/// ask at the stamp of its request, while its own request is no command yet: its one service call polled the
/// driver's list read. The script refuses the next page submit, for want of memory. The look behind it makes
/// the service call that submits the case's page command: the driver publishes the refusal, which ends the
/// request, and the look reads `ended`. The script's record shows the driver holds no command of the case:
/// it took two page submits, the first reading's and the refused one, and ran two callbacks, the first
/// command's and the list read's, and it still runs.
#[test]
fn a_look_reads_ended_behind_a_refused_submit_of_the_case_s_page_command() {
    let (arena, mut disk) = scripted("look-refused", 256 << 10);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let (other, strays, stepped) = (pages.handle.clone(), Cell::new(0), stepped());
    let clock = || {
        for _ in 0..strays.take() {
            let stray = unasked(&other);
            other
                .0
                .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
        }
        stepped()
    };
    let first = rig.page(&mut pages, "close", &clock);
    assert!(first.starts_with("{\"page\":\"close\",\"asked_us\":"));
    strays.set(2);
    assert_eq!(
        rig.page(&mut pages, "open", &clock),
        "{\"page\":\"open\",\"state\":\"out-of-sequence\",\"failed\":\"the reading came out of sequence, as number 3 behind number 1\"}\n"
    );
    assert_eq!(asked(), 1, "the case's request is no command yet");
    SCRIPT.with_borrow_mut(|script| script.log_page_rc.push_back(-libc::ENOMEM));
    let mut looked = |pages: &mut Pages| {
        let lines = rig.page(pages, "open", &clock);
        let look: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
        look["page_look"]["command"].as_str().unwrap().to_owned()
    };
    assert_eq!(looked(&mut pages), "ended");
    let refused = pages.handle.latest().map(|reading| reading.outcome);
    assert_eq!(
        refused,
        Some(Err(StatisticsFailure::Refused(-libc::ENOMEM)))
    );
    assert_eq!((asked(), admin_callbacks()), (2, 2));
    assert_eq!(looked(&mut pages), "ended");
    assert_eq!(asked(), 2, "no page command behind the refused one");
    drop(looked);
    drop(rig);
    assert!(!disk.lost());
}

/// PAGE: a look reads `ended` behind the driver's abandoning the case's page command. The script holds the
/// one page command, so the reading does not return. The admin poll of the look's service call fails with
/// the code 6: the driver turns gone, abandons the command and publishes the loss for the request, which
/// ends it, and the look reads `ended`. The script's record shows that the command itself never ended: the
/// driver took the one page command and no callback of the admin queue has run.
#[test]
fn a_look_reads_ended_behind_the_driver_s_abandoning_the_case_s_page_command() {
    let (arena, mut disk) = scripted("look-abandoned", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let stamps = RefCell::new(vec![5, 6, 1_000_005, 2_000_000]);
    let clock = || stamps.borrow_mut().remove(0);
    let late = rig.page(&mut pages, "close", &clock);
    assert!(late.starts_with("{\"page\":\"close\",\"state\":\"unanswered\","));
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    let lines = rig.page(&mut pages, "open", &clock);
    let look: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    assert_eq!(look["page_look"]["command"], "ended");
    let published = pages.handle.latest();
    assert_eq!(
        published.map(|reading| (reading.sequence, reading.outcome)),
        Some((1, Err(StatisticsFailure::DeviceGone(Some(libc::ENXIO)))))
    );
    assert_eq!(
        (asked(), admin_callbacks()),
        (1, 0),
        "the abandoned command's callback has not run"
    );
    drop(rig);
    assert!(disk.lost());
}

/// A sink that keeps what the run wrote and hands the count of each flush, from 1, to `flushed`: a case
/// changes the scripted driver's script there, or arms its clock, behind the header or behind a part's lines.
struct Released<F: FnMut(usize)> {
    text: Vec<u8>,
    flushes: usize,
    flushed: F,
}

impl<F: FnMut(usize)> std::io::Write for Released<F> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes += 1;
        (self.flushed)(self.flushes);
        Ok(())
    }
}

/// PAGE: a reading that does not return ends nothing, and the look follows it at each later part. The driver
/// holds the first page command unanswered until the run's third flush, behind the part `read-1`. The open
/// part's open reading is written as one that did not return inside the bound: read `n` of the clock returns
/// `n` milliseconds, so the bound's second passes at the thousandth read behind the request, and the part
/// begins at the read behind that. Each of the nine readings behind it is written as not asked, and the driver
/// takes the one page command. Ahead of the open reading of each of the four later parts stands the line of a
/// look, between the end of the part before and the part's begin: `not ended` ahead of `read-1`, and `ended`
/// from `read` on, whose look's service call found the command answered. The five parts run on with their
/// rows, and the run ends with no data command outstanding. The clock notes at each read the length of the
/// driver's call log, by which the case counts the calls of its admin queue the driver had taken at a stamp,
/// a submit of a page command or of its own read of the Changed
/// Namespace List, or a poll of the queue: the count stands still
/// from each part's begin to its end, while the page command is unanswered through the open part and through
/// `read-1`, so nothing is looked at inside a part. The look ahead of `read-1` makes one poll. The look
/// ahead of `read` makes two calls: its poll answers the page command, behind which the driver submits its
/// list read. The look ahead of `write-1` polls that list read, and the one ahead of `write` makes no call.
#[test]
fn a_reading_that_does_not_return_is_followed_by_a_look_at_each_later_part() {
    let (arena, mut disk) = scripted("silent", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let mut out = Released {
        text: Vec::new(),
        flushes: 0,
        flushed: |flush| {
            if flush == 3 {
                SCRIPT.with_borrow_mut(|script| script.log_page_held = false);
            }
        },
    };
    let seen = RefCell::new(Vec::new());
    let clock = logging(&seen);
    ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out).unwrap();
    let (log, seen) = (calls(), seen.borrow());
    let stood = |stamp_us: u64| page_calls(&log[..seen[(stamp_us / 1000) as usize]]);
    let text = String::from_utf8(out.text).unwrap();
    let written = parts(&text);
    let named: Vec<_> = written.iter().map(|part| part.name.as_str()).collect();
    assert_eq!(named, ["open", "read-1", "read", "write-1", "write"]);
    assert!(written.iter().all(|part| !part.rows.is_empty()) && idle());
    let asked_us = written[0].begin_us - 1000 * (PAGE_BOUND_US / 1000 + 1);
    let unanswered =
        format!("the reading asked at {asked_us} did not return inside 1000000 microseconds");
    let unasked = "no page is asked behind a reading that did not return or came out of sequence";
    let reasons: Vec<String> = readings(&text)
        .iter()
        .map(|page| {
            let (place, state) = (
                page["page"].as_str().unwrap(),
                page["state"].as_str().unwrap(),
            );
            format!("{place}: {state}: {}", page["failed"].as_str().unwrap())
        })
        .collect();
    let mut expected = vec![format!("open: unanswered: {unanswered}")];
    for place in ["close", "open"].into_iter().cycle().take(9) {
        expected.push(format!("{place}: unasked: {unasked}"));
    }
    assert_eq!(reasons, expected);
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("{\"page"))
            .count(),
        14,
        "ten readings of one line each and four looks"
    );
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        written
            .iter()
            .all(|part| stood(part.begin_us) == stood(part.end_us))
    );
    let looks = [("not ended", 1), ("ended", 2), ("ended", 1), ("ended", 0)];
    for (place, (command, made)) in looks.into_iter().enumerate() {
        let (before, part) = (&written[place], &written[place + 1]);
        let opening = format!("{{\"part\":\"{}\",\"depth\"", part.name);
        let opening = lines.iter().position(|line| line.starts_with(&opening));
        let look: serde_json::Value = serde_json::from_str(lines[opening.unwrap() - 2]).unwrap();
        let at_us = look["page_look"]["at_us"].as_u64().unwrap();
        assert_eq!(
            lines[opening.unwrap() - 2],
            format!("{{\"page_look\":{{\"at_us\":{at_us},\"command\":\"{command}\"}}}}"),
            "the look ahead of the part {}",
            part.name
        );
        assert!(before.end_us < at_us && at_us < part.begin_us);
        assert_eq!(stood(at_us) - stood(before.end_us), made, "{}", part.name);
    }
    assert_eq!(asked(), 1, "none behind the one that did not return");
}

/// The line of a part's close reading that the case did not ask, byte for byte.
const UNASKED_CLOSE: &str = r#"{"page":"close","state":"unasked","failed":"no page is asked behind a reading that did not return or came out of sequence"}"#;

/// The samples file of a run of the fixture's plan, at a transfer of 256 KiB, that ended behind its open
/// part, byte for byte: the header, the one line `opened` of the part's open reading, the part's own lines
/// with the stamps and the rows that [`parts`] reads of `text`, and the one line `closed` of its close
/// reading. A case compares its unfiltered file with it, so a line more, of the part the run ended in or of
/// any other, a line less or a reading's line of other bytes fails the case.
fn open_part_alone(text: &str, (opened, closed): (&str, &str)) -> String {
    let read = parts(text);
    let open = read.first().expect("the file holds its open part");
    let mut alone = header(256 << 10, 1, PLAN_SHA256, TAPE_SHA256);
    let begin_us = open.begin_us;
    alone.push_str(&format!(
        "\n{opened}\n{{\"part\":\"open\",\"depth\":0,\"begin_us\":{begin_us}}}\n"
    ));
    for (intended_us, start_us, end_us, op, class, outcome) in &open.rows {
        alone.push_str(&format!(
            "[{intended_us},{start_us},{end_us},\"{op}\",{class},\"{outcome}\"]\n"
        ));
    }
    let end_us = open.end_us;
    alone.push_str(&format!(
        "{{\"part\":\"open\",\"end_us\":{end_us}}}\n{closed}\n"
    ));
    alone
}

/// GONE: a device lost between two parts, behind a boundary at which no call of the driver fails, ends the run
/// with a refusal at the next part's first submit. The open part's open reading is published by the service
/// call whose clock read stands at the reading's bound, so it is written as one that did not return and the
/// case asks no further page. That page command has ended, so the open part's close reading makes no call of
/// the driver, and the look ahead of `read-1` polls the driver's read of the Changed Namespace List, which
/// answers, and reads `ended`. Behind the open
/// part's lines the driver refuses its next submit as for a removed queue, with the code 6 and with no admin
/// poll failed: the first read of `read-1`. The run returns the refusal by its part, with the open part's
/// lines in the file and none of `read-1`; the refused submit is the last the driver took, and the driver holds
/// no command. So the case reaches its stop and its teardown, where that refusal ended it in a panic.
#[test]
fn a_device_lost_behind_a_quiet_boundary_ends_the_run_at_the_next_part_s_first_submit() {
    let (arena, mut disk) = scripted("gone-quiet", 256 << 10);
    let (now, late, published) = (Cell::new(0), Cell::new(false), disk.statistics());
    // Read `n` of the clock returns `n` milliseconds, but for the first read that finds a reading published,
    // the read behind the service call that polls the first page command, publishes the page and submits the
    // driver's list read: it stands a whole bound later, and so does each read behind it.
    let clock = || {
        if !late.get() && published.latest().is_some() {
            late.set(true);
            now.set(now.get() + PAGE_BOUND_US);
        }
        now.replace(now.get() + 1000)
    };
    let mut out = Released {
        text: Vec::new(),
        flushes: 0,
        flushed: |flush| {
            if flush == 2 {
                SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
            }
        },
    };
    let ended = ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out);
    let refusal = "the driver's device is lost in the part read-1: the driver refused a command as gone \
                   with the code 6, with no data command outstanding";
    assert_eq!(ended, Err(refusal.to_owned()));
    let text = String::from_utf8(out.text).unwrap();
    // The file holds no line of `read-1`, its look among them: unfiltered, it is the header and the open
    // part between its two readings, byte for byte. The open reading was asked three reads of the clock and
    // one bound ahead of the part's begin.
    let asked_us = parts(&text)[0].begin_us - PAGE_BOUND_US - 3000;
    let opened = format!(
        "{{\"page\":\"open\",\"state\":\"unanswered\",\"failed\":\"the reading asked at {asked_us} did not return inside 1000000 microseconds\"}}"
    );
    assert_eq!(text, open_part_alone(&text, (&opened, UNASKED_CLOSE)));
    let reasons: Vec<_> = readings(&text)
        .iter()
        .map(|page| page["failed"].as_str().unwrap().to_owned())
        .collect();
    assert!(reasons[0].ends_with("did not return inside 1000000 microseconds"));
    assert_eq!(
        reasons[1..],
        ["no page is asked behind a reading that did not return or came out of sequence"]
    );
    let states: Vec<_> = readings(&text)
        .iter()
        .map(|page| page["state"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(states, ["unanswered", "unasked"]);
    // One page command, which the one poll of the admin queue answered: the reading the look finds. Behind
    // it stand the driver's list read and that read's poll, which the look's service call made.
    assert_eq!((asked(), page_calls(&calls())), (1, 4));
    let published = disk.statistics().latest();
    assert_eq!(published.map(|reading| reading.sequence), Some(1));
    let last = SCRIPT.with_borrow(|script| script.submits.last().map(|submit| submit.rc));
    assert_eq!(last, Some(-libc::ENXIO));
    assert!(idle());
}

/// GONE behind a reading out of sequence. The open part's open reading comes out of sequence by an injected
/// control: at the stamp of its request the driver's own publisher publishes two readings the case did not
/// ask, so the first reading the case finds is number 2 behind number 0, while its own page command, which
/// its one service call submitted, is outstanding. The case asks no further page. The look ahead of `read-1`
/// polls that command, which answers as number 3: the page command has ended. Behind the open part's lines
/// the driver refuses its next submit as for a removed queue, with the code 6: the first read of `read-1`.
/// The run returns the refusal by its part, with the open part's lines in the file and none of `read-1`, the
/// look's line among them; the refused submit is the last the driver took, and the driver holds no command
/// of the case: no data command, and its one page command answered.
#[test]
fn a_device_lost_behind_a_reading_out_of_sequence_ends_the_run_at_the_next_part_s_first_submit() {
    let (arena, mut disk) = scripted("gone-stray", 256 << 10);
    let (other, armed, stepped) = (disk.statistics(), Cell::new(false), stepped());
    // The header's flush arms the clock: its next read is the stamp of the first reading's request.
    let clock = || {
        if armed.take() {
            for _ in 0..2 {
                let stray = unasked(&other);
                other
                    .0
                    .publish(stray, Err(StatisticsFailure::DeviceGone(None)));
            }
        }
        stepped()
    };
    let mut out = Released {
        text: Vec::new(),
        flushes: 0,
        flushed: |flush| match flush {
            1 => armed.set(true),
            2 => SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO)),
            _ => {}
        },
    };
    let ended = ran((&mut disk, &arena), &plan(), 300_000, &clock, &mut out);
    let refusal = "the driver's device is lost in the part read-1: the driver refused a command as gone \
                   with the code 6, with no data command outstanding";
    assert_eq!(ended, Err(refusal.to_owned()));
    let text = String::from_utf8(out.text).unwrap();
    // The file holds no line of `read-1`, its look among them: unfiltered, it is the header and the open
    // part between its two readings, byte for byte.
    let opened = "{\"page\":\"open\",\"state\":\"out-of-sequence\",\"failed\":\"the reading came out of sequence, as number 2 behind number 0\"}";
    assert_eq!(text, open_part_alone(&text, (opened, UNASKED_CLOSE)));
    let stated = |page: &serde_json::Value, member: &str| page[member].as_str().unwrap().to_owned();
    let read: Vec<_> = readings(&text)
        .iter()
        .map(|page| (stated(page, "state"), stated(page, "failed")))
        .collect();
    let expected = [
        (
            "out-of-sequence",
            "the reading came out of sequence, as number 2 behind number 0",
        ),
        (
            "unasked",
            "no page is asked behind a reading that did not return or came out of sequence",
        ),
    ];
    assert_eq!(
        read,
        expected.map(|(state, reason)| (state.to_owned(), reason.to_owned()))
    );
    // One page command, the case's own, which the look's poll found answered with a page, as number 3.
    let last = disk.statistics().latest();
    let answered = last.map(|reading| (reading.sequence, reading.outcome.is_ok()));
    assert_eq!((asked(), answered), (1, Some((3, true))));
    let refused = SCRIPT.with_borrow(|script| script.submits.last().map(|submit| submit.rc));
    assert_eq!(refused, Some(-libc::ENXIO));
    assert!(idle());
}

/// GONE beside a page command that stands. The script holds the one page command, so the open part's open
/// reading does not return and the command stays outstanding through the open part and through the look
/// ahead of `read-1`. Behind the open part's lines the driver refuses its next submit as for a removed queue,
/// with the code 6: the first read of `read-1`. A page command holds no queue entry and no buffer of the
/// arena, so the rig finds every entry free and the run returns the refusal by its part, which speaks of the
/// data commands alone. The file holds the open part between its two readings and no line of `read-1`, the
/// refused submit is the last the driver took, and the driver holds no data command. The page command still
/// stands with the driver: it took one, no reading is published and no callback of the admin queue has run.
/// A run that made a service call of the lost driver at the refusal would publish the driver's failure for
/// that command.
#[test]
fn a_device_lost_beside_an_outstanding_page_command_ends_the_run_at_the_next_part_s_first_submit() {
    let (arena, mut disk) = scripted("gone-paged", 256 << 10);
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let mut out = Released {
        text: Vec::new(),
        flushes: 0,
        flushed: |flush| {
            if flush == 2 {
                SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
            }
        },
    };
    let ended = ran((&mut disk, &arena), &plan(), 300_000, &stepped(), &mut out);
    let refusal = "the driver's device is lost in the part read-1: the driver refused a command as gone \
                   with the code 6, with no data command outstanding";
    assert_eq!(ended, Err(refusal.to_owned()));
    let text = String::from_utf8(out.text).unwrap();
    // Read `n` of the clock returns `n` milliseconds, so the bound's second passed at the thousandth read
    // behind the request, and the part began at the read behind that.
    let asked_us = parts(&text)[0].begin_us - 1000 * (PAGE_BOUND_US / 1000 + 1);
    let opened = format!(
        "{{\"page\":\"open\",\"state\":\"unanswered\",\"failed\":\"the reading asked at {asked_us} did not return inside 1000000 microseconds\"}}"
    );
    assert_eq!(text, open_part_alone(&text, (&opened, UNASKED_CLOSE)));
    let refused = SCRIPT.with_borrow(|script| script.submits.last().map(|submit| submit.rc));
    assert_eq!(refused, Some(-libc::ENXIO));
    assert!(idle());
    let answered = admin_callbacks();
    assert_eq!(
        (asked(), disk.statistics().latest(), answered),
        (1, None, 0),
        "the page command stands outstanding behind the refusal"
    );
}

/// The case's end behind a reading that did not return, on a controller that does not disable. The script
/// holds the one page command, so the rig's reading does not return and the command stands with the driver,
/// and each read of the controller's registers that the script holds is short of the proof of a disable. The
/// case's end, [`stopped`], goes through the driver's own stop path, which starts the disable and then parks
/// its thread for good: the case reads the park through the connect module's held hook, on the end's own
/// thread, by the hold's words. At the park the disable is started, the queue pair is not freed and the
/// controller is not detached, its address is still attached, and the page command still stands: the driver
/// took one, and no callback of the admin queue has run. An end that panics at its patience unwinds there
/// instead, and drops the driver, the registration and the arena with that command outstanding. The
/// registration is another arena's: the stop parks ahead of every use of it. The case runs in a child of its
/// own, which ends, with its parked thread, once the case's own thread returned.
#[test]
fn the_case_s_end_parks_where_the_stop_stays_unproven_behind_an_unanswered_page_command() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::raw_volume::tests::the_case_s_end_parks_where_the_stop_stays_unproven_behind_an_unanswered_page_command",
        std::time::Duration::from_secs(60),
        || {
            let (held, parked) = std::sync::mpsc::channel();
            let ended = std::thread::spawn(move || {
                let (arena, mut disk) = scripted("unproven-stop", 256 << 10);
                SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
                let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
                let unanswered = rig.page(&mut pages, "close", &stepped());
                assert!(unanswered.starts_with("{\"page\":\"close\",\"state\":\"unanswered\","));
                drop(rig);
                SCRIPT.with_borrow_mut(|script| script.registers.extend(unproven_registers()));
                let (env, other) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::registered(&env, &other);
                connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = held.send((why.to_owned(), calls(), admin_callbacks()));
                })));
                stopped(disk, registration, std::time::Duration::ZERO)
            });
            let (why, log, answered) = parked
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("the case's end parks in the stop path's hold");
            assert_eq!(why, "the controller's stop stayed unproven");
            let made = |call: Call| log.iter().filter(|made| **made == call).count();
            assert_eq!(
                [Call::LogPage, Call::Disconnect, Call::Free, Call::Detach].map(made),
                [1, 1, 0, 0],
                "one page command and the disable's start, and neither a freed queue pair nor a detach"
            );
            assert_eq!(answered, 0, "the page command's callback has not run");
            assert!(
                attached().contains("scripted:raw-volume-unproven-stop-262144"),
                "the controller stays attached"
            );
            assert!(!ended.is_finished(), "the case's end returned or unwound");
        },
    );
}

/// PAGE: a page of 64 bins of the longest figures in each histogram, with every counter and both stamps at
/// the last value 64 bits hold, gives no line above 4,096 bytes, the longest line the tool's reader takes. A
/// line of bins is its name, 64 bins of two bounds of 20 digits and a count of 10, and 63 commas: 3,543 bytes
/// for the reads and 3,544 for the writes. The reading takes three reads of the clock, its request's and one
/// behind each of its two service calls, of which the second publishes the page. Every read returns one
/// stamp, so no read crosses the bound, and the clock ends the case at a fourth read: a page that is not
/// published fails the case there.
#[test]
fn a_page_of_the_longest_figures_fits_the_reader_s_line() {
    let (arena, mut disk) = scripted("longest", 256 << 10);
    let bins = [(u64::MAX, u64::MAX, u32::MAX); 64];
    let longest = page_bytes([u64::MAX; 11], &bins, &bins);
    SCRIPT.with_borrow_mut(|script| script.page = Some(Box::new(longest)));
    let (mut rig, mut pages) = paged_rig(&mut disk, &arena);
    let reads = Cell::new(0);
    let clock = || {
        let read = reads.replace(reads.get() + 1);
        assert!(read < 3, "the clock is read a fourth time for one reading");
        u64::MAX
    };
    let lines = rig.page(&mut pages, "close", &clock);
    let lengths: Vec<usize> = lines.lines().map(str::len).collect();
    assert_eq!(lengths[1..], [3543, 3544]);
    assert!(lengths.iter().all(|length| *length <= 4096));
    // Both stamps and the ten counters the line states stand at the longest figure.
    let counters = lines.lines().next().unwrap();
    assert_eq!(counters.matches("18446744073709551615").count(), 12);
    let bin = "[18446744073709551615,18446744073709551615,4294967295]";
    assert_eq!(lines.matches(bin).count(), 128);
}
