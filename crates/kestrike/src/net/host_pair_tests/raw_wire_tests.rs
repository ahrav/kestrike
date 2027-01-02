//! The ordinary-lane cases of the raw wire cases: the plan and tape readers, the datagram counts, the header's
//! fields, the row writer, and a pinger and a responder run against each other over the in-memory link.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use super::super::super::link::{Faults, LinkEnd, Net, network, rx_drawn_stands};
use super::super::super::owner_tests::pool;
use super::{
    ACK, CLASSES, DATA, End, FILL, HELD, HIT, KIND, LOST_US, PART_ROWS, PATIENCE_US, PINGER_AT,
    PLACE, PLAN, PLAN_BYTES, Pinger, Plan, READY, RECEIPT, REPLY, Request, Rising, SCAN, SLOTS,
    STRIPE, Settled, Stamp, Stamped, TAPE_LINES_BYTES, TAPE_ROW_BYTES, Tape, WINDOW, admitted,
    concluded, created, datagrams, entered, hexadecimal, identity, loaded, named, observe, opened,
    part, part_rows, patch_sets, pinger_word, placed, placed_below, request, reserved, room, run,
    stamp, stamped, tape_bytes, totals, unrecovered, vacant, verdict,
};
use super::{ASK, BOUNDS, Beside, COUNTERS, COUNTS_AT, Counters, Snapshot, TOLD};
use super::{DRAIN_TURNS, Drops, closing};
use crate::native::OpsReport;
use crate::net::datagram::{
    DatagramError, Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received,
};
use crate::net::ena_hardware_tests::PoolRule;
use crate::net::packet::{PacketLease, PacketPool};
use crate::net::{INDEX_AT, KIND_AT, REQUEST_AT};
use crate::storage::PoolKind;
use crate::storage::owner_fixture::{TestPlatform, arena_on};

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
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
/// The SHA-256 of [`PLAN_TEXT`].
const PLAN_SHA256: &str = "e2771978a7d91a5909b8013f2eeda99e77858f5bd1736a5f5c7d5076721886b5";
/// The SHA-256 of [`TAPE_TEXT`].
const TAPE_SHA256: &str = "f97fa1e13ce1cb544b0c9b17ad03fc85a3e875b998031a300ef51b4e0448a32a";
/// The SHA-256 of [`PLAN_TEXT`] with a `steady_s` of 3.
const LONGER_PLAN_SHA256: &str = "bcab410d88174097379bb17f80ad35c99b85eb23f83dbe03211be6b468860cf5";
/// The fixture plan's sizes, and those of the plan whose objects end at a payload's edge and take the same DATA
/// datagrams, with the SHA-256 of [`PLAN_TEXT`] under those sizes.
const SIZES: &str = "object_bytes 8192 15743 241011 8076";
const EDGED_SIZES: &str = "object_bytes 16336 8145 241011 8192";
const EDGED_PLAN_SHA256: &str = "0496985ecac84e6a8d52b2ab81e83721624c3151e74a03b63500f0c00aeefbd1";
/// The refusal of a plan in other bytes than its writer's.
const UNWRITTEN: &str =
    "the plan's bytes are not the lines measure-raw-pair plan writes for its figures";

fn plan() -> Plan {
    Plan::read(PLAN_TEXT).unwrap()
}

fn tape() -> Tape {
    Tape::read(TAPE_TEXT, 1_000_000, 8).unwrap()
}

fn row(offset_us: u64, key: u64, class: usize) -> Request {
    Request {
        offset_us,
        key,
        class,
    }
}

/// The samples header of a run under the fixture tape's members and [`COMMIT`], with the DATA datagrams the
/// fixture classes take and the two digests, byte for byte. Ahead of the plan's digest stand the two patch
/// sets of the binding crate's library that this test build holds: the install's digest, or `null` where the
/// install gave none, and the commit's.
fn header(plan_sha256: &str, tape_sha256: &str) -> String {
    let installed = match spdk_sys::INSTALL_PATCHES {
        Some(digest) => format!("\"{digest}\""),
        None => "null".to_owned(),
    };
    let committed = spdk_sys::COMMIT_PATCHES;
    format!(
        "{{\"raw\":\"wire\",{MEMBERS},\"built_from\":\"{COMMIT}\",\"facts\":{{\"data_datagrams\":[2,2,30,1],\"install_patches\":{installed},\"commit_patches\":\"{committed}\",\"plan_sha256\":\"{plan_sha256}\",\"tape_sha256\":\"{tape_sha256}\"}}}}"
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
    let named: Vec<&str> = include_str!("raw_wire.rs")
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

/// The plan's eight lines read into the wire's figures, and a plan with a line missing, misnamed, doubled or
/// added, a value that is no number or metadata sizes of another count is refused. The concurrency is 1 to
/// 1,024 and each duration 1 to 86,400 seconds, the workload form's ranges: a value at either end is read, and
/// the next value outside is refused by its name. A plan holds 1 to 255 classes. A plan is read only in the
/// bytes `measure-raw-pair plan` writes for its figures, which the header's digest is taken of: a number with a
/// sign or a leading zero, a carriage return ahead of one line feed or of each, and a last line without its line
/// feed are refused.
#[test]
fn the_plan_reads_its_eight_lines_and_refuses_another_form() {
    let read = plan();
    assert_eq!(read.object_bytes, [8192, 15743, 241_011, 8076]);
    assert_eq!(read.metadata_bytes, [48, 48, 48, 0]);
    assert_eq!((read.population_objects, read.concurrency), (4, 2));
    assert_eq!((read.steady_s, read.saturation_s), (1, 1));
    assert_eq!(read.sha256, PLAN_SHA256);
    let flushed = PLAN_TEXT.replace("raw_flush false", "raw_flush true");
    assert!(
        Plan::read(&flushed).is_ok(),
        "the wire holds raw_flush to its form"
    );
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
        ("volume_gib 1", "volume_gib one"),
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
    let unkept = PLAN_TEXT.replace("volume_gib 1", "volume_gib one");
    assert_eq!(
        Plan::read(&unkept.replace("concurrency 2", "concurrency two")).unwrap_err(),
        "the plan's volume_gib holds a value that is no number",
        "the first line of another form, as the volume's reader names it"
    );
    assert_eq!(
        Plan::read(&PLAN_TEXT.replace("raw_flush false", "raw_flush no")).unwrap_err(),
        "the plan's raw_flush is neither true nor false"
    );
    for (from, to) in [
        ("concurrency 2", "concurrency +2"),
        ("concurrency 2", "concurrency 02"),
        ("object_bytes 8192 ", "object_bytes +8192 "),
        ("metadata_bytes 48 48 48 0", "metadata_bytes 48 048 48 0"),
        ("metadata_bytes 48 48 48 0", "metadata_bytes 48 48 48 00"),
        ("volume_gib 1\n", "volume_gib 1\r\n"),
        ("volume_gib 1\n", "volume_gib 01\n"),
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
    assert_eq!(
        (ranged("concurrency", 1024).unwrap().concurrency, SLOTS),
        (1024, 1024),
        "the greatest concurrency is the wire's count of slots"
    );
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
    let over =
        |rows: u64| format!("the tape's open section holds more than {rows} rows inside steady_s");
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
    // is refused, and one of exactly as many is taken up to its first missing row.
    assert_eq!(
        Tape::of(&opening(PART_ROWS + 1, PART_ROWS + 1), &plan()).unwrap_err(),
        over(PART_ROWS)
    );
    assert_eq!(
        Tape::of(&opening(PART_ROWS, PART_ROWS), &plan()).unwrap_err(),
        first
    );
    assert_eq!(
        Tape::of(&opening(PART_ROWS + 1, PART_ROWS), &plan()).unwrap_err(),
        first,
        "a row beyond the plan's second is not kept"
    );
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
    let open_row = "[125000,\"get\",4,3,1]";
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
            "{\"section\":\"load\",\"rows\":4}",
            "{\"section\":\"load\",\"rows\":+4}",
            unopened("load"),
        ),
        (
            "{\"section\":\"open\",",
            "{\"section\":\"steady\",",
            unopened("open"),
        ),
        (",\"rate\":8}", "}", unopened("open")),
        (",\"rate\":8}", "", unopened("open")),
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
        (open_row, "[125000,\"get\",4]", unread("open", 1)),
        (open_row, "[125000,\"get\",4,3]", unread("open", 1)),
        (open_row, "[125000,\"get\",4,3,1,1]", unread("open", 1)),
        (open_row, "[125000,\"get\",4,3,2]", unread("open", 1)),
        (open_row, "[125000,\"get\",four,3,1]", unread("open", 1)),
        (open_row, "[125000,\"get\",04,3,1]", unread("open", 1)),
        (open_row, "[+125000,\"get\",4,3,1]", unread("open", 1)),
        (open_row, "[125000, \"get\",4,3,1]", unread("open", 1)),
        (open_row, "[125000,\"fill\",4,3,1]", unread("open", 1)),
        (open_row, "[null,\"get\",4,3,1]", unread("open", 1)),
        (open_row, "[125001,\"get\",4,3,1]", unread("open", 1)),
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

/// An open row's offset is `floor(index * 1,000,000 / rate)`, the row's place multiplied before the division:
/// at three rows a second the offsets are 0, 333,333, 666,666, 1,000,000, 1,333,333 and 1,666,666 microseconds,
/// where a period cut to 333,333 microseconds would put the fourth row at 999,999. The rows below one second are
/// the first three, the fourth is due at 1,000,000 and stands outside a steady span of that length, and a tape
/// that states 999,999 for it is refused at that row, as a row behind the cut is at its place.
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
        let offsets = read.open.iter().map(|row| row.offset_us);
        offsets.collect::<Vec<_>>()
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

/// [`admitted`] for texts a case holds: each loader hands over a copy of its text.
fn admitted_of(plan: &str, tape: &str, commit: &str) -> Result<(Plan, Tape, Vec<Stamp>), String> {
    admitted(|| Ok(plan.to_owned()), |_| Ok(tape.to_owned()), commit)
}

/// What the pinger fixes ahead of its port, beside the samples path: it reads the plan and the tape the plan
/// runs and reserves the rows of a part for them. Each input it refuses is refused by its own sentence, one bad
/// input at a time and in this order: the plan, the tape, the commit, the rows.
#[test]
fn the_inputs_are_read_checked_and_reserved_ahead_of_the_port() {
    let (read, rows, storage) = admitted_of(PLAN_TEXT, TAPE_TEXT, COMMIT).unwrap();
    assert_eq!((read, rows), (plan(), tape()));
    assert_eq!(storage.len(), 300_000, "each row touched");
    let longer = PLAN_TEXT.replace("saturation_s 1", "saturation_s 2");
    let (read, _, storage) = admitted_of(&longer, TAPE_TEXT, COMMIT).unwrap();
    assert_eq!((read.saturation_s, storage.len()), (2, 600_000));
    let refused = |plan: &str, tape: &str, commit: &str| {
        admitted_of(plan, tape, commit).map(drop).unwrap_err()
    };
    let unbounded = PLAN_TEXT.replace("concurrency 2", "concurrency 0");
    let striped = PLAN_TEXT.replace("241011", "524289");
    let (ahead, _) = TAPE_TEXT.split_once("{\"section\":\"open\"").unwrap();
    let most = PART_ROWS + 1;
    let long = format!("{ahead}{{\"section\":\"open\",\"rows\":{most},\"rate\":{most}}}\n");
    let short = &COMMIT[1..];
    let concurrency = "the plan's concurrency is outside 1 to 1024";
    let open = "the tape's open section holds more than 33554432 rows inside steady_s";
    let commit = "KESTRIKE_RAW_COMMIT is not 40 lowercase hexadecimal digits";
    let stripe = "a class's object takes more than the 64 DATA datagrams of one stripe";
    assert_eq!(refused(&unbounded, TAPE_TEXT, COMMIT), concurrency);
    assert_eq!(refused(PLAN_TEXT, &long, COMMIT), open);
    assert_eq!(refused(PLAN_TEXT, TAPE_TEXT, short), commit);
    assert_eq!(
        refused(PLAN_TEXT, TAPE_TEXT, &COMMIT.to_uppercase()),
        commit
    );
    assert_eq!(refused(&striped, TAPE_TEXT, COMMIT), stripe);
    assert_eq!(refused(&unbounded, &long, short), concurrency);
    assert_eq!(refused(&striped, &long, short), open);
    assert_eq!(refused(&striped, TAPE_TEXT, short), commit);
}

/// The plan is loaded, read and judged ahead of the tape's load. A plan out of form beside a tape path that
/// names no file is refused with the plan's reason, and the tape's loader is not called; the plan that reads
/// beside that path is refused with the tape's path's error, and a plan path that names no file with the
/// plan's.
#[test]
fn a_plan_out_of_form_is_refused_ahead_of_the_tape_s_load() {
    let dir = scratch("raw-wire-loaded");
    let absent = dir.join("absent.tape");
    let unbounded = PLAN_TEXT.replace("concurrency 2", "concurrency 0");
    let called = Cell::new(0);
    let tape = |bound| {
        called.set(called.get() + 1);
        loaded("KESTRIKE_RAW_TAPE", &absent, bound)
    };
    let refused = admitted(|| Ok(unbounded), tape, COMMIT).map(drop);
    assert_eq!(
        refused.unwrap_err(),
        "the plan's concurrency is outside 1 to 1024"
    );
    assert_eq!(called.get(), 0, "the tape's path is not opened");
    let unloaded = "No such file or directory (os error 2)";
    let refused = admitted(|| Ok(PLAN_TEXT.to_owned()), tape, COMMIT).map(drop);
    assert_eq!(
        refused.unwrap_err(),
        format!("KESTRIKE_RAW_TAPE: {unloaded}")
    );
    assert_eq!(called.get(), 1);
    let plan = || loaded("KESTRIKE_RAW_PLAN", &dir.join("absent.plan"), PLAN_BYTES);
    let refused = admitted(plan, tape, COMMIT).map(drop);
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
    let dir = scratch("raw-wire-bounded");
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
    let refused = admitted(load, uncalled, COMMIT).map(drop);
    assert_eq!(
        refused.unwrap_err(),
        "the plan's lines or classes are outside its form"
    );
    std::fs::write(&plan, padded(16_385)).unwrap();
    let past = "KESTRIKE_RAW_PLAN: the file holds more than the 16384 bytes its text is read to";
    let refused = admitted(load, uncalled, COMMIT).map(drop);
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

/// A plan's file far above its bound is refused by its length, with none of its bytes held: a file of a
/// megabyte is refused with the bound in the loader's sentence and fewer than 4,096 bytes live on the case's
/// thread at the most. A loader that judged the length only behind its read would refuse the file by the
/// bytes it reads, with the room of the file's length live.
#[test]
fn a_plan_s_file_far_above_its_bound_is_refused_by_its_length_with_none_of_its_bytes_held() {
    let dir = scratch("raw-wire-length");
    let path = dir.join("plan");
    std::fs::write(&path, "9".repeat(1 << 20)).unwrap();
    crate::instrument::reset_peak();
    let before = crate::instrument::live_bytes();
    let refused = loaded("KESTRIKE_RAW_PLAN", &path, PLAN_BYTES);
    let grown = crate::instrument::peak_bytes().wrapping_sub(before);
    assert_eq!(
        refused.unwrap_err(),
        "KESTRIKE_RAW_PLAN: the file holds more than the 16384 bytes its text is read to"
    );
    assert!(grown < 4096, "{grown} bytes live for a refused file");
    cleared(&[&path], &[&dir]).unwrap();
}

/// INPUTS: the pinger holds its tape's file to the bound its plan gives. The fixture plan's population of
/// four gives 1,879,048,857 bytes: the 341 of a tape's four fixed lines, four rows of 41 and of 40 bytes,
/// and 33,554,432 open rows of 56. A file that reports one byte more, a sparse one whose length no block
/// backs, is refused by that length through [`entered`], the one function the pinger's case reads its two
/// files by, with the plan's file beside it. The case holds two things: the refusal word for word, with
/// the bound in the loader's sentence, and a peak of the bytes live on the case's thread that stands
/// fewer than 4,096 bytes above the bytes live ahead of the call. The peak is the whole call's, the
/// plan's load included, so the case sees no allocation of the tape's loader by itself, and it sees no
/// read: it shows that the room of the file's length was not reserved, and not that the loader took no
/// room or read no byte ahead of the refusal. A loader that took a tape whole would reserve that room,
/// read the file through and refuse its text behind that, as no tape.
#[test]
fn a_tape_s_file_above_the_bound_of_its_plan_is_refused_with_no_room_taken_for_its_bytes() {
    let dir = scratch("raw-wire-tape-bound");
    let (plan, path) = (dir.join("plan"), dir.join("tape"));
    std::fs::write(&plan, PLAN_TEXT).unwrap();
    let bound: u64 = 341 + 4 * (41 + 40) + 33_554_432 * 56;
    assert_eq!(bound, 1_879_048_857);
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(bound + 1).unwrap();
    drop(file);
    crate::instrument::reset_peak();
    let before = crate::instrument::live_bytes();
    let refused = entered(&plan, &path, COMMIT).map(drop);
    let grown = crate::instrument::peak_bytes().wrapping_sub(before);
    assert_eq!(
        refused.unwrap_err(),
        "KESTRIKE_RAW_TAPE: the file holds more than the 1879048857 bytes its text is read to"
    );
    assert!(grown < 4096, "{grown} bytes live for a refused file");
    cleared(&[&plan, &path], &[&dir]).unwrap();
}

/// INPUTS: the tape's bound is stated at the widest lines the pinger's readers take of a plan's classes,
/// and the pinger admits its inputs with the bound of the plan's population handed to the tape's loader.
/// A header of a kind of 32 bytes and a seed of 20 digits is read, and so is each section's opening with
/// counts of 20 digits: 166, 47, 75 and 53 bytes with their line feeds, the 341 of the bound. A row of each
/// section with a key and an offset of 20 digits and the class 254, the last of a plan's 255, is read: 41,
/// 56 and 40 bytes. The case reads no row of a wider class, which the readers take as well and no plan
/// names. A population whose bound passes 64 bits is refused ahead of the tape's load, by the product of
/// its rows and by the sum alone: the greatest population whose rows and fixed lines fit gives a bound, and
/// the next one, whose rows still fit, gives none.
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
    assert_eq!(tape_bytes(64), Ok(1_879_053_717));
    // The fixed lines and the open section's rows, and the greatest population whose rows fit beside them.
    let fixed = 341 + 33_554_432 * 56;
    let last = (most - fixed) / (41 + 40);
    assert_eq!(last, 227_737_581_133_709_914);
    assert_eq!(tape_bytes(last), Ok(18_446_744_073_709_551_567));
    assert!(
        (last + 1).checked_mul(41 + 40).is_some(),
        "the next one's rows fit"
    );
    assert_eq!(
        tape_bytes(last + 1).unwrap_err(),
        "the plan's population_objects of 227737581133709915 gives its tape's file no bound in 64 bits"
    );
    let handed = Cell::new(0);
    let tape = |bound| {
        handed.set(bound);
        Ok(TAPE_TEXT.to_owned())
    };
    admitted(|| Ok(PLAN_TEXT.to_owned()), tape, COMMIT).unwrap();
    assert_eq!(handed.get(), 341 + 4 * (41 + 40) + 33_554_432 * 56);
    let crowded = PLAN_TEXT.replace(
        "population_objects 4",
        &format!("population_objects {most}"),
    );
    let refused = admitted(|| Ok(crowded), tape, COMMIT).map(drop);
    assert_eq!(
        refused.unwrap_err(),
        "the plan's population_objects of 18446744073709551615 gives its tape's file no bound in 64 bits"
    );
    assert_eq!(handed.get(), 341 + 4 * (41 + 40) + 33_554_432 * 56);
}

/// A length whose bytes find no memory is refused by that name, a plan's file and a tape's alike. The loader
/// asks the allocator for nothing ahead of the room of the file's length: a load of an empty file counts no
/// allocation on the case's thread, so the one refusal the case arms ahead of a load meets that reservation.
/// The load is then refused as no memory for the file's bytes, with the refusal counted once, and the same
/// file is loaded whole behind it. A loader that passed over the failed reservation would read the file and
/// hand its text over. The refusing allocator stands in a test build with debug assertions on, and so does
/// the case.
#[cfg(debug_assertions)]
#[test]
fn a_length_whose_bytes_find_no_memory_is_refused_by_that_name() {
    let dir = scratch("raw-wire-roomless");
    let (empty, path) = (dir.join("empty"), dir.join("launched"));
    std::fs::write(&empty, "").unwrap();
    std::fs::write(&path, PLAN_TEXT).unwrap();
    for (name, limit) in [
        ("KESTRIKE_RAW_PLAN", PLAN_BYTES),
        ("KESTRIKE_RAW_TAPE", 1 << 20),
    ] {
        let before = crate::instrument::allocations();
        let none = loaded(name, &empty, limit);
        let asked = crate::instrument::allocations() - before;
        assert_eq!((none.as_deref(), asked), (Ok(""), 0), "{name}");
        let fired = crate::instrument::refusals();
        crate::instrument::refuse_next();
        let refused = loaded(name, &path, limit);
        assert_eq!(crate::instrument::refusals() - fired, 1, "{name}");
        assert_eq!(
            refused,
            Err(format!("{name}: no memory for the file's bytes"))
        );
        assert_eq!(loaded(name, &path, limit).as_deref(), Ok(PLAN_TEXT));
    }
    cleared(&[&empty, &path], &[&dir]).unwrap();
}

/// A file of bytes that are no UTF-8 text is refused by that name, a plan's and a tape's alike, and no text of
/// it reaches a reader or a digest: the fixture plan's bytes with one byte of no UTF-8 sequence behind them.
/// A loader that replaced such a byte would hand the plan's reader a text.
#[test]
fn a_file_of_bytes_that_are_no_utf_8_text_is_refused_by_that_name() {
    let dir = scratch("raw-wire-bytes");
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
    let (_, read, rows) = inputs.unwrap();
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

/// EXCHANGE: an object is the DATA datagrams of its body and metadata bytes in payloads of 8,192 bytes, the last
/// one the rest: 2, 2, 30 and 1 for the workload's classes.
#[test]
fn an_object_is_the_data_datagrams_of_its_bytes_in_payloads_of_8192() {
    let read = plan();
    let sizes = read.object_bytes.iter().zip(&read.metadata_bytes);
    let counts: Vec<u32> = sizes
        .map(|(body, metadata)| datagrams((body + metadata) as u32))
        .collect();
    assert_eq!(
        counts,
        [2, 2, 30, 1],
        "8,240, 15,791, 241,059 and 8,076 bytes"
    );
    assert_eq!(
        [1, 8191, 8192, 8193, 16_384, 16_385].map(datagrams),
        [1, 1, 1, 2, 2, 3]
    );
}

/// PREPARED and FLOW: a header holds its exchange's kind, slot, sequence and object bytes and reads back as
/// stamped, and holds the slot again where the transport reads a wire slot. Its other bytes stay zero, the
/// transport's kind and fragment index among them, so the transport picks a raw datagram's source port by its
/// slot alone. A datagram shorter than a header reads as none.
#[test]
fn a_header_holds_its_exchange_and_leaves_every_other_byte_zero() {
    let mut header = [0; HEADER_LEN];
    stamp(&mut header, FILL, 1023, 0x0102_0304, 241_059);
    let read = Stamped {
        kind: FILL,
        slot: 1023,
        sequence: 0x0102_0304,
        total: 241_059,
        place: 0,
        pinger: 0,
    };
    assert_eq!(stamped(&header), Some(read));
    assert_eq!(
        header[16..30],
        [0xff, 3, 0, 0, 4, 3, 2, 1, 0xa3, 0xad, 3, 0, FILL, 0]
    );
    assert_eq!(PLACE, 29, "a DATA datagram's place stands behind the kind");
    header[PLACE] = 63;
    assert_eq!(stamped(&header), Some(Stamped { place: 63, ..read }));
    header[PLACE] = 0;
    // A pinger's header holds its word in the eight bytes at 32, outside the bytes the transport reads.
    let word = [0xd4, 0xc3, 0xb2, 0xa1, 0x08, 0x07, 0x06, 0x05];
    header[PINGER_AT..PINGER_AT + 8].copy_from_slice(&word);
    let named = Stamped {
        pinger: 0x0506_0708_a1b2_c3d4,
        ..read
    };
    assert_eq!((stamped(&header), PINGER_AT), (Some(named), 32));
    stamp(&mut header, FILL, 1023, 0x0102_0304, 241_059);
    assert_eq!(stamped(&header), Some(named), "a stamp keeps the word");
    header[PINGER_AT..PINGER_AT + 8].fill(0);
    assert_eq!(header[56..58], [3, 0xff], "slot 1,023 in the wire's order");
    let rest = header[..16].iter().chain(&header[30..56]);
    assert!(rest.chain(&header[58..]).copied().all(|byte| byte == 0));
    assert_eq!(
        (REQUEST_AT, KIND_AT, INDEX_AT),
        (56, 10, 96),
        "the bytes the transport picks a source port by"
    );
    assert_eq!(
        (
            HEADER_LEN,
            [HIT, FILL, REPLY, DATA, ACK, HELD, RECEIPT, ASK, TOLD]
        ),
        (192, [1, 2, 3, 4, 5, 6, 7, 8, 9])
    );
    // An answer's counts stand behind the last byte the transport reads of a header, and end inside it.
    const { assert!(INDEX_AT + 4 <= COUNTS_AT && COUNTS_AT + 40 <= HEADER_LEN) };
    let mut longer = header.to_vec();
    longer.extend([7; 100]);
    assert_eq!(stamped(&longer), Some(read));
    assert_eq!(stamped(&header[..HEADER_LEN - 1]), None);
    assert_eq!(stamped(&[]), None);
}

/// The row writer prints a part in the raw samples form byte for byte: an open row is intended at the part's
/// begin plus its tape offset, a rate row at its start, and a lost row reads `lost`. A rate part's opening line
/// holds the snapshot ahead of it and its closing line the one behind it, each port's five counts in the
/// order its read gave them, the greatest count whole, and `null` for a port the snapshot holds none of: a
/// missing read is written as no count, a zero among them. The open part's lines hold no counters.
#[test]
fn a_part_is_written_in_the_raw_samples_form_byte_for_byte() {
    let stamped = |start_us, span_us, class, fill, lost| Stamp {
        start_us,
        span_us,
        class,
        fill,
        lost,
    };
    let rows = [
        stamped(103, 337, 1, false, false),
        stamped(125_100, 1_000_900, 3, true, true),
    ];
    let mut out = Vec::new();
    let open = tape().open;
    part(
        &mut out,
        ("open", 0),
        (100, 1_126_050),
        &rows,
        &Beside::Open(&open),
    )
    .unwrap();
    let bounds = [
        Snapshot {
            client: Some([1, 2, 3, 4, u64::MAX]),
            owner: None,
        },
        Snapshot {
            client: None,
            owner: Some([0, 7, 0, 0, 0]),
        },
    ];
    part(
        &mut out,
        ("hit", 2),
        (1_126_060, 1_126_300),
        &rows[..1],
        &Beside::Rate(bounds),
    )
    .unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":100}
[100,103,440,"hit",1,"ok"]
[125100,125100,1126000,"fill",3,"lost"]
{"part":"open","end_us":1126050}
{"part":"hit","depth":2,"begin_us":1126060,"counters":{"client":[1,2,3,4,18446744073709551615],"owner":null}}
[103,103,440,"hit",1,"ok"]
{"part":"hit","end_us":1126300,"counters":{"client":null,"owner":[0,7,0,0,0]}}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

/// What a case reads and sets of one end's transport: the length of each datagram the transport took, with its
/// kind, the wire slot the transport reads and its place; where the header of the last datagram it took
/// stands; the datagrams it returned to its end; the most
/// datagrams each of its next sends takes, all of them once the queue is empty;
/// and the state of an uncertain post: `1` arms the transport, whose next send that the transport under it takes
/// a datagram of takes its first datagram alone, as the one the device may hold, and leaves the transport
/// taking none (`2`) until its next reclaim, while an empty offer and one of which the transport under it takes
/// nothing leave it armed: it answers each send until that reclaim that its recovery is due, and `due` counts
/// those answers. `marked` makes the transport's next receive hand its
/// datagrams over marked as cut (`1`) or as another peer's (`2`). `paced` makes each receive leave the
/// transport one datagram to take at its next send and none at the three sends behind that one; a rate
/// part's turn makes no more, since a request the transport does not take ends the turn's starts. `returned`,
/// where a case sets it, takes the header of each datagram the transport returned to its end. `reads` is the
/// script of the port's allowance counters: [`scripted`] gives each read of the port the next one of them,
/// and none once the script is spent. `turn`, where a case sets it, runs ahead of each receive of the
/// transport: the other end's turn, for a case whose other end goes on while this one reads no clock.
#[derive(Clone, Default)]
struct Probe {
    sent: Rc<RefCell<Vec<usize>>>,
    stamps: Rc<RefCell<Vec<(u8, u16, u8)>>>,
    header: Rc<Cell<usize>>,
    received: Rc<Cell<usize>>,
    caps: Rc<RefCell<VecDeque<usize>>>,
    uncertain: Rc<Cell<u8>>,
    due: Rc<Cell<u32>>,
    marked: Rc<Cell<u8>>,
    paced: Rc<Cell<bool>>,
    returned: Rc<RefCell<Option<Vec<Stamped>>>>,
    reads: Rc<RefCell<VecDeque<Counters>>>,
    turn: Rc<RefCell<Option<Turn>>>,
}

/// The other end's turn, which a case gives a transport's probe.
type Turn = Box<dyn FnMut()>;

/// The read of an end's port that the cases give a run and a responder's end: the next read of the script
/// its transport's probe holds, and none where the script is spent.
fn scripted<D>(link: &Counted<D>) -> Counters {
    link.probe.reads.borrow_mut().pop_front().flatten()
}

/// [`scripted`] for a script that holds each read the case expects: a read behind the script's last fails
/// the case.
fn finite<D>(link: &Counted<D>) -> Counters {
    let next = link.probe.reads.borrow_mut().pop_front();
    next.expect("a read behind the script's last")
}

/// A transport that keeps a [`Probe`] of the transport under it.
struct Counted<D> {
    under: D,
    probe: Probe,
}

impl<'a, D: Datagrams<'a>> Datagrams<'a> for Counted<D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        if let Some(turn) = self.probe.turn.borrow_mut().as_mut() {
            turn();
        }
        let got = self.under.receive(pool, into, meta)?;
        self.probe.received.set(self.probe.received.get() + got);
        if let Some(returned) = self.probe.returned.borrow_mut().as_mut() {
            let leases = into[..got].iter().flatten();
            returned.extend(leases.filter_map(|lease| stamped(lease.bytes())));
        }
        if self.probe.paced.get() {
            let mut caps = self.probe.caps.borrow_mut();
            caps.clear();
            caps.extend([1, 0, 0, 0]);
        }
        let marked = self.probe.marked.replace(0);
        for meta in meta.iter_mut().take(got) {
            match marked {
                1 => meta.truncated = true,
                2 => meta.peer = Some(PeerId(1)),
                _ => {}
            }
        }
        Ok(got)
    }

    fn rx_ring(&self) -> u32 {
        self.under.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.under.rx_drawn()
    }

    fn reclaim(&mut self) {
        if self.probe.uncertain.get() == 2 {
            self.probe.uncertain.set(0);
        }
        self.under.reclaim();
    }

    fn recovered(&self) -> bool {
        self.under.recovered()
    }

    /// FLOW and PREPARED hold for every datagram an end hands over: the wire slot the transport reads is the
    /// raw header's slot, a header holds its exchange's fields, a place or a count only as a DATA datagram's or
    /// a receipt's, an answer's mark and its counts only as an answer's, and every other byte zero, and a
    /// payload is one retained range of the arena, which the
    /// device reads in place.
    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let armed = match self.probe.uncertain.get() {
            0 => false,
            1 => true,
            _ => {
                self.probe.due.set(self.probe.due.get() + 1);
                return Err(DatagramError::RecoveryDue);
            }
        };
        // The uncertain post takes the batch's first datagram and no cap of the script.
        let offered = if armed {
            batch.len().min(1)
        } else {
            let cap = self.probe.caps.borrow_mut().pop_front();
            batch.len().min(cap.unwrap_or(usize::MAX))
        };
        if offered == 0 {
            return Ok(0);
        }
        let taken = self.under.send(&batch[..offered])?;
        // The injection stays armed until the link takes the one datagram the device may hold.
        if armed && taken == 1 {
            self.probe.uncertain.set(2);
        }
        for datagram in &batch[..taken] {
            let read = stamped(datagram.header).expect("a raw header");
            let wire = [datagram.header[REQUEST_AT], datagram.header[REQUEST_AT + 1]];
            let wire = u16::from_be_bytes(wire);
            assert_eq!(u32::from(wire), read.slot, "the wire slot is the raw slot");
            let mut form = [0; HEADER_LEN];
            stamp(&mut form, read.kind, read.slot, read.sequence, read.total);
            if matches!(read.kind, DATA | RECEIPT | TOLD) {
                form[PLACE] = read.place;
            }
            if read.kind == TOLD {
                let counts = COUNTS_AT..COUNTS_AT + 40;
                form[counts.clone()].copy_from_slice(&datagram.header[counts]);
            }
            form[PINGER_AT..PINGER_AT + 8].copy_from_slice(&read.pinger.to_le_bytes());
            assert_eq!(datagram.header, form, "a header's fields and no other byte");
            let retained = matches!(datagram.payload[0], Payload::Retained(_));
            let whole = datagram.len() > HEADER_LEN;
            assert_eq!(retained, whole, "a payload is a retained range");
            assert!(datagram.payload[1].is_empty(), "in one piece");
            self.probe.sent.borrow_mut().push(datagram.len());
            let stamps = (read.kind, wire, read.place);
            self.probe.stamps.borrow_mut().push(stamps);
            self.probe.header.set(datagram.header.as_ptr() as usize);
        }
        Ok(taken)
    }
}

type Ends = (
    End<'static, 'static, Counted<LinkEnd<'static>>>,
    End<'static, 'static, Counted<LinkEnd<'static>>>,
);

/// A pinger's end and a responder's end over one clean in-memory link of `capacity` datagrams a direction, each
/// with its own receive pool and source buffer, each end's probe, and the link's own state, by which a case
/// reads and drops what is on the way to an end: end 0 is the pinger's.
fn wired(capacity: usize) -> (Ends, [Probe; 2], Rc<RefCell<Net<'static>>>) {
    seeded(capacity, 0, Faults::default())
}

/// The ends of [`wired`] over a link that draws `faults` toward each end from the root `seed`.
fn seeded(
    capacity: usize,
    seed: u64,
    faults: Faults,
) -> (Ends, [Probe; 2], Rc<RefCell<Net<'static>>>) {
    let (near, far, net) = network(capacity, 8400, seed, [faults; 2]);
    let arena = Box::leak(Box::new(arena_on(TestPlatform::heap(4096), 16, 8)));
    let probes = [Probe::default(), Probe::default()];
    let end = |under, at: usize| {
        let counted = Counted {
            under,
            probe: probes[at].clone(),
        };
        let source = arena.acquire(PoolKind::ReadResponse).unwrap();
        End::new(counted, &*Box::leak(Box::new(pool())), source)
    };
    ((end(near, 0), end(far, 1)), probes, net)
}

/// The ends and the probes of [`wired`], for a case that leaves the link's state alone.
fn ends_over(capacity: usize) -> (Ends, [Probe; 2]) {
    let (ends, probes, _) = wired(capacity);
    (ends, probes)
}

/// The ends over a link that holds 64 datagrams a direction, more than any case queues.
fn ends() -> (Ends, [Probe; 2]) {
    ends_over(64)
}

/// Hands `end`'s transport one datagram of `kind` on `slot` under `sequence`, of an object of `total` bytes: a
/// header alone, or as the DATA datagram of `place` the header and its place's payload.
fn bare<'a>(
    end: &mut End<'_, 'a, impl Datagrams<'a>>,
    of: (u8, u32, u32),
    (total, place): (u32, u8),
) {
    let before = u32::from(place) * 8192;
    let payload = match of.0 {
        DATA => total.saturating_sub(before).min(8192) as usize,
        _ => 0,
    };
    sized(end, of, (total, place), payload);
}

/// Hands `end`'s transport one datagram of `kind` on `slot` under `sequence`, of an object of `total` bytes and
/// of `place`, with the first `payload` bytes of the end's source behind its header.
fn sized<'a>(
    end: &mut End<'_, 'a, impl Datagrams<'a>>,
    (kind, slot, sequence): (u8, u32, u32),
    (total, place): (u32, u8),
    payload: usize,
) {
    let mut header = [0; HEADER_LEN];
    stamp(&mut header, kind, slot, sequence, total);
    header[PLACE] = place;
    let mut datagram = Outgoing {
        peer: PeerId(0),
        header: &header,
        payload: [Payload::EMPTY; 2],
    };
    if payload > 0 {
        let range = end.source.source(0..payload);
        datagram.payload[0] = Payload::Retained(range.expect("the source holds the payload"));
    }
    assert_eq!(end.link.send(&[datagram]), Ok(1));
}

/// The storage of `rows` rows of a part, each touched.
fn storage(rows: usize) -> Vec<Stamp> {
    vec![Stamp::default(); rows]
}

/// A clock that reads one millisecond further at each read and runs `turn` ahead of the read.
fn stepped(turn: impl Fn(u64)) -> impl Fn() -> u64 {
    let now = Cell::new(0);
    move || {
        turn(now.get());
        now.replace(now.get() + 1000)
    }
}

/// One part of a samples text: its depth, begin and end, the end `None` until its closing line, and each row as
/// written.
struct Part {
    name: String,
    depth: u64,
    begin_us: u64,
    end_us: Option<u64>,
    rows: Vec<(u64, u64, u64, String, usize, String)>,
}

impl Part {
    /// The part's end.
    fn ended(&self) -> u64 {
        self.end_us.expect("a closed part")
    }
}

/// Reads the parts behind the header of `text` and checks each part's and each row's order in time, and that
/// each part closes once, before the next one opens and before the text ends.
fn parts(text: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for line in text.lines().skip(1) {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        let number = |value: &serde_json::Value| value.as_u64().unwrap();
        let word = |value: &serde_json::Value| value.as_str().unwrap().to_owned();
        if let Some(row) = value.as_array() {
            let open = parts.last_mut().unwrap();
            let stamps = (number(&row[0]), number(&row[1]), number(&row[2]));
            assert_eq!(
                (row.len(), open.end_us),
                (6, None),
                "a row stands inside an open part"
            );
            assert!(open.begin_us <= stamps.0 && stamps.0 <= stamps.1 && stamps.1 < stamps.2);
            let class = number(&row[4]) as usize;
            open.rows.push((
                stamps.0,
                stamps.1,
                stamps.2,
                word(&row[3]),
                class,
                word(&row[5]),
            ));
        } else if value.get("begin_us").is_some() {
            let begin_us = number(&value["begin_us"]);
            let closed = parts.last().is_none_or(|before| before.ended() <= begin_us);
            assert!(closed, "a part opens behind the close of the one before");
            let depth = number(&value["depth"]);
            let counted = value.get("counters").is_some();
            assert_eq!(
                counted,
                depth > 0,
                "a rate part's opening line alone holds counters"
            );
            parts.push(Part {
                name: word(&value["part"]),
                depth,
                begin_us,
                end_us: None,
                rows: Vec::new(),
            });
        } else {
            let open = parts.last_mut().unwrap();
            let closed = open.end_us.replace(number(&value["end_us"]));
            assert_eq!(closed, None, "{} closes once", open.name);
            assert_eq!(word(&value["part"]), open.name);
            let counted = value.get("counters").is_some();
            assert_eq!(
                counted,
                open.depth > 0,
                "a rate part's closing line alone holds counters"
            );
            assert!(
                open.rows.iter().all(|row| row.2 <= open.ended()),
                "{}",
                open.name
            );
        }
    }
    let named: Vec<_> = parts
        .iter()
        .map(|part| (part.name.as_str(), part.depth))
        .collect();
    let order = [
        ("open", 0),
        ("hit-1", 1),
        ("hit", 2),
        ("fill-1", 1),
        ("fill", 2),
    ];
    assert_eq!(
        named, order,
        "the five parts in the file's order at their depths"
    );
    assert!(parts[4].end_us.is_some(), "the last part closes");
    parts
}

/// The lengths of each class's DATA datagrams: of the fixture plan, whose objects are 8,240, 15,791, 241,059 and
/// 8,076 bytes, and of the plan whose objects end at a payload's edge, 16,384, 8,193, 241,059 and 8,192 bytes.
fn data_lengths(edged: bool) -> [Vec<usize>; 4] {
    let large = [vec![8384; 29], vec![3683]].concat();
    match edged {
        false => [vec![8384, 240], vec![8384, 7791], large, vec![8268]],
        true => [vec![8384, 8384], vec![8384, 193], large, vec![8384]],
    }
}

/// The lengths of the datagrams the pinger and the responder send for one exchange of an object whose DATA
/// datagrams have the lengths `data`.
fn exchange(fill: bool, data: &[usize]) -> (Vec<usize>, Vec<usize>) {
    match fill {
        true => ([&[HEADER_LEN], data].concat(), vec![HEADER_LEN; 2]),
        false => (vec![HEADER_LEN], data.to_vec()),
    }
}

/// Over the in-memory link, with a responder turn at each clock read, for the fixture plan and for a plan whose
/// objects end at a payload's edge, under a pinger's word, as on the pair: the header states each class's DATA
/// datagrams; the open part holds the tape's rows at their intended sends, a key of the population as a hit and
/// a key above it as a fill; each rate part holds its section's classes in order for its second; every row is
/// complete, a fill's among them, whose DATA datagrams the responder counts under the pinger's word alone; and
/// each end sent exactly the datagrams of the rows' exchanges, at the lengths this file states for each class,
/// the pinger beside them the receipts of its held hits, each a header alone, and at the rate parts' eight
/// bounds the pinger one ask and the responder one answer, each a header alone.
#[test]
fn the_pinger_times_every_part_and_both_ends_send_each_exchange_s_datagrams() {
    // The plan whose objects end at a payload's edge, and one with a steady span of another length than the rate
    // parts' second, for which the tape is cut by its own span. Each is read from its text and carries that
    // text's digest.
    let edged = Plan::read(&PLAN_TEXT.replace(SIZES, EDGED_SIZES)).unwrap();
    let longer = Plan::read(&PLAN_TEXT.replace("steady_s 1", "steady_s 3")).unwrap();
    let word = 0x0102_0304_0506_0708;
    for (plan, lengths, digest) in [
        (longer, data_lengths(false), LONGER_PLAN_SHA256),
        (edged, data_lengths(true), EDGED_PLAN_SHA256),
    ] {
        let ((mut pinger, responder), probes) = ends();
        pinger.name_pinger(word);
        let responder = RefCell::new(responder);
        let clock = stepped(|_| responder.borrow_mut().answer());
        let mut out = Vec::new();
        let tape = Tape::of(TAPE_TEXT, &plan).unwrap();
        let rows = reserved(&plan, &tape).unwrap();
        run(
            &mut pinger,
            (&plan, &tape, COMMIT),
            rows,
            &clock,
            scripted,
            &mut out,
        )
        .unwrap();
        let served = responder.borrow().slots[0];
        assert_eq!(
            (
                served.pinger,
                served.header[PINGER_AT..PINGER_AT + 8].to_vec()
            ),
            (word, word.to_le_bytes().to_vec()),
            "the responder served the pinger under its word"
        );
        let text = String::from_utf8(out).unwrap();
        let header = header(digest, TAPE_SHA256);
        assert_eq!(text.lines().next(), Some(header.as_str()));
        let read = parts(&text);
        let open = &read[0];
        let rows: Vec<_> = open
            .rows
            .iter()
            .map(|row| (row.0 - open.begin_us, row.3.as_str(), row.4, row.5.as_str()))
            .collect();
        let taped = [
            (0, "hit", 1, "ok"),
            (125_000, "fill", 3, "ok"),
            (250_000, "hit", 1, "ok"),
            (375_000, "fill", 0, "ok"),
            (500_000, "hit", 0, "ok"),
            (625_000, "hit", 0, "ok"),
            (750_000, "hit", 2, "ok"),
            (875_000, "hit", 1, "ok"),
        ];
        assert_eq!(rows, taped);
        let sections = [
            ("hit", [2, 0, 1, 2]),
            ("hit", [2, 0, 1, 2]),
            ("fill", [2, 1, 1, 0]),
            ("fill", [2, 1, 1, 0]),
        ];
        for (part, (op, classes)) in read[1..].iter().zip(sections) {
            let lasted = part.ended() - part.begin_us;
            assert!(
                (1_000_000..1_050_000).contains(&lasted),
                "{} lasts saturation_s and the last rows' ends: {lasted}",
                part.name
            );
            assert!(
                part.rows.len() > 20,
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
            }
            let together = part.rows[1].1 < part.rows[0].2;
            assert_eq!(
                together,
                part.depth == 2,
                "{} keeps its depth in flight",
                part.name
            );
            // The loop refills its depth: row `n` starts on the turn behind the end that left fewer than the
            // depth in flight, the end of rank `n - depth` among the rows before it, at most three clock reads
            // behind that end. A loop that waits for its whole depth to end starts later.
            let depth = part.depth as usize;
            for n in depth..part.rows.len() {
                let mut ends: Vec<u64> = part.rows[..n].iter().map(|row| row.2).collect();
                ends.sort_unstable();
                let (freed, start) = (ends[n - depth], part.rows[n].1);
                assert!(
                    freed < start && start <= freed + 3000,
                    "{} row {n} starts at {start}, behind the end at {freed}",
                    part.name
                );
            }
            // The loop refills until its second ends: the end that frees the slot a next row would take, of rank
            // `len - depth` among all the part's rows, stands at most three clock reads ahead of the second's
            // end. A loop that stops refilling early leaves that end far ahead of it.
            let mut ends: Vec<u64> = part.rows.iter().map(|row| row.2).collect();
            ends.sort_unstable();
            let (freed, cutoff) = (ends[ends.len() - depth], part.begin_us + 1_000_000);
            assert!(
                freed + 3000 >= cutoff,
                "{} leaves a slot free from {freed}, ahead of its second's end at {cutoff}",
                part.name
            );
            // A turn starts rows only where its first clock read stands below the second's end; a row's own
            // start is a later read of that turn and can stand at or past it. The first turn behind an end at
            // or past the second's end reads its clock at or past it and starts nothing, so no row starts
            // behind the earliest such end. That catches a loop that starts for a turn more only where such an
            // end stands ahead of its late rows; the case of a part's first turn below and at its span's end
            // holds the admission itself.
            if let Some(&late) = ends.iter().find(|&&end| end >= cutoff) {
                for (n, row) in part.rows.iter().enumerate() {
                    assert!(
                        row.1 <= late,
                        "{} row {n} starts at {}, behind the end at {late} at or past its second's end",
                        part.name,
                        row.1
                    );
                }
            }
        }
        // FLOW: the responder answers a request of slot 1 under that slot, so each kind of answer leaves from
        // the port of its request's slot.
        for kind in [DATA, REPLY, ACK] {
            let answers = probes[1].stamps.borrow();
            let from_one = answers.iter().any(|sent| (sent.0, sent.1) == (kind, 1));
            assert!(from_one, "an answer of kind {kind} on slot 1");
        }
        let (mut pinged, mut answered) = (Vec::new(), Vec::new());
        for row in read.iter().flat_map(|part| &part.rows) {
            let (request, answer) = exchange(row.3 == "fill", &lengths[row.4]);
            pinged.extend(request);
            answered.extend(answer);
        }
        let sorted = |mut lengths: Vec<usize>| {
            lengths.sort_unstable();
            lengths
        };
        // The pinger's receipts stand apart: the rows state no count of them. So do the asks of the four
        // rate parts' eight bounds and their answers, each a header alone.
        assert_eq!(
            (took_of(&probes[0], ASK), took_of(&probes[1], TOLD)),
            (8, 8)
        );
        pinged.extend([HEADER_LEN; 8]);
        answered.extend([HEADER_LEN; 8]);
        let kinds = probes[0].stamps.borrow();
        let sent = probes[0].sent.borrow();
        let receipt = |at: &usize| kinds[*at].0 == RECEIPT;
        let (receipts, own): (Vec<usize>, Vec<usize>) = (0..sent.len()).partition(receipt);
        assert!(!receipts.is_empty() && receipts.iter().all(|at| sent[*at] == HEADER_LEN));
        assert_eq!(
            sorted(own.iter().map(|at| sent[*at]).collect()),
            sorted(pinged),
            "the pinger's datagrams"
        );
        assert_eq!(
            sorted(probes[1].sent.borrow().clone()),
            sorted(answered),
            "the responder's datagrams"
        );
    }
}

/// A rate part starts exchanges on a turn whose first clock read stands below its span's end, and none on a
/// turn whose first read stands at it. The clock reads 1,000 microseconds further at each read, so a part's
/// first turn reads 1,000 microseconds behind the part's begin: over a span of 1,001 microseconds that turn
/// starts the part's depth of exchanges, and over a span of 1,000 it starts none and the pinger sends
/// nothing. Every later turn reads past either span, so the rows are the first turn's alone. Hits and fills
/// take their own ways through a turn, so each runs at a depth of 1 and of 2.
#[test]
fn a_rate_part_starts_exchanges_on_a_turn_below_its_span_s_end_and_none_on_a_turn_at_it() {
    for fill in [false, true] {
        for depth in [1, 2] {
            for (span_us, rows) in [(1001, depth), (1000, 0)] {
                let ((mut near, far), probes) = ends();
                let far = RefCell::new(far);
                let clock = stepped(|_| far.borrow_mut().answer());
                let mut pinger = Pinger::new(&mut near, vec![241_059], storage(4));
                pinger.closed(&[row(0, 0, 0)], fill, depth, span_us, &clock);
                let started = pinger.rows.len();
                assert_eq!(
                    started, rows,
                    "fill {fill} at depth {depth} over {span_us} microseconds"
                );
                let sent = probes[0].sent.borrow().len();
                assert_eq!(
                    sent == 0,
                    rows == 0,
                    "fill {fill} at depth {depth} over {span_us} microseconds: {sent} datagrams sent"
                );
            }
        }
    }
}

/// SPAN: with a responder whose transport takes no datagram of an exchange, each exchange is lost one second
/// behind its send, at the turn that finds it so, the open part ends once its last row is lost, and a rate
/// part holds one lost row for each exchange of its depth. The pinger sent the requests and, at each rate
/// part's two bounds, one ask, and nothing else. COUNTERS: the responder takes each request, so slot 0 holds
/// the pinger's exchange at each bound, at the opening of `fill` a fill that still awaits its DATA, and its
/// transport takes each answer: each rate part starts, and each bound's line holds no count of the
/// responder's port, whose read gave none,
/// written `null` and never as a count, and none of the pinger's own port, whose read gave none.
#[test]
fn an_exchange_without_its_last_datagram_is_a_row_lost_a_second_behind_its_send() {
    let ((mut pinger, responder), probes) = ends();
    let responder = RefCell::new(responder);
    // The responder's transport takes the one datagram of a turn whose receive holds an ask, the answer,
    // which the turn sends first, and none of any other turn.
    let clock = stepped(|_| {
        let asked = took_of(&probes[0], ASK) - took_of(&probes[1], TOLD);
        *probes[1].caps.borrow_mut() = VecDeque::from([asked, 0]);
        responder.borrow_mut().answer();
    });
    let mut out = Vec::new();
    run(
        &mut pinger,
        (&plan(), &tape(), COMMIT),
        reserved(&plan(), &tape()).unwrap(),
        &clock,
        scripted,
        &mut out,
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let read = parts(&text);
    assert_eq!(read[0].rows.len(), 8);
    for part in &read {
        let held = if part.depth == 0 {
            8
        } else {
            part.depth as usize
        };
        assert_eq!(part.rows.len(), held, "{}", part.name);
        for row in &part.rows {
            let waited = row.2 - row.1;
            assert_eq!(row.5, "lost", "{} {row:?}", part.name);
            assert!(
                (1_000_000..1_003_000).contains(&waited),
                "{} {row:?}",
                part.name
            );
        }
    }
    assert_eq!(
        *probes[0].sent.borrow(),
        [HEADER_LEN; 22],
        "eight, one, two, one and two requests, and the asks of eight bounds"
    );
    assert_eq!(took_of(&probes[0], ASK), 8);
    assert_eq!(
        *probes[1].sent.borrow(),
        [HEADER_LEN; 8],
        "the answers of eight bounds, and no datagram of an exchange"
    );
    assert_eq!(took_of(&probes[1], TOLD), 8);
    assert_eq!(bounds(&text), ["{\"client\":null,\"owner\":null}"; 8]);
}

/// SPAN: an exchange is lost where it is in flight a second behind its send, at the turn that finds it so, and
/// where its last datagram arrives a second or more behind the send, at that datagram; a microsecond short of
/// the second it is complete, and at the second itself it is lost. One turn's loss scan reads 16 of the taken
/// slots, so 20 exchanges lost together end over two turns.
#[test]
fn an_exchange_ends_lost_at_a_second_and_one_turn_s_scan_reads_sixteen_slots() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(32));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit sent at 0");
    bare(&mut far, (DATA, 0, 1), (8076, 0));
    now.set(999_999);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[0].span_us, pinger.rows[0].lost),
        (999_999, false)
    );
    assert!(pinger.start(false, 0, &clock), "a hit sent at 999,999");
    bare(&mut far, (DATA, 0, 2), (8076, 0));
    now.set(2_000_006);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[1].span_us, pinger.rows[1].lost, pinger.live),
        (1_000_007, true, 0),
        "its one datagram arrived more than a second behind the send, and the row ends there"
    );
    assert!(pinger.start(false, 0, &clock), "a hit sent at 2,000,006");
    bare(&mut far, (DATA, 0, 3), (8076, 0));
    now.set(3_000_006);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[2].span_us, pinger.rows[2].lost, pinger.live),
        (1_000_000, true, 0),
        "its one datagram arrived at the second"
    );
    assert_eq!(LOST_US, 1_000_000);
    for _ in 0..20 {
        assert!(pinger.start(false, 0, &clock));
    }
    assert_eq!((pinger.used, SCAN), (20, 16));
    pinger.expire(4_000_005);
    assert_eq!(pinger.live, 20, "a microsecond short of the second");
    pinger.expire(4_000_006);
    assert_eq!(pinger.live, 4, "one turn reads sixteen slots");
    pinger.expire(4_000_011);
    assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    let spans: Vec<u32> = pinger.rows[3..].iter().map(|row| row.span_us).collect();
    let found = [vec![1_000_000; 12], vec![1_000_005; 4], vec![1_000_000; 4]];
    assert_eq!(
        spans,
        found.concat(),
        "a lost row ends at the turn that found it"
    );
    assert!(pinger.rows[3..].iter().all(|row| row.lost));
}

/// SPAN: a request the transport cannot take waits and keeps its intended send. The transport takes no datagram
/// at the first two sends, so the first row starts at the third and uses its sequence, slot and row once. A
/// start is read before the request is handed over, and an end behind the receive that returned the last
/// datagram.
#[test]
fn a_request_the_transport_cannot_take_waits_and_keeps_its_intended_send() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    probes[0].caps.borrow_mut().extend([0, 0]);
    let seen = RefCell::new(Vec::new());
    let clock = stepped(|_| {
        let stood = (probes[0].sent.borrow().len(), probes[0].received.get());
        seen.borrow_mut().push(stood);
        far.borrow_mut().answer();
    });
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let rows = [row(0, 0, 0), row(0, 1, 0)];
    let span = pinger.open(4, &rows, &clock).unwrap();
    let mut out = Vec::new();
    let open = Beside::Open(&rows);
    part(&mut out, ("open", 0), span, &pinger.rows, &open).unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":0}
[0,6000,8000,"hit",0,"ok"]
[0,7000,10000,"hit",0,"ok"]
{"part":"open","end_us":11000}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
    assert_eq!(
        (pinger.sequence, pinger.used, pinger.free.len()),
        (2, 2, SLOTS as usize),
        "a refused send took no sequence and no slot"
    );
    assert_eq!(*probes[0].sent.borrow(), [HEADER_LEN; 2]);
    let seen = seen.borrow();
    assert_eq!(
        [seen[6], seen[7]],
        [(0, 0), (1, 0)],
        "each start is read before its request is handed over"
    );
    assert_eq!(
        [seen[8], seen[10]],
        [(2, 1), (2, 2)],
        "each end is read behind the receive of the row's datagram"
    );
}

/// EXCHANGE over a link that holds four datagrams a direction, fewer than one turn offers: a hit and a fill of
/// the large object started together move by what the transport takes, each run in order and whole. The pinger
/// sends its two requests and the fill's 30 DATA datagrams, the responder the hit's 30 DATA datagrams, the
/// fill's reply behind them and its acknowledgment.
#[test]
fn a_run_the_transport_takes_in_part_leaves_in_order_and_whole() {
    let ((mut near, far), probes) = ends_over(4);
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(4));
    let rows = [row(0, 0, 0), row(0, 1, 0)];
    pinger.open(1, &rows, &clock).unwrap();
    let outcomes: Vec<_> = pinger.rows.iter().map(|row| (row.fill, row.lost)).collect();
    assert_eq!(outcomes, [(false, false), (true, false)]);
    let large = &data_lengths(false)[2];
    assert_eq!(
        *probes[0].sent.borrow(),
        [&[HEADER_LEN; 2], &large[..]].concat()
    );
    assert_eq!(
        *probes[1].sent.borrow(),
        [&large[..], &[HEADER_LEN; 2]].concat()
    );
    // A run the transport takes in part goes on at the place of its first datagram not yet taken.
    for probe in &probes {
        let stamps = probe.stamps.borrow();
        let places = stamps.iter().filter(|sent| sent.0 == DATA);
        let places: Vec<u8> = places.map(|sent| sent.2).collect();
        assert_eq!(places, (0..30).collect::<Vec<u8>>());
        assert!(stamps.iter().all(|sent| sent.0 == DATA || sent.2 == 0));
    }
}

/// A datagram of an earlier sequence, of another kind than the exchange awaits, of another slot, of no slot or
/// of other object bytes moves no exchange: a hit of two DATA datagrams stays in flight through all of them,
/// with neither of its places counted, and ends at the receive that returns its second own datagram. The
/// datagram of an earlier sequence is one of its first place at its length, so only the sequence refuses it,
/// and so are the ones of other object bytes, whose first place has the same length. A fill that awaits its
/// reply takes no acknowledgment, and one that awaits its acknowledgment no second reply, each a header alone,
/// which only its kind refuses.
#[test]
fn a_datagram_of_another_sequence_kind_or_slot_moves_no_exchange() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(4));
    let clock = stepped(|_| {});
    assert!(
        pinger.start(false, 0, &clock),
        "a hit from slot 0 under sequence 1"
    );
    for of in [(DATA, 0, 0), (ACK, 0, 1), (DATA, 1, 1), (DATA, SLOTS, 1)] {
        bare(&mut far, of, (8240, 0));
    }
    for total in [8241, 16_432, 8192] {
        bare(&mut far, (DATA, 0, 1), (total, 0));
    }
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us),
        (1, 0),
        "the hit is in flight"
    );
    let slot = pinger.end.slots[0];
    assert_eq!(
        (slot.awaited, slot.seen),
        (2, 0),
        "and neither of its places is counted"
    );
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    pinger.receive(&clock);
    assert_eq!(pinger.live, 1, "one of its two datagrams");
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    assert_eq!(
        pinger.rows[0].span_us, 3000,
        "the third clock read behind the send"
    );
    assert!(!pinger.rows[0].lost);
    assert!(pinger.start(true, 0, &clock), "a fill under sequence 2");
    bare(&mut far, (ACK, 0, 2), (8240, 0));
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.end.slots[0].awaits),
        (1, REPLY),
        "an acknowledgment ahead of the reply"
    );
    bare(&mut far, (REPLY, 0, 2), (8240, 0));
    pinger.receive(&clock);
    pinger.end.flush();
    bare(&mut far, (REPLY, 0, 2), (8240, 0));
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.end.slots[0].awaits),
        (1, ACK),
        "a second reply"
    );
    bare(&mut far, (ACK, 0, 2), (8240, 0));
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.rows[1].lost), (0, false));
}

/// EXCHANGE: an end takes no datagram the transport marks as cut or as another peer's, whatever its bytes: a
/// hit's one DATA datagram, at its place's length, moves nothing while its receive is marked so, and the same
/// datagram ends the hit once it is not. A clock that reads below a row's start ends the row and marks its
/// part: the row has no span the clock read.
#[test]
fn a_datagram_the_transport_cut_or_took_from_another_peer_moves_no_exchange() {
    let ((mut near, mut far), probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let now = Cell::new(10);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit sent at 10");
    for marked in [1, 2] {
        bare(&mut far, (DATA, 0, 1), (8076, 0));
        probes[0].marked.set(marked);
        pinger.receive(&clock);
        assert_eq!(
            (
                pinger.live,
                pinger.end.slots[0].awaited,
                probes[0].marked.get()
            ),
            (1, 1, 0),
            "a datagram marked {marked}"
        );
    }
    bare(&mut far, (DATA, 0, 1), (8076, 0));
    now.set(9);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].lost, pinger.outlasted),
        (0, false, true),
        "ended at a clock read below its start, which marks its part"
    );
    drop(pinger);
    // The responder: a request marked so is not served, and the same request is.
    probes[1].sent.borrow_mut().clear();
    probes[1].stamps.borrow_mut().clear();
    for marked in [1, 2] {
        bare(&mut near, (HIT, 0, 1), (8076, 0));
        probes[1].marked.set(marked);
        far.answer();
        assert!(probes[1].sent.borrow().is_empty(), "marked {marked}");
    }
    bare(&mut near, (HIT, 0, 1), (8076, 0));
    far.answer();
    assert_eq!(*probes[1].stamps.borrow(), [(DATA, 0, 0)]);
}

/// EXCHANGE: an end counts each DATA datagram of an object once, by its place. A hit whose first DATA datagram
/// arrives twice, or under a place past its object's, is in flight until its last one arrives, in any order,
/// and without it the row is lost. The responder acknowledges a fill by the same count.
#[test]
fn a_doubled_data_datagram_counts_once_on_both_ends() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![16_384 + 48], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit of three datagrams");
    for place in [0, 0, 3, 64, 255] {
        bare(&mut far, (DATA, 0, 1), (16_432, place));
    }
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.end.slots[0].awaited),
        (1, 2),
        "the first datagram twice and three of no place of the object"
    );
    bare(&mut far, (DATA, 0, 1), (16_432, 2));
    bare(&mut far, (DATA, 0, 1), (16_432, 2));
    now.set(700);
    pinger.receive(&clock);
    assert_eq!(pinger.live, 1, "the last datagram ahead of the second one");
    bare(&mut far, (DATA, 0, 1), (16_432, 1));
    now.set(900);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us, pinger.rows[0].lost),
        (0, 900, false),
        "whole at the datagram that arrived last"
    );
    assert!(pinger.start(false, 0, &clock), "a second hit");
    for place in [0, 0, 1, 1] {
        bare(&mut far, (DATA, 0, 2), (16_432, place));
    }
    pinger.receive(&clock);
    pinger.expire(900 + LOST_US);
    assert_eq!(
        (pinger.rows[1].span_us, pinger.rows[1].lost),
        (1_000_000, true),
        "four datagrams of a hit of three, and no last one"
    );
    drop(pinger);
    // The responder: the fill's first DATA datagram twice is one of three, and the acknowledgment leaves at
    // the third place.
    let ((mut near, mut far), probes) = ends();
    bare(&mut near, (FILL, 5, 9), (16_432, 0));
    far.answer();
    for place in [0, 0, 2, 2] {
        bare(&mut near, (DATA, 5, 9), (16_432, place));
    }
    far.answer();
    assert_eq!(*probes[1].sent.borrow(), [HEADER_LEN], "the reply alone");
    bare(&mut near, (DATA, 5, 9), (16_432, 1));
    far.answer();
    let answers: Vec<_> = probes[1].stamps.borrow().clone();
    assert_eq!(answers, [(REPLY, 5, 0), (ACK, 5, 0)]);
}

/// EXCHANGE: a datagram counts at its own length alone. A DATA datagram of its header alone, or a byte short of
/// or over its place's payload, and a reply or an acknowledgment longer than a header, move no exchange on
/// either end; the same datagrams at their lengths end the hit, move the fill on and bring it its
/// acknowledgment.
#[test]
fn a_datagram_of_another_length_than_its_place_s_counts_for_nothing() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(
        pinger.start(false, 0, &clock),
        "a hit of 8,192 and 48 bytes"
    );
    for (place, payload) in [(0, 0), (0, 8191), (1, 0), (1, 47), (1, 49), (1, 8192)] {
        sized(&mut far, (DATA, 0, 1), (8240, place), payload);
    }
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.end.slots[0].awaited),
        (1, 2),
        "six datagrams of its places at other lengths"
    );
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.rows[0].lost), (0, false));
    assert!(pinger.start(true, 0, &clock), "a fill");
    sized(&mut far, (REPLY, 0, 2), (8240, 0), 1);
    pinger.receive(&clock);
    assert_eq!(pinger.end.slots[0].awaits, REPLY, "a reply of 193 bytes");
    bare(&mut far, (REPLY, 0, 2), (8240, 0));
    pinger.receive(&clock);
    assert_eq!(pinger.end.slots[0].awaits, ACK);
    // An acknowledgment ahead of the fill's DATA datagrams answers none of them: the fill stays in flight
    // until its DATA datagrams left and an acknowledgment arrives behind them.
    bare(&mut far, (ACK, 0, 2), (8240, 0));
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.end.slots[0].out),
        (1, 2),
        "an acknowledgment ahead of the DATA datagrams"
    );
    pinger.end.flush();
    assert_eq!(pinger.end.slots[0].out, 0, "the DATA datagrams left");
    sized(&mut far, (ACK, 0, 2), (8240, 0), 1);
    pinger.receive(&clock);
    assert_eq!(pinger.live, 1, "an acknowledgment of 193 bytes");
    bare(&mut far, (ACK, 0, 2), (8240, 0));
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.rows[1].lost), (0, false));
    drop(pinger);
    // The responder: a fill's DATA datagrams at other lengths bring no acknowledgment, and at theirs one. A
    // DATA datagram that arrives while the reply has still to leave, here in the request's own batch, answers
    // no reply and counts for nothing.
    let ((mut near, mut far), probes) = ends();
    bare(&mut near, (FILL, 5, 9), (8240, 0));
    bare(&mut near, (DATA, 5, 9), (8240, 0));
    far.answer();
    assert_eq!(
        far.slots[5].awaited, 2,
        "a DATA datagram ahead of the reply"
    );
    for (place, payload) in [(0, 0), (0, 8191), (1, 47), (1, 49)] {
        sized(&mut near, (DATA, 5, 9), (8240, place), payload);
    }
    far.answer();
    assert_eq!(*probes[1].sent.borrow(), [HEADER_LEN], "the reply alone");
    bare(&mut near, (DATA, 5, 9), (8240, 0));
    bare(&mut near, (DATA, 5, 9), (8240, 1));
    far.answer();
    let answers: Vec<_> = probes[1].stamps.borrow().clone();
    assert_eq!(answers, [(REPLY, 5, 0), (ACK, 5, 0)]);
}

/// The responder acknowledges a fill once it has received the object's DATA datagrams of the fill's own
/// sequence: DATA datagrams of an earlier sequence on the slot count for nothing. Neither does a DATA
/// datagram of the fill's slot, word, sequence, place and length that names other object bytes, one byte
/// more: the fill counts no place and is not acknowledged, and the datagram of the fill's own object bytes
/// at that place then counts.
#[test]
fn the_responder_counts_the_data_datagrams_of_the_fill_s_own_sequence() {
    let ((mut near, mut far), probes) = ends();
    bare(&mut near, (FILL, 0, 2), (8240, 0));
    far.answer();
    assert_eq!(*probes[1].sent.borrow(), [HEADER_LEN], "the reply");
    bare(&mut near, (DATA, 0, 1), (8240, 0));
    bare(&mut near, (DATA, 0, 1), (8240, 1));
    far.answer();
    assert_eq!(
        probes[1].sent.borrow().len(),
        1,
        "two datagrams of a fill before"
    );
    bare(&mut near, (DATA, 0, 2), (8241, 0));
    far.answer();
    let fill = &far.slots[0];
    assert_eq!(
        (fill.awaited, fill.seen, probes[1].sent.borrow().len()),
        (2, 0, 1),
        "a datagram of other object bytes at the place's length"
    );
    bare(&mut near, (DATA, 0, 2), (8240, 0));
    far.answer();
    assert_eq!(probes[1].sent.borrow().len(), 1, "one of its two datagrams");
    bare(&mut near, (DATA, 0, 2), (8240, 1));
    far.answer();
    assert_eq!(
        *probes[1].sent.borrow(),
        [HEADER_LEN; 2],
        "the acknowledgment"
    );
}

/// EXCHANGE: the responder takes a request only as a pinger sends it: a header alone, under a sequence from one
/// to the rows of a run's five parts. A request with a byte behind its header, of sequence zero or of a sequence
/// above those rows moves nothing, and its slot then serves a pinger's first request. A request of sequence
/// zero is refused by its form and not as a stale one: on slot 5 it stands under a pinger's word that the
/// idle slot does not hold, which is no older than anything the slot took, and it moves nothing; the same
/// request under sequence one is taken. The responder answers
/// under a header it writes: a request whose wire slot differs from its raw slot, with bytes set that the
/// transport reads for a source port, is answered under its raw slot alone, every other byte zero.
#[test]
fn the_responder_takes_a_request_of_a_pinger_s_form_alone_and_answers_under_its_own_header() {
    let ((mut near, mut far), probes) = ends();
    let most = 5 * PART_ROWS as u32;
    let other = 0x0000_0007_0000_0005;
    sized(&mut near, (HIT, 0, 5), (8240, 0), 1);
    sized(&mut near, (FILL, 1, 5), (8240, 0), 1);
    bare(&mut near, (HIT, 2, 0), (8240, 0));
    bare(&mut near, (HIT, 3, most + 1), (8240, 0));
    bare(&mut near, (FILL, 4, u32::MAX), (8240, 0));
    hands(&mut near, (HIT, 5, 0, 8076), other, (0, [0; COUNTERS]), 0);
    far.answer();
    assert!(probes[1].sent.borrow().is_empty() && far.sending.is_empty());
    let untouched = |slot: &super::Slot| (slot.sequence, slot.awaits, slot.total) == (0, 0, 0);
    assert!(far.slots[..6].iter().all(untouched));
    bare(&mut near, (HIT, 0, 1), (8076, 0));
    bare(&mut near, (HIT, 3, most), (8076, 0));
    bare(&mut near, (HIT, 4, 1), (8076, 0));
    hands(&mut near, (HIT, 5, 1, 8076), other, (0, [0; COUNTERS]), 0);
    far.answer();
    assert_eq!(
        *probes[1].stamps.borrow(),
        [(DATA, 0, 0), (DATA, 3, 0), (DATA, 4, 0), (DATA, 5, 0)],
        "a header alone under a pinger's first and last sequence"
    );
    assert_eq!((far.slots[5].pinger, far.slots[5].sequence), (other, 1));
    assert_eq!(taken(&mut near).len(), 4);
    // A request of slot 6 whose wire slot names slot 9, with the transport's kind and fragment index set and a
    // place: the answer's header is the responder's own. The probe of the responder's transport holds each
    // answer's wire slot to its raw slot.
    let mut header = [0; HEADER_LEN];
    stamp(&mut header, HIT, 6, 1, 8076);
    header[REQUEST_AT..REQUEST_AT + 2].copy_from_slice(&9_u16.to_be_bytes());
    (header[KIND_AT], header[INDEX_AT], header[PLACE]) = (7, 1, 5);
    header[PINGER_AT..PINGER_AT + 8].copy_from_slice(&0x1122_3344_5566_7788_u64.to_le_bytes());
    let crossed = Outgoing {
        peer: PeerId(0),
        header: &header,
        payload: [Payload::EMPTY; 2],
    };
    assert_eq!(near.link.under.send(&[crossed]), Ok(1));
    far.answer();
    let answered = Stamped {
        kind: DATA,
        slot: 6,
        sequence: 1,
        total: 8076,
        place: 0,
        pinger: 0x1122_3344_5566_7788,
    };
    assert_eq!(taken(&mut near), [answered]);
    let mut written = [0; HEADER_LEN];
    stamp(&mut written, DATA, 6, 1, 8076);
    written[PINGER_AT..PINGER_AT + 8].copy_from_slice(&0x1122_3344_5566_7788_u64.to_le_bytes());
    assert_eq!(far.slots[6].header, written, "the responder's own header");
    assert_eq!(far.slots[6].header[REQUEST_AT..REQUEST_AT + 2], [0, 6]);
}

/// EXCHANGE: an end counts the 64 DATA datagrams of the longest object, one bit a place. A hit of 524,288 bytes
/// whose last place arrives first and whose first place arrives twice stays in flight until the last of its 64
/// distinct places arrived, and the responder acknowledges a fill of that object at its 64th distinct place.
/// The responder counts a fill's DATA datagrams under the fill's pinger alone: the same places under another
/// pinger's word, at their lengths, bring no acknowledgment.
#[test]
fn an_end_counts_each_of_the_sixty_four_places_of_the_longest_object() {
    let total = 64 * 8192;
    let ((mut near, mut far), _probes) = ends_over(128);
    let mut pinger = Pinger::new(&mut near, vec![total], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit of 64 datagrams");
    for place in [63, 0, 0].into_iter().chain(1..62) {
        bare(&mut far, (DATA, 0, 1), (total, place));
    }
    for _ in 0..8 {
        pinger.receive(&clock);
    }
    let slot = pinger.end.slots[0];
    assert_eq!(
        (pinger.live, slot.awaited, slot.seen),
        (1, 1, !(1 << 62)),
        "every place but the 63rd"
    );
    bare(&mut far, (DATA, 0, 1), (total, 63));
    pinger.receive(&clock);
    assert_eq!(pinger.live, 1, "the last place a second time");
    bare(&mut far, (DATA, 0, 1), (total, 62));
    now.set(500);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us, pinger.rows[0].lost),
        (0, 500, false)
    );
    drop(pinger);
    // The responder, for a fill of a pinger named by a word: the places under another word first.
    let ((mut near, mut far), probes) = ends_over(128);
    let word = 0x0000_00a1_0000_00b2;
    near.name_pinger(word);
    let mut pinger = Pinger::new(&mut near, vec![total], storage(4));
    assert!(pinger.start(true, 0, &clock), "a fill of 64 datagrams");
    far.answer();
    assert_eq!(
        (far.slots[0].pinger, far.slots[0].awaited),
        (word, 64),
        "the fill's request, under its pinger's word"
    );
    drop(pinger);
    near.name_pinger(word + 1);
    let places = |near: &mut End<'static, 'static, Counted<LinkEnd<'static>>>,
                  far: &mut End<'static, 'static, Counted<LinkEnd<'static>>>| {
        for place in (0..64).rev() {
            let before = u32::from(place) * 8192;
            let mut header = near.slots[0].header;
            stamp(&mut header, DATA, 0, 1, total);
            header[PLACE] = place;
            let range = near.source.source(0..(total - before).min(8192) as usize);
            let datagram = Outgoing {
                peer: PeerId(0),
                header: &header,
                payload: [Payload::Retained(range.unwrap()), Payload::EMPTY],
            };
            assert_eq!(near.link.send(&[datagram]), Ok(1));
            far.answer();
        }
    };
    places(&mut near, &mut far);
    assert_eq!(
        (far.slots[0].awaited, far.slots[0].seen),
        (64, 0),
        "64 places under another pinger's word"
    );
    assert_eq!(*probes[1].stamps.borrow(), [(REPLY, 0, 0)]);
    near.name_pinger(word);
    places(&mut near, &mut far);
    assert_eq!(
        *probes[1].stamps.borrow(),
        [(REPLY, 0, 0), (ACK, 0, 0)],
        "one acknowledgment, at the 64th place of the fill's own pinger"
    );
}

/// EXCHANGE: the responder holds one exchange a slot. A second copy of the request it serves moves nothing: a
/// fill's request doubled between its DATA datagrams gets one reply and one acknowledgment, and a hit's request
/// doubled while its DATA datagrams leave sends them once. A request of another sequence replaces the slot's
/// run, also one sent in part. A request of no DATA datagram, or of more than one stripe, is dropped.
#[test]
fn the_responder_serves_a_doubled_request_once_and_drops_an_object_outside_one_stripe() {
    let ((mut near, mut far), probes) = ends_over(4);
    let sent = || std::mem::take(&mut *probes[1].stamps.borrow_mut());
    let drain = |near: &mut End<'static, 'static, Counted<LinkEnd<'static>>>| taken(near).len();
    bare(&mut near, (FILL, 0, 5), (8240, 0));
    far.answer();
    bare(&mut near, (DATA, 0, 5), (8240, 0));
    bare(&mut near, (FILL, 0, 5), (8240, 0));
    bare(&mut near, (DATA, 0, 5), (8240, 1));
    far.answer();
    assert_eq!(
        sent(),
        [(REPLY, 0, 0), (ACK, 0, 0)],
        "one reply, one acknowledgment"
    );
    assert_eq!(drain(&mut near), 2);
    // A hit of 30 DATA datagrams over a link that takes four a turn, its request doubled behind the first four.
    bare(&mut near, (HIT, 1, 6), (241_059, 0));
    far.answer();
    bare(&mut near, (HIT, 1, 6), (241_059, 0));
    far.answer();
    assert_eq!(sent().len(), 4, "the link held the first four");
    assert_eq!(drain(&mut near), 4);
    far.answer();
    let places: Vec<u8> = sent().iter().map(|sent| sent.2).collect();
    assert_eq!(places, [4, 5, 6, 7], "the run went on where it stood");
    // A request of another sequence replaces the run that stands at place 8.
    assert_eq!(drain(&mut near), 4);
    bare(&mut near, (HIT, 1, 7), (8240, 0));
    far.answer();
    assert_eq!(sent(), [(DATA, 1, 0), (DATA, 1, 1)]);
    assert!(far.sending.is_empty() && !far.slots[1].queued);
    assert_eq!(drain(&mut near), 2);
    for total in [0, 64 * 8192 + 1, u32::MAX] {
        bare(&mut near, (HIT, 2, 8), (total, 0));
        bare(&mut near, (FILL, 3, 9), (total, 0));
        far.answer();
    }
    assert!(sent().is_empty() && far.sending.is_empty());
    assert_eq!((far.slots[2].sequence, far.slots[3].awaits), (0, 0));
    // A request of no slot and a datagram one byte short of a header get no answer.
    bare(&mut near, (HIT, SLOTS, 9), (8240, 0));
    let short = Outgoing {
        peer: PeerId(0),
        header: &[0; HEADER_LEN - 1],
        payload: [Payload::EMPTY; 2],
    };
    assert_eq!(near.link.under.send(&[short]), Ok(1));
    far.answer();
    assert!(sent().is_empty() && far.sending.is_empty());
    bare(&mut near, (HIT, 2, 8), (64 * 8192, 0));
    far.answer();
    assert_eq!(
        (far.slots[2].out, sent().len()),
        (60, 4),
        "one stripe whole"
    );
}

/// The run refuses, before any datagram and any line, a class whose object is empty, above `u32` bytes or
/// longer than one stripe, and a tape with an empty section or a row of no class of the plan.
#[test]
fn the_run_refuses_an_object_of_no_datagram_and_a_tape_of_another_plan() {
    let ((mut pinger, _responder), probes) = ends();
    let sized = |object_bytes: Vec<u64>, metadata_bytes: Vec<u64>| Plan {
        object_bytes,
        metadata_bytes,
        ..plan()
    };
    let unloaded = Tape {
        load: Vec::new(),
        ..tape()
    };
    let unopened = Tape {
        open: Vec::new(),
        ..tape()
    };
    let unsaturated = Tape {
        saturation: Vec::new(),
        ..tape()
    };
    let class = "the tape holds an empty section or a row of no class of the plan";
    let object = "a class's object is empty or above u32 bytes";
    let stripe = "a class's object takes more than the 64 DATA datagrams of one stripe";
    for (plan, tape, reason) in [
        (sized(vec![524_289, 1, 1, 1], vec![0; 4]), tape(), stripe),
        (
            sized(vec![524_288, 1, 1, 1], vec![1, 0, 0, 0]),
            tape(),
            stripe,
        ),
        (sized(vec![0, 1, 1, 1], vec![0; 4]), tape(), object),
        (
            sized(vec![u64::from(u32::MAX), 1, 1, 1], vec![1; 4]),
            tape(),
            object,
        ),
        (sized(vec![u64::MAX, 1, 1, 1], vec![1; 4]), tape(), object),
        (sized(vec![8192], vec![48]), tape(), class),
        (plan(), unloaded, class),
        (plan(), unopened, class),
        (plan(), unsaturated, class),
    ] {
        let mut out = Vec::new();
        let refused = run(
            &mut pinger,
            (&plan, &tape, COMMIT),
            storage(8),
            &stepped(|_| {}),
            scripted,
            &mut out,
        );
        assert_eq!(refused.unwrap_err(), reason);
        assert_eq!(reserved(&plan, &tape).unwrap_err(), reason);
        assert!(out.is_empty() && probes[0].sent.borrow().is_empty());
    }
    let most = sized(vec![524_288 - 48, 1, 1, 1], vec![48, 0, 0, 0]);
    assert_eq!(totals(&most, &tape()), Ok(vec![524_288, 1, 1, 1]));
    assert_eq!((datagrams(524_288), STRIPE), (64, 64), "one stripe whole");
}

/// FLOW: an exchange takes the lowest free slot, so the exchanges in flight stand on the lowest slots whatever
/// the order in which earlier ones ended, and a request carries its slot where the transport reads a wire slot.
#[test]
fn an_exchange_takes_the_lowest_free_slot() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(16));
    let clock = stepped(|_| {});
    for _ in 0..5 {
        assert!(pinger.start(false, 0, &clock));
    }
    let mut answer = |slot: u32| bare(&mut far, (DATA, slot, slot + 1), (8076, 0));
    answer(1);
    answer(3);
    pinger.receive(&clock);
    let flying = |pinger: &Pinger<'_, '_, '_, _>| -> Vec<u32> {
        let held = |slot: &u32| pinger.end.slots[*slot as usize].awaits != 0;
        (0..SLOTS).filter(held).collect()
    };
    assert_eq!(
        flying(&pinger),
        [0, 2, 4],
        "the hits of slots 1 and 3 ended"
    );
    assert!(pinger.start(false, 0, &clock));
    assert_eq!(
        flying(&pinger),
        [0, 1, 2, 4],
        "slot 1, though slot 3 ended last"
    );
    assert_eq!(
        pinger.end.slots[1].header[REQUEST_AT..REQUEST_AT + 2],
        [0, 1]
    );
    assert!(pinger.start(false, 0, &clock));
    assert_eq!((flying(&pinger), pinger.used), (vec![0, 1, 2, 3, 4], 5));
}

/// FLOW: each part counts its taken slots anew, so a rate part at depth 1 behind an open part that held five
/// exchanges in flight runs on slot 0 alone, and one at depth 2 on the slots 0 and 1.
#[test]
fn a_rate_part_runs_on_the_slots_below_its_depth_whatever_ran_before() {
    let ((mut near, far), _probes) = ends();
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(64));
    pinger.open(5, &[row(0, 0, 0); 5], &clock).unwrap();
    assert_eq!(
        (pinger.used, pinger.rows.len()),
        (5, 5),
        "five hits sent together"
    );
    let section = [row(0, 0, 0)];
    for depth in [1, 2] {
        pinger.closed(&section, false, depth, 20_000, &clock);
        assert_eq!(pinger.used as usize, depth, "depth {depth}");
        assert!(pinger.rows.len() > depth && pinger.rows.iter().all(|row| !row.lost));
    }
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

/// A base that another account can write and that is not sticky is refused before any entry is made below it,
/// and the same directory closed to other accounts is taken. The case makes that base below its own directory,
/// which no other user can enter, and removes what it made by name: a directory that holds an entry the case
/// did not name is not removed, and that entry stays. Where the case's own directory stands directly below a
/// sticky directory that its group or others can write, the check takes the closed base only where `statx`
/// reports the mount IDs of those two and they name one mount.
#[test]
fn a_scratch_base_another_account_can_write_is_refused_before_any_entry_is_made() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("raw-wire-scratch");
    let shared = dir.join("shared");
    std::fs::create_dir(&shared).unwrap();
    let moded = |mode: u32| {
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    moded(0o777);
    let refused = std::panic::catch_unwind(|| scratch_below(&shared, "raw-wire-refused"));
    let refused = refused.unwrap_err().downcast::<String>().unwrap();
    let named = shared.display();
    assert_eq!(
        *refused,
        format!("the scratch base {named} is refused at {named}")
    );
    let entries = std::fs::read_dir(&shared).unwrap().count();
    assert_eq!(entries, 0, "no entry is made below the refused base");
    moded(0o700);
    let taken = scratch_below(&shared, "raw-wire-taken");
    assert_eq!(taken.parent(), Some(shared.as_path()));
    let kept = taken.join("kept");
    std::fs::write(&kept, "kept").unwrap();
    let refused = cleared(&[], &[&taken, &shared, &dir]).unwrap_err();
    assert_eq!(
        refused.kind(),
        std::io::ErrorKind::DirectoryNotEmpty,
        "{refused}"
    );
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "kept");
    cleared(&[&kept], &[&taken, &shared, &dir]).unwrap();
    assert!(dir.symlink_metadata().is_err());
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
    let relative = placed(Path::new("wire.samples"));
    assert_eq!(
        relative.unwrap_err(),
        "KESTRIKE_RAW_SAMPLES is no absolute path"
    );
    let passed = |_: &Path| Ok(());
    assert_eq!(
        placed_below(Path::new("wire.samples"), passed).unwrap_err(),
        "KESTRIKE_RAW_SAMPLES is no absolute path"
    );
    let dir = scratch("raw-wire-placed");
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
    for path in [held.join("wire.samples"), dir.join("s".repeat(300))] {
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
        placed(&shared.join("wire.samples")).unwrap_err(),
        shared_by(&shared)
    );
    assert_eq!(
        placed(&inner.join("wire.samples")).unwrap_err(),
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
    let dir = scratch("raw-wire-second");
    let refused = "KESTRIKE_RAW_SAMPLES ends in .pending, the suffix of the name the file holds until the case \
                   passed";
    let passed = |_: &Path| Ok(());
    let unreached = |parent: &Path| -> Result<(), PathBuf> {
        panic!("the directories' check is not reached: {parent:?}")
    };
    let failed = dir.join("wire.samples.pending");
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
    for path in [below.join("wire.samples"), dir.join("wire.pending.samples")] {
        let mut second = path.clone().into_os_string();
        second.push(".pending");
        let taken = placed_below(&path, passed);
        assert_eq!(taken, Ok(PathBuf::from(second)), "{path:?}");
    }
    cleared(&[&failed], &[&below, &dir]).unwrap();
}

/// A samples file takes its final name only behind a verdict that passed. The pinger writes the file under its
/// second name, the samples path with the suffix `.pending`. Behind a verdict that fails, by the run's own
/// refusal, by a recovery of the port or by a line that did not reach standard error, the case's last act
/// returns the refusal and touches nothing: the file keeps its second name and no entry stands at the samples
/// path. Behind a verdict that passed the file stands at the samples path with its bytes and no entry at the
/// second name. A further file whose verdict passed while an entry stands at the samples path takes no name
/// there: the link replaces nothing, the standing file keeps its bytes and the further file its second name.
#[test]
fn a_samples_file_takes_its_final_name_only_behind_a_verdict_that_passed() {
    use std::io::Write;
    let dir = scratch("raw-wire-named");
    let samples = dir.join("wire.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    assert_eq!(second, dir.join("wire.samples.pending"));
    let written = |lines: &[u8]| {
        let mut settled = Settled(std::io::BufWriter::new(created(&second).unwrap()));
        settled.write_all(lines).unwrap();
        settled.flush().unwrap();
    };
    let absent = |path: &std::path::Path| {
        let read = path.symlink_metadata();
        read.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    written(b"a run's lines\n");
    let last = || Ok(());
    let unwritten = || Err(std::io::Error::other("closed"));
    let filled = "the part hit filled the storage of its 8 rows";
    let failing = [
        verdict(Err(filled.to_owned()), 0, Ok(()), last),
        verdict(Ok(()), 1, Ok(()), last),
        verdict(Ok(()), 0, Ok(()), unwritten),
    ];
    for failed in failing {
        let reason = failed.clone().unwrap_err();
        assert_eq!(concluded(failed, &second, &samples), Err(reason));
        assert!(absent(&samples), "a run that failed has no file there");
        assert_eq!(std::fs::read(&second).unwrap(), b"a run's lines\n");
    }
    let passed = verdict(Ok(()), 0, Ok(()), last);
    assert_eq!(concluded(passed, &second, &samples), Ok(()));
    assert!(absent(&second), "the second name is removed");
    assert_eq!(std::fs::read(&samples).unwrap(), b"a run's lines\n");
    written(b"a further run's lines\n");
    let refused = concluded(Ok(()), &second, &samples).unwrap_err();
    let unnamed = "the samples file does not take its final name: ";
    assert!(refused.starts_with(unnamed), "{refused}");
    assert_eq!(
        std::fs::read(&samples).unwrap(),
        b"a run's lines\n",
        "the standing file keeps its bytes"
    );
    assert_eq!(std::fs::read(&second).unwrap(), b"a further run's lines\n");
    cleared(&[&samples, &second], &[&dir]).unwrap();
}

/// The directory of the samples path is opened ahead of the link that gives the file its final name: a
/// directory that is not opened ends the pinger's last act with the file under its second name, whole, and no
/// entry at the samples path. The directory here lets the running user enter it and make and remove its
/// entries and not read it, so its open fails where the link and the second name's removal pass. An open
/// behind the link and the removal that fails leaves the file under neither name. An account that opens a
/// directory without its read bit, as root does, has no such directory: the case then holds that the file
/// takes its final name and writes that the refusal did not run.
#[test]
fn a_samples_directory_that_is_not_opened_leaves_the_file_under_its_second_name() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("raw-wire-unopened");
    let closed = dir.join("closed");
    std::fs::create_dir(&closed).unwrap();
    let samples = closed.join("wire.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    let mut file = created(&second).unwrap();
    file.write_all(b"a run's lines\n").unwrap();
    drop(file);
    let moded = |mode: u32| {
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    moded(0o300);
    let unread = std::fs::File::open(&closed).is_err();
    let ended = concluded(Ok(()), &second, &samples);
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

/// A step that fails behind the link takes the final name back, and the refusal says whether it did. The
/// second name's removal is refused here, behind a link that was made: the final name is removed again, the
/// file stands whole under its second name, and the sentence says that the name is removed and its directory
/// synced. Where the final name's removal is refused as well, the name stands and the sentence says that it
/// may. Where the directory's sync behind that removal fails, the sentence says that the removal is not
/// settled. The removals are the case's own, which refuse an entry by its path, and so is the sync that
/// fails; the link, the directory's handle and its other syncs are the file system's.
#[test]
fn a_step_that_fails_behind_the_link_takes_the_final_name_back_and_says_whether_it_did() {
    use std::io::Write;
    use std::path::Path;
    let dir = scratch("raw-wire-settled");
    let samples = dir.join("wire.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    let mut file = created(&second).unwrap();
    file.write_all(b"a run's lines\n").unwrap();
    drop(file);
    let held = |name: &str| Err(std::io::Error::other(format!("the {name} name is held")));
    // The second name's removal is refused, and the final name is removed as the pinger removes it.
    let second_held = |entry: &Path| match entry == second {
        true => held("second"),
        false => std::fs::remove_file(entry),
    };
    let refused = named(&second, &samples, second_held, std::fs::File::sync_all).unwrap_err();
    assert_eq!(
        refused,
        "the samples file's final name is not settled: the second name is held; the name is removed again \
         and its directory synced"
    );
    let named_again = samples.symlink_metadata();
    assert!(
        named_again.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
        "the final name is taken back"
    );
    assert_eq!(
        std::fs::read(&second).unwrap(),
        b"a run's lines\n",
        "the file keeps its second name"
    );
    // The same with a sync of the directory that fails behind the final name's removal: the refusal says
    // that the removal is not settled.
    let unsynced = |_: &std::fs::File| Err(std::io::Error::other("the directory takes no sync"));
    let refused = named(&second, &samples, second_held, unsynced).unwrap_err();
    assert_eq!(
        refused,
        "the samples file's final name is not settled: the second name is held; the name may still stand, \
         since its removal is not settled either: the directory takes no sync"
    );
    // Both removals are refused: the link stands.
    let both_held = |entry: &Path| match entry == second {
        true => held("second"),
        false => held("final"),
    };
    let refused = named(&second, &samples, both_held, std::fs::File::sync_all).unwrap_err();
    assert_eq!(
        refused,
        "the samples file's final name is not settled: the second name is held; the name may still stand, \
         since its removal is not settled either: the final name is held"
    );
    assert_eq!(
        std::fs::read(&samples).unwrap(),
        b"a run's lines\n",
        "the final name stands"
    );
    assert_eq!(std::fs::read(&second).unwrap(), b"a run's lines\n");
    cleared(&[&samples, &second], &[&dir]).unwrap();
}

/// A sync that fails behind the second name's removal leaves the samples file under its final name, its one
/// name: a run that passed keeps its samples. The removal is the file system's, and the directory's sync is the
/// case's own, which fails. The refusal says that the file stands under that name alone with its directory
/// not synced, the file holds its bytes there, and its second name is gone. A step that took the final name
/// back there would remove the file's only name.
#[test]
fn a_sync_that_fails_behind_the_removal_keeps_the_samples_file_under_its_final_name() {
    use std::io::Write;
    let dir = scratch("raw-wire-unsynced");
    let samples = dir.join("wire.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    let mut file = created(&second).unwrap();
    file.write_all(b"a run's lines\n").unwrap();
    drop(file);
    let removed = |entry: &std::path::Path| std::fs::remove_file(entry);
    let unsynced = |_: &std::fs::File| Err(std::io::Error::other("the directory takes no sync"));
    let refused = named(&second, &samples, removed, unsynced).unwrap_err();
    assert_eq!(
        refused,
        "the samples file's final name is not settled: the directory takes no sync; the file stands under \
         that name alone, and its directory is not synced"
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
    let dir = scratch("raw-wire-gone");
    let samples = dir.join("wire.samples");
    let second = placed_below(&samples, |_| Ok(())).unwrap();
    let mut file = created(&second).unwrap();
    file.write_all(b"a run's lines\n").unwrap();
    drop(file);
    let gone = |entry: &std::path::Path| {
        std::fs::remove_file(entry)?;
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    };
    let settled = named(&second, &samples, gone, std::fs::File::sync_all);
    assert_eq!(settled, Ok(()));
    assert_eq!(std::fs::read(&samples).unwrap(), b"a run's lines\n");
    cleared(&[&samples], &[&dir]).unwrap();
}

/// The samples file's flush hands the buffered lines to the file and then syncs the file, and reports a sync that
/// fails. The file here is the writing end of a pipe, which takes the lines and takes no sync: the flush fails by
/// the sync's error, and the lines stand in the pipe. Over a file, the lines stand in the buffer until the flush.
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
    let dir = scratch("raw-wire-settled");
    let path = dir.join("wire.samples");
    let mut settled = Settled(std::io::BufWriter::new(created(&path).unwrap()));
    settled.write_all(b"a part's lines\n").unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"",
        "the lines stand in the buffer"
    );
    settled.flush().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"a part's lines\n");
    cleared(&[&path], &[&dir]).unwrap();
}

/// A sink that keeps what the run writes and, at each flush, the bytes it then holds and the clock reads made so
/// far, and that refuses a write once it holds `room` bytes.
struct Recorded<'r> {
    text: Vec<u8>,
    flushes: Vec<(usize, u64)>,
    reads: &'r Cell<u64>,
    room: usize,
}

impl std::io::Write for Recorded<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.text.len() + bytes.len() > self.room {
            return Err(std::io::Error::other("the sink is full"));
        }
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes.push((self.text.len(), self.reads.get()));
        Ok(())
    }
}

/// The run flushes its sink behind the header and behind each part's closing line, and reads the clock for the
/// next part's begin only behind that flush: read `n` of the clock returns `n` milliseconds, so the reads made at
/// a flush are the milliseconds of the open part's begin, and one fewer than those of a rate part's, ahead of
/// whose begin the pinger reads the clock once behind its ask. A sink that settles its bytes on a flush therefore
/// holds a part's lines before the next part is timed. A sink that takes no further byte ends the run with that
/// reason, inside the header, inside the open part and inside the first rate part, and the pinger sends no
/// request of a part behind the one whose lines were not written.
#[test]
fn the_run_flushes_each_part_ahead_of_the_next_part_s_begin_and_ends_at_a_write_that_fails() {
    let ((mut pinger, responder), probes) = ends();
    let responder = RefCell::new(responder);
    let reads = Cell::new(0_u64);
    let clock = || {
        responder.borrow_mut().answer();
        1000 * reads.replace(reads.get() + 1)
    };
    let mut out = Recorded {
        text: Vec::new(),
        flushes: Vec::new(),
        reads: &reads,
        room: usize::MAX,
    };
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    run(&mut pinger, inputs, rows, &clock, scripted, &mut out).unwrap();
    let text = String::from_utf8(out.text).unwrap();
    let written = parts(&text);
    // Where the header and each part end in the text, with the begin of the part behind each.
    let mut ends = vec![text.find('\n').unwrap() + 1];
    for part in &written {
        let closing = format!("{{\"part\":\"{}\",\"end_us\":{}", part.name, part.ended());
        let at = text.find(&closing).unwrap();
        ends.push(at + text[at..].find('\n').unwrap() + 1);
    }
    assert_eq!(ends[5], text.len());
    // The one clock read of the ask ahead of a rate part stands between the flush and the part's begin.
    let begins = written
        .iter()
        .map(|part| part.begin_us - 1000 * part.depth.min(1));
    let expected: Vec<(usize, u64)> = ends[..5].iter().copied().zip(begins).collect();
    let flushed: Vec<(usize, u64)> = out
        .flushes
        .iter()
        .map(|(bytes, reads)| (*bytes, reads * 1000))
        .collect();
    assert_eq!(flushed[..5], expected[..]);
    assert_eq!(flushed.len(), 6, "the header and five parts");
    assert_eq!(flushed[5].0, text.len());
    // A sink with room inside the header, inside the open part and inside the first rate part.
    let requests = |probe: &Probe| {
        let sent = probe.stamps.borrow();
        sent.iter()
            .filter(|sent| matches!(sent.0, HIT | HELD | FILL))
            .count()
    };
    let whole = requests(&probes[0]);
    let open = written[0].rows.len();
    for (room, sent) in [
        (ends[0] - 1, 0),
        (ends[1] - 1, open),
        (ends[2] - 1, open + written[1].rows.len()),
    ] {
        let ((mut pinger, responder), probes) = ends_over(64);
        let responder = RefCell::new(responder);
        let reads = Cell::new(0_u64);
        let clock = || {
            responder.borrow_mut().answer();
            1000 * reads.replace(reads.get() + 1)
        };
        let mut out = Recorded {
            text: Vec::new(),
            flushes: Vec::new(),
            reads: &reads,
            room,
        };
        let rows = reserved(&plan(), &tape()).unwrap();
        let ended = run(&mut pinger, inputs, rows, &clock, scripted, &mut out);
        assert_eq!(
            ended.unwrap_err(),
            "the samples file is not written: the sink is full",
            "room for {room} bytes"
        );
        assert!(out.text.len() <= room && text.as_bytes().starts_with(&out.text));
        assert_eq!(requests(&probes[0]), sent, "room for {room} bytes");
        assert!(sent < whole);
    }
}

/// A flush that fails ends the run with that error, though the sink took every byte: the header's flush, the
/// open part's and the first rate part's. The pinger sends no request of a part behind the one whose lines
/// were not flushed: none, the open part's eight, and those with the first rate part's. A run that passed
/// over a failed flush would time the next part while the lines before it were not settled.
#[test]
fn a_flush_that_fails_ends_the_run_and_the_pinger_sends_no_request_of_a_later_part() {
    let requests = |probe: &Probe| {
        let sent = probe.stamps.borrow();
        let requests = sent
            .iter()
            .filter(|sent| matches!(sent.0, HIT | HELD | FILL));
        requests.count()
    };
    let ran = |fails: usize| {
        let ((mut pinger, responder), probes) = ends_over(64);
        let responder = RefCell::new(responder);
        let reads = Cell::new(0_u64);
        let clock = || {
            responder.borrow_mut().answer();
            1000 * reads.replace(reads.get() + 1)
        };
        let mut out = Flushed {
            text: Vec::new(),
            flushes: Rc::default(),
            fails,
        };
        let rows = reserved(&plan(), &tape()).unwrap();
        let inputs = (&plan(), &tape(), COMMIT);
        let ended = run(&mut pinger, inputs, rows, &clock, scripted, &mut out);
        (ended, requests(&probes[0]))
    };
    let (whole, sent) = ran(usize::MAX);
    assert_eq!(whole, Ok(()));
    let unflushed = Err("the samples file is not written: the flush fails".to_owned());
    assert_eq!(ran(0), (unflushed.clone(), 0), "the header's flush");
    assert_eq!(ran(1), (unflushed.clone(), 8), "the open part's flush");
    let (ended, first) = ran(2);
    assert_eq!(ended, unflushed, "the first rate part's flush");
    assert!(8 < first && first < sent, "{first} of {sent} requests");
}

/// The samples file is created for its owner alone and only where no entry stands: a second creation and a link
/// at the path are refused and the link's target keeps its bytes. A commit is 40 lowercase hexadecimal digits.
#[test]
fn the_samples_file_is_created_new_and_the_commit_is_forty_hexadecimal_digits() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("raw-wire-samples");
    let path = dir.join("wire.samples");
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
        &COMMIT[1..],
        &format!("{COMMIT}0"),
        &COMMIT.to_uppercase(),
        &COMMIT.replace('0', "g"),
    ] {
        assert!(!hexadecimal(other, 40), "{other:?}");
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

/// RAW-NO-CACHE: the cases' file reaches the crate through its `use` items alone, which name the port cases'
/// bring-up with the rule it holds the pools' reports to, the dataplane it lends and the value under which an
/// owner case ignores SIGTERM outside its serving loop, the inventory's stations,
/// the private-directory check, the transport's datagram and packet types, the fragment length, the serving
/// time and the arena's buffer: no type of the cache's volume, storage, owner, client or session and no frame
/// check reads or writes a raw datagram.
#[test]
fn the_cases_file_names_no_type_of_the_cache() {
    let text = include_str!("raw_wire.rs");
    let named = "use crate::bind::private_state_dir;
use crate::native::{Dataplane, PacketMempool, stations};
use crate::net::REQUEST_AT;
use crate::net::datagram::{DatagramError, Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received};
use crate::net::ena_hardware_tests::{BATCH, CLIENT_PORT, IgnoredTerm, OWNER_PORT, PoolRule, Unexpected, mappings, peer, served_under};
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::packet::{PacketLease, PacketPool};
use crate::net::serving::Serving;
use crate::storage::{Buffer, PoolKind};
";
    assert_eq!(crate_uses(text), crate_uses(named));
    // Among its `use` items the file names, outside the crate, the standard library and `sha2` alone, which
    // digests the plan's text and the tape's; its code names `libc` by path, and by path the binding crate's
    // two constants of a patch set, which the header states.
    let outside = text.lines().filter(|line| {
        line.starts_with("use ")
            && !line.starts_with("use crate::")
            && !line.starts_with("use super::")
    });
    for line in outside {
        let named = line.starts_with("use std::") || line == "use sha2::{Digest, Sha256};";
        assert!(named, "raw_wire.rs names another crate: {line}");
    }
    // An item of the file's top level opens its line; an indented `use` is read as code.
    let code = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//") && !line.starts_with("use "));
    for line in code {
        let reaches = ["crate::", "super::", "::*"];
        assert!(
            !reaches.iter().any(|path| line.contains(path)),
            "raw_wire.rs reaches the crate outside its use items: {line}"
        );
    }
    for word in [
        "Volume", "Storage", "Owner", "Client", "Session", "frame::", "decode",
    ] {
        assert!(!text.contains(word), "raw_wire.rs names {word}");
    }
    assert!(text.contains("link.send") && text.contains("link.receive"));
}

/// A run whose transport started a recovery of its port is refused, with the count of them, one recovery as
/// much as two.
#[test]
fn a_run_with_a_recovery_of_the_port_is_refused() {
    assert_eq!(unrecovered(0), Ok(()));
    assert_eq!(
        unrecovered(1).unwrap_err(),
        "the transport started 1 recoveries of its port inside the run"
    );
    assert_eq!(
        unrecovered(2).unwrap_err(),
        "the transport started 2 recoveries of its port inside the run"
    );
}

/// A case's verdict behind its teardown: the run's own refusal first, then a recovery of the port, then a line
/// that did not reach standard error. The case's last line is written only where none of them stands, once, and
/// a last line that is not written fails the case as well.
#[test]
fn a_case_writes_its_last_line_only_behind_a_whole_run_with_no_recovery() {
    let calls = Cell::new(0);
    let last = || {
        calls.set(calls.get() + 1);
        Ok(())
    };
    let unwritten = || Err(std::io::Error::other("closed"));
    let filled = "the part hit filled the storage of its 8 rows".to_owned();
    let recovered = "the transport started 1 recoveries of its port inside the run";
    let untold = "a line of the case did not reach standard error: closed";
    assert_eq!(
        verdict(Err(filled.clone()), 0, Ok(()), last),
        Err(filled.clone())
    );
    assert_eq!(
        verdict(Err(filled.clone()), 1, unwritten(), last),
        Err(filled)
    );
    assert_eq!(verdict(Ok(()), 1, Ok(()), last).unwrap_err(), recovered);
    assert_eq!(
        verdict(Ok(()), 1, unwritten(), last).unwrap_err(),
        recovered
    );
    assert_eq!(verdict(Ok(()), 0, unwritten(), last).unwrap_err(), untold);
    assert_eq!(calls.get(), 0, "no last line behind a refusal");
    assert_eq!(verdict(Ok(()), 0, Ok(()), last), Ok(()));
    assert_eq!(calls.get(), 1, "the last line, once");
    assert_eq!(verdict(Ok(()), 0, Ok(()), unwritten).unwrap_err(), untold);
}

/// The rule a raw wire case's teardown holds its packet pools' ops reports to, beside the strict rule of the
/// other hardware cases. A payload pool that refused one take, under a transport that counts one datagram not
/// built, passes the raw wire's rule and fails the strict one, which passes reports with no refused take. The
/// raw wire's rule refuses, each by its pool's name, a stray buffer in any pool, a refused take of the header
/// pool and of the receive pool, and two refused takes of the payload pool against one datagram not built.
#[test]
fn a_raw_wire_teardown_accepts_payload_refusals_up_to_the_exhausted_count_and_no_other() {
    let clean = OpsReport {
        returned: 7,
        stray: 0,
        refused: 0,
    };
    let refused = |refused| OpsReport { refused, ..clean };
    let stray = OpsReport { stray: 1, ..clean };
    let wire = PoolRule::Pressure { exhausted: 1 };
    let pressed = [clean, refused(1), clean];
    assert_eq!(wire.check(pressed), Ok(()));
    assert_eq!(
        PoolRule::Strict.check(pressed).unwrap_err(),
        "the payload pool ends with OpsReport { returned: 7, stray: 0, refused: 1 }, where a teardown accepts \
         no stray buffer and at most 0 refused takes"
    );
    assert_eq!(PoolRule::Strict.check([clean; 3]), Ok(()));
    for (reports, pool, report, accepted) in [
        ([stray, clean, clean], "header", stray, 0),
        ([clean, stray, clean], "payload", stray, 1),
        ([clean, clean, stray], "receive", stray, 0),
        ([refused(1), clean, clean], "header", refused(1), 0),
        ([clean, clean, refused(1)], "receive", refused(1), 0),
        ([clean, refused(2), clean], "payload", refused(2), 1),
    ] {
        assert_eq!(
            wire.check(reports).unwrap_err(),
            format!(
                "the {pool} pool ends with {report:?}, where a teardown accepts no stray buffer and at \
                 most {accepted} refused takes"
            )
        );
    }
}

/// Holds `steps` to stand in `body` in their order, each found by its words at its first place.
fn ordered(body: &str, steps: &[&str]) {
    let places: Vec<usize> = steps
        .iter()
        .map(|step| {
            let place = body.find(step);
            place.unwrap_or_else(|| panic!("the body holds no {step}"))
        })
        .collect();
    assert!(places.is_sorted(), "{steps:?} stand at {places:?}");
}

/// The order of each hardware case's body, which only a run on the pair executes, read from the file's text:
/// the peer's stations are read ahead of the port's bring-up, the end hands over the counts of the datagrams
/// it dropped behind its last turn, the allowance counters behind the last turn are
/// read ahead of the port's hand-back and the pools' ops reports behind it, the closing lines are written,
/// the dropped datagrams' among them, ahead
/// of the body's end, which gives the bring-up the port with the rule of the transport's exhausted count for
/// its teardown, and the verdict stands behind the bring-up's return; each body hands its results to that
/// verdict in one line behind the pools' rule, the transport's resets and what the closing lines' writes
/// returned, and the pinger's what its run returned ahead of them, so a body that hands the verdict nothing
/// of its run, or its results ahead of the closing lines, fails; the responder's end is given the read of
/// its port ahead of the readiness line, so no ask meets an end without one; the pinger checks its samples path,
/// admits its inputs and draws its word ahead of the bring-up, creates the samples file under its second name
/// behind the port's start, hands its run the read of its port, writes its run's refusal ahead of the body's
/// end, names its last line once, in the statement of the closure it hands the verdict, and gives the file
/// its final name behind the verdict, as its last step.
#[test]
fn each_hardware_case_keeps_the_order_of_its_body() {
    let text = include_str!("raw_wire.rs");
    let (_, bodies) = text
        .split_once("\nfn the_owner_answers_prepared_datagrams() {")
        .unwrap();
    let (owner, client) = bodies
        .split_once("\nfn the_client_times_prepared_datagrams() {")
        .unwrap();
    let (client, _) = client
        .split_once("\n#[path = \"raw_wire_tests.rs\"]")
        .unwrap();
    // Each body hands its results to the verdict by the line `handed`, behind the pools' rule.
    let close = |handed: &'static str| {
        [
            "stations(&mappings, ",
            "served_under(",
            "let before = burst.port().allowances();",
            "End::new(burst, view,",
            "let (link, source, drops) = end.into_parts();",
            "let report = link.report();",
            "let after = link.port().allowances();",
            "let port = link.into_port();",
            "let ops = pools.map(PacketMempool::report);",
            "closing(&report, &before, &after, &ops, &drops)",
            "exhausted: report.exhausted,",
            handed,
            "(port, rule)",
            "closed.expect(",
            "verdict(",
        ]
    };
    ordered(owner, &close("closed = Some((report.resets, told));"));
    ordered(
        client,
        &close("closed = Some((written, report.resets, told));"),
    );
    ordered(
        owner,
        &[
            "served_under(",
            "end.count_by(|link| link.port().allowances());",
            "observe(format_args!(\"{READY}\"))",
            "end.answer();",
            "drop(serving);",
        ],
    );
    ordered(
        client,
        &[
            "placed(samples)",
            "entered(",
            "pinger_word()",
            "mappings();",
            "stations(&mappings, ",
            "served_under(",
            "end.name_pinger(word);",
            "created(&second)",
            "Settled(",
            "run(",
            "|link| link.port().allowances(),",
            "sync_all()",
            "the raw wire case ends: {reason}",
            "(port, rule)",
            "let last = || observe(format_args!(\"observe: raw-wire samples written\"));",
            "verdict(written, resets, told, last)",
            "concluded(ended, &second, samples)",
        ],
    );
    // The closure's statement stands in its place, and the last line's text stands nowhere else in the body:
    // a second write of it, ahead of the port's hand-back or behind it, is a second place.
    let named = client.matches("observe: raw-wire samples written").count();
    assert_eq!(named, 1, "the pinger's body names its last line once");
}

/// The text of the port's hardware cases, whose runner both raw wire cases start their port through.
const PORT_CASES: &str = include_str!("../ena_hardware_tests.rs");

/// The port cases' runner holds the pools' ops reports to the strict rule: `served` hands `served_under` its
/// body's port beside `PoolRule::Strict` and names no other rule, so a port case that leaves a buffer with a
/// pool fails. The raw wire cases alone hand the runner the rule of pressure, with their transport's count.
#[test]
fn the_port_cases_runner_holds_the_pools_to_the_strict_rule() {
    let (_, served) = PORT_CASES.split_once("\npub(super) fn served<C>(").unwrap();
    let (served, _) = served
        .split_once("\npub(super) fn served_under<C>(")
        .unwrap();
    let handed = "|dataplane, caller| (body(dataplane, caller), PoolRule::Strict),";
    assert!(served.contains(handed), "{served}");
    assert_eq!(served.matches("PoolRule::").count(), 1, "one rule is named");
}

/// The runner under a rule fails a case whose pools the rule refuses, with the rule's refusal, behind the
/// port's proven stop and ahead of the pools' release: in `served_under` the body's port is stopped, the
/// pools' reports are read behind that stop, the rule judges them, its refusal is the panic's text, and the
/// body hands the port back for the release only behind that. A runner that read the reports ahead of the
/// stop, or that handed the port back with a refused report, fails the case.
#[test]
fn the_runner_under_a_rule_panics_with_its_refusal_ahead_of_the_pools_release() {
    let (_, under) = PORT_CASES
        .split_once("\npub(super) fn served_under<C>(")
        .unwrap();
    let (under, _) = under.split_once("\n}\n").unwrap();
    ordered(
        under,
        &[
            "let (mut port, rule) = body(dataplane, &mut *stage.0);",
            "port.stop_once().expect(\"the port's DMA stop is proven\");",
            "let reports = pools.map(|pool| pool.report());",
            "if let Err(refusal) = rule.check(reports) {",
            "panic!(\"{refusal}\");",
            "(Returned::Port(port), ())",
        ],
    );
}

/// The environment value that makes a child case of this file the child of the case behind it: `ready` for
/// [`a_child_writes_the_readiness_line_and_waits`], `unwritable` for
/// [`a_child_s_line_fails_where_standard_error_takes_no_write`] and `closing` for
/// [`a_child_writes_the_closing_lines`].
const LINE_CHILD: &str = "KESTRIKE_RAW_WIRE_LINE_CHILD";

/// The line a launcher waits for, byte for byte.
const READY_LINE: &str = "observe: raw-wire responder ready\n";

/// The test harness of this executable on the one case `case` of this file, with [`LINE_CHILD`] set to `role`
/// and the harness's own options, its output captured. The child is spawned while no fixture or test
/// membership of the process lives, as the crate's children are.
fn harness(case: &str, role: &str) -> std::process::Command {
    let case = format!("net::host_pair_tests::raw_wire::tests::{case}");
    let mut harness = std::process::Command::new(std::env::current_exe().unwrap());
    harness.args([case.as_str(), "--exact", "--test-threads=1"]);
    harness
        .env(LINE_CHILD, role)
        .env_remove("RUST_TEST_NOCAPTURE");
    harness
}

/// Spawns `harness` as the crate's children are spawned.
fn spawned(harness: &mut std::process::Command) -> std::process::Child {
    let quiet = crate::bind::fixture::spawn_quiet();
    let child = harness.spawn();
    drop(quiet);
    child.unwrap()
}

/// Started by the case behind it, with [`LINE_CHILD`] set to `ready`: writes the readiness line as the responder
/// does, prints a line through the print macro and waits until its standard input ends. In any other run it
/// does nothing.
#[test]
fn a_child_writes_the_readiness_line_and_waits() {
    if std::env::var(LINE_CHILD).as_deref() != Ok("ready") {
        return;
    }
    observe(format_args!("{READY}")).unwrap();
    eprintln!("a line the harness holds back");
    let mut rest = String::new();
    std::io::stdin().read_line(&mut rest).unwrap();
}

/// A case's line reaches standard error past the harness's capture, while the case runs: a harness started with
/// its own options, on a case that writes the readiness line as the responder does and then waits, shows that
/// line alone on its standard error with the case still running, and nothing the case prints through the print
/// macro though the case passes. The line is the launcher's, byte for byte.
#[test]
fn a_case_s_line_reaches_standard_error_while_the_case_runs_under_the_harness_s_capture() {
    use std::io::{BufRead, BufReader, Read};
    use std::process::Stdio;
    let mut harness = harness("a_child_writes_the_readiness_line_and_waits", "ready");
    harness.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = spawned(harness.stderr(Stdio::piped()));
    let mut said = BufReader::new(child.stderr.take().unwrap());
    let (lines, told) = std::sync::mpsc::channel();
    // The reader hands over the first line as it arrives and returns what follows it once the stream ends.
    let reader = std::thread::spawn(move || {
        let (mut first, mut rest) = (String::new(), String::new());
        said.read_line(&mut first).unwrap();
        lines.send(first).unwrap();
        said.read_to_string(&mut rest).unwrap();
        rest
    });
    // A harness that held the line back would show none while its case waits: the bound ends that wait.
    let first = told.recv_timeout(std::time::Duration::from_secs(60));
    let running = child.try_wait().unwrap().is_none();
    drop(child.stdin.take());
    let mut printed = String::new();
    let mut out = child.stdout.take().unwrap();
    out.read_to_string(&mut printed).unwrap();
    let status = child.wait().unwrap();
    let rest = reader.join().unwrap();
    assert_eq!(first.as_deref(), Ok(READY_LINE), "the first line");
    assert_eq!(format!("{READY}\n"), READY_LINE);
    assert!(running, "the case still ran when its line stood");
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{status:?}\n{printed}");
    assert_eq!(rest, "", "the harness's standard error behind the line");
}

/// Started by the case behind it, with [`LINE_CHILD`] set to `unwritable` and a standard error that takes no
/// write: the line's write fails. In any other run it does nothing.
#[test]
fn a_child_s_line_fails_where_standard_error_takes_no_write() {
    if std::env::var(LINE_CHILD).as_deref() != Ok("unwritable") {
        return;
    }
    let unwritten = observe(format_args!("{READY}"));
    assert!(unwritten.is_err(), "the line was reported as written");
}

/// A line that does not reach standard error fails its write: under a standard error opened for reading alone,
/// which takes no write, the child's line returns an error, where the standard library's own handle reports
/// such a write as done and the responder would serve a launcher that never read its readiness line.
#[test]
fn a_line_that_standard_error_does_not_take_fails_its_write() {
    use std::process::Stdio;
    let mut harness = harness(
        "a_child_s_line_fails_where_standard_error_takes_no_write",
        "unwritable",
    );
    let unwritable = std::fs::File::open("/dev/null").unwrap();
    harness.stdin(Stdio::null()).stdout(Stdio::piped());
    let child = spawned(harness.stderr(unwritable));
    let ended = child.wait_with_output().unwrap();
    let printed = String::from_utf8_lossy(&ended.stdout);
    let passed = ended.status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{:?}\n{printed}", ended.status);
}

/// A request whose post the transport left uncertain counts as taken and opens its row, and the transport takes
/// nothing of the batch that the same turn offers behind it. The flush that meets that answer runs the
/// transport's own turn before the next send: the queued DATA datagrams of a fill in flight leave on a later
/// turn's flush, the request's exchange runs to its end and no row is lost.
#[test]
fn a_request_the_transport_left_uncertain_is_followed_by_the_transport_s_turn() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let armed = Cell::new(false);
    let clock = stepped(|_| {
        // The first fill's acknowledgment is the pinger's third datagram: the second fill's DATA datagrams
        // stand queued then, and the next send is the request that takes the freed slot.
        if probes[0].received.get() == 3 && !armed.replace(true) {
            probes[0].uncertain.set(1);
        }
        far.borrow_mut().answer();
    });
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(64));
    pinger.closed(&[row(0, 0, 0)], true, 2, 200_000, &clock);
    assert!(armed.get(), "the post was left uncertain once");
    assert_eq!(
        (probes[0].due.get(), probes[0].uncertain.get()),
        (1, 0),
        "the turn's batch met a transport whose recovery was due, and a reclaim settled the post"
    );
    assert!(pinger.rows.len() > 2 && pinger.rows.iter().all(|row| !row.lost));
    // The request of the uncertain post opened its row and took its sequence: each request the transport
    // took is one row.
    let sent = probes[0].stamps.borrow();
    let requests = sent.iter().filter(|sent| sent.0 == FILL).count();
    let rows = pinger.rows.len();
    assert_eq!((requests, pinger.sequence as usize), (rows, rows));
}

/// A request offered behind a post the transport left uncertain, in the same turn, is not taken: the transport
/// answers that its recovery is due, its own turn follows at once, and the request opens no row and takes no
/// sequence. The first request meets the uncertain post and counts as taken. The second start of the turn meets
/// the answer and returns `false`, with the sequence, the rows, the lowest free slot and the exchanges in flight
/// as the first start left them, and the start's own reclaim has settled the post ahead of any receive. In a
/// part the request so declined starts on a later turn and no row is lost. The case rejects a start that runs
/// the transport's turn on that answer and returns `true` with no row opened: a closed part starts the same row
/// again at once, and an open part steps past it, so a row of the tape is never sent.
#[test]
fn a_request_offered_behind_an_uncertain_post_starts_on_a_later_turn() {
    {
        let ((mut near, _far), probes) = ends();
        let clock = stepped(|_| ());
        let mut pinger = Pinger::new(&mut near, vec![241_059], storage(64));
        probes[0].uncertain.set(1);
        assert!(
            pinger.start(true, 0, &clock),
            "the request of the uncertain post counts as taken"
        );
        let stood = (
            pinger.sequence,
            pinger.rows.len(),
            pinger.free.peek().map(|slot| slot.0),
            pinger.live,
        );
        let second = pinger.start(true, 0, &clock);
        let stands = (
            pinger.sequence,
            pinger.rows.len(),
            pinger.free.peek().map(|slot| slot.0),
            pinger.live,
        );
        assert_eq!(
            (second, stands),
            (false, stood),
            "the second start declines: its sequence, rows, lowest free slot and exchanges in flight stand"
        );
        assert_eq!(
            stood,
            (1, 1, Some(1), 1),
            "the first start alone opened a row"
        );
        assert_eq!(
            (probes[0].due.get(), probes[0].uncertain.get()),
            (1, 0),
            "the start met a transport whose recovery was due, and its own reclaim settled the post"
        );
    }
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(64));
    probes[0].uncertain.set(1);
    pinger.closed(&[row(0, 0, 0)], true, 2, 200_000, &clock);
    assert_eq!(
        (probes[0].due.get(), probes[0].uncertain.get()),
        (1, 0),
        "the turn's second request met a transport whose recovery was due, and a reclaim settled the post"
    );
    assert!(pinger.rows.len() > 2 && pinger.rows.iter().all(|row| !row.lost));
    // The request that met the answer opened no row and took no sequence: each request the transport took
    // is one row.
    let sent = probes[0].stamps.borrow();
    let requests = sent.iter().filter(|sent| sent.0 == FILL).count();
    let rows = pinger.rows.len();
    assert_eq!((requests, pinger.sequence as usize), (rows, rows));
}

/// The test transport's uncertain post is a datagram the link under it took, as the product's is one its device
/// may hold. An armed injection stays armed across an offer of which the link takes nothing and across an empty
/// offer, and a send behind either is not answered as recovery due: the one datagram the link takes poisons the
/// transport, and nothing else does. The link holds one datagram a direction and the far end takes no turn, so
/// it is full behind the first request. The case rejects a double that poisons itself on an offer its link did
/// not take, a state the product's uncertain post cannot reach.
#[test]
fn the_test_transport_s_uncertain_post_is_a_datagram_its_link_took() {
    let ((mut near, mut far), probes) = ends_over(1);
    bare(&mut near, (HIT, 0, 1), (8076, 0));
    probes[0].uncertain.set(1);
    let mut header = [0; HEADER_LEN];
    stamp(&mut header, HIT, 1, 2, 8076);
    let request = Outgoing {
        peer: PeerId(0),
        header: &header,
        payload: [Payload::EMPTY; 2],
    };
    assert_eq!(
        near.link.send(&[request]),
        Ok(0),
        "the full link takes none"
    );
    let armed = probes[0].uncertain.get();
    assert_eq!(
        (armed, near.link.send(&[request]), probes[0].due.get()),
        (1, Ok(0), 0),
        "the injection is still armed, and a further send is not answered as recovery due"
    );
    assert_eq!(
        (near.link.send(&[]), probes[0].uncertain.get()),
        (Ok(0), 1),
        "an empty offer leaves it armed as well"
    );
    // The far end takes the first request off the link: the next offer's one datagram is the uncertain post.
    assert_eq!(taken(&mut far).len(), 1);
    assert_eq!(near.link.send(&[request]), Ok(1));
    assert_eq!(
        (near.link.send(&[request]), probes[0].uncertain.get()),
        (Err(DatagramError::RecoveryDue), 2),
        "the datagram the link took poisons the transport"
    );
    near.link.reclaim();
    assert_eq!((probes[0].due.get(), probes[0].uncertain.get()), (1, 0));
}

/// SPAN: a fill whose queued DATA datagrams the next batch would offer is ended as lost ahead of that batch once
/// it stands a second behind its send, on a turn whose loss scan did not read its slot as well, and no further
/// datagram of it leaves. A younger fill queued behind it keeps its run, which leaves whole and in order, and
/// the freed slot's next fill stands behind that run in the sending order.
#[test]
fn a_fill_a_second_behind_its_send_is_lost_ahead_of_the_batch_that_would_send_its_data() {
    let ((mut near, mut far), probes) = ends_over(128);
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(8));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(true, 0, &clock), "a fill sent at 0, on slot 0");
    now.set(600_000);
    assert!(
        pinger.start(true, 0, &clock),
        "a fill sent at 600,000, on slot 1"
    );
    bare(&mut far, (REPLY, 0, 1), (241_059, 0));
    bare(&mut far, (REPLY, 1, 2), (241_059, 0));
    pinger.receive(&clock);
    assert_eq!(pinger.end.sending, [0, 1]);
    // The wire slot and the place of each DATA datagram the pinger's transport took since the last reading.
    let data = || -> Vec<(u16, u8)> {
        let mut sent = probes[0].stamps.borrow_mut();
        let data = sent.iter().filter(|sent| sent.0 == DATA);
        let data = data.map(|sent| (sent.1, sent.2)).collect();
        sent.clear();
        data
    };
    pinger.flush(999_999);
    let first: Vec<(u16, u8)> = (0..8).map(|place| (0, place)).collect();
    assert_eq!(
        data(),
        first,
        "the older fill's first eight, a microsecond short of its second"
    );
    pinger.flush(1_000_000);
    assert_eq!(
        (pinger.rows[0].span_us, pinger.rows[0].lost, pinger.live),
        (1_000_000, true, 1),
        "lost at the turn that would have sent its next datagrams"
    );
    let second: Vec<(u16, u8)> = (0..8).map(|place| (1, place)).collect();
    assert_eq!(
        data(),
        second,
        "the batch holds the younger fill's datagrams alone"
    );
    assert_eq!(pinger.end.sending, [1]);
    assert!(!pinger.end.slots[0].queued && pinger.end.slots[0].out == 0);
    now.set(1_000_000);
    assert!(
        pinger.start(true, 0, &clock),
        "a third fill, on the freed slot 0"
    );
    bare(&mut far, (REPLY, 0, 3), (241_059, 0));
    pinger.receive(&clock);
    assert_eq!(pinger.end.sending, [1, 0], "behind the younger fill's run");
    for _ in 0..7 {
        pinger.flush(1_000_000);
    }
    let younger = (8..30).map(|place| (1, place));
    let rest: Vec<(u16, u8)> = younger.chain((0..30).map(|place| (0, place))).collect();
    assert_eq!(data(), rest, "each run whole and in order");
    bare(&mut far, (ACK, 1, 2), (241_059, 0));
    bare(&mut far, (ACK, 0, 3), (241_059, 0));
    pinger.receive(&clock);
    let lost: Vec<bool> = pinger.rows.iter().map(|row| row.lost).collect();
    assert_eq!((lost, pinger.live), (vec![true, false, false], 0));
}

/// SPAN and PREPARED: a part runs inside the memory that stood before it. Over the in-memory link, whose own
/// work is not counted, two rate parts at depth 2, of hits and of fills of a one-datagram and a thirty-datagram
/// object, with sends the link takes in part, allocate nothing on either end. The hits are held exchanges,
/// their receipts among the part's datagrams, and the responder's transport takes three datagrams of each of
/// its first eight batches, so the first receipt names three.
#[test]
fn a_part_allocates_nothing_on_either_end() {
    let ((mut near, far), probes) = ends_over(16);
    for probe in &probes {
        probe.sent.borrow_mut().reserve(1 << 16);
        probe.stamps.borrow_mut().reserve(1 << 16);
    }
    probes[1].caps.borrow_mut().extend([3; 8]);
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8076], storage(256));
    let section = [row(0, 0, 0), row(0, 1, 1)];
    let before = crate::instrument::allocations();
    pinger.closed(&section, false, 2, 60_000, &clock);
    let hits = pinger.rows.len();
    let whole = pinger.rows.iter().all(|row| !row.lost);
    pinger.closed(&section, true, 2, 60_000, &clock);
    let allocated = crate::instrument::allocations() - before;
    assert_eq!(allocated, 0, "allocations inside the two parts");
    assert!(hits > 2 && whole, "{hits} hits");
    assert!(pinger.rows.len() > 2 && pinger.rows.iter().all(|row| !row.lost));
    let short = probes.iter().any(|probe| probe.sent.borrow().len() > 64);
    assert!(short, "more datagrams than the link holds at once");
    assert!(probes[1].caps.borrow().is_empty(), "eight capped batches");
    let sent = probes[0].stamps.borrow();
    let first = sent.iter().find(|sent| sent.0 == RECEIPT);
    assert_eq!(first, Some(&(RECEIPT, 0, 3)), "the first window, three");
    assert_eq!(took_of(&probes[0], HIT), 0, "each hit a held exchange");
}

/// SPAN and EXCHANGE: a fill whose reply arrives a second behind its send is lost at the reply and sends no
/// DATA datagram. A fill lost with part of its DATA datagrams sent leaves the sending order with its slot, and
/// sends no further one.
#[test]
fn a_lost_fill_sends_no_further_data_datagram() {
    let ((mut near, mut far), probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(true, 0, &clock), "a fill sent at 0");
    bare(&mut far, (REPLY, 0, 1), (241_059, 0));
    now.set(LOST_US);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us, pinger.rows[0].lost),
        (0, 1_000_000, true),
        "lost at the reply that arrived at the second"
    );
    pinger.end.flush();
    assert_eq!(*probes[0].sent.borrow(), [HEADER_LEN], "the request alone");
    assert!(pinger.start(true, 0, &clock), "a second fill, on slot 0");
    bare(&mut far, (REPLY, 0, 2), (241_059, 0));
    pinger.receive(&clock);
    pinger.end.flush();
    assert_eq!(probes[0].sent.borrow().len(), 10, "eight of its 30");
    pinger.expire(2 * LOST_US);
    assert!(pinger.rows[1].lost && pinger.live == 0);
    assert!(pinger.end.sending.is_empty() && !pinger.end.slots[0].queued);
    pinger.end.flush();
    assert_eq!(probes[0].sent.borrow().len(), 10, "and no further one");
}

/// The rows' storage is reserved ahead of the run, the rows of `saturation_s` at 300,000 a second for the
/// fixture plan. The run refuses, ahead of any line, a storage shorter than the open part, and refuses a rate
/// part that filled its storage.
#[test]
fn the_rows_storage_is_reserved_ahead_of_the_run_and_bounds_each_part() {
    let rows = reserved(&plan(), &tape()).unwrap();
    assert_eq!(rows.len(), 300_000, "each row touched");
    // The reserve follows `saturation_s` and not `steady_s`, whichever is the longer.
    let spans = |steady_s: u64, saturation_s: u64| Plan {
        steady_s,
        saturation_s,
        ..plan()
    };
    assert_eq!(reserved(&spans(1, 3), &tape()).unwrap().len(), 900_000);
    assert_eq!(reserved(&spans(3, 1), &tape()).unwrap().len(), 300_000);
    let ((mut pinger, responder), probes) = ends();
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let short = run(
        &mut pinger,
        inputs,
        storage(7),
        &stepped(|_| {}),
        scripted,
        &mut out,
    );
    assert_eq!(
        short.unwrap_err(),
        "the storage of 7 rows is shorter than the open part"
    );
    assert!(out.is_empty() && probes[0].sent.borrow().is_empty());
    let responder = RefCell::new(responder);
    let clock = stepped(|_| responder.borrow_mut().answer());
    let filled = run(&mut pinger, inputs, storage(8), &clock, scripted, &mut out);
    assert_eq!(
        filled.unwrap_err(),
        "the part hit-1 filled the storage of its 8 rows"
    );
    assert_eq!(
        took_of(&probes[0], ASK),
        1,
        "the refused part asks ahead of it and not behind"
    );
    // The refused part wrote no line: the text holds the header and the open part alone, closed.
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines.len(),
        11,
        "the header, the open part's two lines and its eight rows"
    );
    assert_eq!(lines[0], header(PLAN_SHA256, TAPE_SHA256));
    assert!(lines[1].starts_with("{\"part\":\"open\",\"depth\":0,"));
    assert!(lines[10].starts_with("{\"part\":\"open\",\"end_us\":"));
    assert!(!text.contains("hit-1") && text.ends_with('\n'));
}

/// SPAN: a row's span runs from its send on. A hit whose last datagram is received at the clock read of its
/// send is a row `ok` of span zero. A hit whose last datagram is received at a clock read below its send, which
/// a clock that only rises does not give, is no row of span zero: it marks its part on the pinger. A run
/// holds each clock read to the read before it, so its pinger ends no row below its send: the run refuses the
/// part in which a read fell, once it ended, with none of its rows written.
#[test]
fn a_row_that_ends_at_a_clock_read_below_its_send_ends_the_run_with_its_part() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(8));
    let now = Cell::new(1000);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit sent at 1,000");
    bare(&mut far, (DATA, 0, 1), (8076, 0));
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[0].span_us, pinger.rows[0].lost, pinger.live),
        (0, false, 0),
        "an end at the send's own read"
    );
    assert!(!pinger.outlasted);
    assert!(pinger.start(false, 0, &clock), "a second hit sent at 1,000");
    bare(&mut far, (DATA, 0, 2), (8076, 0));
    now.set(999);
    pinger.receive(&clock);
    assert_eq!(pinger.live, 0, "the exchange ended");
    assert!(pinger.outlasted, "a clock read below the send is no span");
    drop(pinger);
    // A run whose clock reads below the open part's begin from its fourth read to its eleventh, behind the send
    // of the part's first request at its third: each of those reads counts as the third, the part ends at the
    // turn that finds the fall, ahead of the clock's rise, and the run is refused for the read that fell, with
    // the header alone written.
    let ((mut pinger, responder), _probes) = ends();
    let responder = RefCell::new(responder);
    let reads = Cell::new(0_u64);
    let clock = || {
        responder.borrow_mut().answer();
        match reads.replace(reads.get() + 1) {
            read @ 0..=2 => 5000 + read * 1000,
            read @ 3..=10 => 4000 + read,
            read => 10_000 + read * 1000,
        }
    };
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    let ended = run(&mut pinger, inputs, rows, &clock, scripted, &mut out);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part open or ahead of it"
    );
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text, header(PLAN_SHA256, TAPE_SHA256) + "\n");
}

/// Whether the pinger of `probe`'s end has sent a request of a rate part: a hit behind its first ask.
fn rated(probe: &Probe) -> bool {
    let stamps = probe.stamps.borrow();
    let asked = stamps.iter().position(|stamp| stamp.0 == ASK);
    asked.is_some_and(|at| {
        let behind = &stamps[at..];
        behind.iter().any(|stamp| matches!(stamp.0, HIT | HELD))
    })
}

/// SPAN: the clock's guard holds the reads of a rate part as it holds the open part's. The run's clock rises a
/// millisecond a read, against a responder that answers, through the open part and the opening ask of the
/// part `hit-1`. The reads behind the send of that part's first request stand at zero, below the part's
/// begin, three of them before the clock would rise again. The part ends at the first turn that finds the
/// fall, two of those reads in, the turn's and the part's end, and the run ends with that part's name,
/// whatever the clock reads behind it, the open part's ten lines written and no line of `hit-1`. A rate
/// loop that
/// took a turn's read below its begin would count the part's time from the later read to the earlier one.
#[test]
fn a_clock_read_below_the_read_before_it_in_a_rate_part_ends_the_run_with_that_part() {
    let ((mut pinger, responder), probes) = ends();
    let responder = RefCell::new(responder);
    let (reads, low) = (Cell::new(0_u64), Cell::new(0));
    let clock = || {
        responder.borrow_mut().answer();
        let read = reads.replace(reads.get() + 1) * 1000;
        if rated(&probes[0]) && low.get() < 3 {
            low.set(low.get() + 1);
            return 0;
        }
        read
    };
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    let ended = run(&mut pinger, inputs, rows, &clock, scripted, &mut out);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part hit-1 or ahead of it"
    );
    assert_eq!(low.get(), 2, "two reads fell");
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.lines().count(), 11, "the header and the open part");
    assert!(!text.contains("hit-1") && text.ends_with('\n'));
}

/// The clock reads a run makes at the most from a read that fell on, in the cases of a clock that stays
/// below its old mark.
const SUNK_READS: u64 = 64;

/// Whether the pinger of `probe`'s end has sent a request of any part.
fn requested(probe: &Probe) -> bool {
    let stamps = probe.stamps.borrow();
    stamps
        .iter()
        .any(|stamp| matches!(stamp.0, HIT | HELD | FILL))
}

/// Runs the fixture's tape by the fixture's plan from a pinger against a responder, under a clock that rises
/// a millisecond a read until `begun` holds of the pinger's probe and, from its first read behind that on,
/// ticks a microsecond a read from one: it falls and goes on far below its old mark for the rest of the run.
/// The responder takes a turn ahead of each read, and ahead of none from the fall on where `silent` is set,
/// so the exchange in flight at the fall never completes. Returns the run's end, the samples it wrote, and
/// the clock reads the run made and the datagrams its pinger received from the read that fell on, with no
/// slot of the pinger's end left with a datagram to await and none left in its sending order.
///
/// # Panics
///
/// When the pinger sends a datagram behind the read that fell, when the run reads its clock
/// [`SUNK_READS`] times from that read on, so a run that goes on by a value the fall froze fails here and
/// does not run on, and when the run returns with an exchange still in flight or a datagram still queued.
fn sunk(begun: fn(&Probe) -> bool, silent: bool) -> (Result<(), String>, String, [u64; 2]) {
    let ((mut pinger, responder), probes) = ends();
    let responder = RefCell::new(responder);
    let (reads, low) = (Cell::new(0_u64), Cell::new(0_u64));
    // The datagrams the pinger had sent and received at the read that fell.
    let stood = Cell::new((0, 0));
    let clock = || {
        let fell = low.get() > 0 || begun(&probes[0]);
        if !(fell && silent) {
            responder.borrow_mut().answer();
        }
        if !fell {
            return reads.replace(reads.get() + 1) * 1000;
        }
        let sent = probes[0].stamps.borrow().len();
        if low.get() == 0 {
            stood.set((sent, probes[0].received.get()));
        }
        assert_eq!(
            sent,
            stood.get().0,
            "the pinger sent a datagram behind the read that fell"
        );
        low.set(low.get() + 1);
        assert!(
            low.get() < SUNK_READS,
            "the run read its clock {SUNK_READS} times from the read that fell on"
        );
        low.get()
    };
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    let ended = run(&mut pinger, inputs, rows, &clock, scripted, &mut out);
    let (sent, received) = stood.get();
    assert!(low.get() > 0, "a read fell");
    assert_eq!(
        probes[0].stamps.borrow().len(),
        sent,
        "no datagram behind the read that fell"
    );
    let waits = pinger.slots.iter().any(|run| run.awaits != 0);
    assert!(
        !waits && pinger.sending.is_empty(),
        "an exchange is in flight or a datagram queued behind the run"
    );
    let drained = (probes[0].received.get() - received) as u64;
    (ended, String::from_utf8(out).unwrap(), [low.get(), drained])
}

/// SPAN: a rate part in which a clock read fell starts nothing more, whatever is left of its time, and ends
/// at the turn that finds the fall. The clock falls behind the first request of the part `hit-1` and ticks
/// on far below its old mark: by the value the run holds its reads to, the part's second never passes. The
/// part ends at its next turn: the hit in flight ends as lost, the pinger sends nothing more and drains the
/// eight DATA datagrams of one window that the responder had sent for the held hit, and the run ends with
/// the fall's sentence and that part's name, two clock reads from the read that fell: the turn's and the
/// part's end. The samples hold the header and the open part. A part that went on by the held reads would
/// start its next hit behind the first, turn after turn, until its rows were full.
#[test]
fn a_rate_part_in_which_the_clock_fell_and_stays_below_its_mark_starts_nothing_more_and_ends() {
    let (ended, text, behind) = sunk(rated, false);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part hit-1 or ahead of it"
    );
    assert_eq!(behind, [2, 8], "the reads and the drained datagrams");
    assert_eq!(text.lines().count(), 11, "the header and the open part");
    assert!(!text.contains("hit-1") && text.ends_with('\n'));
}

/// SPAN: an exchange that does not complete holds no part behind a clock read that fell. The clock falls
/// behind the first request of the part `hit-1` and ticks on far below its old mark, and the responder
/// answers nothing from then on: the second behind which the hit is lost, judged at the held reads, would
/// never pass. The part ends at its next turn, with the hit ended as lost and a drain that takes nothing,
/// and the run ends with the fall's sentence, two clock reads from the read that fell. A part that kept to
/// the second alone would take turns without end with the hit in flight.
#[test]
fn an_exchange_that_does_not_complete_behind_a_fallen_clock_ends_with_its_part() {
    let (ended, text, behind) = sunk(rated, true);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part hit-1 or ahead of it"
    );
    assert_eq!(behind, [2, 0], "the reads and the drained datagrams");
    assert_eq!(text.lines().count(), 11, "the header and the open part");
}

/// SPAN: an open part in which a clock read fell sends none of the rows still to come. The clock falls
/// behind the part's first request, with seven rows due at later offsets, and ticks on far below its old
/// mark: by the value the run holds its reads to, no further row ever comes due. The part ends at its next
/// turn: the hit in flight ends as lost, the pinger drains the hit's two DATA datagrams, and the run ends
/// with the fall's sentence at the part `open`, two clock reads from the read that fell, with the header
/// alone written. A part that waited for its next row's time would take turns without end.
#[test]
fn an_open_part_in_which_the_clock_fell_and_stays_below_its_mark_leaves_its_later_rows_unsent() {
    let (ended, text, behind) = sunk(requested, false);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part open or ahead of it"
    );
    assert_eq!(behind, [2, 2], "the reads and the drained datagrams");
    assert_eq!(text, header(PLAN_SHA256, TAPE_SHA256) + "\n");
}

/// Whether the pinger of `probe`'s end has sent an ask.
fn asked(probe: &Probe) -> bool {
    probe.stamps.borrow().iter().any(|stamp| stamp.0 == ASK)
}

/// SPAN and COUNTERS: an ask ends at a clock read that fell, ahead of that turn's receive, and the run ends
/// there. The clock falls behind the opening ask of the part `hit-1` and ticks on far below its old mark.
/// Against a responder that answers nothing from then on, the ask's second, judged at the held reads, would
/// never pass: the ask ends at its first turn's read, with no answer taken, and the run ends with the
/// fall's sentence and that part's name, not with the refusal of a part whose ask got no answer: one clock
/// read from the fall on, no request of the part sent and the open part's lines written. An ask that kept
/// to its second alone would take turns without end. Against a responder that answers, the answer stands
/// with the pinger's transport at that read, and the run ends the same way with no datagram received from
/// the fall on: an ask that judged the fall behind its turn's receive would take the answer.
#[test]
fn an_ask_ends_at_a_clock_read_that_fell_and_the_run_ends_there() {
    for silent in [true, false] {
        let (ended, text, behind) = sunk(asked, silent);
        assert_eq!(
            ended.unwrap_err(),
            "a clock read stood below the read before it, at the part hit-1 or ahead of it"
        );
        assert_eq!(behind, [1, 0], "the reads and the received datagrams");
        assert_eq!(text.lines().count(), 11, "the header and the open part");
    }
}

/// SPAN: a start whose own clock read fell ends its turn ahead of the turn's send of queued datagrams, in
/// the open part and in a rate part of fills. A fill of 30 DATA datagrams is in flight with its reply
/// heard, so its datagrams stand queued, when the part comes to its next start and the clock read at that
/// start falls, far below its old mark: the open part's second row comes due at its third turn, and the
/// rate part, whose transport refused its second fill at the first turn, starts it again at the second.
/// The part ends there: the pinger's transport took the first fill's request and no other datagram, the
/// fill ended as lost with its slot free and nothing of its run left in the sending order, and the part
/// read its clock eight times: at its begin, at the first fill's start, at the reply's receive, at the
/// start that fell, at its end, and at three turns in the open part, or at two turns and at the start the
/// transport refused in the rate part. A turn that went on to its send behind the fallen start would hand
/// the transport the fill's first eight DATA datagrams.
#[test]
fn a_start_whose_read_fell_ends_its_turn_ahead_of_the_queued_datagrams() {
    for rate in [false, true] {
        let ((mut near, far), probes) = ends();
        let far = RefCell::new(far);
        let mut pinger = Pinger::new(&mut near, vec![241_059], storage(4));
        let reads = Cell::new(0_u64);
        let ticks = || {
            far.borrow_mut().answer();
            match reads.replace(reads.get() + 1) {
                read @ 0..=5 => 1000 * (read + 1),
                read => {
                    assert!(read < SUNK_READS, "the part reads its clock on");
                    read
                }
            }
        };
        let clock = Rising {
            clock: &ticks,
            last_us: Cell::new(0),
            fell: Cell::new(false),
        };
        let span = if rate {
            // The transport takes the first fill's request and refuses the second once.
            probes[0].caps.borrow_mut().extend([1, 0]);
            pinger.closed(&[row(0, 1, 0)], true, 2, 1_000_000, &clock)
        } else {
            // The fill is due at the begin and the second row five milliseconds behind it, at the third turn.
            let rows = [row(0, 1, 0), row(5000, 2, 0)];
            pinger.open(1, &rows, &clock).unwrap()
        };
        assert_eq!(span, (1000, 6000), "the begin, and an end at the held read");
        assert_eq!(
            *probes[0].sent.borrow(),
            [HEADER_LEN],
            "the fill's request alone: rate {rate}"
        );
        assert_eq!((pinger.rows.len(), reads.get()), (1, 8), "rate {rate}");
        assert!(pinger.rows[0].lost && pinger.end.sending.is_empty());
        assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    }
}

/// SPAN: a part that ends at a fall ends each exchange in flight as lost and frees its slot, the open part
/// and a rate part alike. Two hits are in flight, against a responder that takes no turn, when the read of
/// the part's second turn falls, far below its old mark. The part ends there, six clock reads in: its
/// begin, its first turn, the two starts, the turn that fell and its end. Each hit is a row `lost` that
/// ends at the held read, the second's start, and none is in flight: every slot is free and awaits no
/// datagram, and the sending order is empty. An end that drained and left the exchanges as they stood
/// would keep both slots taken.
#[test]
fn a_part_that_ends_at_a_fall_ends_each_exchange_in_flight_as_lost_and_frees_its_slot() {
    for rate in [false, true] {
        let ((mut near, _far), probes) = ends();
        let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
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
        let rows = [row(0, 0, 0), row(0, 1, 0)];
        let span = match rate {
            true => pinger.closed(&rows, false, 2, 1_000_000, &clock),
            false => pinger.open(2, &rows, &clock).unwrap(),
        };
        assert_eq!(span, (1000, 4000), "rate {rate}");
        assert_eq!(probes[0].sent.borrow().len(), 2, "the two requests");
        let ended: Vec<_> = pinger
            .rows
            .iter()
            .map(|row| (row.start_us, row.span_us, row.lost))
            .collect();
        assert_eq!(ended, [(3000, 1000, true), (4000, 0, true)], "rate {rate}");
        assert_eq!(
            (pinger.live, pinger.free.len(), reads.get()),
            (0, SLOTS as usize, 6),
            "rate {rate}"
        );
        let waits = pinger.end.slots.iter().any(|run| run.awaits != 0);
        assert!(!waits && pinger.end.sending.is_empty(), "rate {rate}");
    }
}

/// SPAN: a part in which a clock read fell ends through its one cleanup whichever read fell, its last
/// ones too, and a receive whose own read fell ends no exchange as complete. Each of three parts runs one
/// hit of one DATA datagram, and one read falls: the read behind the receive that returned the hit's
/// datagram, in an open part; the open part's end read; and a rate part's end read. At the first the hit
/// ends as lost and its datagram is dropped as one of no exchange in flight; at the two end reads the hit
/// had ended whole. In each the part's loop then ends by itself, and behind the fall the responder's side
/// hands the pinger one more datagram, of no exchange. The part drains it: the pinger counts it as a
/// datagram of no exchange in flight, beside the hit's own at the first fall, with no other drop and no
/// drain that ended at its bound. A part that ended such a fall with no cleanup would leave that datagram
/// with its transport and count none, and a receive that went on at its fallen read would end the hit
/// whole.
#[test]
fn a_fall_at_a_part_s_last_reads_ends_through_the_part_s_cleanup() {
    // The read at which the clock falls, whether the part is a rate part, the reads the part makes, and
    // whether the hit ends as lost, with its datagram dropped.
    let parts = [
        (4, false, 6, true),
        (5, false, 6, false),
        (6, true, 7, false),
    ];
    for (fall, rate, made, lost) in parts {
        let ((mut near, far), probes) = ends();
        let far = Rc::new(RefCell::new(far));
        let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
        let (reads, fell) = (Cell::new(0_u64), Rc::new(Cell::new(false)));
        // Ahead of the pinger's first receive behind the fall, a DATA datagram of a sequence it never sent.
        let (other, armed) = (Rc::clone(&far), Rc::clone(&fell));
        let stray = move || {
            if armed.replace(false) {
                bare(&mut *other.borrow_mut(), (DATA, 0, 99), (8076, 0));
            }
        };
        probes[0].turn.replace(Some(Box::new(stray)));
        let ticks = || {
            far.borrow_mut().answer();
            match reads.replace(reads.get() + 1) {
                read if read < fall => 1000 * (read + 1),
                read => {
                    assert!(read < SUNK_READS, "the part reads its clock on");
                    if read == fall {
                        fell.set(true);
                    }
                    read
                }
            }
        };
        let clock = Rising {
            clock: &ticks,
            last_us: Cell::new(0),
            fell: Cell::new(false),
        };
        if rate {
            pinger.closed(&[row(0, 0, 0)], false, 1, 1500, &clock);
        } else {
            pinger.open(1, &[row(0, 0, 0)], &clock).unwrap();
        }
        assert_eq!(
            (reads.get(), pinger.live, pinger.free.len()),
            (made, 0, SLOTS as usize),
            "the fall at read {fall}"
        );
        assert_eq!(pinger.rows[0].lost, lost, "the fall at read {fall}");
        let dropped = 1 + u64::from(lost);
        assert_eq!(
            (pinger.end.drops.by, pinger.end.drops.bounded),
            ([0, 0, 0, 0, dropped, 0, 0], 0),
            "the fall at read {fall}"
        );
    }
}

/// SPAN: the fall is told ahead of the open part's own refusal. The transport takes no request, so the
/// part's first row waits with no exchange in flight from the part's first turn on. Its second turn is read
/// a minute and more behind the first, and the read at that turn's start of the row falls, far below its
/// old mark: the start offers the transport nothing. The run ends with the fall's sentence at the part
/// `open`, with the header alone written, one offer made to the transport and six clock reads: the begin,
/// two turns, two starts and the part's end. The part leaves its loop behind the fallen start, ahead of
/// its test of the idle minute, and returns no refusal. A run would end with the refusal of a row not
/// taken for a minute, which the fallen start made up, where two things stood together: a part whose
/// fallen start did not end the turn ahead of that test, and a run that told the part's own result ahead
/// of the fall.
#[test]
fn a_fall_is_told_ahead_of_the_open_part_s_own_refusal() {
    let ((mut pinger, _responder), probes) = ends();
    probes[0].caps.borrow_mut().extend([0; 2]);
    let reads = Cell::new(0_u64);
    let clock = || match reads.replace(reads.get() + 1) {
        read @ 0..=2 => 1000 * (read + 1),
        3 => 62_000_000,
        read => {
            assert!(read < SUNK_READS, "the run reads its clock on");
            read
        }
    };
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    let ended = run(&mut pinger, inputs, rows, &clock, scripted, &mut out);
    assert_eq!(
        ended.unwrap_err(),
        "a clock read stood below the read before it, at the part open or ahead of it"
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        header(PLAN_SHA256, TAPE_SHA256) + "\n"
    );
    assert!(probes[0].sent.borrow().is_empty(), "no request was taken");
    assert_eq!((probes[0].caps.borrow().len(), reads.get()), (1, 6));
}

/// SPAN: a row's stamp holds a span of `u32::MAX` microseconds at the most. An exchange found lost exactly that
/// far behind its send is written with that end, and one found a microsecond later, by the loss scan or by its
/// last datagram, marks its part, which the run then refuses once the part ended, with none of the part's rows
/// written, so no row stands with an earlier end than the clock read that ended it. The span is the row's own:
/// each exchange is sent at the read ahead of the one that ends it.
#[test]
fn a_row_that_ends_further_behind_its_send_than_its_stamp_holds_ends_the_run_with_its_part() {
    let most = u64::from(u32::MAX);
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(8));
    let now = Cell::new(1000);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit sent at 1,000");
    pinger.expire(1000 + most);
    assert_eq!(
        (
            pinger.rows[0].span_us,
            pinger.rows[0].lost,
            pinger.outlasted
        ),
        (u32::MAX, true, false),
        "a span of u32::MAX microseconds is the row's own"
    );
    assert!(pinger.start(false, 0, &clock), "a second hit sent at 1,000");
    pinger.expire(1001 + most);
    assert_eq!((pinger.rows[1].lost, pinger.live), (true, 0));
    assert!(pinger.outlasted, "a microsecond more than a stamp holds");
    pinger.outlasted = false;
    assert!(pinger.start(false, 0, &clock), "a third hit sent at 1,000");
    bare(&mut far, (DATA, 0, 3), (8076, 0));
    now.set(1001 + most);
    pinger.receive(&clock);
    assert_eq!((pinger.rows[2].lost, pinger.live), (true, 0));
    assert!(pinger.outlasted, "at the row's last datagram as well");
    drop(pinger);
    // A run whose clock stands 2^32 microseconds further at its fourth read, behind the send of the open part's
    // first request: the turn that finds the exchange lost ends it more than a stamp holds behind its send, the
    // part runs to its end, and the run is refused with the header alone written.
    let ((mut pinger, _responder), probes) = ends();
    let reads = Cell::new(0_u64);
    let clock = || match reads.replace(reads.get() + 1) {
        read @ 0..=2 => read * 1000,
        read => read * 1000 + (1 << 32),
    };
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    let ended = run(&mut pinger, inputs, rows, &clock, scripted, &mut out);
    assert_eq!(
        ended.unwrap_err(),
        "a row of the part open ended below its send or more than 4294967295 microseconds behind it, a span its stamp does not hold"
    );
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text, header(PLAN_SHA256, TAPE_SHA256) + "\n");
    assert_eq!(
        *probes[0].sent.borrow(),
        [HEADER_LEN; 8],
        "the open part ran to its last row"
    );
}

/// SPAN: a rate part whose row its stamp does not hold is refused as the open part is, with its own name and
/// none of its rows written. The run's clock rises a millisecond a read, against a responder that answers,
/// through the open part and the opening ask of the part `hit-1`. From the read behind the send of that
/// part's first request it stands 2^32 microseconds further: the turn that finds the exchange lost ends it
/// more than a stamp holds behind its send. The run ends with that part's sentence, and the samples hold the
/// header and the open part's ten lines alone. A run that refused the open part alone would write the part
/// `hit-1` with that row and go on.
#[test]
fn a_row_of_a_rate_part_that_its_stamp_does_not_hold_ends_the_run_with_that_part() {
    let ((mut pinger, responder), probes) = ends();
    let responder = RefCell::new(responder);
    let reads = Cell::new(0_u64);
    let clock = || {
        responder.borrow_mut().answer();
        let read = reads.replace(reads.get() + 1) * 1000;
        if rated(&probes[0]) {
            read + (1 << 32)
        } else {
            read
        }
    };
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    let ended = run(&mut pinger, inputs, rows, &clock, scripted, &mut out);
    assert_eq!(
        ended.unwrap_err(),
        "a row of the part hit-1 ended below its send or more than 4294967295 microseconds behind it, a span its stamp does not hold"
    );
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 11, "the header and the open part's ten lines");
    assert_eq!(lines[0], header(PLAN_SHA256, TAPE_SHA256));
    assert!(lines[1].starts_with("{\"part\":\"open\",\"depth\":0,"));
    assert!(lines[10].starts_with("{\"part\":\"open\",\"end_us\":"));
    assert!(!text.contains("hit-1") && text.ends_with('\n'));
    let asks = probes[0].stamps.borrow();
    let asks = asks.iter().filter(|stamp| stamp.0 == ASK).count();
    assert_eq!(asks, 1, "the part's opening ask and no ask behind it");
}

/// EXCHANGE: a second copy of a request starts no run again behind another pinger's request. A pinger's hit of
/// 30 DATA datagrams is under way, four places sent, when another pinger's request takes the slot. The path
/// then delivers a second copy of the first pinger's request. The responder keeps the replaced exchange's word
/// and sequence and drops the copy: the slot stays the other pinger's, no place of the hit leaves again, and
/// the hit ends as a row `lost` a second behind its send. A later request of the first pinger is newer and is
/// served, and a copy of the other pinger's request moves nothing behind it.
#[test]
fn a_second_copy_of_a_request_starts_no_run_again_behind_another_pinger_s_request() {
    const WORD: u64 = 0x0000_0001_a1b2_c3d4;
    let ((mut near, mut far), _probes) = ends_over(4);
    near.name_pinger(WORD);
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8240], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit of 30 datagrams");
    let request = pinger.end.slots[0].header;
    far.answer();
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.end.slots[0].awaited), (1, 26));
    // Another pinger's hit of two datagrams on the slot, under no word: it replaces the run.
    bare(&mut *pinger.end, (HIT, 0, 5), (8240, 0));
    far.answer();
    assert_eq!(
        (far.slots[0].pinger, far.slots[0].sequence, far.slots[0].out),
        (0, 5, 0),
        "the other pinger's two datagrams left"
    );
    pinger.receive(&clock);
    assert_eq!(pinger.end.slots[0].awaited, 26, "none of them is the hit's");
    // The first pinger's request once more, byte for byte.
    let copy = Outgoing {
        peer: PeerId(0),
        header: &request,
        payload: [Payload::EMPTY; 2],
    };
    assert_eq!(pinger.end.link.send(&[copy]), Ok(1));
    for _ in 0..16 {
        far.answer();
        pinger.receive(&clock);
    }
    assert_eq!(
        (far.slots[0].pinger, far.slots[0].sequence, far.slots[0].out),
        (0, 5, 0),
        "the copy starts no run"
    );
    assert_eq!(
        (pinger.live, pinger.end.slots[0].awaited),
        (1, 26),
        "no place of the hit arrived behind the copy"
    );
    now.set(LOST_US);
    pinger.expire(LOST_US);
    assert_eq!((pinger.live, pinger.rows[0].lost), (0, true));
    // The first pinger's next request on the slot is newer, and a copy of the other pinger's moves nothing.
    assert!(pinger.start(false, 1, &clock), "a hit of two datagrams");
    far.answer();
    assert_eq!((far.slots[0].pinger, far.slots[0].sequence), (WORD, 2));
    bare(&mut *pinger.end, (HIT, 0, 5), (8240, 0));
    far.answer();
    assert_eq!((far.slots[0].pinger, far.slots[0].sequence), (WORD, 2));
    now.set(LOST_US + 300);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[1].span_us, pinger.rows[1].lost),
        (0, 300, false)
    );
}

/// Hands `end`'s transport one hit request of two DATA datagrams on slot 0 under `sequence`, named by the
/// pinger's word `word`: a request of another pinger than the end's own.
fn worded<'a>(end: &mut End<'_, 'a, impl Datagrams<'a>>, word: u64, sequence: u32) {
    hands(end, (HIT, 0, sequence, 8240), word, (0, [0; COUNTERS]), 0);
}

/// What the responder's slot 0 holds: its exchange's word and sequence, and the datagrams its run has still
/// to send.
fn served(far: &End<'static, 'static, Counted<LinkEnd<'static>>>) -> (u64, u32, u32) {
    let slot = &far.slots[0];
    (slot.pinger, slot.sequence, slot.out)
}

/// EXCHANGE: a late request of an ended pinger never makes the responder forget a pinger whose exchange is
/// live. A pinger's hit of 30 DATA datagrams is under way, four places sent, when the path delivers a late
/// request of one ended pinger and then one of another. Each replaces the slot's exchange, and the slot keeps
/// the live pinger's word and sequence behind both. The second ended pinger then sends two further requests,
/// which the slot takes in turn: a later request of the pinger that holds the slot makes the slot forget no
/// pinger it keeps. The path then delivers a second copy of the live request:
/// the responder drops it, sends nothing, and the slot stays the second ended pinger's. A third ended
/// pinger's request takes the slot's last free entry and a fourth's is dropped, and a further copy of the live
/// request moves nothing behind them either. The hit ends as a row `lost` a second behind its send, with the
/// four places of its one run.
#[test]
fn a_second_copy_of_a_live_request_starts_no_run_again_behind_ended_pingers_late_requests() {
    const LIVE: u64 = 0x0000_0001_a1b2_c3d4;
    const ENDED: [u64; 4] = [0x0000_0002_a1b2_c3d4, 0x51, 0x52, 0x53];
    let ((mut near, mut far), probes) = ends_over(4);
    near.name_pinger(LIVE);
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8240], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit of 30 datagrams");
    let request = pinger.end.slots[0].header;
    far.answer();
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.end.slots[0].awaited), (1, 26));
    // Two ended pingers' late requests, each a hit of two datagrams: each takes the slot. The second pinger's
    // two further requests then take it in turn, ahead of the second copy of the live request.
    for (word, sequence) in [(ENDED[0], 9), (ENDED[1], 4), (ENDED[1], 5), (ENDED[1], 6)] {
        worded(&mut *pinger.end, word, sequence);
        far.answer();
        assert_eq!(served(&far), (word, sequence, 0));
        pinger.receive(&clock);
        assert_eq!(pinger.end.slots[0].awaited, 26, "none of them is the hit's");
    }
    for round in 0..2 {
        if round == 1 {
            // A third ended pinger's request takes the slot's last free entry, and a fourth's is dropped.
            for (word, sequence) in [(ENDED[2], 2), (ENDED[3], 7)] {
                worded(&mut *pinger.end, word, sequence);
                far.answer();
                pinger.receive(&clock);
            }
        }
        let stood = [(ENDED[1], 6, 0), (ENDED[2], 2, 0)][round];
        assert_eq!(served(&far), stood);
        let left = probes[1].sent.borrow().len();
        // The live pinger's request once more, byte for byte.
        let copy = Outgoing {
            peer: PeerId(0),
            header: &request,
            payload: [Payload::EMPTY; 2],
        };
        assert_eq!(pinger.end.link.send(&[copy]), Ok(1));
        for _ in 0..16 {
            far.answer();
            pinger.receive(&clock);
        }
        assert_eq!(served(&far), stood, "the copy starts no run");
        assert_eq!(
            probes[1].sent.borrow().len(),
            left,
            "the responder sends nothing behind the copy"
        );
        assert_eq!(
            (pinger.live, pinger.end.slots[0].awaited),
            (1, 26),
            "no place of the hit arrived behind the copy"
        );
    }
    now.set(LOST_US);
    pinger.expire(LOST_US);
    assert_eq!((pinger.live, pinger.rows[0].lost), (0, true));
}

/// EXCHANGE: a slot takes the requests of four pingers in a responder's life, and a fifth pinger's requests
/// on it are dropped. Three pingers' hits on a slot are answered, and a fourth pinger's hit of 30 DATA
/// datagrams takes the slot behind them: the slot keeps the three and has no free entry. Part-way through
/// that hit a fifth pinger's request arrives. The responder drops it and the slot is as it was: the hit goes
/// on to its last place and ends `ok`, over its one run of 30 datagrams. The fifth pinger's own exchange on
/// the slot gets no answer and ends as a row `lost` a second behind its send: a row with no figure. A request
/// of a pinger the slot keeps, at that pinger's kept sequence or below it, is dropped with the slot as it
/// was. A newer request of a kept pinger is still taken, the slot's pinger goes where that one stood, and a
/// copy of its request moves nothing.
#[test]
fn a_slot_takes_the_requests_of_four_pingers_and_drops_a_fifth_pinger_s() {
    const KEPT: [u64; 3] = [0x61, 0x62, 0x0000_0002_a1b2_c3d4];
    const LIVE: u64 = 0x0000_0001_a1b2_c3d4;
    const FIFTH: u64 = 0x65;
    let ((mut near, mut far), probes) = ends_over(4);
    for word in KEPT {
        worded(&mut near, word, 3);
        far.answer();
        let answered = taken(&mut near);
        let answered: Vec<_> = answered
            .iter()
            .map(|read| (read.pinger, read.place))
            .collect();
        assert_eq!(answered, [(word, 0), (word, 1)], "a hit of two datagrams");
    }
    near.name_pinger(LIVE);
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit of 30 datagrams");
    far.answer();
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.end.slots[0].awaited), (1, 26));
    assert_eq!(served(&far), (LIVE, 1, 26));
    // A fifth pinger's request: the slot holds four pingers, and the request moves nothing.
    worded(&mut *pinger.end, FIFTH, 1);
    far.answer();
    assert_eq!(
        served(&far),
        (LIVE, 1, 22),
        "the fifth pinger's request is dropped and the hit's run goes on"
    );
    now.set(700);
    for _ in 0..8 {
        pinger.receive(&clock);
        far.answer();
    }
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us, pinger.rows[0].lost),
        (0, 700, false),
        "the live exchange goes on to its end"
    );
    let answers = probes[1].sent.borrow().len();
    assert_eq!(
        answers,
        3 * 2 + 30,
        "one run of the hit and no datagram for the fifth pinger"
    );
    drop(pinger);
    // The fifth pinger's own exchange on the slot.
    near.name_pinger(FIFTH);
    let mut fifth = Pinger::new(&mut near, vec![8240], storage(4));
    assert!(fifth.start(false, 0, &clock), "a hit of two datagrams");
    for _ in 0..4 {
        far.answer();
        fifth.receive(&clock);
    }
    assert_eq!(served(&far), (LIVE, 1, 0));
    assert_eq!((fifth.live, probes[1].sent.borrow().len()), (1, answers));
    now.set(700 + LOST_US);
    fifth.expire(700 + LOST_US);
    assert_eq!((fifth.live, fifth.rows[0].lost), (0, true));
    // A pinger the slot keeps at the sequence 3: its request at that sequence and one below it move nothing.
    worded(&mut *fifth.end, KEPT[1], 3);
    worded(&mut *fifth.end, KEPT[1], 2);
    far.answer();
    assert_eq!(
        (served(&far), probes[1].sent.borrow().len()),
        ((LIVE, 1, 0), answers),
        "a kept pinger's request at or below its kept sequence is dropped"
    );
    // Its newer request is taken, and the slot's pinger is kept in its place.
    worded(&mut *fifth.end, KEPT[0], 4);
    far.answer();
    assert_eq!(served(&far), (KEPT[0], 4, 0));
    worded(&mut *fifth.end, LIVE, 1);
    worded(&mut *fifth.end, FIFTH, 2);
    far.answer();
    assert_eq!(served(&far), (KEPT[0], 4, 0));
    assert_eq!(probes[1].sent.borrow().len(), answers + 2);
}

/// The stamps of the datagrams `end`'s transport holds for it, eight at most, each taken off the transport.
fn taken(end: &mut End<'static, 'static, Counted<LinkEnd<'static>>>) -> Vec<Stamped> {
    let mut into = [const { None }; 8];
    let mut meta = [Received::default(); 8];
    let got = end.link.receive(end.pool, &mut into, &mut meta).unwrap();
    let leases = into.iter_mut().take(got);
    leases
        .map(|lease| stamped(lease.take().unwrap().bytes()).unwrap())
        .collect()
}

/// EXCHANGE: the responder takes a request only where it is newer than the last one its slot took. A request
/// the path delivers behind a later one of its slot moves nothing: a hit's run goes on under the later sequence
/// where it stood, and a fill is acknowledged at its own DATA datagrams with one reply. A request of another
/// pinger is newer where the slot keeps no request of that pinger at its sequence or a later one and, for a
/// pinger the slot does not know, has a free entry, so a pinger started against a responder that served
/// another is answered under its own word, and a datagram under another word moves none of its exchanges.
#[test]
fn the_responder_drops_a_request_older_than_its_slot_s_last_and_serves_a_second_pinger() {
    let ((mut near, mut far), _probes) = ends_over(4);
    let of = |taken: Vec<Stamped>| -> Vec<(u32, u8)> {
        let of = taken.iter().map(|read| (read.sequence, read.place));
        of.collect()
    };
    // A hit of 30 DATA datagrams under sequence 7, over a link that takes four a turn, and a hit under
    // sequence 8 behind it on the same slot: the later one replaces the run.
    bare(&mut near, (HIT, 0, 7), (241_059, 0));
    far.answer();
    assert_eq!(of(taken(&mut near)), [(7, 0), (7, 1), (7, 2), (7, 3)]);
    bare(&mut near, (HIT, 0, 8), (241_059, 0));
    far.answer();
    assert_eq!(of(taken(&mut near)), [(8, 0), (8, 1), (8, 2), (8, 3)]);
    // The request of sequence 7 again, behind the one of sequence 8, and one of sequence 8 again.
    bare(&mut near, (HIT, 0, 7), (241_059, 0));
    bare(&mut near, (HIT, 0, 8), (241_059, 0));
    far.answer();
    assert_eq!(
        of(taken(&mut near)),
        [(8, 4), (8, 5), (8, 6), (8, 7)],
        "the run of sequence 8 goes on where it stood"
    );
    assert_eq!((far.slots[0].sequence, far.slots[0].out), (8, 22));
    // A second pinger, under its own word: its first request on slot 0 is of sequence 1, below the slot's 8.
    let drawn = (pinger_word().unwrap(), pinger_word().unwrap());
    assert_ne!(drawn.0, drawn.1, "two draws of a pinger's word");
    near.name_pinger(0x0000_0001_a1b2_c3d4);
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit of two datagrams");
    assert_eq!(
        pinger.end.slots[0].header[PINGER_AT..PINGER_AT + 8],
        [0xd4, 0xc3, 0xb2, 0xa1, 1, 0, 0, 0]
    );
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    pinger.receive(&clock);
    assert_eq!(
        pinger.live, 1,
        "two datagrams of its sequence under no word"
    );
    far.answer();
    now.set(400);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us, pinger.rows[0].lost),
        (0, 400, false),
        "answered under its word"
    );
    assert_eq!(
        (far.slots[0].pinger, far.slots[0].sequence),
        (0x0000_0001_a1b2_c3d4, 1)
    );
    drop(pinger);
    // A third pinger, whose word differs from the second's above its low 32 bits alone, is another pinger: its
    // request of sequence 1 is taken behind the second's of sequence 1.
    near.name_pinger(0x0000_0002_a1b2_c3d4);
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(4));
    assert!(pinger.start(false, 0, &clock));
    far.answer();
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.rows[0].lost), (0, false));
    // A fill under sequence 9, and a fill of sequence 3 delivered between its DATA datagrams.
    let ((mut near, mut far), probes) = ends();
    bare(&mut near, (FILL, 1, 9), (8240, 0));
    far.answer();
    bare(&mut near, (DATA, 1, 9), (8240, 0));
    bare(&mut near, (FILL, 1, 3), (8240, 0));
    bare(&mut near, (DATA, 1, 9), (8240, 1));
    far.answer();
    let answers = [(REPLY, 1, 0), (ACK, 1, 0)];
    assert_eq!(*probes[1].stamps.borrow(), answers, "one reply");
    // The request of an exchange the slot ended is no newer either, and is answered once.
    bare(&mut near, (FILL, 1, 9), (8240, 0));
    far.answer();
    assert_eq!(*probes[1].stamps.borrow(), answers);
    assert_eq!((far.slots[1].awaits, far.slots[1].queued), (0, false));
}

/// SPAN: the open part ends the run where a minute passes with no exchange in flight and the due request still
/// not taken. Over a link that holds one datagram, against a responder that takes no turn, the first request is
/// lost a second behind its send and the second is never taken: the part ends with that reason a minute behind
/// the first turn that found nothing in flight, with the one row and no datagram of the second request. A
/// request the transport refuses for less than the minute is taken then and keeps its intended send, and a row
/// that is due more than a minute behind the one before it is no wait.
#[test]
fn the_open_part_ends_where_a_due_request_is_not_taken_for_a_minute_with_none_in_flight() {
    // Each clock read stands a quarter of a second behind the one before, and `turn` runs ahead of it. A part
    // that reads the clock past two minutes fails the case.
    fn quarters(turn: impl Fn()) -> impl Fn() -> u64 {
        let now = Cell::new(0_u64);
        move || {
            turn();
            assert!(now.get() < 120_000_000, "the part goes on past two minutes");
            now.replace(now.get() + 250_000)
        }
    }
    let ((mut near, far), probes) = ends_over(1);
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let reads = Cell::new(0_u64);
    let count = || reads.set(reads.get() + 1);
    let refused = pinger.open(4, &[row(0, 0, 0), row(0, 1, 0)], &quarters(count));
    assert_eq!(
        refused.unwrap_err(),
        "the open part's row 1 was not taken for 60 seconds with no exchange in flight"
    );
    assert_eq!(*probes[0].sent.borrow(), [HEADER_LEN], "one request");
    let rows: Vec<_> = pinger
        .rows
        .iter()
        .map(|row| (row.start_us, row.span_us, row.lost))
        .collect();
    assert_eq!(rows, [(500_000, 1_000_000, true)], "the first row alone");
    assert_eq!((pinger.live, pinger.sequence), (0, 1));
    // The first row is found lost on the turn read at 1,500,000, the first with nothing in flight, and each turn
    // reads the clock twice: the turn read at 61,500,000 is the last, and its start reads once more.
    assert_eq!((reads.get() - 1) * 250_000, 61_750_000);
    assert_eq!(PATIENCE_US, 60_000_000);
    drop(far);
    // A transport that takes nothing from the first send on: the part ends a minute behind its first turn, with
    // no row and no datagram.
    let ((mut near, far), probes) = ends();
    probes[0].caps.borrow_mut().extend([0; 200]);
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let refused = pinger.open(4, &[row(0, 0, 0)], &quarters(|| {}));
    assert_eq!(
        refused.unwrap_err(),
        "the open part's row 0 was not taken for 60 seconds with no exchange in flight"
    );
    assert!(pinger.rows.is_empty() && probes[0].sent.borrow().is_empty());
    assert_eq!(probes[0].caps.borrow().len(), 200 - 121, "121 turns");
    drop(far);
    // A transport that takes nothing at its first hundred sends, fifty seconds of turns, and takes the request
    // then.
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    probes[0].caps.borrow_mut().extend([0; 100]);
    let answer = || far.borrow_mut().answer();
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let rows = [row(0, 0, 0), row(90_000_000, 1, 0)];
    let span = pinger.open(4, &rows, &quarters(answer)).unwrap();
    let mut out = Vec::new();
    let open = Beside::Open(&rows);
    part(&mut out, ("open", 0), span, &pinger.rows, &open).unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":0}
[0,50500000,51000000,"hit",0,"ok"]
[90000000,90250000,90750000,"hit",0,"ok"]
{"part":"open","end_us":91000000}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

/// SPAN: the minute counts one unbroken wait with no exchange in flight. Over a transport that takes nothing at
/// its first 80 sends, 40 seconds of turns, the first request is taken then and answered. The second request
/// is due 45 seconds behind the part's begin, and the transport takes nothing at the 80 sends from there, 40
/// seconds more, and takes the request then. The two waits hold 79 seconds together and fewer than 40 each,
/// with an exchange and turns that owe no request between them, so the part ends with both rows. A minute
/// counted from the first wait's first turn would end the part inside the second wait.
#[test]
fn the_minute_with_none_in_flight_counts_one_unbroken_wait() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    probes[0].caps.borrow_mut().extend([0; 80]);
    let now = Cell::new(0_u64);
    // Each clock read stands a quarter of a second behind the one before, and the responder takes its turn
    // ahead of it. At the read of 44 seconds, with nothing in flight and no request due, the transport is set
    // to take nothing at its next 80 sends.
    let clock = || {
        if now.get() == 44_000_000 {
            probes[0].caps.borrow_mut().extend([0; 80]);
        }
        far.borrow_mut().answer();
        assert!(now.get() < 120_000_000, "the part goes on past two minutes");
        now.replace(now.get() + 250_000)
    };
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let rows = [row(0, 0, 0), row(45_000_000, 1, 0)];
    let span = pinger.open(4, &rows, &clock).unwrap();
    let mut out = Vec::new();
    let open = Beside::Open(&rows);
    part(&mut out, ("open", 0), span, &pinger.rows, &open).unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":0}
[0,40500000,41000000,"hit",0,"ok"]
[45000000,85250000,85750000,"hit",0,"ok"]
{"part":"open","end_us":86000000}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
    assert!(
        probes[0].caps.borrow().is_empty(),
        "the transport refused 80 sends in each wait"
    );
}

/// One storage holds a part's rows: the rows of `saturation_s` at 300,000 a second or the open part's rows,
/// whichever are more, and 33,554,432 rows at most, the most rows the tool reads of a part. A tape whose open
/// part holds more is refused by its count, and a storage of more rows holds a part of that many alone. So a
/// rate part of 112 seconds or more reserves the most rows, a run's five parts take fewer sequences than a
/// `u32` holds, and a part's rows are 512 MiB at 16 bytes a row.
#[test]
fn a_part_holds_at_most_the_rows_the_tool_reads_of_a_part() {
    assert_eq!(PART_ROWS, 1 << 25);
    assert_eq!(part_rows(1, 8), Ok(300_000));
    assert_eq!(part_rows(1, 300_001), Ok(300_001), "the open part's rows");
    assert_eq!(part_rows(111, 8), Ok(33_300_000));
    for saturation_s in [112, 86_400, u64::MAX] {
        assert_eq!(part_rows(saturation_s, 8), Ok(33_554_432));
    }
    assert_eq!(part_rows(1, 33_554_432), Ok(33_554_432));
    assert_eq!(
        part_rows(86_400, 33_554_433).unwrap_err(),
        "the tape's open section holds 33554433 rows inside steady_s, above the 33554432 rows of a part"
    );
    assert_eq!(
        [8, 33_554_432, 33_554_433, usize::MAX].map(room),
        [8, 33_554_432, 33_554_432, 33_554_432]
    );
    assert!(5 * PART_ROWS < u64::from(u32::MAX));
    assert_eq!(PART_ROWS * size_of::<Stamp>() as u64, 512 << 20);
}

/// SPAN: a part runs inside the rows' storage, and a request waits for a free slot. A rate part that fills the
/// storage starts no further exchange and ends once its last exchange ended, far ahead of its second's end: it
/// holds the storage's rows, which stand where they stood, every one of them whole. With all 1,024 slots in
/// flight, a start sends nothing and takes no sequence and no row, though the storage and the link hold more,
/// and the request starts once a slot is free.
#[test]
fn a_part_stops_at_its_storage_and_a_request_waits_for_a_free_slot() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    // A storage of eight touched rows in an allocation of 64: the part runs in the eight.
    let mut wide = Vec::with_capacity(64);
    wide.resize(8, Stamp::default());
    let mut pinger = Pinger::new(&mut near, vec![8076], wide);
    let (room, held, stood) = (pinger.room, pinger.rows.capacity(), pinger.rows.as_ptr());
    assert!(room == 8 && held >= 64, "{room} rows of {held}");
    let (begin_us, end_us) = pinger.closed(&[row(0, 0, 0)], false, 2, 1_000_000, &clock);
    assert!(
        end_us - begin_us < 100_000,
        "the part ends with its last exchange, ahead of its second's end"
    );
    assert_eq!(
        (
            pinger.rows.len(),
            pinger.rows.capacity(),
            pinger.rows.as_ptr()
        ),
        (room, held, stood),
        "the storage's rows, where they stood"
    );
    assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    assert!(pinger.rows.iter().all(|row| !row.lost));
    assert!(!pinger.start(false, 0, &clock), "no row is free");
    assert_eq!(*probes[0].sent.borrow(), vec![HEADER_LEN; room]);
    assert_eq!(pinger.sequence as usize, room);
    drop(pinger);
    let ((mut near, mut far), probes) = ends_over(2 * SLOTS as usize);
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(2 * SLOTS as usize));
    let clock = stepped(|_| {});
    for _ in 0..SLOTS {
        assert!(pinger.start(false, 0, &clock));
    }
    assert!(!pinger.start(false, 0, &clock), "no slot is free");
    let stands = |pinger: &Pinger<'_, '_, '_, _>| {
        let sent = probes[0].sent.borrow().len();
        (sent, pinger.sequence, pinger.rows.len(), pinger.live)
    };
    assert_eq!(stands(&pinger), (1024, 1024, 1024, 1024));
    bare(&mut far, (DATA, 7, 8), (8076, 0));
    pinger.receive(&clock);
    assert!(pinger.start(false, 0, &clock), "slot 7 is free");
    assert_eq!(stands(&pinger), (1025, 1025, 1025, 1024));
    let reused = &pinger.end.slots[7];
    assert_eq!((reused.sequence, reused.row), (1025, 1024));
}

/// The oracle of a samples text holds each part to one closing line: a text without the close of its first or
/// of its last part, and one that closes a part twice, are no samples text, and the text they are cut from is.
#[test]
fn the_samples_oracle_holds_each_part_to_one_close() {
    let ((mut pinger, responder), _probes) = ends();
    let responder = RefCell::new(responder);
    let clock = stepped(|_| responder.borrow_mut().answer());
    let mut out = Vec::new();
    let rows = reserved(&plan(), &tape()).unwrap();
    let inputs = (&plan(), &tape(), COMMIT);
    run(&mut pinger, inputs, rows, &clock, scripted, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(parts(&text).len(), 5);
    let closes: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("end_us"))
        .collect();
    let unclosed = text.replacen(&format!("{}\n", closes[0]), "", 1);
    let unended = text.replacen(&format!("{}\n", closes[4]), "", 1);
    let twice = format!("{text}{}\n", closes[4]);
    for broken in [unclosed, unended, twice] {
        assert_ne!(broken, text);
        let read = std::panic::catch_unwind(|| parts(&broken).len());
        assert!(read.is_err(), "a part that closes no time or twice");
    }
}

/// The samples header names the plan a run was made under: `facts` holds, as `plan_sha256` ahead of the tape's
/// digest, the SHA-256 of the plan's text as the reader was handed it. The fixture plan and a plan whose classes
/// take the same DATA datagrams give header lines that differ in that member alone. A plan of the same figures
/// in other bytes, here without its last line feed, is refused: its digest is one the tool's reader prints for
/// no workload.
#[test]
fn the_header_names_the_plan_by_the_digest_of_its_text() {
    let plans = [
        (plan(), PLAN_SHA256),
        (
            Plan::read(&PLAN_TEXT.replace(SIZES, EDGED_SIZES)).unwrap(),
            EDGED_PLAN_SHA256,
        ),
    ];
    for (plan, digest) in &plans {
        assert_eq!(plan.sha256, *digest);
        let ((mut pinger, responder), _probes) = ends();
        let responder = RefCell::new(responder);
        let mut out = Vec::new();
        let rows = reserved(plan, &tape()).unwrap();
        let inputs = (plan, &tape(), COMMIT);
        run(
            &mut pinger,
            inputs,
            rows,
            &stepped(|_| responder.borrow_mut().answer()),
            scripted,
            &mut out,
        )
        .unwrap();
        let text = String::from_utf8(out).unwrap();
        let header = header(digest, TAPE_SHA256);
        assert_eq!(text.lines().next(), Some(header.as_str()));
    }
    assert_eq!(Plan::read(PLAN_TEXT.trim_end()).unwrap_err(), UNWRITTEN);
}

/// The samples header names the tape a run was made under: `facts` holds, as `tape_sha256`, its last member,
/// the SHA-256 of
/// the tape's whole text as the reader was handed it, the fixture tape's a known answer whatever the steady
/// span keeps of its open section. A tape with one key exchanged for another key of its class, with the same
/// operations, classes, offsets and counts, gives the same rows under a header that differs in that member
/// alone.
#[test]
fn the_header_names_the_tape_by_the_digest_of_its_text() {
    let rekeyed = "62ef604e32b7e2bfd4c8cd7e6f177ffbeca5d28cdde9dbb158999e382185a857";
    let keys = ("[0,\"get\",2,1,1]", "[0,\"get\",1,1,1]");
    assert_eq!(TAPE_TEXT.matches(keys.0).count(), 1, "the first open row");
    let other = Tape::read(&TAPE_TEXT.replacen(keys.0, keys.1, 1), 1_000_000, 8).unwrap();
    assert_eq!(
        (tape().sha256.as_str(), other.sha256.as_str()),
        (TAPE_SHA256, rekeyed)
    );
    let half = Tape::read(TAPE_TEXT, 500_000, 8).unwrap();
    assert_eq!((half.open.len(), half.sha256.as_str()), (4, TAPE_SHA256));
    let shape = |tape: &Tape| -> Vec<(u64, usize)> {
        let rows = tape.load.iter().chain(&tape.open).chain(&tape.saturation);
        rows.map(|row| (row.offset_us, row.class)).collect()
    };
    assert_eq!(shape(&other), shape(&tape()), "offsets, classes and counts");
    assert_eq!((tape().open[0].key, other.open[0].key), (2, 1));
    let made = |tape: &Tape| {
        let ((mut pinger, responder), _probes) = ends();
        let responder = RefCell::new(responder);
        let mut out = Vec::new();
        let rows = reserved(&plan(), tape).unwrap();
        let inputs = (&plan(), tape, COMMIT);
        run(
            &mut pinger,
            inputs,
            rows,
            &stepped(|_| responder.borrow_mut().answer()),
            scripted,
            &mut out,
        )
        .unwrap();
        String::from_utf8(out).unwrap()
    };
    let (fixture, exchanged) = (made(&tape()), made(&other));
    let headed = |digest: &str| header(PLAN_SHA256, digest);
    assert_eq!(fixture.lines().next(), Some(headed(TAPE_SHA256).as_str()));
    assert_eq!(exchanged.lines().next(), Some(headed(rekeyed).as_str()));
    let same = fixture.lines().skip(1).eq(exchanged.lines().skip(1));
    assert!(same, "the same rows under both headers");
}

/// Cuts what stands on the way to the pinger to a receiving end's ring of `places` datagrams: the ones a
/// responder's turn put there past that count are dropped, the newest first. Returns how many stood there
/// ahead of the cut.
fn ringed(net: &RefCell<Net<'static>>, places: usize) -> usize {
    let mut net = net.borrow_mut();
    let stood = net.pending(0);
    let mut kept = 0;
    net.retain(0, |_| {
        kept += 1;
        kept <= places
    });
    stood
}

/// The hold, with no device: the pinger's end is a receiving end whose ring holds 16 datagrams and drops each
/// one that arrives past them, and the responder takes two turns at each clock read, each of up to a batch,
/// so it can offer more between two receives of the pinger than the batch a receive takes; the figures the
/// case prints say what each arm offered. Over that end the exchange that nothing
/// holds, two hits of the open part of the 30-datagram object sent together, has datagrams dropped and loses
/// a row. A rate part of hits at depth 2, two of that object for each one-datagram one, has none dropped
/// and loses no row. The ring's count is the bound's: with the pinger taking no turn, two held hits of that
/// object put their two windows on the way, 16 DATA datagrams, and no further one over any number of the
/// responder's turns. The case prints each arm's figures at the receiving end.
#[test]
fn a_held_part_loses_no_row_over_a_ring_that_drops_an_unheld_exchange_s_datagrams() {
    const RING: usize = 16;
    let ((mut near, far), probes, net) = wired(64);
    let far = RefCell::new(far);
    let (fullest, over) = (Cell::new(0), Cell::new(0));
    let clock = stepped(|_| {
        for _ in 0..2 {
            far.borrow_mut().answer();
            let stood = ringed(&net, RING);
            fullest.set(fullest.get().max(stood.min(RING)));
            over.set(over.get() + stood.saturating_sub(RING));
        }
    });
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8076], storage(256));
    // Since the last reading: the datagrams the ring dropped, the most it held, and the part's rows with the
    // lost ones among them. The responder's transport took the offered ones.
    let figures = |arm: &str, rows: &[Stamp]| {
        let offered = std::mem::take(&mut *probes[1].sent.borrow_mut()).len();
        let (dropped, most) = (over.replace(0), fullest.replace(0));
        let lost = rows.iter().filter(|row| row.lost).count();
        eprintln!(
            "{arm}: {offered} datagrams offered, {} admitted, {dropped} dropped, {most} in the ring at \
             the most; {} rows, {lost} lost",
            offered - dropped,
            rows.len()
        );
        (dropped, most, rows.len(), lost)
    };
    let together = [row(0, 0, 0), row(0, 1, 0)];
    pinger.open(2, &together, &clock).unwrap();
    let (dropped, _, rows, lost) = figures("unheld", &pinger.rows);
    assert!(
        dropped > 0 && lost > 0,
        "the ring drops datagrams of an exchange that nothing holds: {dropped} dropped, {lost} of \
         {rows} rows lost"
    );
    let section = [row(0, 0, 0), row(0, 1, 0), row(0, 2, 1)];
    pinger.closed(&section, false, 2, 300_000, &clock);
    let (dropped, _, rows, lost) = figures("held", &pinger.rows);
    assert_eq!(
        (dropped, lost),
        (0, 0),
        "datagrams dropped and rows lost of {rows}"
    );
    assert!(rows > 8, "{rows} rows");
    assert!(pinger.start(false, 0, &clock) && pinger.start(false, 0, &clock));
    for _ in 0..8 {
        clock();
    }
    let (dropped, most, ..) = figures("held, the pinger idle", &[]);
    let waiting = net.borrow().pending(0);
    assert_eq!(
        (dropped, most, waiting),
        (0, RING, RING),
        "two windows on the way and no datagram past them"
    );
}

/// EXCHANGE and WINDOW at the responder: a held hit of 30 DATA datagrams sends its first eight and, with none
/// heard received, no further one on any later turn. A receipt of `n` opens `n`. Behind a receipt that names
/// three, with two hits that nothing holds queued behind the held run, the next batch holds the three the
/// receipt opens and the first five of the run behind; the transport takes four of it, and each run moves by
/// what was taken of it. The turns then pass over the held run at its window and send the runs behind it in
/// their order, a batch a turn and each whole with no receipt, while every run keeps its place. Behind a
/// receipt that names the eleven the held run sent it sends eight, and so to its last datagram, where it
/// leaves the sending order.
#[test]
fn a_held_run_stops_at_its_window_and_a_receipt_of_n_opens_n() {
    let total = 241_059;
    let ((mut near, mut far), probes) = ends_over(128);
    // The wire slot and the place of each DATA datagram the responder's transport took since the last reading.
    let data = || -> Vec<(u16, u8)> {
        let mut sent = probes[1].stamps.borrow_mut();
        let data = sent.iter().filter(|sent| sent.0 == DATA);
        let data = data.map(|sent| (sent.1, sent.2)).collect();
        sent.clear();
        data
    };
    let places = |slot: u16, places: std::ops::Range<u8>| -> Vec<(u16, u8)> {
        places.map(|place| (slot, place)).collect()
    };
    bare(&mut near, (HELD, 0, 1), (total, 0));
    far.answer();
    assert_eq!(data(), places(0, 0..8), "the window's eight");
    for _ in 0..3 {
        far.answer();
    }
    assert!(data().is_empty(), "eight sent and none heard received");
    let held = far.slots[0];
    assert_eq!(
        (WINDOW, held.out, held.heard, held.queued),
        (8, 22, 0, true)
    );
    bare(&mut near, (HIT, 1, 1), (total, 0));
    bare(&mut near, (HIT, 2, 1), (8240, 0));
    bare(&mut near, (RECEIPT, 0, 1), (total, 3));
    probes[1].caps.borrow_mut().push_back(4);
    far.answer();
    let mixed = [places(0, 8..11), places(1, 0..1)].concat();
    assert_eq!(
        data(),
        mixed,
        "four taken of the three opened and five behind"
    );
    assert_eq!(
        (far.slots[0].out, far.slots[1].out),
        (19, 29),
        "each run moved by what the transport took of it"
    );
    for first in [1, 9, 17] {
        far.answer();
        assert_eq!(data(), places(1, first..first + 8), "past the held run");
        assert_eq!(far.sending, [0, 1, 2], "every run keeps its place");
    }
    far.answer();
    let last = [places(1, 25..30), places(2, 0..2)].concat();
    assert_eq!(data(), last, "the runs behind the held one, in their order");
    assert_eq!(far.sending, [0], "the held run keeps its place");
    for (named, opened) in [(11, 11..19), (19, 19..27), (27, 27..30)] {
        bare(&mut near, (RECEIPT, 0, 1), (total, named));
        far.answer();
        assert_eq!(data(), places(0, opened), "behind a receipt of {named}");
        far.answer();
        assert!(data().is_empty(), "and no further one");
    }
    assert!(far.sending.is_empty() && !far.slots[0].queued);
}

/// EXCHANGE: a receipt moves the responder's count only as a header alone under its slot's held exchange that
/// names more than the count heard and no more than the DATA datagrams the run sent. With five heard of 13
/// sent a held run stands at its window, and a receipt that would open it moves nothing where it names
/// another sequence, another pinger or other object bytes or carries a byte behind its header; neither does
/// one that names a count below the one heard, that count again, or a count above the datagrams sent, which
/// are the ones the transport took: a receipt of six moves nothing where it took five of a window's eight. The
/// same receipt in its form then opens eight. A receipt for an exchange that nothing holds changes nothing of
/// its slot.
#[test]
fn a_receipt_of_another_exchange_or_count_moves_nothing() {
    let (total, word) = (241_059, 0x0a0b_0c0d_0e0f_1011_u64);
    let ((mut near, mut far), probes) = ends_over(128);
    // Hands the pinger's transport one datagram of `kind` on slot 0: under a word, a sequence and object
    // bytes, with `count` at its place and `tail` bytes of the source behind its header.
    let mut hand =
        |kind: u8, (word, sequence, total): (u64, u32, u32), (count, tail): (u8, usize)| {
            let mut header = [0; HEADER_LEN];
            stamp(&mut header, kind, 0, sequence, total);
            header[PLACE] = count;
            header[PINGER_AT..PINGER_AT + 8].copy_from_slice(&word.to_le_bytes());
            let mut datagram = Outgoing {
                peer: PeerId(0),
                header: &header,
                payload: [Payload::EMPTY; 2],
            };
            if tail > 0 {
                let range = near.source.source(0..tail);
                datagram.payload[0] = Payload::Retained(range.expect("the source holds the tail"));
            }
            assert_eq!(near.link.send(&[datagram]), Ok(1));
        };
    // The count the responder's slot 0 heard, the datagrams its run has still to send, and the datagrams the
    // responder's transport took.
    let stood = |far: &End<'static, 'static, Counted<LinkEnd<'static>>>| {
        let slot = &far.slots[0];
        (slot.heard, slot.out, probes[1].sent.borrow().len())
    };
    let own = (word, 5, total);
    // The responder's transport takes five of the first window's eight: a receipt that names six counts a
    // datagram that never left, moves nothing, and the turn sends the window's other three.
    probes[1].caps.borrow_mut().push_back(5);
    hand(HELD, own, (0, 0));
    far.answer();
    hand(RECEIPT, own, (6, 0));
    far.answer();
    assert_eq!(stood(&far), (0, 22, 8), "a count above the five taken");
    hand(RECEIPT, own, (5, 0));
    far.answer();
    assert_eq!(stood(&far), (5, 17, 13), "five heard of 13 sent");
    for (what, of, named) in [
        ("an earlier sequence", (word, 4, total), (13, 0)),
        ("a later sequence", (word, 6, total), (13, 0)),
        ("another pinger", (word + 1, 5, total), (13, 0)),
        ("other object bytes", (word, 5, total - 1), (13, 0)),
        ("a byte behind the header", own, (13, 1)),
        ("a count below the one heard", own, (3, 0)),
        ("the count heard", own, (5, 0)),
        ("a count above the datagrams sent", own, (14, 0)),
        ("a count of more datagrams than an object's", own, (255, 0)),
    ] {
        hand(RECEIPT, of, named);
        far.answer();
        assert_eq!(stood(&far), (5, 17, 13), "{what}");
    }
    // A second copy of the held request and an earlier request that nothing holds start no run again: the
    // slot keeps its count, its run and its hold.
    hand(HELD, own, (0, 0));
    hand(HIT, (word, 4, total), (0, 0));
    far.answer();
    assert_eq!(
        stood(&far),
        (5, 17, 13),
        "a request no newer than the slot's"
    );
    assert!(far.slots[0].held);
    hand(RECEIPT, own, (13, 0));
    far.answer();
    assert_eq!(stood(&far), (13, 9, 21), "the receipt in its form");
    // A hit that nothing holds replaces the slot's exchange: a receipt under it leaves its count where it
    // stood, and its run goes on a batch a turn.
    let unheld = (word, 6, total);
    hand(HIT, unheld, (0, 0));
    far.answer();
    hand(RECEIPT, unheld, (8, 0));
    far.answer();
    assert_eq!(stood(&far), (0, 14, 37));
    assert!(!far.slots[0].held);
}

/// The responder's turn, then the pinger's batch and its receive at the clock's reading, `turns` times over.
fn turned<'a, D: Datagrams<'a>>(
    pinger: &mut Pinger<'_, '_, 'a, D>,
    far: &mut End<'_, 'a, D>,
    clock: &impl Fn() -> u64,
    turns: usize,
) {
    for _ in 0..turns {
        far.answer();
        pinger.flush(clock());
        pinger.receive(clock);
    }
}

/// EXCHANGE and SPAN: no receipt is sent a second time. A held hit of 30 DATA datagrams whose first receipt
/// arrives and whose second the path loses stands with 16 sent and eight heard: the responder sends no
/// further datagram, the pinger no further receipt, and the row ends `lost` a second behind its send, at the
/// turn that finds it so. The slot's next request replaces the held run, which starts at its own window. In
/// a rate part whose every receipt the path loses, each hit of that object ends so and each hit of one
/// datagram is complete, and the part ends within its duration and that second.
#[test]
fn a_held_exchange_whose_receipt_is_lost_ends_lost_a_second_behind_its_send() {
    let ((mut near, mut far), probes, net) = wired(64);
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(8));
    pinger.held = true;
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a held hit sent at 0");
    // Eight arrive, their receipt opens eight more, and the receipt of those is on its way.
    turned(&mut pinger, &mut far, &clock, 3);
    pinger.flush(0);
    let receipts = || -> Vec<u8> {
        let sent = probes[0].stamps.borrow();
        let receipts = sent.iter().filter(|sent| sent.0 == RECEIPT);
        receipts.map(|sent| sent.2).collect()
    };
    assert_eq!(receipts(), [8, 16], "a receipt for each turn's count");
    assert_eq!(net.borrow().pending(1), 1, "the second receipt on its way");
    net.borrow_mut().clear(1);
    turned(&mut pinger, &mut far, &clock, 4);
    let (held, counted) = (far.slots[0], pinger.end.slots[0]);
    assert_eq!((held.heard, held.out, counted.awaited), (8, 14, 14));
    assert_eq!(receipts(), [8, 16], "no receipt a second time");
    assert!(pinger.end.sending.is_empty() && held.queued);
    // A second copy of a counted place, a place past the object's and a place at another length than its own
    // count for nothing and owe no receipt.
    bare(&mut far, (DATA, 0, 1), (241_059, 0));
    bare(&mut far, (DATA, 0, 1), (241_059, 64));
    sized(&mut far, (DATA, 0, 1), (241_059, 16), 8191);
    turned(&mut pinger, &mut far, &clock, 2);
    assert_eq!(
        receipts(),
        [8, 16],
        "no receipt for a datagram that counts for nothing"
    );
    assert_eq!(pinger.end.slots[0].awaited, 14);
    pinger.expire(LOST_US - 1);
    assert_eq!(pinger.live, 1, "a microsecond short of the second");
    pinger.expire(LOST_US);
    assert_eq!(
        (pinger.rows[0].span_us, pinger.rows[0].lost, pinger.live),
        (1_000_000, true, 0)
    );
    now.set(LOST_US);
    assert!(pinger.start(false, 0, &clock), "the slot's next request");
    probes[1].stamps.borrow_mut().clear();
    turned(&mut pinger, &mut far, &clock, 1);
    far.answer();
    let replaced = far.slots[0];
    assert_eq!(
        (replaced.sequence, replaced.heard, replaced.out),
        (2, 0, 22),
        "the new run stands at its own window"
    );
    let first: Vec<(u8, u16, u8)> = (0..8).map(|place| (DATA, 0, place)).collect();
    assert_eq!(*probes[1].stamps.borrow(), first);
    // The new run's receipt waits for the pinger's next batch. A second behind the request, that batch ends
    // the row `lost` ahead of the receipt's send, and the receipt leaves the sending order with it.
    pinger.flush(2 * LOST_US);
    assert_eq!(
        (pinger.rows[1].span_us, pinger.rows[1].lost, pinger.live),
        (1_000_000, true, 0)
    );
    assert_eq!(receipts(), [8, 16], "no receipt of a row that ended");
    assert!(pinger.end.sending.is_empty());
    drop(pinger);
    // A rate part at depth 2, two hits of the 30-datagram object for each hit of one datagram, over a path
    // that drops every receipt. The clock itself holds the part to its end: a part that did not drain
    // would read it past the duration and the second.
    let ((mut near, far), _probes, net) = wired(64);
    let far = RefCell::new(far);
    let clock = stepped(|now_us| {
        assert!(now_us < 1_500_000 + LOST_US + 5000, "read at {now_us}");
        net.borrow_mut()
            .retain(1, |datagram| datagram[KIND] != RECEIPT);
        far.borrow_mut().answer();
    });
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8076], storage(4096));
    let section = [row(0, 0, 0), row(0, 1, 0), row(0, 2, 1)];
    let (begin_us, end_us) = pinger.closed(&section, false, 2, 1_500_000, &clock);
    let lasted = end_us - begin_us;
    assert!(
        (1_500_000..1_500_000 + LOST_US + 5000).contains(&lasted),
        "the part ends within its duration and a second: {lasted}"
    );
    let large: Vec<&Stamp> = pinger.rows.iter().filter(|row| row.class == 0).collect();
    assert!(
        large.len() >= 4 && large.len() < pinger.rows.len(),
        "{} hits of the 30-datagram object and a hit of one datagram among {} rows",
        large.len(),
        pinger.rows.len()
    );
    for row in &pinger.rows {
        let waited = (1_000_000..1_003_000).contains(&row.span_us);
        assert_eq!(
            (row.lost, waited),
            (row.class == 0, row.class == 0),
            "{row:?}"
        );
    }
}

/// The open part and the fills send what an exchange sends that nothing holds, also on slots whose last
/// exchange was held on both ends. Behind a rate part of held hits at depth 2, an open part of a hit and a
/// fill of the 30-datagram object sent together puts on the wire, in this order, the two requests and the
/// fill's DATA datagrams from the pinger, and the hit's DATA datagrams, a batch a turn with no receipt, the
/// fill's reply and its acknowledgment from the responder. A rate part of fills at depth 1 sends, for each
/// row in order, the request and the object's DATA datagrams, and the reply and the acknowledgment back; one
/// at depth 2 sends each row's exchange once. No datagram of them is a held request or a receipt, and no
/// slot is left held.
#[test]
fn the_open_part_and_the_fills_send_the_datagrams_of_an_exchange_that_nothing_holds() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8076], storage(256));
    let section = [row(0, 0, 0), row(0, 1, 1)];
    pinger.closed(&section, false, 2, 60_000, &clock);
    assert!(pinger.rows.len() > 2 && pinger.rows.iter().all(|row| !row.lost));
    let held = |end: &End<'static, 'static, Counted<LinkEnd<'static>>>| {
        end.slots.iter().filter(|slot| slot.held).count()
    };
    assert_eq!((held(pinger.end), held(&far.borrow())), (2, 2));
    // What an end's transport took since the last reading: each datagram's kind, wire slot, place and length.
    let took = |at: usize| -> Vec<(u8, u16, u8, usize)> {
        let stamps = std::mem::take(&mut *probes[at].stamps.borrow_mut());
        let sent = std::mem::take(&mut *probes[at].sent.borrow_mut());
        let both = stamps.iter().zip(sent);
        both.map(|(stamp, len)| (stamp.0, stamp.1, stamp.2, len))
            .collect()
    };
    let (large, small) = (&data_lengths(false)[2], &data_lengths(false)[3]);
    let alone = |kind: u8, slot: u16| (kind, slot, 0, HEADER_LEN);
    let data = |slot: u16, lengths: &[usize]| -> Vec<(u8, u16, u8, usize)> {
        let places = lengths.iter().enumerate();
        places
            .map(|(place, len)| (DATA, slot, place as u8, *len))
            .collect()
    };
    took(0);
    took(1);
    pinger
        .open(1, &[row(0, 0, 0), row(0, 1, 0)], &clock)
        .unwrap();
    let requests = vec![alone(HIT, 0), alone(FILL, 1)];
    assert_eq!(took(0), [requests, data(1, large)].concat());
    let answers = vec![alone(REPLY, 1), alone(ACK, 1)];
    assert_eq!(took(1), [data(0, large), answers].concat());
    pinger.closed(&section, true, 1, 20_000, &clock);
    let rows = pinger.rows.len();
    assert!(rows > 2 && pinger.rows.iter().all(|row| !row.lost));
    let (mut pinged, mut answered) = (Vec::new(), Vec::new());
    for at in 0..rows {
        let lengths = if at % 2 == 0 { large } else { small };
        pinged.push(alone(FILL, 0));
        pinged.extend(data(0, lengths));
        answered.extend([alone(REPLY, 0), alone(ACK, 0)]);
    }
    assert_eq!((took(0), took(1)), (pinged, answered));
    pinger.closed(&section, true, 2, 20_000, &clock);
    let rows = pinger.rows.len();
    assert!(rows > 2 && pinger.rows.iter().all(|row| !row.lost));
    // Each row's exchange once: its request and its DATA datagrams out, its reply and its acknowledgment
    // back, and nothing beside them.
    let kinds = |at: usize, kind: u8| took_of(&probes[at], kind);
    let data_out = rows.div_ceil(2) * large.len() + rows / 2 * small.len();
    assert_eq!((kinds(0, FILL), kinds(0, DATA)), (rows, data_out));
    assert_eq!((kinds(1, REPLY), kinds(1, ACK)), (rows, rows));
    assert_eq!(probes[0].sent.borrow().len(), rows + data_out);
    assert_eq!(probes[1].sent.borrow().len(), 2 * rows);
    assert_eq!((held(pinger.end), held(&far.borrow())), (0, 0));
}

/// How many datagrams of `kind` the probe's transport took.
fn took_of(probe: &Probe, kind: u8) -> usize {
    let sent = probe.stamps.borrow();
    sent.iter().filter(|sent| sent.0 == kind).count()
}

/// PREPARED and FLOW for the held exchange at the pinger. A held request leaves its slot's own header under
/// the kind of a held hit. A receipt leaves a batch header of the end: a header alone on its exchange's slot,
/// under the exchange's sequence, object bytes and word, which names the DATA datagrams its slot has counted
/// when it leaves. The slot goes on counting while its receipt has still to leave, so one receipt names the
/// count of two receives where the transport took none between them. A hit that ends at its receive owes no
/// receipt, and one that ends while its receipt waits sends none.
#[test]
fn a_held_request_and_a_receipt_leave_prepared_headers_on_their_exchange_s_flow() {
    let (total, word) = (241_059, 0x1112_1314_1516_1718_u64);
    let ((mut near, mut far), probes) = ends();
    near.name_pinger(word);
    let mut pinger = Pinger::new(&mut near, vec![total, 8240], storage(8));
    pinger.held = true;
    let clock = stepped(|_| {});
    assert!(pinger.start(false, 1, &clock), "two datagrams, on slot 0");
    assert!(pinger.start(false, 0, &clock), "thirty, on slot 1");
    let at = |header: &[u8; HEADER_LEN]| header.as_ptr() as usize;
    assert_eq!(probes[0].header.get(), at(&pinger.end.slots[1].header));
    assert_eq!(*probes[0].stamps.borrow(), [(HELD, 0, 0), (HELD, 1, 0)]);
    // The responder's first batch holds the short hit whole and six of the long one, its second the two that
    // fill the long one's window.
    far.answer();
    far.answer();
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.end.sending.clone()),
        (1, VecDeque::from([1])),
        "the short hit ended and owes nothing; the long one owes a receipt"
    );
    probes[0].caps.borrow_mut().push_back(0);
    pinger.flush(0);
    pinger.receive(&clock);
    let waits = pinger.end.slots[1];
    assert_eq!(
        (waits.out, waits.awaited, waits.seen),
        (1, 22, 0xff),
        "eight counted over two receives, the receipt still to leave"
    );
    pinger.flush(0);
    assert_eq!(probes[0].header.get(), at(&pinger.end.heads[0]));
    assert_eq!(probes[0].stamps.borrow()[2..], [(RECEIPT, 1, 8)]);
    assert_eq!(probes[0].sent.borrow()[2..], [HEADER_LEN]);
    let receipt = Stamped {
        kind: RECEIPT,
        slot: 1,
        sequence: 2,
        total,
        place: 8,
        pinger: word,
    };
    assert_eq!(taken(&mut far), [receipt]);
    // A hit of two datagrams whose first arrives alone owes a receipt, and ends at its second while the
    // receipt waits: the receipt leaves the sending order with the slot and is not sent.
    assert!(pinger.start(false, 1, &clock), "on the freed slot 0");
    probes[1].caps.borrow_mut().push_back(1);
    far.answer();
    pinger.receive(&clock);
    assert_eq!(pinger.end.sending, [0], "one of its two");
    probes[0].caps.borrow_mut().push_back(0);
    pinger.flush(0);
    far.answer();
    pinger.receive(&clock);
    assert!(pinger.end.sending.is_empty() && !pinger.rows[2].lost);
    pinger.flush(0);
    assert_eq!(took_of(&probes[0], RECEIPT), 1, "the long hit's one");
}

/// EXCHANGE and SPAN: a held hit that loses a DATA datagram on the way is sent whole and ends as a row `lost`
/// a second behind its send. A receipt names the datagrams its pinger counted, seven of the first eight and
/// not the place of the last one, so the responder's window stands one narrower from there on: it sends
/// seven for each receipt, its last datagram alone, and leaves the sending order with its run sent, while
/// the pinger still awaits the place that never arrived.
#[test]
fn a_held_exchange_whose_data_datagram_is_lost_is_sent_whole_and_ends_lost() {
    let ((mut near, mut far), probes, net) = wired(64);
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(8));
    pinger.held = true;
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a held hit sent at 0");
    far.answer();
    net.borrow_mut().retain(0, |datagram| datagram[PLACE] != 2);
    turned(&mut pinger, &mut far, &clock, 12);
    let sent = probes[0].stamps.borrow();
    let receipts = sent.iter().filter(|sent| sent.0 == RECEIPT);
    let receipts: Vec<u8> = receipts.map(|sent| sent.2).collect();
    assert_eq!(receipts, [7, 14, 21, 28, 29], "the datagrams counted");
    let (run, counted) = (far.slots[0], pinger.end.slots[0]);
    assert_eq!(
        (run.out, run.queued, counted.awaited),
        (0, false, 1),
        "the run sent whole and one place never counted"
    );
    assert_eq!(took_of(&probes[1], DATA), 30);
    pinger.expire(LOST_US);
    assert_eq!(
        (pinger.rows[0].span_us, pinger.rows[0].lost, pinger.live),
        (1_000_000, true, 0)
    );
}

/// EXCHANGE: a lost receipt is covered by the exchange's next one. Of a held hit of 30 DATA datagrams the
/// first three arrive alone, and the path loses their receipt. The window's other five arrive, the receipt
/// of eight opens eight more, and the hit ends whole, each of its places sent once.
#[test]
fn a_lost_receipt_is_covered_by_the_exchange_s_next_one() {
    let ((mut near, mut far), probes, net) = wired(64);
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(8));
    pinger.held = true;
    let clock = stepped(|_| {});
    assert!(pinger.start(false, 0, &clock));
    probes[1].caps.borrow_mut().push_back(3);
    turned(&mut pinger, &mut far, &clock, 1);
    pinger.flush(0);
    assert_eq!(
        net.borrow().pending(1),
        1,
        "the receipt of three on its way"
    );
    net.borrow_mut().clear(1);
    turned(&mut pinger, &mut far, &clock, 12);
    let sent = probes[0].stamps.borrow();
    let receipts = sent.iter().filter(|sent| sent.0 == RECEIPT);
    let receipts: Vec<u8> = receipts.map(|sent| sent.2).collect();
    assert_eq!(
        receipts,
        [3, 8, 16, 24],
        "the lost one and the ones behind it"
    );
    assert_eq!(took_of(&probes[1], DATA), 30);
    assert_eq!((pinger.rows[0].lost, pinger.live), (false, 0));
}

/// EXCHANGE and SPAN over the link's seeded faults, toward both ends: a datagram lost, a second copy,
/// another order and an earlier datagram again. Over each seed a rate part of held hits, of the 30-datagram
/// object and of one datagram by turns, ends within its duration, a second and the turns of its last starts
/// and of the loss scan, and a row is complete only where the link carried each DATA place of its exchange
/// toward the pinger: a copy counts for no place the link lost. A row is complete exactly where the pinger's
/// receives returned every place of its exchange below the second behind its send, and it ends at the
/// clock's read behind the receive that returned the last of them, so a copy counts for no place that is
/// still on the way either. The sweep holds lost rows and, at each of its two depths, a complete hit of the
/// 30-datagram object, which needs its receipts; each part lasts its duration at the least; and the link
/// lost, doubled, put in another order and sent again a datagram toward each end.
#[test]
fn a_held_part_ends_and_counts_each_place_once_over_the_link_s_seeded_faults() {
    let faults = Faults {
        loss: 2,
        duplicate: 5,
        reorder: 20,
        stale: 2,
        ..Faults::default()
    };
    let (mut whole, mut lost) = ([0, 0], 0);
    // What the link lost, doubled, put in another order and sent again, toward each end.
    let mut drawn = [[0; 4]; 2];
    for (depth, seed) in (1..=16).map(|seed| (2, seed)).chain([(32, 17), (32, 18)]) {
        let ((mut near, far), probes, net) = seeded(1024, seed, faults);
        *probes[0].returned.borrow_mut() = Some(Vec::new());
        let far = RefCell::new(far);
        // The DATA places the link carried toward the pinger, a bit each, by their exchange's sequence; and
        // the places the pinger's receives returned, with the clock's read behind the last new one.
        let carried = RefCell::new(vec![0_u64; 4097]);
        let returned = RefCell::new(vec![(0_u64, 0); 4097]);
        let clock = stepped(|now_us| {
            assert!(now_us < 200_000 + LOST_US + 64_000, "seed {seed}: {now_us}");
            for read in probes[0].returned.borrow_mut().as_mut().unwrap().drain(..) {
                let had = &mut returned.borrow_mut()[read.sequence as usize];
                if had.0 & (1 << read.place) == 0 {
                    *had = (had.0 | 1 << read.place, now_us);
                }
            }
            far.borrow_mut().answer();
            net.borrow_mut().retain(0, |datagram| {
                let read = stamped(datagram).expect("a raw header");
                carried.borrow_mut()[read.sequence as usize] |= 1 << read.place;
                true
            });
        });
        let mut pinger = Pinger::new(&mut near, vec![241_059, 8076], storage(4096));
        let span = pinger.closed(&[row(0, 0, 0), row(0, 1, 1)], false, depth, 200_000, &clock);
        assert!(span.1 - span.0 >= 200_000 && !pinger.rows.is_empty());
        assert!(net.borrow().draw_error().is_none(), "seed {seed}");
        for (side, drawn) in drawn.iter_mut().enumerate() {
            let did = net.borrow().report(side);
            let counts = [did.lost, did.duplicated, did.reordered, did.stale];
            (0..4).for_each(|at| drawn[at] += counts[at]);
        }
        for (at, row) in pinger.rows.iter().enumerate() {
            let places = [(1 << 30) - 1, 1][usize::from(row.class)];
            let all = carried.borrow()[at + 1] == places;
            // A row is complete exactly where every place was returned below the second behind its send, and
            // it then ends at the read behind the last of them.
            let (got, by) = returned.borrow()[at + 1];
            let in_time = got == places && by < row.start_us + LOST_US;
            let ended = by == row.start_us + u64::from(row.span_us);
            assert!(
                row.lost != in_time && (row.lost || (all && ended)),
                "seed {seed}, depth {depth}, row {at}: {row:?}"
            );
            whole[usize::from(depth > 2)] += u32::from(!row.lost && row.class == 0);
            lost += u32::from(row.lost);
        }
    }
    let held = whole[0] > 0 && whole[1] > 0;
    assert!(held && lost > 0, "{whole:?} whole of 30, {lost} lost");
    assert!(drawn.iter().flatten().all(|count| *count > 0), "{drawn:?}");
}

/// EXCHANGE at a pinger whose transport takes one datagram between two of its receives: a rate part of hits
/// hands the transport its queued receipts ahead of the turn's requests. A held hit of 30 DATA datagrams is
/// complete beside two slots of one-datagram hits, whose requests would take every such place of the
/// transport for the part's duration, more than the second behind which the hit were lost, and no row is
/// lost.
#[test]
fn a_held_hit_s_receipt_leaves_ahead_of_the_requests_of_its_turn() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8076], storage(1024));
    let mut section = [row(0, 1, 1); 1024];
    section[0] = row(0, 0, 0);
    probes[0].paced.set(true);
    let span = pinger.closed(&section, false, 3, LOST_US + 200_000, &clock);
    assert!(span.1 - span.0 >= LOST_US + 200_000, "the part's duration");
    let rows = pinger.rows.len();
    assert!(
        rows > 3 && pinger.rows.iter().all(|row| !row.lost),
        "{rows} rows, the held hit of 30 DATA datagrams among them"
    );
    assert!(took_of(&probes[0], RECEIPT) >= 3, "a receipt a window");
}

/// A rate part's turn makes one send of a batch: ahead of its requests in a part of hits, behind them in a
/// part of fills. The clock keeps at each read how many datagrams the pinger's transport took. Of hits at
/// depth 3, the transport refuses the third request and the next turn's batch, so two receipts wait, of
/// eight each, and takes one datagram of the batch behind that: the first receipt leaves, and no request
/// starts while the second waits. The second leaves at the next read, the refused request at the read
/// behind it. Of fills at depth 2, of one DATA datagram and of 30, one datagram taken a call, the 30 leave
/// a read apart at the least, and the next fill's request between two of them, at its batch's read.
#[test]
fn a_rate_part_s_turn_sends_one_batch_ahead_of_a_hit_s_requests_and_behind_a_fill_s() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let reads = RefCell::new(Vec::new());
    let clock = stepped(|_| {
        reads.borrow_mut().push(probes[0].sent.borrow().len());
        far.borrow_mut().answer();
    });
    // The clock reads ahead of the send of the pinger's datagram `at`.
    let read = |at: usize| reads.borrow().iter().filter(|took| **took <= at).count();
    let took = |at: std::ops::Range<usize>| probes[0].stamps.borrow()[at].to_vec();
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8076], storage(64));
    probes[0].caps.borrow_mut().extend([1, 1, 0, 0, 1]);
    let section = [row(0, 0, 0), row(0, 1, 0), row(0, 2, 1)];
    pinger.closed(&section, false, 3, 30_000, &clock);
    assert_eq!(took(0..3), [(HELD, 0, 0), (HELD, 1, 0), (RECEIPT, 0, 8)]);
    assert_eq!(took(3..5), [(RECEIPT, 1, 8), (HELD, 2, 0)]);
    assert_eq!((read(3), read(4)), (read(2) + 1, read(2) + 2));
    let from = probes[0].sent.borrow().len();
    probes[0].caps.borrow_mut().extend([1; 64]);
    pinger.closed(&[section[2], section[0]], true, 2, 10_000, &clock);
    let sent = took(0..probes[0].sent.borrow().len());
    let large = (from..sent.len()).filter(|at| (sent[*at].0, sent[*at].1) == (DATA, 1));
    let large: Vec<usize> = large.collect();
    let apart = large.windows(2).all(|pair| read(pair[0]) < read(pair[1]));
    assert!(large.len() == 30 && apart, "one DATA datagram a turn");
    let ahead = |pair: &[usize]| sent[pair[0] + 1].0 == FILL && read(pair[0] + 1) == read(pair[1]);
    assert!(large.windows(2).any(ahead), "a request, then the batch");
}

/// A rate part of hits with a free slot hands its waiting receipts on batch by batch, ahead of a further
/// receive, and starts toward its depth on the first turn on which none waits. At depth 10, of a hit of one
/// DATA datagram and nine of 30, the case hands the pinger the DATA datagrams itself, a place of a slot at a
/// time in the order the receipts wait: the single one and a place of seven hits, whose batch of receipts the
/// transport refuses; a place of the other two, so nine receipts wait beside the free slot; a second place
/// of the first hit behind the next batch, of which the transport takes one receipt; and from there, each
/// batch taken whole, eight places whenever none is on the way. A receive behind the batch of eight would
/// queue eight receipts beside the ninth, turn after turn. The nine receipts leave with no request beside
/// the refused batch or the one taken in part, whose turn still receives; the first hit's second receipt and
/// the free slot's request leave right behind them, on the turn behind the whole batch's; and every row is
/// complete with the clock below a second, so no exchange's expiry let the request start.
#[test]
fn a_part_with_a_free_slot_hands_its_waiting_receipts_on_ahead_of_a_further_receive() {
    let ((mut near, far), probes, net) = wired(1024);
    let far = RefCell::new(far);
    // The DATA datagram `at` of the 270 of the nine hits of 30, a place of each slot in turn, and behind them
    // the one of the free slot's next hit.
    let hand = |at: u32| match at {
        270 => bare(&mut far.borrow_mut(), (DATA, 0, 11), (8076, 0)),
        _ => bare(
            &mut far.borrow_mut(),
            (DATA, 1 + at % 9, 2 + at % 9),
            (241_059, (at / 9) as u8),
        ),
    };
    bare(&mut far.borrow_mut(), (DATA, 0, 1), (8076, 0));
    (0..7).for_each(hand);
    let next = Cell::new(7);
    let clock = stepped(|_| {
        let from = next.get();
        if net.borrow().pending(0) == 0 && from < 271 {
            let wave = match from {
                7 => 2,
                9 => 1,
                _ => 8,
            };
            next.set((from + wave).min(271));
            (from..next.get()).for_each(hand);
        }
    });
    let mut section = [row(0, 0, 0); 10];
    section[0] = row(0, 1, 1);
    // The transport takes the ten requests a send each, refuses the send behind them and takes one datagram
    // of the next.
    *probes[0].caps.borrow_mut() = VecDeque::from([1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1]);
    let mut pinger = Pinger::new(&mut near, vec![241_059, 8076], storage(11));
    let span = pinger.closed(&section, false, 10, LOST_US, &clock);
    let sent = probes[0].stamps.borrow();
    let waited: Vec<(u8, u16, u8)> = (1..=9).map(|slot| (RECEIPT, slot, 1)).collect();
    assert_eq!(
        sent[10..19],
        waited,
        "one receipt, then the eight behind it"
    );
    let last = [(RECEIPT, 1, 2), (HELD, 0, 0)];
    assert_eq!(sent[19..21], last, "the ninth and the free slot's request");
    let rows = &pinger.rows;
    // The clock's reads from the tenth request to the eleventh: a receive and a turn's first read three times,
    // the first read of the turn whose batch leaves the queue empty, and the request's own.
    let reads = (rows[10].start_us - rows[9].start_us) / 1000;
    assert_eq!(reads, 8, "the turn behind the whole batch's");
    let whole = rows.len() == 11 && rows.iter().all(|row| !row.lost);
    assert!(whole && span.1 < LOST_US, "each row complete by {}", span.1);
}

/// One mechanism for both rate parts of a hit: a part at one exchange in flight requests each hit as a held
/// exchange. Over a clean link each hit of the 30-datagram object sends a receipt for each of its first three
/// windows, which name 8, 16 and 24, and none at the receive that ends it. That a slot's next request starts
/// its count at nothing is held by `a_held_exchange_whose_receipt_is_lost_ends_lost_a_second_behind_its_send`.
#[test]
fn a_part_at_one_exchange_in_flight_holds_its_hits_and_a_hit_that_ends_sends_no_receipt() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(64));
    pinger.closed(&[row(0, 0, 0)], false, 1, 60_000, &clock);
    let rows = pinger.rows.len();
    assert!(
        rows > 2 && pinger.rows.iter().all(|row| !row.lost),
        "{rows} rows"
    );
    let requests = (took_of(&probes[0], HELD), took_of(&probes[0], HIT));
    assert_eq!(requests, (rows, 0), "each hit a held exchange");
    let sent = probes[0].stamps.borrow();
    let receipts = sent.iter().filter(|sent| sent.0 == RECEIPT);
    let receipts: Vec<u8> = receipts.map(|sent| sent.2).collect();
    assert_eq!(receipts, [8, 16, 24].repeat(rows), "three receipts a hit");
}

/// WINDOW at 32 exchanges in flight, over a link that holds what both ends put on it and drops nothing. With
/// a responder that takes four turns for each clock read, a rate part of hits of the 30-datagram object never
/// has more than `8 * 32` DATA datagrams on the way to the pinger and loses no row, and with the pinger
/// taking no turn, 32 held hits put exactly their 32 windows on the way, over any number of the responder's
/// turns. With a responder that takes no turn and the DATA datagrams of 32 windows arriving a place of every
/// slot at a time, so that each receive counts for eight slots, the pinger puts exactly `32 + 8 * 32`
/// datagrams on the way to the responder, its requests and a receipt for each datagram, and no further one.
/// The case hands the pinger those DATA datagrams itself: a responder that read no request sent none, so the
/// last count is of what a pinger sends at the most and of no state the two ends of a part reach.
#[test]
fn a_held_part_at_depth_32_keeps_what_is_on_the_way_within_the_window_s_bound() {
    const DEPTH: usize = 32;
    let total = 241_059;
    let ((mut near, far), _probes, net) = wired(1024);
    let far = RefCell::new(far);
    let to_pinger = Cell::new(0);
    let clock = stepped(|_| {
        for _ in 0..4 {
            far.borrow_mut().answer();
            to_pinger.set(to_pinger.get().max(net.borrow().pending(0)));
        }
    });
    let mut pinger = Pinger::new(&mut near, vec![total], storage(4096));
    pinger.closed(&[row(0, 0, 0)], false, DEPTH, 300_000, &clock);
    let rows = pinger.rows.len();
    assert!(
        rows > DEPTH && pinger.rows.iter().all(|row| !row.lost),
        "{rows} rows"
    );
    let data = to_pinger.replace(0);
    assert!(
        DEPTH < data && data <= 8 * DEPTH,
        "{data} DATA datagrams on the way to the pinger at the most"
    );
    for _ in 0..DEPTH {
        assert!(pinger.start(false, 0, &clock));
    }
    for _ in 0..8 {
        clock();
    }
    let waiting = net.borrow().pending(0);
    assert_eq!(
        (waiting, to_pinger.get()),
        (8 * DEPTH, 8 * DEPTH),
        "32 windows on the way and no datagram past them"
    );
    drop(pinger);
    let ((mut near, mut far), probes, net) = wired(1024);
    let mut pinger = Pinger::new(&mut near, vec![total], storage(64));
    pinger.held = true;
    let clock = stepped(|_| {});
    for _ in 0..DEPTH {
        assert!(pinger.start(false, 0, &clock));
    }
    for place in 0..8 {
        for slot in 0..DEPTH as u32 {
            bare(&mut far, (DATA, slot, slot + 1), (total, place));
        }
    }
    for _ in 0..DEPTH + 2 {
        pinger.receive(&clock);
        pinger.flush(0);
    }
    let receipts = took_of(&probes[0], RECEIPT);
    assert_eq!(
        (receipts, net.borrow().pending(1)),
        (8 * DEPTH, DEPTH + 8 * DEPTH),
        "each request and a receipt for each datagram, on the way to a responder that reads none"
    );
}

/// A port's read that names itself by `mark`: five counts apart, so a line shows which read of which port it
/// holds and each count's place.
fn read_of(mark: u64) -> Counters {
    Some([mark, mark + 1, mark + 2, mark + 3, mark + 4])
}

/// The member `counters` of each rate part's two lines of a samples text, in the text's order: a part's
/// opening line ahead of its closing line. [`parts`] holds the member to the rate parts' two lines.
fn bounds(text: &str) -> Vec<&str> {
    let lines = text
        .lines()
        .filter_map(|line| line.split_once(",\"counters\":"));
    lines
        .map(|(_, counters)| counters.strip_suffix('}').unwrap())
        .collect()
}

/// COUNTERS: over the in-memory link, with a responder turn at each clock read and a script of eight reads for
/// each port, a rate part's opening line holds the read of each port made ahead of the part and its closing
/// line the one made behind it, each port's five counts in the order its read gave them: the pinger's own
/// port's by the function its caller gave the run, and the responder's by its answer to the ask of that bound.
/// The asks name the bounds one to eight under the pinger's word on slot 0, and each answer its ask's. Every
/// clock read notes how many reads each script has left and how many asks and answers the transports took. The
/// notes at a part's begin read and at its end read are equal, so no read of either port and no datagram of
/// the exchange stands inside a part's clocks, and the bounds around the parts used each read once. At the
/// clock read ahead of a part's begin read, which is the ask's, the responder's read is made and the pinger's
/// own is not: the own read stands behind the exchange, next to the begin read. A count is written as it was
/// read, whole and at its place: the two bounds of the part `hit` hold counts up to the greatest of 64 bits,
/// some lower behind the part than ahead of it and some higher, and each line holds its own read's. A read
/// behind a script's eighth fails the case.
#[test]
fn a_rate_part_s_lines_hold_both_ports_reads_at_its_bounds_and_its_clocks_hold_none() {
    let word = 0x0a0b_0c0d_0102_0304;
    let ((mut pinger, mut responder), probes) = ends();
    pinger.name_pinger(word);
    responder.count_by(finite);
    let script = |port: u64| {
        let mut reads: Vec<Counters> = (0..8).map(|read| read_of(port + 10 * read)).collect();
        reads[2] = Some([u64::MAX, port, 1 << 63, (1 << 32) + port, 0]);
        reads[3] = Some([u64::MAX - port, port + 1, u64::MAX, 1 << 32, 0]);
        reads
    };
    for (probe, port) in probes.iter().zip([100, 200]) {
        probe.reads.borrow_mut().extend(script(port));
        probe.returned.replace(Some(Vec::new()));
    }
    let responder = RefCell::new(responder);
    let notes = RefCell::new(Vec::new());
    let clock = stepped(|now_us| {
        responder.borrow_mut().answer();
        let left = |probe: &Probe| probe.reads.borrow().len();
        let took = [took_of(&probes[0], ASK), took_of(&probes[1], TOLD)];
        let note = [left(&probes[0]), left(&probes[1]), took[0], took[1]];
        notes.borrow_mut().push((now_us, note));
    });
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    run(&mut pinger, inputs, rows, &clock, finite, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let written = |port: u64, read: usize| {
        let counts = script(port)[read].expect("each read gives its counts");
        format!("{counts:?}").replace(' ', "")
    };
    let expected: Vec<String> = (0..8)
        .map(|read| {
            format!(
                "{{\"client\":{},\"owner\":{}}}",
                written(100, read),
                written(200, read)
            )
        })
        .collect();
    assert_eq!(bounds(&text), expected);
    let noted = |at_us: u64| {
        let notes = notes.borrow();
        let read = notes.iter().find(|(now_us, _)| *now_us == at_us);
        read.expect("a stamp of a part is a clock read").1
    };
    let read = parts(&text);
    for (at, part) in read.iter().enumerate().skip(1) {
        // The bound ahead of the part is the run's `2 * at - 1`th.
        let used = 2 * at - 1;
        let ahead = [8 - used, 8 - used, used, used];
        let asked = [9 - used, 8 - used, used, used];
        assert_eq!(noted(part.begin_us - 1000), asked, "{} is asked", part.name);
        assert_eq!(noted(part.begin_us), ahead, "{} begins", part.name);
        assert_eq!(noted(part.ended()), ahead, "{} ends", part.name);
    }
    assert_eq!(notes.borrow().last().unwrap().1, [0, 0, 8, 8]);
    assert!(!text.lines().nth(1).unwrap().contains("counters"));
    for (probe, kind, place) in [(&probes[1], ASK, 0), (&probes[0], TOLD, 1)] {
        let returned = probe.returned.borrow();
        let exchanged = returned.as_ref().unwrap().iter();
        let exchanged: Vec<Stamped> = exchanged
            .filter(|read| read.kind == kind)
            .copied()
            .collect();
        let named: Vec<Stamped> = (1..=8)
            .map(|sequence| Stamped {
                kind,
                slot: 0,
                sequence,
                total: 0,
                place,
                pinger: word,
            })
            .collect();
        assert_eq!(exchanged, named);
    }
}

/// COUNTERS: a read that gives none and a closing answer that does not arrive are written `null`, and no
/// count stands in their place. The responder's transport does not take the answer of the first rate
/// part's closing bound: that bound's line holds `null` for the responder's port, written a second behind
/// its ask, the responder read its port on the turn that took the ask all the same, so the later bounds
/// hold its later reads, and the next part runs behind the answer of its own opening ask. The
/// pinger's own read gives none at the second rate part's two bounds, and the responder's read gives none at
/// the third's first: its answer says so at once, the pinger waits no second for it, and the part runs.
#[test]
fn a_read_that_gives_none_and_an_answer_that_does_not_arrive_are_written_null() {
    let ((mut pinger, mut responder), probes) = ends();
    responder.count_by(finite);
    for (probe, port, none) in [(&probes[0], 100, [2, 3]), (&probes[1], 200, [4, 4])] {
        let reads = (0..8).map(|read| read_of(port + 10 * read).filter(|_| !none.contains(&read)));
        probe.reads.borrow_mut().extend(reads);
    }
    let responder = RefCell::new(responder);
    let dropped = Cell::new(false);
    let clock = stepped(|_| {
        // The responder's next send, the answer of the second ask on the way, takes nothing.
        if took_of(&probes[0], ASK) == 2 && !dropped.replace(true) {
            probes[1].caps.borrow_mut().push_back(0);
        }
        responder.borrow_mut().answer();
    });
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    run(&mut pinger, inputs, rows, &clock, finite, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let expected = [
        r#"{"client":[100,101,102,103,104],"owner":[200,201,202,203,204]}"#,
        r#"{"client":[110,111,112,113,114],"owner":null}"#,
        r#"{"client":null,"owner":[220,221,222,223,224]}"#,
        r#"{"client":null,"owner":[230,231,232,233,234]}"#,
        r#"{"client":[140,141,142,143,144],"owner":null}"#,
        r#"{"client":[150,151,152,153,154],"owner":[250,251,252,253,254]}"#,
        r#"{"client":[160,161,162,163,164],"owner":[260,261,262,263,264]}"#,
        r#"{"client":[170,171,172,173,174],"owner":[270,271,272,273,274]}"#,
    ];
    assert_eq!(bounds(&text), expected);
    assert_eq!(
        (took_of(&probes[0], ASK), took_of(&probes[1], TOLD)),
        (8, 7),
        "each bound asked once, and no answer sent a second time"
    );
    let read = parts(&text);
    let waited = |at: usize| read[at].begin_us - read[at - 1].ended();
    assert!(waited(1) < 10_000, "{}", waited(1));
    assert!((1_000_000..1_004_000).contains(&waited(2)), "{}", waited(2));
    assert!(waited(3) < 10_000, "{}", waited(3));
}

/// COUNTERS: a rate part whose opening ask got no answer inside its second is not started. Over the
/// in-memory link, with a script of a whole run's eight reads for each port, the
/// run's fifth bound, the opening of `fill-1`, its fourth part, gets no answer inside its second in two
/// runs. In the first the responder's transport does not take the answer. In the second the responder takes
/// no turn from the clock read that follows the ask's offer until the read that ends the ask's second, on
/// which it reads its port and sends its answer ahead of the pinger's test of that read: the pinger ends
/// the ask there and takes no answer. Each run
/// ends with the refusal, which names the part, its place among the run's five, the bound and the second.
/// The last clock read is the one a second behind the read that followed the ask's offer, so the run made
/// no begin read; the pinger's script holds four reads still, so it read its own port at the four bounds
/// before and not at this one, and the responder's holds three, the fifth read made for the ask; and the
/// samples text ends with the closing line of `hit` and holds no line of `fill-1`.
#[test]
fn a_rate_part_whose_opening_ask_got_no_answer_inside_its_second_is_not_started() {
    for late in [false, true] {
        let ((mut pinger, mut responder), probes, net) = wired(64);
        responder.count_by(finite);
        for (probe, port) in [(&probes[0], 100), (&probes[1], 200)] {
            let reads = (0..8).map(|read| read_of(port + 10 * read));
            probe.reads.borrow_mut().extend(reads);
        }
        let responder = RefCell::new(responder);
        // The clock read that follows the offer of the fifth ask, and the last clock read.
        let (asked_us, last_us) = (Cell::new(None), Cell::new(0));
        let clock = stepped(|now_us| {
            last_us.set(now_us);
            if took_of(&probes[0], ASK) == 5 && asked_us.get().is_none() {
                asked_us.set(Some(now_us));
                if !late {
                    // The responder's next send, the answer of the ask on the way, takes nothing.
                    probes[1].caps.borrow_mut().push_back(0);
                }
            }
            let second = asked_us.get().map(|asked_us: u64| asked_us + 1_000_000);
            if !late || second.is_none_or(|second| now_us >= second) {
                responder.borrow_mut().answer();
            }
        });
        let mut out = Vec::new();
        let inputs = (&plan(), &tape(), COMMIT);
        let rows = reserved(&plan(), &tape()).unwrap();
        let ended = run(&mut pinger, inputs, rows, &clock, finite, &mut out);
        let refusal = "the part fill-1, part 4 of the run's 5, is not started: the ask of its opening bound, bound 5 of the run's 8, got no answer within 1 second";
        assert_eq!(ended, Err(refusal.to_owned()));
        let asked_us = asked_us.get().expect("the fifth ask left");
        assert_eq!(
            last_us.get(),
            asked_us + 1_000_000,
            "no clock read behind the one that ended the ask's second"
        );
        let left = |probe: &Probe| probe.reads.borrow().len();
        assert_eq!(
            (left(&probes[0]), left(&probes[1])),
            (4, 3),
            "the pinger's own port read at four bounds, and the responder's for the fifth ask"
        );
        // The answer that left behind the second stands on the way to the pinger, which took none of it.
        let answers = (took_of(&probes[1], TOLD), net.borrow().pending(0));
        assert_eq!(answers, if late { (5, 1) } else { (4, 0) });
        assert_eq!(took_of(&probes[0], ASK), 5, "no ask behind the refused one");
        let text = String::from_utf8(out).unwrap();
        let closing = text.lines().last().unwrap();
        assert!(
            closing.starts_with("{\"part\":\"hit\",\"end_us\":"),
            "{closing}"
        );
        assert!(!text.contains("\"part\":\"fill-1\"") && text.ends_with('\n'));
    }
}

/// COUNTERS: a run whose responder answers no ask ends at its first rate part. The responder takes no
/// turn: the open part's rows end lost, and the run ends with the refusal of `hit-1`, its second part, at
/// the first of its eight bounds. The pinger sent one ask and no held request and made no read of its own
/// port, whose script holds a whole run's eight reads still, and the samples text ends with the open
/// part's closing line.
#[test]
fn a_run_whose_responder_answers_no_ask_ends_at_its_first_rate_part() {
    let ((mut pinger, _responder), probes) = ends();
    probes[0].reads.borrow_mut().extend((1..=8).map(read_of));
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    let ended = run(
        &mut pinger,
        inputs,
        rows,
        &stepped(|_| {}),
        finite,
        &mut out,
    );
    let refusal = "the part hit-1, part 2 of the run's 5, is not started: the ask of its opening bound, bound 1 of the run's 8, got no answer within 1 second";
    assert_eq!(ended, Err(refusal.to_owned()));
    let sent = (took_of(&probes[0], ASK), took_of(&probes[0], HELD));
    assert_eq!((sent, probes[0].reads.borrow().len()), ((1, 0), 8));
    let text = String::from_utf8(out).unwrap();
    let closing = text.lines().last().unwrap();
    assert!(
        closing.starts_with("{\"part\":\"open\",\"end_us\":"),
        "{closing}"
    );
    assert!(!text.contains("\"part\":\"hit-1\"") && text.ends_with('\n'));
}

/// The five counts of the answer `datagram` holds, read from its bytes apart from the pinger's reading.
fn counts_of(datagram: &[u8]) -> Vec<u64> {
    let (counts, _) = datagram[COUNTS_AT..COUNTS_AT + 40].as_chunks::<8>();
    counts
        .iter()
        .map(|count| u64::from_le_bytes(*count))
        .collect()
}

/// Hands `end`'s transport one header of `kind` under `slot`, `bound` and `word`, of an object of `total`
/// bytes, with `mark` at its place and `counts` where an answer holds them, and `longer` bytes of the end's
/// source behind its header: an ask or an answer, or a request or a receipt under a pinger's word, whose
/// `bound` is its sequence and whose `mark` is a receipt's count.
fn hands<'a>(
    end: &mut End<'_, 'a, impl Datagrams<'a>>,
    (kind, slot, bound, total): (u8, u32, u32, u32),
    word: u64,
    (mark, counts): (u8, [u64; COUNTERS]),
    longer: usize,
) {
    let mut header = [0; HEADER_LEN];
    stamp(&mut header, kind, slot, bound, total);
    header[PINGER_AT..PINGER_AT + 8].copy_from_slice(&word.to_le_bytes());
    header[PLACE] = mark;
    for (at, count) in counts.iter().enumerate() {
        header[COUNTS_AT + 8 * at..][..8].copy_from_slice(&count.to_le_bytes());
    }
    let mut datagram = Outgoing {
        peer: PeerId(0),
        header: &header,
        payload: [Payload::EMPTY; 2],
    };
    if longer > 0 {
        let range = end.source.source(0..longer);
        datagram.payload[0] = Payload::Retained(range.expect("the source holds the bytes"));
    }
    assert_eq!(end.link.send(&[datagram]), Ok(1));
}

/// Hands `end`'s transport one answer in its form under `bound` and `word` that holds `counts`, with `longer`
/// bytes of the end's source behind its header.
fn tells<'a>(
    end: &mut End<'_, 'a, impl Datagrams<'a>>,
    (bound, word): (u32, u64),
    counts: Counters,
    longer: usize,
) {
    let held = (u8::from(counts.is_some()), counts.unwrap_or_default());
    hands(end, (TOLD, 0, bound, 0), word, held, longer);
}

/// Hands `end`'s transport one ask in its form under `word` and `bound`.
fn ask<'a>(end: &mut End<'_, 'a, impl Datagrams<'a>>, word: u64, bound: u32) {
    hands(end, (ASK, 0, bound, 0), word, (0, [0; COUNTERS]), 0);
}

/// The responder's turn, and what the pinger's transport then returns: each datagram's header, its length,
/// the wire slot its bytes name and the five counts its header holds at [`COUNTS_AT`].
fn turn(
    near: &mut End<'static, 'static, Counted<LinkEnd<'static>>>,
    far: &mut End<'static, 'static, Counted<LinkEnd<'static>>>,
) -> Vec<(Stamped, usize, [u8; 2], Vec<u64>)> {
    far.answer();
    let mut into = [const { None }; 8];
    let mut meta = [Received::default(); 8];
    let got = near.link.receive(near.pool, &mut into, &mut meta).unwrap();
    let returned = into.iter_mut().take(got);
    let returned = returned.map(|lease| {
        let lease = lease.take().expect("a returned datagram");
        let bytes = lease.bytes();
        let wire = [bytes[REQUEST_AT], bytes[REQUEST_AT + 1]];
        (stamped(bytes).unwrap(), bytes.len(), wire, counts_of(bytes))
    });
    returned.collect()
}

/// COUNTERS: the responder answers an ask in its form on the turn that takes it, with one read of its port, by
/// one header under slot 0 and the ask's bound and word: 1 at its place and the five counts from byte 104,
/// eight bytes each in little-endian order, each count whole, where the read gave them, and zero in both
/// places where it gave none, as an end does that was given no read. A read of five zeros is a read: its
/// answer holds the mark. FLOW: the answer leaves from the port of slot 0. The answer stands under the ask's
/// word, the word of the held exchanges, whose pinger the end serves. An ask moves no run: two held
/// exchanges at their windows,
/// one on the ask's slot, keep their sequences, their windows and their order of sending through the asks,
/// and a receipt behind the asks opens its run's window as before. Each bound is answered once: a second
/// copy of an ask and an ask of an earlier bound get no read and no answer. An ask out of its form gets
/// none either: one with a byte behind its header, on another slot, which holds an exchange of the ask's
/// pinger as well, with object bytes, with a place, of a
/// bound above the run's eight and of the bound zero, the last two also ahead of the first answer, where
/// the end keeps no bound under the word. Of two asks in one receive the responder answers the
/// higher bound, by one read, an ask out of its form at a bound above both taking neither's place, and the
/// script's last read is spent: a further read would fail the case.
#[test]
fn an_ask_is_answered_by_one_read_of_the_port_and_moves_no_run_of_its_slot() {
    let total = 241_059;
    let word: u64 = 0x1122_3344_5566_7788;
    let ((mut near, mut far), probes) = ends_over(128);
    for slot in [7, 0] {
        hands(
            &mut near,
            (HELD, slot, 1, total),
            word,
            (0, [0; COUNTERS]),
            0,
        );
    }
    far.answer();
    far.answer();
    let held = |far: &End<'static, 'static, Counted<LinkEnd<'static>>>| {
        let run = |slot: usize| {
            let run = far.slots[slot];
            (run.sequence, run.out, run.heard, run.queued)
        };
        let order: Vec<u32> = far.sending.iter().copied().collect();
        ([run(7), run(0)], order)
    };
    let stood = ([(1, 22, 0, true); 2], vec![7, 0]);
    assert_eq!(held(&far), stood, "two held runs at their windows");
    assert_eq!(taken(&mut near).len() + taken(&mut near).len(), 16);
    let ask = |near: &mut End<'static, 'static, Counted<LinkEnd<'static>>>,
               (slot, bound, total): (u32, u32, u32),
               (place, longer): (u8, usize)| {
        hands(
            near,
            (ASK, slot, bound, total),
            word,
            (place, [0; COUNTERS]),
            longer,
        );
    };
    let told = |bound: u32, mark: u8, counts: [u64; COUNTERS]| {
        let read = Stamped {
            kind: TOLD,
            slot: 0,
            sequence: bound,
            total: 0,
            place: mark,
            pinger: word,
        };
        vec![(read, HEADER_LEN, [0, 0], counts.to_vec())]
    };
    // A bound outside the run's eight is no ask under a served word of which the end keeps no bound, either.
    for bound in [0, 9] {
        ask(&mut near, (0, bound, 0), (0, 0));
        assert_eq!(turn(&mut near, &mut far), [], "the bound {bound}");
    }
    ask(&mut near, (0, 1, 0), (0, 0));
    let unread = turn(&mut near, &mut far);
    assert_eq!(unread, told(1, 0, [0; 5]), "an end that was given no read");
    far.count_by(finite);
    let wide = [u64::MAX, 1 << 63, (1 << 32) + 1, 0, 7];
    let reads = [Some(wide), None, Some([0; 5]), read_of(9)];
    probes[1].reads.borrow_mut().extend(reads);
    ask(&mut near, (0, 2, 0), (0, 0));
    assert_eq!(turn(&mut near, &mut far), told(2, 1, wide));
    ask(&mut near, (0, 3, 0), (0, 0));
    let none = turn(&mut near, &mut far);
    assert_eq!(none, told(3, 0, [0; 5]), "a read that gave none");
    ask(&mut near, (0, 4, 0), (0, 0));
    let zeros = turn(&mut near, &mut far);
    assert_eq!(zeros, told(4, 1, [0; 5]), "a read of five zeros");
    // No read and no answer: a second copy, an earlier bound, and each ask out of its form.
    for (form, longer) in [
        ((0, 4, 0), (0, 0)),
        ((0, 2, 0), (0, 0)),
        ((0, 5, 0), (0, 1)),
        ((7, 5, 0), (0, 0)),
        ((0, 5, 1), (0, 0)),
        ((0, 9, 0), (0, 0)),
        ((0, 0, 0), (0, 0)),
    ] {
        ask(&mut near, form, longer);
        assert_eq!(turn(&mut near, &mut far), [], "{form:?} {longer:?}");
    }
    // An ask with a place is a header no end sends: it goes past the probe of the cases' transport.
    let mut placed = [0; HEADER_LEN];
    stamp(&mut placed, ASK, 0, 5, 0);
    placed[PINGER_AT..PINGER_AT + 8].copy_from_slice(&word.to_le_bytes());
    placed[PLACE] = 1;
    let placed = Outgoing {
        peer: PeerId(0),
        header: &placed,
        payload: [Payload::EMPTY; 2],
    };
    assert_eq!(near.link.under.send(&[placed]), Ok(1));
    assert_eq!(turn(&mut near, &mut far), [], "an ask with a place");
    assert_eq!(
        (probes[1].reads.borrow().len(), took_of(&probes[1], TOLD)),
        (1, 4),
        "one read and one answer a bound"
    );
    ask(&mut near, (0, 5, 0), (0, 0));
    ask(&mut near, (0, 6, 0), (0, 0));
    ask(&mut near, (0, 7, 1), (0, 0));
    let higher = turn(&mut near, &mut far);
    assert_eq!(
        higher,
        told(6, 1, read_of(9).unwrap()),
        "two asks in one receive"
    );
    ask(&mut near, (0, 5, 0), (0, 0));
    assert_eq!(
        turn(&mut near, &mut far),
        [],
        "the bound that was passed over"
    );
    assert_eq!(took_of(&probes[1], TOLD), 5);
    assert_eq!(held(&far), stood, "the runs as they stood");
    hands(
        &mut near,
        (RECEIPT, 0, 1, total),
        word,
        (8, [0; COUNTERS]),
        0,
    );
    far.answer();
    let opened = ([(1, 22, 0, true), (1, 14, 8, true)], vec![7, 0]);
    assert_eq!(held(&far), opened, "the window a receipt opens");
    assert_eq!((COUNTS_AT, BOUNDS), (104, 8));
}

/// COUNTERS: the responder reads its port only for the pinger whose requests it serves, the pinger of the
/// exchange that slot 0 holds. The port's script holds the live pinger's three reads and one more, which
/// the case finds unread at its end. An end that took no request gives no read and no answer to an ask in
/// its form: under a pinger's
/// word, as a copy of an ended run's ask is, and under the word zero, which an idle slot holds. A request
/// that the end serves on another slot makes its pinger none whose asks it answers. The live pinger's ask
/// that one receive returns ahead of its first request on slot 0 gets none: the turn holds an ask to the
/// slot as it reads the ask. Behind that request the earlier word's ask and the word zero's get none, the
/// live pinger's bounds get one read each, and a second copy of each gets none. The second bound's ask
/// stands in one receive ahead of a newer request of its pinger: the turn sends the answer under the ask's
/// bound and then the request's DATA datagrams. A turn that answers no ask sends its request's DATA
/// datagrams all the same: a second copy of an ask ahead of a newer request of its pinger, and an ask
/// ahead of the request by which another pinger takes the slot. That ask's bound is answered once its
/// pinger, back on the slot, asks it again, in a receive in which the slot changes hands and back behind
/// the ask.
#[test]
fn the_responder_reads_its_port_only_for_the_pinger_whose_exchange_slot_0_holds() {
    let ((mut near, mut far), probes) = ends();
    far.count_by(finite);
    probes[1].reads.borrow_mut().extend((1..=4).map(read_of));
    let (gone, live) = (0x0102_0304_0506_0708, 0x1112_1314_1516_1718);
    // What the pinger's transport returns behind the responder's turn: each datagram's kind, word and
    // sequence or bound, and the first count its header holds.
    let mut returned = |near: &mut End<'static, 'static, Counted<LinkEnd<'static>>>| {
        let sent = turn(near, &mut far).into_iter();
        let sent =
            sent.map(|(read, _, _, counts)| (read.kind, read.pinger, read.sequence, counts[0]));
        sent.collect::<Vec<_>>()
    };
    for word in [gone, 0] {
        ask(&mut near, word, 1);
        assert_eq!(returned(&mut near), [], "{word:#x} at a fresh end");
    }
    hands(&mut near, (HIT, 3, 1, 8076), gone, (0, [0; COUNTERS]), 0);
    ask(&mut near, gone, 1);
    let served = [(DATA, gone, 1, 0)];
    assert_eq!(returned(&mut near), served, "a request on slot 3 alone");
    ask(&mut near, live, 1);
    worded(&mut near, live, 1);
    assert_eq!(
        returned(&mut near),
        [(DATA, live, 1, 0); 2],
        "an ask ahead of its pinger's first request on slot 0"
    );
    for word in [gone, 0] {
        ask(&mut near, word, 1);
        assert_eq!(returned(&mut near), [], "{word:#x} behind that request");
    }
    ask(&mut near, live, 1);
    assert_eq!(returned(&mut near), [(TOLD, live, 1, 1)]);
    ask(&mut near, live, 1);
    assert_eq!(returned(&mut near), [], "a second copy");
    ask(&mut near, live, 2);
    worded(&mut near, live, 5);
    assert_eq!(
        returned(&mut near),
        [(TOLD, live, 2, 2), (DATA, live, 5, 0), (DATA, live, 5, 0)],
        "an ask ahead of a newer request of its pinger"
    );
    ask(&mut near, live, 2);
    worded(&mut near, live, 6);
    assert_eq!(
        returned(&mut near),
        [(DATA, live, 6, 0); 2],
        "a second copy ahead of a newer request"
    );
    ask(&mut near, live, 3);
    worded(&mut near, gone, 1);
    assert_eq!(
        returned(&mut near),
        [(DATA, gone, 1, 0); 2],
        "an ask ahead of the request that takes the slot from its pinger"
    );
    worded(&mut near, live, 7);
    ask(&mut near, live, 3);
    worded(&mut near, gone, 2);
    worded(&mut near, live, 8);
    assert_eq!(
        returned(&mut near),
        [(TOLD, live, 3, 3), (DATA, live, 8, 0), (DATA, live, 8, 0)],
        "the slot changes hands and back behind the ask"
    );
    assert_eq!(
        (probes[1].reads.borrow().len(), took_of(&probes[1], TOLD)),
        (1, 3)
    );
}

/// COUNTERS and PREPARED: the responder's turn that takes an ask runs inside the memory that stood before
/// it. Over the in-memory link, whose own work is not counted, the turn that reads the port and answers
/// the served pinger's ask allocates nothing, and neither does the turn that gives a second copy of that
/// ask none. The port's script holds the one read and one more, which stays unread.
#[test]
fn a_turn_that_takes_an_ask_allocates_nothing() {
    let ((mut near, mut far), probes) = ends();
    far.count_by(finite);
    probes[1].reads.borrow_mut().extend((1..=2).map(read_of));
    for probe in &probes {
        probe.sent.borrow_mut().reserve(64);
        probe.stamps.borrow_mut().reserve(64);
    }
    let word = 0x1122_3344_5566_7788;
    worded(&mut near, word, 1);
    far.answer();
    let mut counted = || {
        ask(&mut near, word, 1);
        let before = crate::instrument::allocations();
        far.answer();
        crate::instrument::allocations() - before
    };
    assert_eq!(
        (counted(), counted()),
        (0, 0),
        "allocations of the turn that answers and of the turn that gives a second copy none"
    );
    let returned = taken(&mut near).into_iter();
    let returned: Vec<(u8, u32)> = returned.map(|read| (read.kind, read.sequence)).collect();
    assert_eq!(returned, [(DATA, 1), (DATA, 1), (TOLD, 1)]);
    assert_eq!(
        (probes[1].reads.borrow().len(), took_of(&probes[1], TOLD)),
        (1, 1)
    );
}

/// COUNTERS: the responder answers the asks of the pinger whose exchange slot 0 holds, keeps the highest
/// bound it answered under each pinger's word and forgets none. Each answer below is one read of a script
/// that holds one read more than the answers, which the case finds unread at its end, and each pinger
/// sends a request on slot 0 ahead of its asks, which takes the slot for the first four. While another
/// pinger's exchange holds slot 0, a pinger's asks get no read and no answer: a second
/// copy, an earlier bound and a bound it never asked. Once a later request of that pinger took the slot
/// back, a second copy of its answered ask and an earlier bound still get none, its next bound is answered
/// and a second copy of that one gets none: an end that keeps the word and the bound it answered last
/// alone, or the first bound it answered under a word, answers one of them again. Of two pingers' asks in
/// one receive the turn answers the served pinger's alone, at the highest bound that pinger asked, which
/// stands neither first nor last among them, and the other pinger's gets none on that turn and on the
/// next, whose receive is empty: the responder keeps no ask for a later turn. A turn that answers each
/// ask, the
/// receive's first or last ask, or the last pinger it read an ask of, gives another answer. An ask of the
/// served pinger gets none where a request of another pinger takes the slot behind it in the same
/// receive; and where that pinger's ask stands behind its request there, that ask alone is answered, at a
/// lower bound than the first pinger's and, for the fourth pinger, at the third's own bound. A
/// fourth pinger is answered behind its request; a fifth pinger's request is dropped by the slot, so its
/// asks get none at any bound, and the fourth is answered behind them. The first pinger, back on the slot
/// once more, gets none at its kept bound and one answer at the bound that the handoff refused, which the
/// end did not keep. Where the slot goes to another pinger and back behind the first pinger's ask in one
/// receive, with an ask of the other pinger between the two requests, at a bound the end answered and at
/// one it did not, the first pinger's ask is answered and the other's gets none.
#[test]
fn a_bound_is_answered_once_behind_other_pingers_asks_and_a_fifth_pinger_s_ask_gets_none() {
    let ((mut near, mut far), probes) = ends();
    far.count_by(finite);
    probes[1].reads.borrow_mut().extend((1..=11).map(read_of));
    // The word and the bound of each answer of the responder's turn, with the read it holds.
    let mut answers = |near: &mut End<'static, 'static, Counted<LinkEnd<'static>>>| {
        let told = turn(near, &mut far).into_iter();
        let told = told.filter(|(read, ..)| read.kind == TOLD);
        let told = told.map(|(read, _, _, counts)| (read.pinger, read.sequence, counts[0]));
        told.collect::<Vec<_>>()
    };
    let [a, b, c, d, e] = [0xa1, 0xb2, 0xc3, 0xd4, 0xe5];
    worded(&mut near, a, 1);
    ask(&mut near, a, 2);
    assert_eq!(answers(&mut near), [(a, 2, 1)]);
    worded(&mut near, b, 1);
    ask(&mut near, b, 1);
    assert_eq!(answers(&mut near), [(b, 1, 2)]);
    for bound in [2, 1, 3] {
        ask(&mut near, a, bound);
        assert_eq!(
            answers(&mut near),
            [],
            "the bound {bound} while another pinger holds slot 0"
        );
    }
    worded(&mut near, a, 2);
    for bound in [2, 1] {
        ask(&mut near, a, bound);
        assert_eq!(
            answers(&mut near),
            [],
            "the bound {bound} behind another pinger's ask"
        );
    }
    ask(&mut near, a, 3);
    assert_eq!(answers(&mut near), [(a, 3, 3)]);
    ask(&mut near, a, 3);
    assert_eq!(answers(&mut near), [], "a second copy of the raised bound");
    ask(&mut near, b, 4);
    ask(&mut near, a, 5);
    ask(&mut near, a, 4);
    ask(&mut near, b, 3);
    assert_eq!(
        answers(&mut near),
        [(a, 5, 4)],
        "the served pinger's highest bound, among another pinger's asks"
    );
    assert_eq!(answers(&mut near), [], "no ask is kept for a later turn");
    ask(&mut near, a, 6);
    worded(&mut near, b, 2);
    assert_eq!(
        answers(&mut near),
        [],
        "an ask ahead of the request that took the slot from its pinger"
    );
    ask(&mut near, b, 2);
    worded(&mut near, c, 1);
    ask(&mut near, c, 1);
    assert_eq!(
        answers(&mut near),
        [(c, 1, 5)],
        "of the asks around a request that takes the slot, its pinger's"
    );
    ask(&mut near, c, 2);
    worded(&mut near, d, 1);
    ask(&mut near, d, 2);
    assert_eq!(
        answers(&mut near),
        [(d, 2, 6)],
        "of two pingers' asks at one bound, the one whose request took the slot"
    );
    worded(&mut near, e, 1);
    for bound in [1, 8] {
        ask(&mut near, e, bound);
        assert_eq!(answers(&mut near), [], "a fifth pinger's bound {bound}");
    }
    ask(&mut near, d, 3);
    assert_eq!(
        answers(&mut near),
        [(d, 3, 7)],
        "the slot dropped the fifth's request and serves the fourth"
    );
    worded(&mut near, a, 3);
    ask(&mut near, a, 5);
    assert_eq!(answers(&mut near), [], "the bound kept through each change");
    ask(&mut near, a, 6);
    assert_eq!(
        answers(&mut near),
        [(a, 6, 8)],
        "the bound that the handoff refused"
    );
    // Each ask of the first pinger, the other pinger's ask and the read of the answer, with the two
    // pingers' next sequences on the slot.
    for (bound, other, read, (taking, back)) in [(7, 1, 9, (3, 4)), (8, 5, 10, (4, 5))] {
        ask(&mut near, a, bound);
        worded(&mut near, b, taking);
        ask(&mut near, b, other);
        worded(&mut near, a, back);
        assert_eq!(
            answers(&mut near),
            [(a, bound, read)],
            "the slot changes hands and back around another pinger's ask at the bound {other}"
        );
    }
    assert_eq!(
        (probes[1].reads.borrow().len(), took_of(&probes[1], TOLD)),
        (1, 10)
    );
}

/// COUNTERS: the pinger takes the answer under its word and the bound it asked at, a header alone, and no
/// other. An answer of a later bound, one of another word, one with a byte behind its header, one the transport
/// cut, one of another peer and a header of another kind under the word and the bound, an ask's own in an
/// answer's form, are dropped, and the
/// ask returns no answer, which is no answered none, a second behind the clock read that
/// follows its offer. At the next bound an answer of the bound before, which the path delivered late, is dropped
/// ahead of the bound's own, whose counts the pinger returns at once: so are three answers under the word and
/// the bound that stand out of an answer's form, one with a mark of 2, one on another slot and one with
/// object bytes, each ahead of the bound's own in one receive. An answer that holds five zeros under
/// its mark gives five counts, and no missing read.
#[test]
fn the_pinger_takes_the_answer_of_its_word_and_its_bound_alone() {
    let word = 0x1122_3344_5566_7788;
    let ((mut near, far), probes) = ends();
    near.name_pinger(word);
    let far = RefCell::new(far);
    let reads = Cell::new(0_u32);
    let clock = stepped(|_| {
        let mut far = far.borrow_mut();
        match reads.replace(reads.get() + 1) {
            0 => {
                tells(&mut far, (2, word), read_of(10), 0);
                tells(&mut far, (1, word + 1), read_of(20), 0);
                tells(&mut far, (1, word), read_of(30), 1);
                ask(&mut far, word, 1);
            }
            read @ 1..=2 => {
                probes[0].marked.set(read as u8);
                tells(&mut far, (1, word), read_of(40), 0);
            }
            1001 => {
                tells(&mut far, (1, word), read_of(50), 0);
                let wrong = read_of(70).unwrap();
                hands(&mut far, (TOLD, 0, 2, 0), word, (2, wrong), 0);
                hands(&mut far, (TOLD, 3, 2, 0), word, (1, wrong), 0);
                hands(&mut far, (TOLD, 0, 2, 1), word, (1, wrong), 0);
                tells(&mut far, (2, word), read_of(60), 0);
            }
            1002 => tells(&mut far, (3, word), Some([0; 5]), 0),
            _ => {}
        }
    });
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(8));
    assert_eq!(pinger.ask(&clock), None, "no answer of the first bound");
    assert_eq!(
        (reads.get(), probes[0].received.get()),
        (1001, 6),
        "a second of reads behind the first, and each answer returned and dropped"
    );
    assert_eq!(pinger.ask(&clock), Some(read_of(60)));
    assert_eq!((reads.get(), probes[0].received.get()), (1002, 11));
    assert_eq!(
        pinger.ask(&clock),
        Some(Some([0; 5])),
        "five zeros are five counts"
    );
    assert_eq!(took_of(&probes[0], ASK), 3, "one ask a bound");
    // The counting transport gives each datagram its link drew, which its probe counted as handed on. The probe's count is taken and set to zero, so a member that gave that tally in the link's place reads zero.
    rx_drawn_stands(
        &mut near.link,
        near.pool,
        probes[0].received.replace(0) as u64,
    );
}

/// COUNTERS: the ask's second is held to the microsecond, on a clock whose reads stand off the stepped
/// clock's grid of a thousand. The second runs from the read that follows the ask's offer, here 37. An
/// answer on the way at the read 999,999 microseconds behind that one is returned with its counts. In the
/// next ask the clock goes from 999,999 microseconds behind its first read to 1,000,001, with an answer on
/// the way at that read: the ask ends with no answer and leaves that one untaken. The clock's script holds
/// the five reads the two asks make and fails the case on a sixth.
#[test]
fn the_ask_s_second_ends_between_two_clock_reads_off_the_grid() {
    let word = 0x1122_3344_5566_7788;
    let ((mut near, far), probes, net) = wired(64);
    near.name_pinger(word);
    let far = RefCell::new(far);
    // Each read of the clock, and the bound of the answer that the responder's end sends ahead of it.
    let script = [
        (37, 0),
        (1_000_036, 1),
        (2_000_037, 0),
        (3_000_036, 0),
        (3_000_038, 2),
    ];
    let reads = RefCell::new(VecDeque::from(script));
    let clock = || {
        let read = reads.borrow_mut().pop_front();
        let (now_us, bound) = read.expect("a clock read behind the script's last");
        if bound > 0 {
            let counts = read_of(u64::from(bound));
            tells(&mut far.borrow_mut(), (bound, word), counts, 0);
        }
        now_us
    };
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(8));
    assert_eq!(
        pinger.ask(&clock),
        Some(read_of(1)),
        "an answer a microsecond inside the second"
    );
    assert_eq!(
        pinger.ask(&clock),
        None,
        "the second ran out between two reads"
    );
    assert_eq!(
        (reads.borrow().len(), net.borrow().pending(0)),
        (0, 1),
        "each read made, and the late answer on the way"
    );
    assert_eq!(took_of(&probes[0], ASK), 2, "one offer an ask");
}

/// COUNTERS: an ask or an answer whose post the transport left uncertain counts as taken and is handed over no
/// second time, and the transport's own turn stands between that post and the end's next send. The pinger's
/// turn follows each offer of an ask, so the ask whose one offer the device may hold is answered. A
/// responder's answer that met such a post is the transport's, and the batch that the same turn offers behind
/// it meets a transport whose recovery is due: the flush runs the transport's turn, and the batch leaves on
/// the responder's next turn. An ask of which the transport takes no offer for its second but the last, which
/// it left uncertain, gives none, since its second ran out at the clock read behind that offer. The
/// transport's turn stands behind that last offer as well: the next ask's first offer leaves, and the answer
/// that arrives late for the ask before it is dropped.
#[test]
fn an_ask_or_an_answer_the_transport_left_uncertain_is_followed_by_the_transport_s_turn() {
    let ((mut near, mut far), probes) = ends();
    far.count_by(scripted);
    let reads = [read_of(1), read_of(2), read_of(3), read_of(4), read_of(5)];
    probes[1].reads.borrow_mut().extend(reads);
    // The responder serves the pinger: its slot 0 holds a hit of one DATA datagram under the pinger's word.
    bare(&mut near, (HIT, 0, 1), (8076, 0));
    far.answer();
    assert_eq!(taken(&mut near).len(), 1);
    let far = RefCell::new(far);
    let unsettled = Cell::new(0);
    let (read, armed) = (Cell::new(0_u32), Cell::new(u32::MAX));
    let clock = stepped(|_| {
        far.borrow_mut().answer();
        unsettled.set(unsettled.get().max(probes[1].uncertain.get()));
        if read.replace(read.get() + 1) == armed.get() {
            probes[0].uncertain.set(1);
        }
    });
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(8));
    probes[0].uncertain.set(1);
    assert_eq!(
        pinger.ask(&clock),
        Some(read_of(1)),
        "the ask left on its one offer, which the device may hold"
    );
    assert_eq!(
        (probes[0].uncertain.get(), took_of(&probes[0], ASK)),
        (0, 1)
    );
    probes[1].uncertain.set(1);
    // The turn that takes the ask also takes a hit's request, so its batch is offered behind the answer.
    bare(pinger.end, (HIT, 5, 1), (8240, 0));
    assert_eq!(
        pinger.ask(&clock),
        Some(read_of(2)),
        "the answer left on the post the device may hold"
    );
    assert_eq!(
        (
            unsettled.get(),
            probes[1].due.get(),
            took_of(&probes[1], TOLD)
        ),
        (0, 1, 2),
        "the responder's turn settled the post behind its batch's one offer, and the answer left once"
    );
    assert_eq!(
        took_of(&probes[1], DATA),
        1,
        "the turn's batch, the hit's two DATA datagrams, did not leave behind the uncertain post"
    );
    assert_eq!(pinger.ask(&clock), Some(read_of(3)));
    assert_eq!(
        took_of(&probes[1], DATA),
        3,
        "the batch left on the responder's next turn"
    );
    // The ask's second holds 1,001 offers: the transport takes none of the first thousand, and the clock
    // read ahead of the last leaves that one uncertain.
    probes[0].caps.borrow_mut().extend([0; 1000]);
    armed.set(read.get() + 999);
    assert_eq!(
        pinger.ask(&clock),
        None,
        "the second ran out at the clock read behind the last offer"
    );
    assert_eq!(
        (
            probes[0].uncertain.get(),
            probes[0].due.get(),
            took_of(&probes[0], ASK)
        ),
        (0, 0, 4),
        "the last offer counts as taken, and the transport's turn settled its post"
    );
    assert_eq!(
        pinger.ask(&clock),
        Some(read_of(5)),
        "the next ask's first offer left, and the late answer was dropped"
    );
}

/// COUNTERS: an answer that reaches the pinger inside a part is dropped as a datagram of no exchange in
/// flight. In a part of hits at one exchange in flight, whose held hit stands on slot 0, the responder hands
/// the pinger on every turn two answers in their form under the pinger's word, one under the bound it asked
/// last and one under the sequence of the hit its slot 0 holds: no row is lost, each hit is a held exchange,
/// and the receipts of each hit name rising counts of its DATA datagrams up to 24, the count at which the
/// window covers the rest of its 30.
#[test]
fn an_answer_that_arrives_inside_a_part_moves_no_row_and_no_receipt() {
    let word = 0x0102_0304_0506_0708;
    let ((mut near, far), probes) = ends();
    near.name_pinger(word);
    let far = RefCell::new(far);
    let clock = stepped(|_| {
        let mut far = far.borrow_mut();
        let hit = far.slots[0].sequence;
        tells(&mut far, (0, word), read_of(40), 0);
        tells(&mut far, (hit, word), read_of(40), 0);
        far.answer();
    });
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(64));
    pinger.closed(&[row(0, 0, 0)], false, 1, 60_000, &clock);
    let rows = pinger.rows.len();
    assert!(
        rows > 2 && pinger.rows.iter().all(|row| !row.lost),
        "{rows} rows"
    );
    assert!(took_of(&probes[1], TOLD) > 2 * rows, "two answers a turn");
    let requests = (took_of(&probes[0], HELD), took_of(&probes[0], HIT));
    assert_eq!(requests, (rows, 0), "each hit a held exchange");
    let sent = probes[0].stamps.borrow();
    let receipts = sent.iter().filter(|sent| sent.0 == RECEIPT);
    let receipts: Vec<u8> = receipts.map(|sent| sent.2).collect();
    // A hit's receipts rise: the count falls where the next hit's first receipt follows a hit's last.
    let lasts = receipts.windows(2).filter(|pair| pair[1] <= pair[0]);
    let lasts = lasts.map(|pair| pair[0]).chain(receipts.last().copied());
    let lasts: Vec<u8> = lasts.collect();
    assert_eq!(lasts, [24].repeat(rows), "{receipts:?}");
}

/// A sink that keeps what the run writes, counts its flushes in `flushes` and fails the flush `fails`,
/// counted from 0.
struct Flushed {
    text: Vec<u8>,
    flushes: Rc<Cell<usize>>,
    fails: usize,
}

impl std::io::Write for Flushed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let flush = self.flushes.replace(self.flushes.get() + 1);
        match flush == self.fails {
            true => Err(std::io::Error::other("the flush fails")),
            false => Ok(()),
        }
    }
}

/// DRAIN: the pinger takes what the responder still sends of an ended part ahead of the next part's opening
/// bound, and the next part's clocks hold none of it. The responder takes no turn until the open part's lines
/// are flushed, so each of the tape's eight open rows ends `lost` with its request on the way. From that
/// flush on it takes a turn ahead of each receive of the pinger's transport, as an end does that goes on
/// while the pinger reads no clock, and serves the eight late requests: the 40 DATA datagrams of the six
/// hits and the replies of the two fills, 42 datagrams. The drain takes all 42 ahead of the first clock read
/// behind the open part's end read, which is the opening ask's: the note of that read holds them. One clock
/// read stands between the open part's end read and the first rate part's begin read, so the drain read
/// none. Between the begin read and the end read of the part `hit-1` the pinger's transport returns the
/// DATA datagrams of the part's own rows and no other, and over the whole run the pinger counts the 42 as
/// datagrams of no exchange in flight, no other drop and no drain that ended at its bound. A run without
/// the drain takes some of the 42 in its opening ask and the rest inside the part. The samples text holds
/// none of a case's closing lines: [`parts`] reads each of its lines, and none names a drop.
#[test]
fn the_drain_takes_an_ended_part_s_late_datagrams_ahead_of_the_next_part_s_opening_bound() {
    let ((mut pinger, responder), probes) = ends();
    pinger.name_pinger(0x0102_0304_0506_0708);
    let responder = Rc::new(RefCell::new(responder));
    let flushes = Rc::new(Cell::new(0));
    let (far, flushed) = (Rc::clone(&responder), Rc::clone(&flushes));
    // The header's flush and the open part's: the responder serves behind the second.
    let serve = move || {
        if flushed.get() >= 2 {
            far.borrow_mut().answer();
        }
    };
    probes[0].turn.replace(Some(Box::new(serve)));
    let notes = RefCell::new(Vec::new());
    let clock = stepped(|now_us| {
        let returned = probes[0].received.get();
        notes.borrow_mut().push((now_us, returned));
    });
    let mut out = Flushed {
        text: Vec::new(),
        flushes,
        fails: usize::MAX,
    };
    let inputs = (&plan(), &tape(), COMMIT);
    let rows = reserved(&plan(), &tape()).unwrap();
    run(&mut pinger, inputs, rows, &clock, scripted, &mut out).unwrap();
    let text = String::from_utf8(out.text).unwrap();
    assert!(!text.contains("observe:") && !text.contains("drops"));
    let written = parts(&text);
    let (open, first) = (&written[0], &written[1]);
    let lost = open.rows.iter().filter(|row| row.5 == "lost").count();
    assert_eq!((open.rows.len(), lost), (8, 8), "each open row ends lost");
    let noted = |at_us: u64| {
        let notes = notes.borrow();
        let read = notes.iter().find(|(now_us, _)| *now_us == at_us);
        read.expect("a stamp of a part is a clock read").1
    };
    assert_eq!(noted(open.ended()), 0, "none arrived inside the open part");
    assert_eq!(
        first.begin_us,
        open.ended() + 2000,
        "one clock read, the ask's, between the two parts"
    );
    assert_eq!(
        noted(open.ended() + 1000),
        42,
        "the late datagrams, taken ahead of the ask's clock read"
    );
    assert_eq!(noted(first.begin_us), 43, "and the ask's answer");
    // Each class's DATA datagrams, of the fixture plan's objects.
    let data = [2, 2, 30, 1];
    assert!(first.rows.len() > 2 && first.rows.iter().all(|row| row.5 == "ok"));
    let own: usize = first.rows.iter().map(|row| data[row.4]).sum();
    assert_eq!(
        noted(first.ended()) - noted(first.begin_us),
        own,
        "the part's own DATA datagrams and no other, inside its two reads"
    );
    assert_eq!(
        (pinger.drops.by, pinger.drops.bounded),
        ([0, 0, 0, 0, 42, 0, 0], 0)
    );
}

/// DRAIN: a drain that meets a datagram on every turn ends at its bound, 65,536 turns, and is counted as one
/// that ended there. The sender puts one datagram on the way ahead of each receive of the pinger's
/// transport, so every turn of the drain takes one: the drain returns behind 65,536 of them, each counted as
/// one of no exchange in flight, with one drain counted at its bound. A drain of a quiet link takes one turn
/// and counts nothing. A drain with no bound would not return here.
#[test]
fn a_drain_that_meets_a_datagram_on_every_turn_ends_at_its_bound_and_is_counted() {
    let ((mut near, _far), probes, net) = wired(64);
    let mut late = [0; HEADER_LEN];
    stamp(&mut late, DATA, 0, 1, 8076);
    let sender = Rc::clone(&net);
    let send = move || sender.borrow_mut().inject(0, &late);
    probes[0].turn.replace(Some(Box::new(send)));
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    pinger.drain();
    assert_eq!(DRAIN_TURNS, 65_536);
    let ended = |drops: &Drops| (drops.by, drops.bounded, probes[0].received.get());
    let bounded = ([0, 0, 0, 0, 65_536, 0, 0], 1, 65_536);
    assert_eq!(ended(&pinger.end.drops), bounded);
    probes[0].turn.replace(None);
    pinger.drain();
    assert_eq!(ended(&pinger.end.drops), bounded, "a quiet link's drain");
}

/// The counts a case expects of the datagrams an end dropped, by each reason's place on the closing line.
#[derive(Default)]
struct Tally([u64; 7]);

impl Tally {
    /// Adds one at each place of `more` and holds `drops` to the sums, with no drain at its bound.
    fn holds(&mut self, drops: &Drops, more: &[usize], what: &str) {
        for at in more {
            self.0[*at] += 1;
        }
        assert_eq!((drops.by, drops.bounded), (self.0, 0), "{what}");
    }
}

/// A datagram one byte short of a header.
fn short<'a>() -> Outgoing<'static, 'a> {
    Outgoing {
        peer: PeerId(0),
        header: &[0; HEADER_LEN - 1],
        payload: [Payload::EMPTY; 2],
    }
}

/// DROPS at the responder: each datagram its turn drops moves the count of one reason, by one, and a datagram
/// it takes moves none. The case hands the responder a datagram for each place that drops one, and reads the
/// seven counts behind each turn. Ahead of every slot's rule: a request the transport marked as cut, one it
/// marked as another peer's, a datagram one byte short of a header and a request of no slot. A request: one
/// with a byte behind its header counts by its length; one of sequence zero, of an empty object and of an
/// object above a stripe, a second copy, a request of a kept pinger at its kept sequence and a fifth
/// pinger's each moved nothing. A DATA datagram: on a slot that awaits none and ahead of its fill's reply it
/// is of no exchange in flight; of a place counted already or past the run it moved nothing; at another
/// length it counts by its length. A receipt: of an exchange that is not held or of another sequence it is
/// of no exchange in flight; a longer one counts by its length; one that names no datagram, more than were
/// sent or the count heard moved nothing. An ask: a longer one counts by its length; one out of its form,
/// an answered bound's second copy and the lower of two bounds in one receive moved nothing; one of a
/// pinger slot 0 does not hold, as the turn reads it or behind the receive, is of no exchange in flight.
/// A reply, an acknowledgment, an answer and a kind the responder knows none of are of no exchange in
/// flight. A responder that counted a drop under another reason, twice or not at all fails at that turn.
#[test]
fn the_responder_counts_each_datagram_it_drops_under_its_one_reason() {
    let [cut, peer, header, slot, exchange, length, nothing] = [0, 1, 2, 3, 4, 5, 6];
    let [w, x, y, z, v] = [0x11, 0x22, 0x33, 0x44, 0x55];
    let none = (0, [0; COUNTERS]);
    let ((mut near, mut far), probes) = ends();
    let mut tally = Tally::default();
    for (marked, at) in [(1, cut), (2, peer)] {
        bare(&mut near, (HIT, 0, 1), (8076, 0));
        probes[1].marked.set(marked);
        far.answer();
        tally.holds(&far.drops, &[at], "a request the transport marked");
    }
    assert_eq!(near.link.under.send(&[short()]), Ok(1));
    bare(&mut near, (HIT, SLOTS, 1), (8076, 0));
    far.answer();
    tally.holds(&far.drops, &[header, slot], "no header and no slot");
    sized(&mut near, (HIT, 4, 5), (8240, 0), 1);
    far.answer();
    tally.holds(&far.drops, &[length], "a request with a byte behind it");
    bare(&mut near, (HIT, 4, 0), (8076, 0));
    bare(&mut near, (HIT, 4, 1), (0, 0));
    bare(&mut near, (HIT, 4, 1), (64 * 8192 + 1, 0));
    far.answer();
    let unformed = "a sequence and two objects no pinger sends";
    tally.holds(&far.drops, &[nothing; 3], unformed);
    hands(&mut near, (HIT, 4, 2, 8076), w, none, 0);
    far.answer();
    tally.holds(&far.drops, &[], "a request the slot takes");
    hands(&mut near, (HIT, 4, 2, 8076), w, none, 0);
    far.answer();
    tally.holds(&far.drops, &[nothing], "its second copy");
    for other in [x, y, z] {
        hands(&mut near, (HIT, 4, 1, 8076), other, none, 0);
    }
    far.answer();
    tally.holds(&far.drops, &[], "three other pingers' requests");
    hands(&mut near, (HIT, 4, 2, 8076), w, none, 0);
    hands(&mut near, (HIT, 4, 1, 8076), v, none, 0);
    far.answer();
    let kept = "a kept pinger's kept sequence and a fifth pinger's request";
    tally.holds(&far.drops, &[nothing; 2], kept);
    // A fill on slot 1, whose reply leaves at the end of the turn that takes its request.
    bare(&mut near, (DATA, 3, 1), (8240, 0));
    bare(&mut near, (FILL, 1, 1), (8240, 0));
    bare(&mut near, (DATA, 1, 1), (8240, 0));
    far.answer();
    let early = "a DATA datagram on an idle slot and one ahead of its fill's reply";
    tally.holds(&far.drops, &[exchange; 2], early);
    bare(&mut near, (DATA, 1, 1), (8240, 0));
    far.answer();
    tally.holds(&far.drops, &[], "the fill's first place");
    bare(&mut near, (DATA, 1, 1), (8240, 0));
    bare(&mut near, (DATA, 1, 1), (8240, 5));
    sized(&mut near, (DATA, 1, 1), (8240, 1), 7);
    far.answer();
    let strays = "a place counted already, one past the run and another length";
    tally.holds(&far.drops, &[nothing, nothing, length], strays);
    bare(&mut near, (DATA, 1, 1), (8240, 1));
    far.answer();
    tally.holds(&far.drops, &[], "the fill's last place");
    assert_eq!(far.slots[1].awaits, 0, "the fill is acknowledged");
    // A held hit on slot 2, of which the responder sends a window of eight.
    let held = (RECEIPT, 2, 1, 241_059);
    hands(&mut near, (RECEIPT, 1, 1, 8240), 0, (1, [0; COUNTERS]), 0);
    hands(&mut near, (HELD, 2, 1, 241_059), w, none, 0);
    far.answer();
    tally.holds(&far.drops, &[exchange], "a receipt of a fill");
    hands(&mut near, held, w, (0, [0; COUNTERS]), 0);
    hands(&mut near, held, w, (9, [0; COUNTERS]), 0);
    hands(&mut near, held, w, (3, [0; COUNTERS]), 1);
    far.answer();
    let counts = "a receipt of no datagram, of more than were sent and a longer one";
    tally.holds(&far.drops, &[nothing, nothing, length], counts);
    hands(&mut near, held, w, (3, [0; COUNTERS]), 0);
    far.answer();
    tally.holds(&far.drops, &[], "a receipt that raises the count");
    assert_eq!(far.slots[2].heard, 3);
    hands(&mut near, held, w, (3, [0; COUNTERS]), 0);
    hands(
        &mut near,
        (RECEIPT, 2, 2, 241_059),
        w,
        (4, [0; COUNTERS]),
        0,
    );
    far.answer();
    let again = "the receipt's second copy and one of another sequence";
    tally.holds(&far.drops, &[nothing, exchange], again);
    // The asks of slot 0, which the pinger `w` holds.
    hands(&mut near, (HIT, 0, 1, 8076), w, none, 0);
    far.answer();
    hands(&mut near, (ASK, 0, 1, 0), w, none, 1);
    hands(&mut near, (ASK, 0, 1, 8), w, none, 0);
    ask(&mut near, x, 1);
    far.answer();
    let unasked = "an ask with a byte behind it, one with object bytes and another pinger's";
    tally.holds(&far.drops, &[length, nothing, exchange], unasked);
    ask(&mut near, w, 1);
    far.answer();
    tally.holds(&far.drops, &[], "an ask that is answered");
    ask(&mut near, w, 1);
    far.answer();
    tally.holds(&far.drops, &[nothing], "the answered bound again");
    ask(&mut near, w, 2);
    ask(&mut near, w, 3);
    far.answer();
    tally.holds(
        &far.drops,
        &[nothing],
        "the lower of two bounds of a receive",
    );
    ask(&mut near, w, 4);
    hands(&mut near, (HIT, 0, 1, 8076), x, none, 0);
    far.answer();
    let left = "an ask whose pinger the slot holds no longer behind the receive";
    tally.holds(&far.drops, &[exchange], left);
    assert_eq!(took_of(&probes[1], TOLD), 2, "the bounds 1 and 3");
    bare(&mut near, (REPLY, 0, 1), (8076, 0));
    bare(&mut near, (ACK, 0, 1), (8076, 0));
    hands(&mut near, (TOLD, 0, 1, 0), w, none, 0);
    bare(&mut near, (99, 0, 1), (8076, 0));
    far.answer();
    let kinds = "a reply, an acknowledgment, an answer and a kind it knows none of";
    tally.holds(&far.drops, &[exchange; 4], kinds);
}

/// DROPS at the pinger: each datagram a receive, an ask or a drain drops moves the count of one reason, by
/// one, a datagram the pinger takes moves none, and a row that ends `lost` moves none. A hit of two DATA
/// datagrams is in flight on slot 0. Ahead of every slot's rule: a datagram the transport marked as cut, one
/// it marked as another peer's, one a byte short of a header and one of no slot. Of no exchange in flight:
/// a datagram on a slot that awaits nothing, and one of another sequence, kind, object bytes and word than
/// the slot's. A place counted already and a place past the run moved nothing, and a place at another length
/// counts by its length. An acknowledgment that arrives while its fill's DATA datagrams have still to leave
/// is of no exchange in flight. At a bound the ask takes its first answer and drops the datagram ahead of
/// it, the answer's second copy and a short datagram behind it in the same receive, each under its reason.
/// A drain counts what it takes the same way. A row that ends `lost` by the loss scan, with no datagram
/// received, moves no count: a drop stays apart from a lost exchange.
#[test]
fn the_pinger_counts_each_datagram_it_drops_under_its_one_reason_and_a_lost_row_moves_none() {
    let [cut, peer, header, slot, exchange, length, nothing] = [0, 1, 2, 3, 4, 5, 6];
    let ((mut near, mut far), probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(8));
    let now = Cell::new(0);
    let clock = || now.get();
    let mut tally = Tally::default();
    assert!(pinger.start(false, 0, &clock), "a hit from slot 0");
    for (marked, at) in [(1, cut), (2, peer)] {
        bare(&mut far, (DATA, 0, 1), (8240, 0));
        probes[0].marked.set(marked);
        pinger.receive(&clock);
        let marked = "a datagram the transport marked";
        tally.holds(&pinger.end.drops, &[at], marked);
    }
    assert_eq!(far.link.under.send(&[short()]), Ok(1));
    bare(&mut far, (DATA, SLOTS, 1), (8240, 0));
    pinger.receive(&clock);
    tally.holds(&pinger.end.drops, &[header, slot], "no header and no slot");
    bare(&mut far, (DATA, 3, 1), (8240, 0));
    bare(&mut far, (DATA, 0, 2), (8240, 0));
    bare(&mut far, (ACK, 0, 1), (8240, 0));
    bare(&mut far, (DATA, 0, 1), (8241, 0));
    hands(&mut far, (DATA, 0, 1, 8240), 7, (0, [0; COUNTERS]), 8192);
    pinger.receive(&clock);
    let others = "an idle slot, another sequence, kind, object and word";
    tally.holds(&pinger.end.drops, &[exchange; 5], others);
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    pinger.receive(&clock);
    tally.holds(&pinger.end.drops, &[], "the hit's first place");
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    bare(&mut far, (DATA, 0, 1), (8240, 7));
    sized(&mut far, (DATA, 0, 1), (8240, 1), 7);
    pinger.receive(&clock);
    let strays = "a place counted already, one past the run and another length";
    tally.holds(&pinger.end.drops, &[nothing, nothing, length], strays);
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    pinger.receive(&clock);
    tally.holds(&pinger.end.drops, &[], "the hit's last place");
    assert_eq!((pinger.live, pinger.rows[0].lost), (0, false));
    assert!(pinger.start(true, 0, &clock), "a fill under sequence 2");
    bare(&mut far, (REPLY, 0, 2), (8240, 0));
    bare(&mut far, (ACK, 0, 2), (8240, 0));
    pinger.receive(&clock);
    let early = "an acknowledgment ahead of the fill's DATA datagrams";
    tally.holds(&pinger.end.drops, &[exchange], early);
    pinger.end.flush();
    bare(&mut far, (ACK, 0, 2), (8240, 0));
    pinger.receive(&clock);
    tally.holds(&pinger.end.drops, &[], "the fill's acknowledgment");
    assert_eq!((pinger.live, pinger.rows[1].lost), (0, false));
    // At a bound: one batch holds a late datagram, the answer, its second copy and a short datagram.
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    tells(&mut far, (1, 0), read_of(5), 0);
    tells(&mut far, (1, 0), read_of(5), 0);
    assert_eq!(far.link.under.send(&[short()]), Ok(1));
    assert_eq!(pinger.ask(&clock), Some(read_of(5)));
    let bound = "a late datagram, the answer's second copy and a short one";
    tally.holds(&pinger.end.drops, &[exchange, exchange, header], bound);
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    bare(&mut far, (DATA, SLOTS, 1), (8240, 0));
    pinger.drain();
    tally.holds(&pinger.end.drops, &[exchange, slot], "what a drain takes");
    assert!(
        pinger.start(false, 0, &clock),
        "a hit that gets no datagram"
    );
    now.set(LOST_US);
    pinger.expire(now.get());
    assert_eq!((pinger.live, pinger.rows[2].lost), (0, true));
    tally.holds(&pinger.end.drops, &[], "a row lost by the loss scan");
}

/// Started by the case behind it, with [`LINE_CHILD`] set to `closing`: writes a case's closing lines for a
/// report, two reads of the allowance counters, three pools' reports and an end's counts that each name
/// themselves. In any other run it does nothing.
#[test]
fn a_child_writes_the_closing_lines() {
    if std::env::var(LINE_CHILD).as_deref() != Ok("closing") {
        return;
    }
    let drops = Drops {
        by: [11, 12, 13, 14, 15, 16, 17],
        bounded: 18,
    };
    closing(&1, &[2, 3], &[4, 5], &[6, 7, 8], &drops).unwrap();
}

/// A case's closing lines are four, on standard error, in one order: the transport's report, the allowance
/// counters, the pools' reports and, last, the datagrams the end dropped, each reason's name ahead of its
/// count in the reasons' order with the drains that ended at their bound behind them. The first three
/// lines are the transport's, the allowance counters' and the pools' lines, byte for byte. A harness on a
/// child that writes them shows the four lines alone on its standard error. A case that wrote the drops'
/// line ahead of another line, under another name or with two counts exchanged fails here.
#[test]
fn a_case_s_closing_lines_are_four_and_the_dropped_datagrams_line_is_the_last() {
    use std::process::Stdio;
    let mut harness = harness("a_child_writes_the_closing_lines", "closing");
    harness.stdin(Stdio::null()).stdout(Stdio::piped());
    let child = spawned(harness.stderr(Stdio::piped()));
    let ended = child.wait_with_output().unwrap();
    let printed = String::from_utf8_lossy(&ended.stdout);
    let passed = ended.status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{:?}\n{printed}", ended.status);
    let lines = "observe: raw-wire transport 1
observe: raw-wire allowances before [2, 3] after [4, 5]
observe: raw-wire pools header 6 payload 7 receive 8
observe: raw-wire drops cut 11 another-peer 12 no-header 13 no-slot 14 no-exchange 15 another-length 16 \
                 moved-nothing 17 drain-bounded 18
";
    assert_eq!(String::from_utf8_lossy(&ended.stderr), lines);
}
