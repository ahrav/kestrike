//! The decision file: the one text that the reader takes, the two committed examples, and the reading of its times.

use super::decision::{DECISION_BYTES, DecisionRefusal, Kind, Statement, release_text};
use super::*;
use crate::failover::rollout::print::entries;

const START: &str = include_str!("../wave_decision_examples/start.txt");
const ROLLBACK: &str = include_str!("../wave_decision_examples/rollback.txt");
const ISSUED_S: u64 = 1_799_053_200;
const COLOR: Wave = Wave {
    zone: Zone(7),
    color: Color(2),
};

/// The digest that `sha256sum` prints as `text`.
fn summed(text: &str) -> [u8; 32] {
    std::array::from_fn(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap())
}

fn read(text: &str) -> Result<Authorization, DecisionRefusal> {
    Authorization::read(text.as_bytes(), COLOR, u64::MAX, ISSUED_S, 0)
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
    let start = "d1155dff227b9a1e0e58715fb7a79e7f61ed9accce43278226c2d0b963551feb";
    let rollback = "f9e43f99c02cf39cc562cbe4cf98fe928f85f3038b43e09cf57098dbe1d0b541";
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
            "an uppercase digit",
            turned("target=0123456789abcdef", "target=0123456789Abcdef"),
            Line(6),
        ),
        (
            "a short digest",
            turned("receipt-sha256=5e", "receipt-sha256="),
            Line(9),
        ),
        ("an absent line", turned("rollback=f9", "f9"), Line(8)),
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
        ("no last line feed", START.trim_end().to_owned(), Line(14)),
        ("a further line", format!("{START}note=1\n"), Line(15)),
        ("a further line feed", format!("{START}\n"), Line(15)),
        (
            "a carriage return",
            turned("zone=7\n", "zone=7\r\n"),
            Line(3),
        ),
        ("no text", String::new(), Line(1)),
        (
            "a file past its bound",
            format!("{START}{}", "a".repeat(DECISION_BYTES)),
            Length,
        ),
    ];
    for (name, file, refusal) in rows {
        assert_eq!(read(&file), Err(refusal), "{name}");
    }
    assert!(read(&long(128)).is_ok());
    let mut bytes = START.as_bytes().to_vec();
    let at = START.find("launch").unwrap();
    bytes[at] = 0xFF;
    let taken = Authorization::read(&bytes, COLOR, u64::MAX, ISSUED_S, 0);
    assert_eq!(taken, Err(Line(11)), "bytes that are no text");
}

/// The fixture that writes files for the other cases writes this form: the example's own fields give its bytes back.
#[test]
fn the_tests_writer_writes_the_committed_form() {
    let [(toward, _), _] = releases();
    let written = Statement {
        rollback: read(START).unwrap().rollback(),
        receipt: [0x5E; 32],
        register: [0xE9; 32],
        until_s: ISSUED_S + 3_600,
        ..Statement::of(Kind::Start, &toward, COLOR, ISSUED_S)
    };
    assert_eq!(written.to_string(), START);
}

/// A file is read for one wave: its zone and, for a start, its color.
#[test]
fn a_decision_file_reads_for_its_own_zone_and_color() {
    let wave = |zone: u16, color: u16| Wave {
        zone: Zone(zone),
        color: Color(color),
    };
    let of = |file: &str, wave: Wave| {
        Authorization::read(file.as_bytes(), wave, u64::MAX, ISSUED_S, 0).map(|read| read.wave())
    };
    let other = Err(DecisionRefusal::Wave);
    assert_eq!(of(START, wave(7, 2)), Ok(wave(7, 2)));
    assert_eq!(of(START, wave(8, 2)), other);
    assert_eq!(of(START, wave(7, 5)), other);
    assert_eq!(of(ROLLBACK, wave(7, 5)), Ok(wave(7, 5)));
    assert_eq!(of(ROLLBACK, wave(8, 2)), other);
}

/// The wall clock counts once. The start example stands for one hour: the gate's clock reads 5,000,000 at the read, so
/// the whole hour ends at 3,605,000,000 there.
#[test]
fn a_decision_ends_at_its_own_end_or_the_caller_s_whichever_comes_first() {
    let rows = [
        (
            "a second ahead of its issue",
            3_600,
            ISSUED_S - 1,
            Err(DecisionRefusal::Early),
        ),
        (
            "an unread wall clock",
            3_600,
            0,
            Err(DecisionRefusal::Early),
        ),
        ("its issue", u64::MAX, ISSUED_S, Ok(3_605_000_000)),
        ("its last second", u64::MAX, ISSUED_S + 3_599, Ok(6_000_000)),
        (
            "its end",
            u64::MAX,
            ISSUED_S + 3_600,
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
            ISSUED_S,
            Ok(7_000_000),
        ),
    ];
    for (name, until_us, wall_s, expected) in rows {
        let taken = Authorization::read(START.as_bytes(), COLOR, until_us, wall_s, 5_000_000);
        assert_eq!(taken.map(|read| read.until_us()), expected, "{name}");
    }
}

/// The release's text holds each format set in the form that [`entries`] reads, ascending by its build's digest, so the
/// order of the list changes nothing and each row of it does.
#[test]
fn a_release_s_text_holds_its_format_sets_in_digest_order() {
    let listed = release(1, NEW);
    let mut reversed = listed.clone();
    reversed.formats.reverse();
    assert_ne!(listed, reversed);
    let text = release_text(&listed);
    assert_eq!(text, release_text(&reversed));
    let (head, sets) = text.split_at(text.find("format-set=").unwrap());
    assert!(head.ends_with("policy=1\ncolors=1,2\n"), "{head}");
    let sets = entries(sets).unwrap();
    let digests: Vec<_> = sets.iter().map(|entry| entry.digest).collect();
    assert_eq!(digests, [OLD, NEW]);
    let current = FormatSet::current();
    for entry in sets {
        let rows: Vec<_> = entry.rows.iter().map(|(_, versions)| *versions).collect();
        assert_eq!(rows, Family::ALL.map(|family| current.versions(family)));
    }
}
