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

#[test]
fn a_get_of_a_key_outside_the_population_stays_a_get_and_shares_that_sum_to_one_draw_every_other_get()
 {
    let changed = |text: String, from: &str, to: &str| {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text.replace(from, to)
    };
    let workload = String::from_utf8(read(&format!("{FIXTURES}/workload.json"))).unwrap();
    let workload = changed(workload, "\"miss_share\": 0.125", "\"miss_share\": 0.5");
    let workload = changed(
        workload,
        "\"requests_per_second\": 6",
        "\"requests_per_second\": 200",
    );
    let workload = changed(
        workload,
        "\"invalidate_share\": 0.25",
        "\"invalidate_share\": 0.5",
    );
    let workload = changed(workload, "\"replace_share\": 0.3", "\"replace_share\": 0.5");
    let tape = written(workload.as_bytes(), 34);
    let open = (tape.lines()).skip_while(|line| !line.starts_with("{\"section\":\"open\""));
    let rows = open.skip(1).take_while(|line| line.starts_with('['));
    let (mut loaded, mut missed) = (0, 0);
    for row in rows {
        let row = fields(row);
        match row[2].parse::<u64>().unwrap() < 8 {
            true => {
                assert_ne!(row[1], "\"get\"", "{row:?}");
                loaded += 1;
            }
            false => {
                assert_eq!((row[1], row[4]), ("\"get\"", "1"), "{row:?}");
                missed += 1;
            }
        }
    }
    assert_eq!(
        loaded + missed,
        600,
        "200 rows a second over the 3 s of the restart span"
    );
    assert!(loaded > 100 && missed > 100, "{loaded} {missed}");
}

#[derive(Default)]
struct Counting {
    writes: usize,
    largest: usize,
    lines: usize,
}

impl std::io::Write for Counting {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.writes += 1;
        self.largest = self.largest.max(bytes.len());
        self.lines += bytes.iter().filter(|&&byte| byte == b'\n').count();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_tape_is_handed_on_one_line_a_write() {
    let workload = read(&format!("{FIXTURES}/workload.json"));
    let mut counting = Counting::default();
    write(&workload, 34, &mut counting).unwrap_or_else(|refused| panic!("{refused:?}"));
    let golden = read(&format!("{FIXTURES}/tape.jsonl"));
    let lines = golden.iter().filter(|&&byte| byte == b'\n').count();
    assert_eq!((counting.writes, counting.lines), (lines, lines));
    let longest = golden
        .split_inclusive(|&byte| byte == b'\n')
        .map(<[u8]>::len)
        .max();
    assert_eq!(Some(counting.largest), longest);
}
