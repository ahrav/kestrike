use std::path::Path;

use super::super::member::{Member, split};
use super::{Refusal, mutation, write};
use crate::measure::sha256;
use crate::measure::tape::{self, draw};
use crate::measure::workload::Workload;

const FIXTURES: &str =
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures";

fn read(path: &str) -> Vec<u8> {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read(top.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn written(workload: &[u8], seed: u64) -> String {
    let mut tape = Vec::new();
    write(workload, seed, &mut tape).unwrap_or_else(|refused| panic!("{refused:?}"));
    String::from_utf8(tape).unwrap()
}

fn fields(row: &str) -> Vec<&str> {
    let row = row.strip_prefix('[').and_then(|row| row.strip_suffix(']'));
    row.unwrap_or_else(|| panic!("a row")).split(',').collect()
}

#[test]
fn the_fixture_workload_s_tape_is_the_cell_s_fixture_tape_byte_for_byte() {
    let workload = read(&format!("{FIXTURES}/workload.json"));
    let golden = String::from_utf8(read(&format!("{FIXTURES}/tape.jsonl"))).unwrap();
    assert_eq!(written(&workload, 34), golden);
    let header = golden.lines().next().unwrap();
    assert!(header.ends_with(&format!(
        "\"workload_sha256\":\"{}\"}}",
        sha256::hex(&workload)
    )));
}

#[test]
fn a_composed_tape_differs_from_the_inner_tape_in_its_header_and_in_the_words_of_loaded_open_rows()
{
    let workload = read(&format!("{FIXTURES}/workload.json"));
    let plain = split(&workload).unwrap().plain;
    let read = Workload::read(plain.as_bytes()).unwrap();
    let mut inner = Vec::new();
    tape::write(&read, 34, &mut inner).unwrap();
    let inner = String::from_utf8(inner).unwrap();
    let composed = written(&workload, 34);
    assert_eq!(inner.lines().count(), composed.lines().count());
    let (mut section, mut changed) = ("", 0);
    for (at, (inner, composed)) in inner.lines().zip(composed.lines()).enumerate() {
        if inner.starts_with("{\"section\":") {
            section = inner;
        }
        if at == 0 {
            assert_ne!(inner, composed, "the header names another digest");
            assert_eq!(inner.len(), composed.len());
            continue;
        }
        if inner == composed {
            continue;
        }
        changed += 1;
        assert!(section.starts_with("{\"section\":\"open\""), "{composed}");
        let (was, is) = (fields(inner), fields(composed));
        assert_eq!(
            (was[0], was[2], was[3]),
            (is[0], is[2], is[3]),
            "{composed}"
        );
        assert_eq!((was[1], was[4]), ("\"get\"", "1"));
        assert!(is[2].parse::<u64>().unwrap() < read.population_objects());
        assert!(
            ["\"invalidate\"", "\"replace\""].contains(&is[1]),
            "{composed}"
        );
    }
    assert_eq!(
        changed, 8,
        "the fixture tape holds three invalidates and five replaces"
    );
}

#[test]
fn the_word_of_an_open_row_follows_stream_five_against_the_two_shares() {
    let member = |invalidate, replace| Member {
        retired_units: 1,
        invalidate_share: invalidate,
        replace_share: replace,
        attach_budget_bytes: 1 << 28,
    };
    let (mut invalidated, mut replaced) = (0, 0);
    for i in 0..2000 {
        let point = draw(7, 5, i) % 100;
        let drawn = mutation(&member((25, 100), (3, 10)), 7, i);
        let expected = match point {
            ..25 => Some(("invalidate", 1)),
            25..55 => Some(("replace", i + 2)),
            55.. => None,
        };
        assert_eq!(drawn, expected, "{i}");
        invalidated += u32::from(point < 25);
        replaced += u32::from((25..55).contains(&point));
        let fine = draw(7, 5, i) % 1000;
        let drawn = mutation(&member((5, 1000), (1, 10)), 7, i);
        let word = drawn.map(|(word, _)| word);
        let expected = match fine {
            ..5 => Some("invalidate"),
            5..105 => Some("replace"),
            105.. => None,
        };
        assert_eq!(word, expected, "{i}");
        assert_eq!(mutation(&member((0, 1), (0, 1)), 7, i), None);
        assert_eq!(
            mutation(&member((0, 1), (999_999_999, 1_000_000_000)), 7, i).is_some(),
            draw(7, 5, i) % 1_000_000_000 < 999_999_999
        );
    }
    assert!(
        invalidated > 400 && replaced > 500,
        "{invalidated} {replaced}"
    );
}

#[test]
fn a_file_without_the_member_and_a_seed_outside_the_file_s_seeds_write_nothing() {
    let workload = read(&format!("{FIXTURES}/workload.json"));
    let plain = split(&workload).unwrap().plain;
    let mut tape = Vec::new();
    let refused = write(plain.as_bytes(), 34, &mut tape).unwrap_err();
    assert!(
        matches!(&refused, Refusal::File(why) if why == "composition: the key is missing"),
        "{refused:?}"
    );
    let refused = write(&workload, 35, &mut tape).unwrap_err();
    assert!(matches!(refused, Refusal::Seed), "{refused:?}");
    assert!(tape.is_empty());
}
