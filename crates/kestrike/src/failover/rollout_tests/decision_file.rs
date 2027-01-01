//! The decision file: the one text that the reader takes, the two committed examples, and the reading of its times.

use super::decision::{DecisionRefusal, Kind, Statement, release_text};
use super::*;
use crate::failover::rollout::print::entries;

const START: &str = include_str!("../wave_decision_examples/start.txt");
const ROLLBACK: &str = include_str!("../wave_decision_examples/rollback.txt");
/// What `sha256sum` prints for the receipt that the two examples name, which a made record with every gate lifted gives
/// under `readiness judge`, and for the text `[]` of its empty exception register.
const RECEIPT_SHA256: &str = "76fa220167f19c1605fb7f89c46d5f5cc2acab4e8865ba42b78d3a551ca275b4";
const REGISTER_SHA256: &str = "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945";
const ISSUED_S: u64 = 1_799_053_200;
const ISSUED_US: u64 = 1_799_053_200_000_000;
const COLOR: Wave = Wave {
    zone: Zone(7),
    color: Color(2),
};

/// The digest that `sha256sum` prints as `text`.
fn summed(text: &str) -> [u8; 32] {
    std::array::from_fn(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap())
}

fn read(text: &str) -> Result<Authorization, DecisionRefusal> {
    Authorization::read(text.as_bytes(), COLOR, u64::MAX, ISSUED_US, 0)
}

/// The releases of the two examples. Their texts are written out here, and the examples' `release-sha256` lines are
/// what `sha256sum` prints for those texts.
fn releases() -> [(Release, String); 2] {
    let forth = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
    let back = [0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32, 0x10];
    let release = |id, target: [u8; 8], configuration, colors: [u16; 2]| Release {
        id,
        target: std::array::from_fn(|at| target[at % 8]),
        configuration: [configuration; 32],
        policy: 3,
        colors: colors.map(Color).to_vec(),
        formats: Vec::new(),
    };
    let start = format!(
        "wave-release=1\nrelease=41\ntarget={}\nconfiguration={}\npolicy=3\ncolors=2,5\n",
        "0123456789abcdef".repeat(4),
        "c1".repeat(32),
    );
    let rollback = format!(
        "wave-release=1\nrelease=40\ntarget={}\nconfiguration={}\npolicy=3\ncolors=5,2\n",
        "fedcba9876543210".repeat(4),
        "c0".repeat(32),
    );
    [
        (release(41, forth, 0xC1, [2, 5]), start),
        (release(40, back, 0xC0, [5, 2]), rollback),
    ]
}

#[test]
fn the_committed_examples_read_under_the_digests_that_sha256sum_gives() {
    let start = "69a0f2da13049778fcdd18b64be8f6e40a4a35974c85a2c8f004f74ac253845f";
    let rollback = "654b5f9db22ce1ee4ef8f9a344c780594dc2bdc1b8bf9135f3240eb555f9e47c";
    let [(toward, forth), (former, back)] = releases();
    assert_eq!(
        (release_text(&toward), release_text(&former)),
        (forth, back)
    );
    let taken = read(START).unwrap();
    assert_eq!((taken.kind(), taken.wave()), (Kind::Start, COLOR));
    assert_eq!(taken.digest(), summed(start));
    assert_eq!(taken.rollback(), Some(summed(rollback)));
    assert_eq!(taken.issued_s(), ISSUED_S);
    assert_eq!(taken.until_us(), 3_600_000_000);
    assert!(taken.describes(&toward) && !taken.describes(&former));
    let taken = read(ROLLBACK).unwrap();
    assert_eq!((taken.kind(), taken.wave()), (Kind::Rollback, COLOR));
    assert_eq!(taken.digest(), summed(rollback));
    assert_eq!(taken.rollback(), None);
    assert_eq!(taken.until_us(), 604_800_000_000);
    assert!(taken.describes(&former) && !taken.describes(&toward));
    let turned = [
        ("another id", "\nrelease=41\n", "\nrelease=42\n"),
        ("another target", "target=0123", "target=1123"),
        ("another text", "release-sha256=abfe", "release-sha256=bbfe"),
    ];
    for (name, from, to) in turned {
        assert_eq!(START.matches(from).count(), 1, "{name}");
        let taken = read(&START.replace(from, to)).unwrap();
        assert!(!taken.describes(&toward), "{name}");
    }
    let reconfigured = Release {
        configuration: [0xC2; 32],
        ..toward.clone()
    };
    let relisted = Release {
        formats: vec![(toward.target, FormatSet::current())],
        ..toward
    };
    for (name, other) in [
        ("another configuration", reconfigured),
        ("one more format set", relisted),
    ] {
        assert!(!read(START).unwrap().describes(&other), "{name}");
    }
}

/// Each row turns the start example, or the rollback example, out of the one form, with the line that refuses it.
#[test]
fn a_decision_file_reads_in_its_one_form_alone() {
    use DecisionRefusal::{Length, Line, Version};
    let turned = |from: &str, to: &str| {
        assert_eq!(START.matches(from).count(), 1, "{from:?}");
        START.replace(from, to)
    };
    let back = |from: &str, to: &str| ROLLBACK.replace(from, to);
    let long = |name: usize| turned("author=author", &format!("author={}", "a".repeat(name)));
    let padded = |bytes: usize| format!("{START}{}", "a".repeat(bytes - START.len()));
    let way_back = "rollback=654b5f9db22ce1ee4ef8f9a344c780594dc2bdc1b8bf9135f3240eb555f9e47c\n";
    let descriptor = "abfe6a5e7bcd453e194011ef1d55c1e7e81a19af495b0ca38c8da7cdf05eb1a3";
    let rows = [
        (
            "another version",
            turned("decision=1\n", "decision=2\n"),
            Version(2),
        ),
        ("no version", turned("wave-decision=1\n", ""), Line(1)),
        (
            "a version with a leading zero",
            turned("decision=1\n", "decision=01\n"),
            Line(1),
        ),
        ("another kind", turned("kind=start", "kind=halt"), Line(2)),
        (
            "a repeated line",
            turned("zone=7\n", "zone=7\nzone=7\n"),
            Line(4),
        ),
        ("a signed number", turned("zone=7\n", "zone=+7\n"), Line(3)),
        (
            "a start of any color",
            turned("color=2\n", "color=any\n"),
            Line(4),
        ),
        (
            "a rollback of one color",
            back("color=any\n", "color=2\n"),
            Line(4),
        ),
        (
            "two lines exchanged",
            turned("zone=7\ncolor=2\n", "color=2\nzone=7\n"),
            Line(3),
        ),
        (
            "a release with a leading zero",
            turned("\nrelease=41\n", "\nrelease=041\n"),
            Line(5),
        ),
        (
            "an uppercase digit",
            turned("target=0123456789abcdef", "target=0123456789Abcdef"),
            Line(6),
        ),
        (
            "a release's text that is no digest",
            turned(descriptor, "none"),
            Line(7),
        ),
        (
            "a start's way back that is no digest",
            turned(way_back, "rollback=any\n"),
            Line(8),
        ),
        (
            "a short digest",
            turned("receipt-sha256=76", "receipt-sha256="),
            Line(9),
        ),
        (
            "a register that is no digest",
            turned(REGISTER_SHA256, "none"),
            Line(10),
        ),
        ("an absent line", turned(way_back, ""), Line(8)),
        ("a value with no key", turned("rollback=65", "65"), Line(8)),
        (
            "a rollback that names a way back",
            back("rollback=none", &format!("rollback={}", "5e".repeat(32))),
            Line(8),
        ),
        (
            "a space in a name",
            turned("agent=launch", "agent=the launch"),
            Line(11),
        ),
        ("a name of no character", long(0), Line(12)),
        ("a name of 129 characters", long(129), Line(12)),
        (
            "a name outside ASCII",
            turned("agent=launch", "agent=l\u{e4}unch"),
            Line(11),
        ),
        (
            "a time of issue with a leading zero",
            turned("issued=", "issued=0"),
            Line(13),
        ),
        ("a signed end", turned("until=", "until=+"), Line(14)),
        ("no last line feed", START.trim_end().to_owned(), Line(14)),
        ("a further line", format!("{START}note=1\n"), Line(15)),
        ("a further line feed", format!("{START}\n"), Line(15)),
        (
            "a carriage return",
            turned("zone=7\n", "zone=7\r\n"),
            Line(3),
        ),
        ("no text", String::new(), Line(1)),
        ("a further line up to the bound", padded(4_096), Line(15)),
        ("a file one byte past the bound", padded(4_097), Length),
    ];
    for (name, file, refusal) in rows {
        assert_eq!(read(&file), Err(refusal), "{name}");
    }
    assert!(read(&long(128)).is_ok());
    let untext = |file: &str, at: usize| {
        let mut bytes = file.as_bytes().to_vec();
        bytes.insert(at, 0xFF);
        Authorization::read(&bytes, COLOR, u64::MAX, ISSUED_US, 0)
    };
    let at = START.find("=launch").unwrap() + 1;
    let keyed = turned("kind=start", "kine=start");
    assert_eq!(untext(START, at), Err(Line(11)), "a byte of no text");
    assert_eq!(untext(&keyed, at), Err(Line(2)), "a wrong key ahead of it");
    assert_eq!(
        untext(START, START.len()),
        Err(Line(15)),
        "it ends the file"
    );
}

/// The fixture that writes files for the other cases writes this form: each example's own fields give its bytes back,
/// and the fixture's rollback authorization is the one that its file gives.
#[test]
fn the_tests_writer_writes_the_committed_form() {
    let [(toward, _), (former, _)] = releases();
    let written = |kind: Kind, release: &Release, rollback: Option<[u8; 32]>, life_s: u64| {
        Statement {
            rollback,
            receipt: summed(RECEIPT_SHA256),
            register: summed(REGISTER_SHA256),
            until_s: ISSUED_S + life_s,
            ..Statement::of(kind, release, COLOR, ISSUED_S)
        }
        .to_string()
    };
    let beside = read(START).unwrap().rollback();
    assert_eq!(written(Kind::Start, &toward, beside, 3_600), START);
    assert_eq!(written(Kind::Rollback, &former, None, 604_800), ROLLBACK);
    let back = approval(&former, COLOR, 7_000_000).returning();
    let file = Statement::of(Kind::Rollback, &former, COLOR, back.issued_s());
    assert_eq!(back, file.taken(COLOR, 7_000_000));
    assert_eq!(back, approval(&former, COLOR, 7_000_000).returning());
}

/// A file is read for one wave: its zone and, for a start, its color.
#[test]
fn a_decision_file_reads_for_its_own_zone_and_color() {
    let wave = |zone: u16, color: u16| Wave {
        zone: Zone(zone),
        color: Color(color),
    };
    let of = |file: &str, wave: Wave| {
        Authorization::read(file.as_bytes(), wave, u64::MAX, ISSUED_US, 0).map(|read| read.wave())
    };
    let other = Err(DecisionRefusal::Wave);
    assert_eq!(of(START, wave(7, 2)), Ok(wave(7, 2)));
    assert_eq!(of(START, wave(8, 2)), other);
    assert_eq!(of(START, wave(7, 5)), other);
    assert_eq!(of(ROLLBACK, wave(7, 5)), Ok(wave(7, 5)));
    assert_eq!(of(ROLLBACK, wave(8, 2)), other);
}

/// The wall clock counts once, to the microsecond. The start example stands for one hour, from 1,799,053,200,000,000 to
/// 1,799,056,800,000,000: the gate's clock reads 5,000,000 at the read, so the whole hour ends at 3,605,000,000 there.
#[test]
fn a_decision_ends_at_its_own_end_or_the_caller_s_whichever_comes_first() {
    let rows = [
        (
            "a microsecond ahead of its issue",
            3_600,
            1_799_053_199_999_999,
            Err(DecisionRefusal::Early),
        ),
        (
            "an unread wall clock",
            3_600,
            0,
            Err(DecisionRefusal::Early),
        ),
        (
            "its issue",
            u64::MAX,
            1_799_053_200_000_000,
            Ok(3_605_000_000),
        ),
        (
            "its last second",
            u64::MAX,
            1_799_056_799_000_000,
            Ok(6_000_000),
        ),
        (
            "its last microsecond",
            u64::MAX,
            1_799_056_799_999_999,
            Ok(5_000_001),
        ),
        (
            "its end",
            u64::MAX,
            1_799_056_800_000_000,
            Err(DecisionRefusal::Ended),
        ),
        (
            "past its end",
            u64::MAX,
            u64::MAX,
            Err(DecisionRefusal::Ended),
        ),
        (
            "the caller's earlier end",
            7_000_000,
            1_799_053_200_000_000,
            Ok(7_000_000),
        ),
    ];
    let ends = |file: &str, until_us: u64, wall_us: u64| {
        Authorization::read(file.as_bytes(), COLOR, until_us, wall_us, 5_000_000)
            .map(|read| read.until_us())
    };
    for (name, until_us, wall_us, expected) in rows {
        assert_eq!(ends(START, until_us, wall_us), expected, "{name}");
    }
    let endless = START.replace("until=1799056800", "until=18446744073709551615");
    assert_eq!(ends(&endless, u64::MAX, u64::MAX), Ok(u64::MAX));
}

/// The block that the release's text holds for the build `NEW` under the set of the case below: a family reads from its
/// place in the list, counted from 1, to three above it, and writes the two versions between.
const BLOCK: &str = "\
format-set=1
executable-sha256=1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e
family=ShardRecord reads=1-4 writes=2-3
family=VolumeRecord reads=2-5 writes=3-4
family=CoveragePage reads=3-6 writes=4-5
family=Census reads=4-7 writes=5-6
family=Receipt reads=5-8 writes=6-7
family=HostRecord reads=6-9 writes=7-8
family=Activation reads=7-10 writes=8-9
family=RecordHeader reads=8-11 writes=9-10
family=RecoveryBlock reads=9-12 writes=10-11
family=CheckpointUnit reads=10-13 writes=11-12
family=Watermark reads=11-14 writes=12-13
family=Assignment reads=12-15 writes=13-14
family=Frame reads=13-16 writes=14-15
family=ClockContract reads=14-17 writes=15-16
family=Mappings reads=15-18 writes=16-17
family=Link reads=16-19 writes=17-18
family=Report reads=17-20 writes=18-19
family=Request reads=18-21 writes=19-20
family=Heartbeat reads=19-22 writes=20-21
family=Probe reads=20-23 writes=21-22
family=AttachmentEra reads=21-24 writes=22-23
family=TakeoverFence reads=22-25 writes=23-24
family=WaveGrade reads=23-26 writes=24-25
family=GenerationWait reads=24-27 writes=25-26
family=SuffixRun reads=25-28 writes=26-27
family=SuffixBound reads=26-29 writes=27-28
";

/// The release's text holds each build's own format set in the form that [`entries`] reads, ascending by the build's
/// digest, so the order of the list changes nothing for distinct build digests, and each row of it does.
#[test]
fn a_release_s_text_holds_its_format_sets_in_digest_order() {
    let own = FormatSet::new(std::array::from_fn(|at| {
        let low = at as u32 + 1;
        Versions {
            reads: (low, low + 3),
            writes: (low + 1, low + 2),
        }
    }));
    let current = FormatSet::current();
    let listed = Release {
        formats: vec![(OLD, current), (NEW, own.unwrap())],
        ..release(1, NEW)
    };
    let mut reversed = listed.clone();
    reversed.formats.reverse();
    assert_ne!(listed, reversed);
    let text = release_text(&listed);
    assert_eq!(text, release_text(&reversed));
    let (head, sets) = text.split_at(text.find("format-set=").unwrap());
    assert!(head.ends_with("policy=1\ncolors=1,2\n"), "{head}");
    let (earlier, block) = sets.split_at(sets.rfind("format-set=").unwrap());
    assert_eq!(block, BLOCK);
    assert!(earlier.ends_with('\n'), "{earlier}");
    let [entry] = &entries(earlier).unwrap()[..] else {
        panic!("one set ahead of it: {earlier}");
    };
    assert_eq!(entry.digest, OLD);
    let rows: Vec<_> = entry.rows.iter().map(|(_, versions)| *versions).collect();
    assert_eq!(rows, Family::ALL.map(|family| current.versions(family)));
}
