use super::{Line, MEASURES, Refusal, Unit, Verdict, acknowledged, judge, judge_within};
use crate::heap::asked;
use crate::measure::bounds::COUNT_MAX;
use crate::measure::samples::{PHASES, PhaseName, Samples};
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;

const WORKLOAD: &[u8] = include_bytes!("../../tests/measure/workload.json");
const LARGE: u64 = 1_048_576;

fn workload() -> Workload {
    Workload::read(WORKLOAD).expect("the made workload reads")
}

fn started(
    intended: u64,
    start: u64,
    end: u64,
    op: &str,
    key: u64,
    bytes: u64,
    outcome: &str,
) -> String {
    format!("[{intended},{start},{end},\"{op}\",{key},{bytes},\"{outcome}\"]")
}

fn row(intended: u64, end: u64, op: &str, key: u64, bytes: u64, outcome: &str) -> String {
    format!("[{intended},{intended},{end},\"{op}\",{key},{bytes},\"{outcome}\"]")
}

fn miss_of(fill: &str) -> String {
    let columns: Vec<&str> = fill.trim_matches(['[', ']']).split(',').collect();
    let [intended, _, _, _, key, bytes, _] = columns[..] else {
        panic!("{fill} is no row");
    };
    format!("[{intended},{intended},{intended},\"get\",{key},{bytes},\"miss\"]")
}

struct Made {
    header: String,
    phases: Vec<(String, Vec<String>, String)>,
}

impl Made {
    fn text(&self) -> String {
        let mut text = format!("{}\n", self.header);
        for (at, (open, rows, close)) in self.phases.iter().enumerate() {
            text.push_str(&format!("{open}\n"));
            for row in rows {
                if (at == 1 || at == 3) && row.contains("\"fill\"") {
                    text.push_str(&format!("{}\n", miss_of(row)));
                }
                text.push_str(&format!("{row}\n"));
            }
            text.push_str(&format!("{close}\n"));
        }
        text
    }

    fn rows(&mut self, phase: usize) -> &mut Vec<String> {
        &mut self.phases[phase].1
    }

    fn verdict(&self) -> Result<Verdict, Refusal> {
        let samples = Samples::read(self.text().as_bytes()).expect("the made samples read");
        judge(&workload(), &samples)
    }

    fn within(&self, cap: u64) -> Result<Verdict, Refusal> {
        let samples = Samples::read(self.text().as_bytes()).expect("the made samples read");
        judge_within(&workload(), &samples, cap)
    }
}

fn made() -> Made {
    let header = format!(
        r#"{{"form":1,"kind":"made","seed":6,"workload_sha256":"{}","run":"r"}}"#,
        workload().sha256()
    );
    let phase = |name: &str, begin: u64, command: Option<u64>, end: u64, rows: Vec<String>| {
        let command = command
            .map(|at| format!(",\"command_us\":{at}"))
            .unwrap_or_default();
        let open = format!("{{\"phase\":\"{name}\",\"begin_us\":{begin}{command}}}");
        (
            open,
            rows,
            format!("{{\"phase\":\"{name}\",\"end_us\":{end}}}"),
        )
    };
    let load = (0..8).map(|key| {
        row(
            1_000_000,
            1_100_000 + 100_000 * key,
            "fill",
            key,
            LARGE,
            "acked",
        )
    });
    let mut steady = Vec::new();
    for i in (0..400u64).rev() {
        let (latency, bytes) = match i < 380 {
            true => (380 - i, LARGE),
            false => (1001 + (i - 380), 4096),
        };
        let intended = 3_000_000 + 1000 * i;
        steady.push(started(
            intended,
            intended + latency - 1,
            intended + latency,
            "get",
            i % 8,
            bytes,
            "hit",
        ));
        steady.push(started(
            intended,
            intended + 2000 + i,
            intended + 2001 + i,
            "fill",
            8 + i,
            bytes,
            "acked",
        ));
    }
    steady.push(row(3_500_000, 3_500_100, "get", 1, LARGE, "refused"));
    steady.push(row(3_500_000, 3_500_100, "fill", 1, LARGE, "error"));
    let mut saturation: Vec<String> = [5_010_000, 5_020_000]
        .into_iter()
        .chain((1..9).map(|part| 5_050_000 + 100_000 * part))
        .chain([6_000_000])
        .map(|end| row(5_000_000, end, "get", 0, 1000, "hit"))
        .collect();
    saturation.push(row(5_000_000, 5_000_100, "get", 0, 1000, "miss"));
    let restart = vec![
        row(7_000_100, 7_100_000, "get", 9, LARGE, "hit"),
        row(7_000_100, 7_150_000, "fill", 2, LARGE, "acked"),
        row(7_000_100, 7_200_000, "get", 2, LARGE, "hit"),
        row(7_000_100, 7_400_000, "get", 5, LARGE, "hit"),
        row(7_000_100, 7_300_000, "get", 3, LARGE, "hit"),
        row(7_000_100, 10_000_050, "fill", 9, LARGE, "acked"),
        row(10_000_051, 10_000_060, "fill", 10, LARGE, "acked"),
        row(10_400_000, 10_500_000, "get", 4, LARGE, "hit"),
    ];
    let mut refill: Vec<String> = (0..8)
        .map(|key| {
            row(
                12_000_100,
                12_100_000 + 1000 * key,
                "fill",
                key,
                LARGE,
                "acked",
            )
        })
        .collect();
    refill.insert(3, row(12_000_100, 12_000_200, "fill", 3, LARGE, "refused"));
    refill.reverse();
    Made {
        header,
        phases: vec![
            phase("load", 1_000_000, None, 2_000_000, load.collect()),
            phase("steady", 3_000_000, None, 4_000_000, steady),
            phase("saturation", 5_000_000, None, 6_000_000, saturation),
            phase("restart", 7_000_000, Some(7_000_050), 11_000_000, restart),
            phase("refill", 12_000_000, Some(12_000_040), 13_000_000, refill),
        ],
    }
}

fn rendered(verdict: &Verdict) -> Vec<String> {
    verdict
        .lines()
        .iter()
        .map(|line| line.render("made"))
        .collect()
}

fn noted(verdict: &Verdict, text: &str) -> bool {
    verdict.notes().iter().any(|note| note.contains(text))
}

#[test]
fn each_of_the_ten_measures_gives_its_expected_line() {
    let verdict = made().verdict().expect("the made file is judged");
    let expected = [
        r#"MEASURE {"target": "made.hit-latency-p50", "value": 0.200, "low": 0.180, "high": 0.221}"#,
        r#"MEASURE {"target": "made.hit-latency-p90", "value": 0.360, "low": 0.348, "high": 0.372}"#,
        r#"MEASURE {"target": "made.hit-latency-p99", "value": 1.016, "low": 1.012, "high": 1.020}"#,
        r#"MEASURE {"target": "made.hit-latency-large-p99", "value": 0.377, "low": 0.372, "high": 0.380}"#,
        r#"MEASURE {"target": "made.fill-latency-p99", "value": 2.396, "low": 2.392, "high": 2.400}"#,
        r#"MEASURE {"target": "made.hit-throughput", "value": 11000, "low": 10000, "high": 20000}"#,
        r#"MEASURE {"target": "made.fill-throughput", "value": 8388608, "low": 0, "high": 10485760}"#,
        r#"MEASURE {"target": "made.first-recovered-hit", "value": 0.299950, "low": 0.299950, "high": 0.299950}"#,
        r#"MEASURE {"target": "made.origin-load", "value": 2, "low": 2, "high": 2}"#,
        r#"MEASURE {"target": "made.refill-time", "value": 0.106960, "low": 0.106960, "high": 0.106960}"#,
    ];
    assert_eq!(rendered(&verdict), expected);
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(names, MEASURES);
    for line in verdict.lines() {
        assert!(
            line.low() <= line.value() && line.value() <= line.high(),
            "{line:?}"
        );
    }
    assert!(noted(
        &verdict,
        "phase steady: 1 refused and 1 error rows count for no measure"
    ));
    assert!(noted(
        &verdict,
        "phase refill: 1 refused and 0 error rows count for no measure"
    ));
    assert!(noted(
        &verdict,
        "phase load: 0 refused and 0 error rows count for no measure"
    ));
}

#[test]
fn a_phase_with_no_counting_row_prints_no_line_for_its_latency_and_rate_measures() {
    let mut made = made();
    made.rows(1).clear();
    made.rows(2).retain(|row| !row.contains("\"hit\""));
    made.rows(0).clear();
    let verdict = made.verdict().expect("judged");
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(names, ["first-recovered-hit", "origin-load", "refill-time"]);
    for name in &MEASURES[..7] {
        assert!(noted(&verdict, &format!("{name}: phase")), "{name}");
    }
    assert!(noted(
        &verdict,
        "hit-latency-p50: phase steady holds no counting row"
    ));
    assert!(noted(
        &verdict,
        "hit-throughput: phase saturation holds no counting row"
    ));
}

#[test]
fn a_quantile_whose_bound_has_no_rank_prints_no_line_and_names_its_count() {
    let mut made = made();
    let mut small = 0;
    made.rows(1).retain(|row| {
        let hit = row.contains("\"hit\"");
        small += usize::from(hit && row.contains(",4096,"));
        !hit || (row.contains(",4096,") && small <= 5)
    });
    let verdict = made.verdict().expect("judged");
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert!(
        !names.iter().any(|name| name.starts_with("hit-latency")),
        "{names:?}"
    );
    assert!(noted(
        &verdict,
        "hit-latency-p50: 5 rows give no lower or upper order rank at 95 percent"
    ));
    assert!(noted(
        &verdict,
        "hit-latency-p99: 5 rows give no upper order rank at 95 percent"
    ));
    assert!(noted(
        &verdict,
        "hit-latency-large-p99: phase steady holds no counting row"
    ));
}

#[test]
fn a_refill_that_lacks_a_key_prints_no_refill_line_and_names_its_count() {
    let mut made = made();
    made.rows(4).retain(|row| !row.contains("\"fill\",7,"));
    let verdict = made.verdict().expect("judged");
    assert!(
        !verdict
            .lines()
            .iter()
            .any(|line| line.name() == "refill-time")
    );
    assert!(noted(
        &verdict,
        "refill-time: the acknowledged fills hold 7 of 8 keys"
    ));
    let mut made = made_with_refill_keys(&[0, 1, 2, 3, 4, 5, 6, 8, 9]);
    made.rows(4)
        .push(row(12_000_100, 12_200_000, "fill", 6, LARGE, "acked"));
    let verdict = made.verdict().expect("judged");
    assert!(noted(
        &verdict,
        "refill-time: the acknowledged fills hold 7 of 8 keys"
    ));
}

fn made_with_refill_keys(keys: &[u64]) -> Made {
    let mut made = made();
    *made.rows(4) = keys
        .iter()
        .map(|&key| row(12_000_100, 12_100_000 + key, "fill", key, LARGE, "acked"))
        .collect();
    made
}

/// `made_with_refill_keys(first)` with one more acknowledged fill of each key of `second` on a
/// later clock that starts behind the last fill of `first`, so a key of both lists holds two
/// rows that differ in every time and do not overlap.
fn made_with_refills_of_two_units(first: &[u64], second: &[u64]) -> Made {
    let mut made = made_with_refill_keys(first);
    let later = |&key: &u64| row(12_150_000, 12_200_000 + key, "fill", key, LARGE, "acked");
    made.rows(4).extend(second.iter().map(later));
    made
}

/// Two units whose acknowledged refill keys are disjoint and together are the made workload's 8
/// keys, with each unit's 8 load fills in the load phase, as a merge of the two units' files
/// holds them.
fn made_with_disjoint_units() -> Made {
    let mut made = made_with_refills_of_two_units(&[0, 2, 4, 6], &[1, 3, 5, 7]);
    let load = made.rows(0).clone();
    made.rows(0).extend(load);
    made
}

/// The rendered lines of `verdict` other than its `refill-time` line.
fn other_lines(verdict: &Verdict) -> Vec<String> {
    let mut lines = rendered(verdict);
    lines.retain(|line| !line.contains(".refill-time\""));
    lines
}

/// The notes of `verdict` that do not open `refill-time:`.
fn other_notes(verdict: &Verdict) -> Vec<String> {
    let mut notes = verdict.notes().to_vec();
    notes.retain(|note| !note.starts_with("refill-time:"));
    notes
}

/// The rendered `refill-time` lines of `verdict` and its notes that open `refill-time:`.
fn refill_time(verdict: &Verdict) -> (Vec<String>, Vec<String>) {
    let mut lines = rendered(verdict);
    lines.retain(|line| line.contains(".refill-time\""));
    let mut notes = verdict.notes().to_vec();
    notes.retain(|note| note.starts_with("refill-time:"));
    (lines, notes)
}

/// The `refill-time` line of the made workload at `seconds`.
fn refill_line(seconds: &str) -> String {
    format!(
        r#"MEASURE {{"target": "made.refill-time", "value": {seconds}, "low": {seconds}, "high": {seconds}}}"#
    )
}

/// The note of a refill phase whose acknowledged fills hold 7 of the made workload's 8 keys.
const SHORT_OF_A_KEY: &str =
    "refill-time: the acknowledged fills hold 7 of 8 keys below population_objects";

/// The note of a refill phase whose acknowledged fills hold none of the made workload's 8 keys.
const NO_KEY: &str =
    "refill-time: the acknowledged fills hold 0 of 8 keys below population_objects";

/// The note of a refill phase whose acknowledged fills hold each of the made workload's 8 keys,
/// `repeated` of them more than once.
fn several(repeated: u64) -> String {
    format!(
        "refill-time: phase refill holds more than one acknowledged fill for {repeated} of 8 keys \
         below population_objects; a refill time is one unit's, and one unit's refill \
         acknowledges no key twice"
    )
}

/// The note of a load phase that holds `loaded` acknowledged fills of the made workload's 8 keys.
fn pooled_load(loaded: u64) -> String {
    format!(
        "refill-time: phase load holds {loaded} acknowledged fills of the 8 keys below \
         population_objects; a refill time is one unit's, and one unit's load acknowledges no \
         key twice"
    )
}

#[test]
fn a_refill_of_two_units_each_short_of_another_key_prints_no_refill_line_and_one_note() {
    let units = [[0, 1, 2, 3, 4, 6, 7], [0, 1, 2, 3, 4, 5, 7]];
    for unit in units {
        let alone = made_with_refill_keys(&unit).verdict().expect("judged");
        let short = SHORT_OF_A_KEY.to_owned();
        assert_eq!(refill_time(&alone), (vec![], vec![short]));
    }
    let pooled = made_with_refill_keys(&units.concat());
    let verdict = pooled.verdict().expect("judged");
    assert_eq!(refill_time(&verdict), (vec![], vec![several(6)]));
}

#[test]
fn refill_time_ends_at_the_last_acknowledged_fill_of_a_key_below_the_population() {
    let line = refill_line("0.106960");
    let mut made = made();
    let before = made.verdict().expect("judged");
    assert_eq!(refill_time(&before), (vec![line.clone()], vec![]));
    made.rows(4)
        .push(row(12_000_100, 12_900_000, "fill", 8, LARGE, "acked"));
    let after = made.verdict().expect("judged");
    assert_eq!(refill_time(&after), (vec![line], vec![]));
}

#[test]
fn refill_time_is_printed_only_where_each_key_below_the_population_is_acknowledged_exactly_once() {
    let mut greatest_first = made_with_refill_keys(&[0, 1, 2, 3, 4, 5, 6]);
    let first = row(12_000_100, 12_050_000, "fill", 7, LARGE, "acked");
    greatest_first.rows(4).push(first);
    // A merged file whose load phase was cut out, or holds one fill of each key between its
    // units, shows no more load fills than one unit's: its disjoint units read as one unit.
    let disjoint = || made_with_refills_of_two_units(&[0, 2, 4, 6], &[1, 3, 5, 7]);
    let mut cut_out = disjoint();
    cut_out.rows(0).clear();
    // Each unit's load was cut behind its fourth key: the load phase holds two acknowledged fills
    // of each of keys 0 to 3, which are the population's 8 fills and no more.
    let mut short_loads = disjoint();
    short_loads.rows(0).truncate(4);
    let half = short_loads.rows(0).clone();
    short_loads.rows(0).extend(half);
    let mut another_size = made_with_refill_keys(&[0, 1, 2, 3, 4, 5, 6, 7]);
    let small = row(12_150_000, 12_200_003, "fill", 3, 4096, "acked");
    another_size.rows(4).push(small);
    let cases = [
        (
            "one complete unit whose greatest key ends first",
            greatest_first,
            (vec![refill_line("0.099966")], vec![]),
        ),
        (
            "two units whose acknowledged keys are disjoint, each unit's load fills in the file",
            made_with_disjoint_units(),
            (vec![], vec![pooled_load(16)]),
        ),
        (
            "two units whose acknowledged keys are disjoint, the load phase cut out of the file",
            cut_out,
            (vec![refill_line("0.199967")], vec![]),
        ),
        (
            "two units whose acknowledged keys are disjoint, one load fill of each key in the file",
            disjoint(),
            (vec![refill_line("0.199967")], vec![]),
        ),
        (
            "two units whose acknowledged keys are disjoint, each unit's load cut behind key 3",
            short_loads,
            (vec![refill_line("0.199967")], vec![]),
        ),
        (
            "two complete units",
            made_with_refills_of_two_units(&[0, 1, 2, 3, 4, 5, 6, 7], &[0, 1, 2, 3, 4, 5, 6, 7]),
            (vec![], vec![several(8)]),
        ),
        (
            "one key twice, the second fill at other times",
            made_with_refills_of_two_units(&[0, 1, 2, 3, 4, 5, 6, 7], &[3]),
            (vec![], vec![several(1)]),
        ),
        (
            "one key twice, the second fill of another byte count",
            another_size,
            (vec![], vec![several(1)]),
        ),
        (
            "one key three times, two of the fills at the same times",
            made_with_refills_of_two_units(&[0, 1, 2, 3, 3, 4, 5, 6, 7], &[3]),
            (vec![], vec![several(1)]),
        ),
        (
            "a key outside the population twice, once ahead of every key below it",
            made_with_refill_keys(&[8, 0, 1, 2, 3, 4, 5, 6, 7, 8]),
            (vec![refill_line("0.099967")], vec![]),
        ),
        (
            "a missing key beside a key twice",
            made_with_refill_keys(&[0, 1, 2, 3, 4, 5, 6, 6]),
            (vec![], vec![SHORT_OF_A_KEY.to_owned()]),
        ),
        (
            "two units short of the same key",
            made_with_refills_of_two_units(&[0, 1, 2, 3, 4, 5, 6], &[0, 1, 2, 3, 4, 5, 6]),
            (vec![], vec![SHORT_OF_A_KEY.to_owned()]),
        ),
        (
            "no key below the population",
            made_with_refill_keys(&[8]),
            (vec![], vec![NO_KEY.to_owned()]),
        ),
    ];
    let one_unit = made().rows(4).clone();
    // Each row that expects a note holds the made run's four other phases and no refill row that
    // was refused or failed, so its other notes are those of one complete unit of such rows.
    let complete = made_with_refill_keys(&[0, 1, 2, 3, 4, 5, 6, 7]);
    let phase_notes = other_notes(&complete.verdict().expect("judged"));
    assert_eq!(phase_notes.len(), 5);
    for (name, mut made, expected) in cases {
        let verdict = made.verdict().expect("judged");
        assert_eq!(refill_time(&verdict), expected, "{name}");
        // A note in the place of the `refill-time` line leaves the nine other lines as the four
        // other phases give them: the lines of the same file with the made run's refill rows.
        // It leaves the five phases' notes as well.
        if expected.0.is_empty() {
            assert_eq!(other_notes(&verdict), phase_notes, "{name}");
            *made.rows(4) = one_unit.clone();
            let others = other_lines(&made.verdict().expect("judged"));
            assert_eq!(others.len(), 9, "{name}");
            assert_eq!(other_lines(&verdict), others, "{name}");
        }
    }
}

#[test]
fn the_row_limit_of_refill_time_counts_an_acknowledged_fill_of_a_key_outside_the_population() {
    let mut made = made();
    for phase in 0..4 {
        made.rows(phase).clear();
    }
    made.rows(4)
        .push(row(12_000_100, 12_050_000, "fill", 8, LARGE, "acked"));
    let (measure, count) = ("refill-time", 9);
    assert_eq!(made.within(8), Err(Refusal::Rows { measure, count }));
}

#[test]
fn the_row_limit_of_refill_time_refuses_ahead_of_the_note_of_a_key_acknowledged_twice() {
    let mut made = made_with_refill_keys(&[0, 0, 1, 2, 3, 4, 5, 6, 7]);
    for phase in 0..4 {
        made.rows(phase).clear();
    }
    let (measure, count) = ("refill-time", 9);
    assert_eq!(made.within(8), Err(Refusal::Rows { measure, count }));
    let admitted = made.within(9).expect("judged");
    assert_eq!(refill_time(&admitted), (vec![], vec![several(1)]));
}

/// The note of a refill of the made workload's keys that takes `seconds`, the cap of `cap_s`
/// seconds or longer.
fn capped(seconds: &str, cap_s: u64) -> String {
    format!(
        "refill-time: the last acknowledged fill of a key below population_objects ends \
         {seconds} s behind command_us, at or above refill_cap_s of {cap_s} s; a refill that \
         takes the cap or longer prints no line"
    )
}

#[test]
fn a_refill_that_takes_refill_cap_s_or_longer_prints_no_refill_line_and_one_note() {
    let cap_us = 12_000_040 + 60_000_000;
    let judged = |end: u64| {
        let mut made = made_with_refill_keys(&[0, 1, 2, 4, 5, 6, 7]);
        made.phases[4].2 = r#"{"phase":"refill","end_us":80000000}"#.to_owned();
        // The fill that decides is of a key between the others and stands among their rows. An
        // acknowledged fill of a key outside the population and two fills of population keys
        // that were not acknowledged end later and move nothing.
        let deciding = row(12_000_100, end, "fill", 3, LARGE, "acked");
        made.rows(4).insert(3, deciding);
        made.rows(4).extend([
            row(12_000_100, cap_us + 5, "fill", 8, LARGE, "acked"),
            row(12_000_100, cap_us + 6, "fill", 5, LARGE, "refused"),
            row(12_000_100, cap_us + 7, "fill", 6, LARGE, "error"),
        ]);
        made.verdict().expect("judged")
    };
    let found = [judged(cap_us - 1), judged(cap_us), judged(cap_us + 1)];
    let expected = [
        (vec![refill_line("59.999999")], vec![]),
        (vec![], vec![capped("60.000000", 60)]),
        (vec![], vec![capped("60.000001", 60)]),
    ];
    assert_eq!(found.each_ref().map(refill_time), expected);
    let others = found.each_ref().map(other_lines);
    assert_eq!(others[0].len(), 9);
    assert_eq!(others[1], others[0]);
    assert_eq!(others[2], others[0]);
    // The cap's note stands beside the five phases' notes, which the three files share.
    let notes = found.each_ref().map(other_notes);
    assert_eq!(notes[0].len(), 5);
    assert_eq!(notes[1], notes[0]);
    assert_eq!(notes[2], notes[0]);
}

#[test]
fn the_cap_of_refill_time_follows_the_refill_cap_s_of_the_workload() {
    let cap = (r#""refill_cap_s": 60"#, r#""refill_cap_s": 7200"#);
    let (long, mut made) = rewritten(&[cap]);
    made.phases[4].2 = r#"{"phase":"refill","end_us":8000000000}"#.to_owned();
    let mut judged = |time_us: u64| {
        let keys = (0..7).map(|key| row(12_000_100, 12_100_000 + key, "fill", key, LARGE, "acked"));
        *made.rows(4) = keys.collect();
        let last = row(12_000_100, 12_000_040 + time_us, "fill", 7, LARGE, "acked");
        made.rows(4).push(last);
        let samples = Samples::read(made.text().as_bytes()).expect("the made samples read");
        refill_time(&judge(&long, &samples).expect("judged"))
    };
    let found = [
        judged(60_000_000),
        judged(7_199_999_999),
        judged(7_200_000_000),
    ];
    let expected = [
        (vec![refill_line("60.000000")], vec![]),
        (vec![refill_line("7199.999999")], vec![]),
        (vec![], vec![capped("7200.000000", 7200)]),
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_refill_past_refill_cap_s_keeps_the_row_limit_and_the_notes_of_a_missing_and_a_repeated_key() {
    let past_the_cap = 12_000_040 + 60_000_001;
    let late = |keys: &[u64], key: u64| {
        let mut made = made_with_refill_keys(keys);
        for phase in 0..4 {
            made.rows(phase).clear();
        }
        made.phases[4].2 = r#"{"phase":"refill","end_us":80000000}"#.to_owned();
        let last = row(12_000_100, past_the_cap, "fill", key, LARGE, "acked");
        made.rows(4).push(last);
        made
    };
    let short = late(&[0, 1, 2, 3, 4, 5], 6).verdict().expect("judged");
    let missing = SHORT_OF_A_KEY.to_owned();
    assert_eq!(refill_time(&short), (vec![], vec![missing]));
    let twice = late(&[0, 1, 2, 3, 4, 5, 6, 7], 3);
    let admitted = twice.within(9).expect("judged");
    assert_eq!(refill_time(&admitted), (vec![], vec![several(1)]));
    let (measure, count) = ("refill-time", 9);
    assert_eq!(twice.within(8), Err(Refusal::Rows { measure, count }));
}

#[test]
fn a_load_that_acknowledges_more_population_fills_than_keys_prints_no_refill_line_and_one_note() {
    let judged = |key: u64| {
        let mut made = made();
        // A ninth acknowledged fill stands among the load's rows. Two fills of population keys
        // that were not acknowledged end later and count for nothing.
        let ninth = row(1_000_000, 1_950_000, "fill", key, LARGE, "acked");
        made.rows(0).insert(3, ninth);
        made.rows(0).extend([
            row(1_000_000, 1_960_000, "fill", 5, LARGE, "refused"),
            row(1_000_000, 1_970_000, "fill", 6, LARGE, "error"),
        ]);
        made.verdict().expect("judged")
    };
    // The three files differ in the key of the ninth fill alone. A key outside the population
    // leaves the load at the population's 8 fills; the greatest key below it and the least make
    // it 9.
    let found = [judged(8), judged(7), judged(0)];
    let expected = [
        (vec![refill_line("0.106960")], vec![]),
        (vec![], vec![pooled_load(9)]),
        (vec![], vec![pooled_load(9)]),
    ];
    assert_eq!(found.each_ref().map(refill_time), expected);
    let others = found.each_ref().map(other_lines);
    assert_eq!(others[0].len(), 9);
    assert_eq!(others[1], others[0]);
    assert_eq!(others[2], others[0]);
    // The load's note stands beside the five phases' notes, which the three files share.
    let notes = found.each_ref().map(other_notes);
    assert_eq!(notes[0].len(), 5);
    assert_eq!(notes[1], notes[0]);
    assert_eq!(notes[2], notes[0]);
}

#[test]
fn a_targets_file_that_names_refill_time_gets_no_value_from_disjoint_units_and_a_pooled_load() {
    let named = r#"{"kind":"made","targets":[{"id":"made.refill-time"}]}"#;
    let targets = Targets::read(named.as_bytes(), "made").expect("the targets read");
    let selected = |made: Made| {
        let verdict = made.verdict().expect("judged");
        verdict.select(&targets).expect("kinds match")
    };
    // The made run gives the target its value: the one line the targets file names.
    assert_eq!(rendered(&selected(made())), [refill_line("0.106960")]);
    let pooled = selected(made_with_disjoint_units());
    assert_eq!(rendered(&pooled), Vec::<String>::new());
    assert_eq!(refill_time(&pooled), (vec![], vec![pooled_load(16)]));
    assert!(!noted(&pooled, "\"made.refill-time\": left out"));
}

#[test]
fn a_pooled_load_gives_its_note_behind_the_row_limit_and_the_key_notes_and_ahead_of_the_cap() {
    let past_the_cap = 12_000_040 + 60_000_001;
    // A load of 9 acknowledged fills of the 8 keys, and a refill of `keys` whose last
    // acknowledged fill, of `key`, ends past the cap.
    let pooled = |keys: &[u64], key: u64| {
        let mut made = made_with_refill_keys(keys);
        for phase in 1..4 {
            made.rows(phase).clear();
        }
        let ninth = row(1_000_000, 1_950_000, "fill", 0, LARGE, "acked");
        made.rows(0).push(ninth);
        made.phases[4].2 = r#"{"phase":"refill","end_us":80000000}"#.to_owned();
        let last = row(12_000_100, past_the_cap, "fill", key, LARGE, "acked");
        made.rows(4).push(last);
        made
    };
    let short = pooled(&[0, 1, 2, 3, 4, 5], 6).verdict().expect("judged");
    let missing = SHORT_OF_A_KEY.to_owned();
    assert_eq!(refill_time(&short), (vec![], vec![missing]));
    let twice = pooled(&[0, 1, 2, 3, 4, 5, 6, 7, 8], 3);
    let admitted = twice.within(10).expect("judged");
    assert_eq!(refill_time(&admitted), (vec![], vec![several(1)]));
    let (measure, count) = ("refill-time", 10);
    assert_eq!(twice.within(9), Err(Refusal::Rows { measure, count }));
    let mut whole = pooled(&[0, 1, 2, 3, 4, 5, 6], 7);
    let ahead = whole.verdict().expect("judged");
    assert_eq!(refill_time(&ahead), (vec![], vec![pooled_load(9)]));
    // The same refill behind a load of the population's 8 fills reads the cap's note.
    whole.rows(0).pop();
    let behind = whole.verdict().expect("judged");
    let cap = capped("60.000001", 60);
    assert_eq!(refill_time(&behind), (vec![], vec![cap]));
}

#[test]
fn a_restart_span_with_no_recovered_hit_reads_restart_span_s_three_times() {
    let mut made = made();
    made.rows(3)
        .retain(|row| !(row.contains("\"get\",3,") || row.contains("\"get\",5,")));
    let verdict = made.verdict().expect("judged");
    let line = r#"MEASURE {"target": "made.first-recovered-hit", "value": 3.000000, "low": 3.000000, "high": 3.000000}"#;
    assert!(rendered(&verdict).contains(&line.to_owned()));
    assert!(noted(
        &verdict,
        "first-recovered-hit: phase restart holds no recovered hit"
    ));
    let mut empty = crate::measure::judge::tests::made();
    empty.rows(3).clear();
    let verdict = empty.verdict().expect("judged");
    assert!(rendered(&verdict).contains(&line.to_owned()));
    assert!(
        !verdict
            .lines()
            .iter()
            .any(|line| line.name() == "origin-load")
    );
}

#[test]
fn origin_load_prints_0_for_a_span_of_gets_alone_and_no_line_for_a_span_without_rows() {
    let line = |made: &Made| {
        let verdict = made.verdict().expect("judged");
        let found = verdict
            .lines()
            .iter()
            .find(|line| line.name() == "origin-load");
        (
            found.map(|line| line.render("made")),
            verdict.notes().to_vec(),
        )
    };
    let mut gets = made();
    gets.rows(3).retain(|row| !row.contains("\"fill\""));
    let zero = r#"MEASURE {"target": "made.origin-load", "value": 0, "low": 0, "high": 0}"#;
    assert_eq!(line(&gets).0.as_deref(), Some(zero));
    let mut empty = made();
    empty.rows(3).clear();
    let (found, notes) = line(&empty);
    assert_eq!(found, None);
    let sentence = "origin-load: phase restart holds no row inside the span (0 rows in the phase)";
    assert!(notes.iter().any(|note| note == sentence), "{notes:?}");
    let mut late = made();
    *late.rows(3) = vec![
        row(10_000_051, 10_000_060, "fill", 10, LARGE, "acked"),
        row(10_400_000, 10_500_000, "get", 4, LARGE, "hit"),
    ];
    let (found, notes) = line(&late);
    assert_eq!(found, None);
    let sentence = "origin-load: phase restart holds no row inside the span (3 rows in the phase)";
    assert!(notes.iter().any(|note| note == sentence), "{notes:?}");
    let mut edge = made();
    *edge.rows(3) = vec![row(7_000_100, 10_000_050, "fill", 9, LARGE, "refused")];
    let one = r#"MEASURE {"target": "made.origin-load", "value": 1, "low": 1, "high": 1}"#;
    assert_eq!(line(&edge).0.as_deref(), Some(one));
}

#[test]
fn a_phase_of_no_span_prints_no_rate_line() {
    let mut made = made();
    made.phases[2].2 = r#"{"phase":"saturation","end_us":5000000}"#.to_owned();
    made.rows(2).clear();
    made.rows(2)
        .push(row(5_000_000, 5_000_000, "get", 0, 1000, "hit"));
    let verdict = made.verdict().expect("judged");
    assert!(
        !verdict
            .lines()
            .iter()
            .any(|line| line.name() == "hit-throughput")
    );
    assert!(noted(
        &verdict,
        "hit-throughput: phase saturation spans no time"
    ));
}

#[test]
fn a_header_of_another_digest_kind_or_seed_and_an_absent_phase_are_refused() {
    let digest = workload().sha256().to_owned();
    let other = digest.replacen(
        &digest[..1],
        if digest.starts_with('0') { "1" } else { "0" },
        1,
    );
    let cases = [
        (digest.as_str(), other.as_str(), Refusal::Digest),
        ("\"kind\":\"made\"", "\"kind\":\"ebs\"", Refusal::Kind),
        ("\"seed\":6", "\"seed\":7", Refusal::Seed),
    ];
    for (from, to, refusal) in cases {
        let mut made = made();
        made.header = made.header.replacen(from, to, 1);
        assert_eq!(made.verdict(), Err(refusal));
    }
    for (cut, name) in [(4, PhaseName::Refill), (0, PhaseName::Load)] {
        let mut made = made();
        made.phases.truncate(cut);
        assert_eq!(made.verdict(), Err(Refusal::Absent(name)));
    }
}

#[test]
fn a_measure_of_more_rows_than_its_limit_is_refused_wherever_it_is_counted() {
    let rows = |measure, count| Err(Refusal::Rows { measure, count });
    let mut made = made();
    assert_eq!(made.within(3), rows("hit-latency-p50", 400));
    made.rows(1).retain(|row| !row.contains("\"hit\""));
    assert_eq!(made.within(3), rows("fill-latency-p99", 400));
    made.rows(1).clear();
    assert_eq!(made.within(3), rows("hit-throughput", 11));
    made.rows(2).clear();
    assert_eq!(made.within(3), rows("fill-throughput", 8));
    made.rows(0).clear();
    assert_eq!(made.within(1), rows("origin-load", 2));
    assert_eq!(made.within(2), rows("refill-time", 8));
    let mut hits_alone = self::made();
    for phase in 0..3 {
        hits_alone.rows(phase).clear();
    }
    *hits_alone.rows(3) = (3..6)
        .map(|key| row(7_000_100, 7_100_000 + key, "get", key, LARGE, "hit"))
        .collect();
    assert_eq!(hits_alone.within(2), rows("first-recovered-hit", 3));
    made.rows(3)
        .push(row(7_000_100, 8_000_000, "fill", 12, LARGE, "refused"));
    assert_eq!(made.within(2), rows("origin-load", 3));
    made.rows(3)
        .push(row(7_000_100, 10_000_051, "fill", 13, LARGE, "refused"));
    assert_eq!(made.within(2), rows("origin-load", 3));
    assert_eq!(made.within(5), rows("refill-time", 8));
    assert!(made.within(COUNT_MAX).is_ok());
    assert_eq!(made.within(COUNT_MAX), made.verdict());
}

#[test]
fn a_targets_file_with_two_rows_keeps_two_lines_and_an_empty_one_keeps_none() {
    let two =
        r#"{"kind":"made","targets":[{"id":"made.origin-load"},{"id":"made.hit-latency-p50"}]}"#;
    let targets = Targets::read(two.as_bytes(), "made").expect("the targets read");
    let verdict = made()
        .verdict()
        .expect("judged")
        .select(&targets)
        .expect("kinds match");
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(names, ["hit-latency-p50", "origin-load"]);
    assert!(noted(&verdict, "\"made.refill-time\": left out"));
    assert!(!noted(&verdict, "\"made.origin-load\": left out"));
    let empty = Targets::read(br#"{"kind":"made","targets":[]}"#, "made").expect("reads");
    let verdict = made()
        .verdict()
        .expect("judged")
        .select(&empty)
        .expect("kinds match");
    assert!(verdict.lines().is_empty());
    assert_eq!(
        verdict
            .notes()
            .iter()
            .filter(|note| note.contains("left out"))
            .count(),
        10
    );
}

#[test]
fn a_line_clamps_its_bounds_around_its_value_and_prints_each_unit() {
    let line = Line::clamped("x", Unit::MicrosAsMillis, 1_234, 1_500, 1_000);
    assert_eq!(
        (line.low(), line.value(), line.high()),
        (1_234, 1_234, 1_234)
    );
    let text = Line::clamped("x", Unit::MicrosAsSeconds, 7, 0, 3_000_001).render("a\"b");
    assert_eq!(
        text,
        r#"MEASURE {"target": "a\"b.x", "value": 0.000007, "low": 0.000000, "high": 3.000001}"#
    );
    let text = Line::clamped("x", Unit::Count, 5, 5, 5).render("k");
    assert_eq!(
        text,
        r#"MEASURE {"target": "k.x", "value": 5, "low": 5, "high": 5}"#
    );
}

fn shared_workload(invalidate: &str, replace: &str) -> Workload {
    let text = std::str::from_utf8(WORKLOAD).expect("the made workload is UTF-8");
    let seeds = "\"seeds\": [6, 5]";
    assert_eq!(text.matches(seeds).count(), 1);
    let member = format!(
        r#""composition": {{"retired_units": 531, "invalidate_share": {invalidate}, "replace_share": {replace}, "attach_budget_bytes": 536870912}}"#
    );
    let composed = text.replace(seeds, &format!("{member}, {seeds}"));
    Workload::read(composed.as_bytes()).expect("the made workload with a composition reads")
}

fn shared(invalidate: &str, replace: &str) -> (Workload, Made) {
    let (plain, composed) = (workload(), shared_workload(invalidate, replace));
    let mut made = made();
    assert_eq!(made.header.matches(plain.sha256()).count(), 1);
    made.header = made.header.replace(plain.sha256(), composed.sha256());
    (composed, made)
}

fn composed() -> (Workload, Made) {
    shared("0.01", "0.01")
}

fn judged(workload: &Workload, made: &Made) -> Result<Verdict, Refusal> {
    let samples = Samples::read(made.text().as_bytes()).expect("the made samples read");
    judge(workload, &samples)
}

fn first_recovered(made: &Made) -> String {
    let verdict = made.verdict().expect("judged");
    let line = verdict
        .lines()
        .iter()
        .find(|line| line.name() == "first-recovered-hit");
    line.expect("the line stands").render("made")
}

#[test]
fn a_hit_counts_as_recovered_inside_the_span_before_any_fill_of_its_key() {
    let expect = |seconds: &str| {
        format!(
            r#"MEASURE {{"target": "made.first-recovered-hit", "value": {seconds}, "low": {seconds}, "high": {seconds}}}"#
        )
    };
    let mut made = made();
    made.rows(3)
        .push(row(7_000_100, 7_350_000, "fill", 3, LARGE, "acked"));
    assert_eq!(first_recovered(&made), expect("0.299950"));
    made.rows(3)
        .push(row(7_000_100, 7_300_000, "fill", 3, LARGE, "acked"));
    assert_eq!(first_recovered(&made), expect("0.299950"));
    made.rows(3)
        .push(row(7_000_100, 7_299_999, "fill", 3, LARGE, "acked"));
    assert_eq!(first_recovered(&made), expect("0.399950"));
}

#[test]
fn a_span_of_fewer_microseconds_than_parts_keeps_its_bounds_around_its_value() {
    let mut made = made();
    made.phases[2].0 = r#"{"phase":"saturation","begin_us":5000000}"#.to_owned();
    made.phases[2].2 = r#"{"phase":"saturation","end_us":5000007}"#.to_owned();
    *made.rows(2) = [5_000_000, 5_000_003, 5_000_007]
        .into_iter()
        .map(|end| row(5_000_000, end, "get", 0, 7, "hit"))
        .collect();
    let verdict = made.verdict().expect("judged");
    let line = verdict
        .lines()
        .iter()
        .find(|line| line.name() == "hit-throughput");
    let line = line.expect("the line stands");
    assert_eq!(
        (line.value(), line.low(), line.high()),
        (3_000_000, 0, 10_000_000)
    );
}

fn origin_load(made: &Made) -> String {
    let verdict = made.verdict().expect("judged");
    let line = verdict
        .lines()
        .iter()
        .find(|line| line.name() == "origin-load");
    line.expect("the line stands").render("made")
}

#[test]
fn origin_load_counts_every_fill_row_of_the_span_whatever_its_outcome() {
    let count = |n: u32| {
        format!(
            r#"MEASURE {{"target": "made.origin-load", "value": {n}, "low": {n}, "high": {n}}}"#
        )
    };
    let mut made = made();
    assert_eq!(origin_load(&made), count(2));
    made.rows(3)
        .push(row(7_000_100, 8_000_000, "fill", 12, LARGE, "refused"));
    made.rows(3)
        .push(row(7_000_100, 10_000_050, "fill", 13, LARGE, "error"));
    assert_eq!(origin_load(&made), count(4));
    made.rows(3)
        .push(row(7_000_100, 10_000_051, "fill", 14, LARGE, "refused"));
    assert_eq!(origin_load(&made), count(4));
    made.rows(3)
        .push(row(7_000_100, 7_500_000, "get", 3, LARGE, "refused"));
    assert_eq!(origin_load(&made), count(4));
    let verdict = made.verdict().expect("judged");
    assert!(noted(
        &verdict,
        "phase restart: 3 refused and 1 error rows; the 2 of them that are fills ending inside the span \
         count for origin-load alone, the others for no measure"
    ));
    let first = verdict
        .lines()
        .iter()
        .find(|line| line.name() == "first-recovered-hit");
    assert_eq!(first.map(|line| line.value()), Some(299_950));
    let mut refused = super::tests::made();
    refused.rows(3).retain(|row| !row.contains("\"fill\""));
    refused
        .rows(3)
        .push(row(7_000_100, 7_150_000, "fill", 2, LARGE, "refused"));
    assert_eq!(origin_load(&refused), count(1));
    let line = first_recovered(&refused);
    assert!(line.contains("\"value\": 0.199950"), "{line}");
}

#[test]
fn the_restart_index_holds_only_fills_inside_the_span_on_population_keys() {
    let mut made = made();
    made.rows(3)
        .push(row(10_000_051, 10_100_000, "fill", 4, LARGE, "acked"));
    let population = workload().population_objects();
    made.rows(3).push(row(
        7_000_100, 7_160_000, "fill", population, LARGE, "acked",
    ));
    let samples = Samples::read(made.text().as_bytes()).expect("the made samples read");
    let restart = samples.phase(PhaseName::Restart).expect("a restart phase");
    let command = restart
        .command_us()
        .expect("a restart phase holds command_us");
    let span_end = u128::from(command) + u128::from(workload().restart_span_s()) * 1_000_000;
    let filled = acknowledged(restart, span_end, workload().population_objects());
    let mut keys: Vec<(u64, u64)> = filled.into_iter().collect();
    keys.sort_unstable();
    assert_eq!(keys, [(2, 7_150_000)]);
}

#[test]
fn targets_of_another_kind_are_refused_by_select_an_empty_list_included() {
    for text in [
        r#"{"kind":"other","targets":[{"id":"other.origin-load"}]}"#,
        r#"{"kind":"other","targets":[]}"#,
    ] {
        let targets = Targets::read(text.as_bytes(), "other").expect("the targets read");
        let verdict = made().verdict().expect("judged");
        assert_eq!(verdict.select(&targets), Err(Refusal::TargetsKind));
    }
}

#[test]
fn a_left_out_note_escapes_control_characters_of_the_kind() {
    let kind = "a\nb\u{85}c\u{2028}d\u{7f}";
    let text = r#"{"kind":"a\nb\u0085c\u2028d\u007f","targets":[]}"#;
    let targets = Targets::read(text.as_bytes(), kind).expect("the targets read");
    let mut verdict = made().verdict().expect("judged");
    verdict.kind = kind.to_owned();
    let verdict = verdict.select(&targets).expect("the kinds match");
    let notes: Vec<&String> = verdict
        .notes()
        .iter()
        .filter(|note| note.contains("left out"))
        .collect();
    assert_eq!(notes.len(), MEASURES.len());
    for note in notes {
        assert!(
            !note.contains(['\n', '\u{85}', '\u{2028}', '\u{7f}']),
            "{note}"
        );
        assert!(
            note.starts_with(r#""a\nb\u{85}c\u{2028}d\u{7f}."#),
            "{note}"
        );
    }
}

/// Each `from` must match exactly once after all preceding edits.
fn rewritten(edits: &[(&str, &str)]) -> (Workload, Made) {
    let mut text = String::from_utf8(WORKLOAD.to_vec()).expect("UTF-8");
    for (from, to) in edits {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text = text.replacen(from, to, 1);
    }
    let workload = Workload::read(text.as_bytes()).expect("the rewritten workload reads");
    let mut made = made();
    made.header = format!(
        r#"{{"form":1,"kind":"{}","seed":6,"workload_sha256":"{}","run":"r"}}"#,
        workload.kind(),
        workload.sha256()
    );
    (workload, made)
}

#[test]
fn a_verdict_writes_its_lines_under_the_kind_it_judged() {
    let (other, made) = rewritten(&[(r#""kind": "made""#, r#""kind": "other""#)]);
    let samples = Samples::read(made.text().as_bytes()).expect("the made samples read");
    let verdict = judge(&other, &samples).expect("judged");
    assert_eq!(verdict.kind(), "other");
    let text = verdict.text();
    assert_eq!(text.lines().count(), MEASURES.len());
    for (written, name) in text.lines().zip(MEASURES) {
        let target = format!(r#"MEASURE {{"target": "other.{name}", "value": "#);
        assert!(written.starts_with(&target), "{written}");
    }
    let gets = verdict.gets_text();
    assert_eq!(gets.lines().count(), PHASES.len());
    for (written, phase) in gets.lines().zip(PHASES) {
        let phase = format!(r#"GETS {{"phase": "{}", "gets": "#, phase.word());
        assert!(written.starts_with(&phase), "{written}");
    }
}

#[test]
fn a_refused_or_error_fill_changes_neither_fill_throughput_nor_refill_time() {
    let made = made();
    let before = made.verdict().expect("judged");
    let mut failed = Made {
        header: made.header.clone(),
        phases: made.phases.clone(),
    };
    for outcome in ["refused", "error"] {
        let load = row(1_000_000, 1_950_000, "fill", 0, LARGE, outcome);
        failed.rows(0).push(load);
        let refill = row(12_000_100, 12_900_000, "fill", 0, LARGE, outcome);
        failed.rows(4).push(refill);
    }
    let after = failed.verdict().expect("judged");
    for name in ["fill-throughput", "refill-time"] {
        assert_eq!(line_of(&after, name), line_of(&before, name), "{name}");
    }
    failed.rows(4).retain(|row| !row.contains("\"fill\",7,"));
    for outcome in ["refused", "error"] {
        let refill = row(12_000_100, 12_107_000, "fill", 7, LARGE, outcome);
        failed.rows(4).push(refill);
    }
    let lacking = failed.verdict().expect("judged");
    let held = "refill-time: the acknowledged fills hold 7 of 8 keys";
    assert!(noted(&lacking, held));
    let lines = lacking.lines().iter();
    assert_eq!(lines.filter(|line| line.name() == "refill-time").count(), 0);
}

/// `asked` counts bytes requested during `judge_within`; sample parsing happens before counting
/// starts.
#[test]
fn a_measure_past_its_cap_is_refused_ahead_of_the_buffer_its_rows_fill() {
    const ROWS: u64 = 4096;
    let population = (
        r#""population_objects": 8,"#,
        r#""population_objects": 8192,"#,
    );
    let cases: [(usize, &str, &str, u64, &str); 4] = [
        (1, "hit-latency-p50", "get", 3_000_000, "hit"),
        (1, "fill-latency-p99", "fill", 3_000_000, "acked"),
        (3, "origin-load", "fill", 7_000_100, "acked"),
        (4, "refill-time", "fill", 12_000_100, "acked"),
    ];
    for (phase, measure, op, intended, outcome) in cases {
        let made_row = |i: u64| row(intended + i, intended + 200_000 + i, op, i, LARGE, outcome);
        let (wide, mut made) = rewritten(&[population]);
        for other in 0..5 {
            made.rows(other).clear();
        }
        *made.rows(phase) = (0..ROWS).map(made_row).collect();
        let samples = Samples::read(made.text().as_bytes()).expect("the made samples read");
        let (refused, bytes) = asked(|| judge_within(&wide, &samples, ROWS - 1));
        let count = ROWS as usize;
        assert_eq!(refused, Err(Refusal::Rows { measure, count }));
        assert!(bytes < 4 * count, "{measure}: {bytes} bytes asked");
        let (judged, bytes) = asked(|| judge_within(&wide, &samples, ROWS));
        assert!(judged.is_ok(), "{measure}");
        assert!(bytes >= 8 * count, "{measure}: {bytes} bytes asked");
    }
}

#[test]
fn a_span_of_15_microseconds_holds_ten_equal_parts_of_one_and_a_half() {
    let same_part: Vec<bool> = (0..15_u64)
        .map(|offset| {
            let mut made = made();
            made.phases[2].0 = r#"{"phase":"saturation","begin_us":5000000}"#.to_owned();
            made.phases[2].2 = r#"{"phase":"saturation","end_us":5000015}"#.to_owned();
            *made.rows(2) = [offset, offset + 1]
                .into_iter()
                .map(|at| row(5_000_000, 5_000_000 + at, "get", 0, 150, "hit"))
                .collect();
            let verdict = made.verdict().expect("judged");
            let (value, low, high) = line_of(&verdict, "hit-throughput");
            assert_eq!((value, low), (20_000_000, 0), "offset {offset}");
            assert!([100_000_000, 200_000_000].contains(&high), "{high}");
            high == 200_000_000
        })
        .collect();
    let expected = [
        true, false, false, true, false, false, true, false, false, true, false, false, true,
        false, true,
    ];
    assert_eq!(same_part, expected);
}

fn line_of(verdict: &Verdict, name: &str) -> (u128, u128, u128) {
    let line = verdict.lines().iter().find(|line| line.name() == name);
    let line = line.unwrap_or_else(|| panic!("{name} stands"));
    (line.value(), line.low(), line.high())
}

#[test]
fn a_row_at_the_floor_of_a_fractional_part_edge_counts_in_the_part_before_it() {
    let mut made = made();
    made.phases[2].0 = r#"{"phase":"saturation","begin_us":5000000}"#.to_owned();
    made.phases[2].2 = r#"{"phase":"saturation","end_us":5000015}"#.to_owned();
    *made.rows(2) = [5_000_001, 5_000_002, 5_000_003]
        .into_iter()
        .map(|end| row(5_000_000, end, "get", 0, 150, "hit"))
        .collect();
    let verdict = made.verdict().expect("judged");
    assert_eq!(
        line_of(&verdict, "hit-throughput"),
        (30_000_000, 0, 100_000_000)
    );
}

#[test]
fn each_restart_measure_keeps_its_value_at_its_cap_beside_excluded_rows() {
    let mut made = made();
    for phase in [0, 1, 2, 4] {
        made.rows(phase).clear();
    }
    *made.rows(3) = vec![
        row(7_000_100, 7_100_000, "get", 9, LARGE, "hit"),
        row(7_000_100, 7_150_000, "fill", 2, LARGE, "acked"),
        row(7_000_100, 7_200_000, "get", 2, LARGE, "hit"),
        row(7_000_100, 7_300_000, "get", 3, LARGE, "hit"),
        row(7_000_100, 7_400_000, "get", 4, LARGE, "hit"),
        row(10_000_051, 10_000_060, "fill", 5, LARGE, "acked"),
        row(10_400_000, 10_500_000, "get", 6, LARGE, "hit"),
    ];
    let rows = |measure, count| Err(Refusal::Rows { measure, count });
    let verdict = made.within(2).expect("two rows of each restart measure");
    assert_eq!(line_of(&verdict, "origin-load"), (1, 1, 1));
    assert_eq!(
        line_of(&verdict, "first-recovered-hit"),
        (299_950, 299_950, 299_950)
    );
    let mut more = Made {
        header: made.header.clone(),
        phases: made.phases.clone(),
    };
    more.rows(3)
        .push(row(7_000_100, 7_500_000, "get", 5, LARGE, "hit"));
    assert_eq!(more.within(2), rows("first-recovered-hit", 3));
    made.rows(3)
        .push(row(7_000_100, 7_600_000, "fill", 7, LARGE, "acked"));
    let verdict = made.within(2).expect("each restart measure at its cap");
    assert_eq!(line_of(&verdict, "origin-load"), (2, 2, 2));
    assert_eq!(
        line_of(&verdict, "first-recovered-hit"),
        (299_950, 299_950, 299_950)
    );
    made.rows(3)
        .push(row(7_000_100, 7_700_000, "fill", 1, LARGE, "refused"));
    assert_eq!(made.within(2), rows("origin-load", 3));
}

#[test]
fn a_saturation_fill_that_answers_a_miss_reads_and_leaves_hit_throughput_to_the_hits() {
    let made = made();
    let before = made.verdict().expect("judged");
    let mut answered = Made {
        header: made.header.clone(),
        phases: made.phases.clone(),
    };
    answered.rows(2).push(started(
        5_000_000, 5_000_200, 5_000_300, "fill", 0, 1000, "acked",
    ));
    let after = answered
        .verdict()
        .expect("a fill that answers a miss reads");
    assert_eq!(
        line_of(&after, "hit-throughput"),
        line_of(&before, "hit-throughput")
    );
}

#[test]
fn origin_load_reads_0_for_a_span_of_misses_and_failed_gets_alone() {
    let mut made = made();
    *made.rows(3) = vec![
        row(7_000_100, 7_100_000, "get", 3, LARGE, "miss"),
        row(7_000_100, 7_200_000, "get", 4, LARGE, "refused"),
        row(7_000_100, 7_300_000, "get", 5, LARGE, "error"),
    ];
    let verdict = made.verdict().expect("judged");
    assert_eq!(line_of(&verdict, "origin-load"), (0, 0, 0));
}

#[test]
fn a_row_ending_on_an_interior_part_edge_counts_in_the_part_it_opens() {
    let mut made = made();
    made.phases[2].0 = r#"{"phase":"saturation","begin_us":5000000}"#.to_owned();
    made.phases[2].2 = r#"{"phase":"saturation","end_us":5000010}"#.to_owned();
    *made.rows(2) = [5_000_000, 5_000_001]
        .into_iter()
        .map(|end| row(5_000_000, end, "get", 0, 100, "hit"))
        .collect();
    let verdict = made.verdict().expect("judged");
    assert_eq!(
        line_of(&verdict, "hit-throughput"),
        (20_000_000, 0, 100_000_000)
    );
}

#[test]
fn first_recovered_hit_takes_the_earliest_fill_of_a_key_and_reads_completion_at_the_cutoff() {
    let mut made = made();
    *made.rows(3) = vec![
        row(7_000_100, 7_100_000, "get", 8, LARGE, "hit"),
        row(7_000_100, 7_400_000, "fill", 3, LARGE, "acked"),
        row(7_000_100, 7_150_000, "fill", 3, LARGE, "acked"),
        row(7_000_100, 7_150_000, "fill", 4, LARGE, "acked"),
        row(7_000_100, 7_400_000, "fill", 4, LARGE, "acked"),
        row(7_000_100, 7_200_000, "get", 3, LARGE, "hit"),
        row(7_000_100, 7_210_000, "get", 4, LARGE, "hit"),
        row(7_000_100, 7_300_000, "get", 5, LARGE, "hit"),
    ];
    let verdict = made.verdict().expect("judged");
    assert_eq!(
        line_of(&verdict, "first-recovered-hit"),
        (299_950, 299_950, 299_950)
    );
    *made.rows(3) = vec![started(
        7_000_100, 10_000_040, 10_000_060, "get", 6, LARGE, "hit",
    )];
    let verdict = made.verdict().expect("judged");
    assert!(noted(
        &verdict,
        "first-recovered-hit: phase restart holds no recovered hit within 3 s of command_us"
    ));
    let span = (3_000_000, 3_000_000, 3_000_000);
    assert_eq!(line_of(&verdict, "first-recovered-hit"), span);
    let fallback = "first-recovered-hit: phase restart holds no recovered hit";
    *made.rows(3) = vec![row(7_000_100, 10_000_049, "get", 6, LARGE, "hit")];
    let inside = made.verdict().expect("judged");
    assert!(!noted(&inside, fallback));
    assert_eq!(
        line_of(&inside, "first-recovered-hit"),
        (2_999_999, 2_999_999, 2_999_999)
    );
    *made.rows(3) = vec![row(7_000_100, 10_000_050, "get", 6, LARGE, "hit")];
    let at_the_cutoff = made.verdict().expect("judged");
    assert!(!noted(&at_the_cutoff, fallback));
    assert_eq!(line_of(&at_the_cutoff, "first-recovered-hit"), span);
    *made.rows(3) = vec![row(7_000_100, 10_000_051, "get", 6, LARGE, "hit")];
    let past_the_cutoff = made.verdict().expect("judged");
    assert!(noted(&past_the_cutoff, fallback));
    assert_eq!(line_of(&past_the_cutoff, "first-recovered-hit"), span);
}

#[test]
fn the_restart_cutoff_follows_the_restart_span_s_of_the_workload() {
    let span = (r#""restart_span_s": 3,"#, r#""restart_span_s": 2,"#);
    let (two, mut made) = rewritten(&[span]);
    let mut first_recovered = |end: u64| {
        *made.rows(3) = vec![row(7_000_100, end, "get", 6, LARGE, "hit")];
        let samples = Samples::read(made.text().as_bytes()).expect("the made samples read");
        let verdict = judge(&two, &samples).expect("judged");
        let fallback = "first-recovered-hit: phase restart holds no recovered hit within 2 s";
        let (value, low, high) = line_of(&verdict, "first-recovered-hit");
        assert_eq!((low, high), (value, value), "a hit ending at {end}");
        (value, noted(&verdict, fallback))
    };
    assert_eq!(first_recovered(9_000_049), (1_999_999, false));
    assert_eq!(first_recovered(9_000_050), (2_000_000, false));
    assert_eq!(first_recovered(9_000_051), (2_000_000, true));
    assert_eq!(first_recovered(10_000_050), (2_000_000, true));
}

#[test]
fn hit_latency_large_p99_counts_the_hits_of_large_object_bytes_alone() {
    let made = made();
    let before = made.verdict().expect("judged");
    let mut larger = Made {
        header: made.header.clone(),
        phases: made.phases.clone(),
    };
    larger
        .rows(1)
        .push(row(3_600_000, 3_900_000, "get", 0, 2 * LARGE, "hit"));
    let after = larger.verdict().expect("judged");
    assert_eq!(
        line_of(&after, "hit-latency-large-p99"),
        line_of(&before, "hit-latency-large-p99")
    );
    assert_ne!(
        line_of(&after, "hit-latency-p99"),
        line_of(&before, "hit-latency-p99"),
        "the larger hit counts among the phase's hits"
    );
}

#[test]
fn hit_latency_large_p99_takes_the_large_class_between_a_smaller_and_a_larger_class() {
    let edits = [
        (
            r#""object_bytes": [4096, 1048576],"#,
            r#""object_bytes": [4096, 1048576, 2097152],"#,
        ),
        (
            r#""metadata_bytes": [64, 256],"#,
            r#""metadata_bytes": [64, 256, 512],"#,
        ),
        (r#""weights": [0, 1],"#, r#""weights": [0, 1, 1],"#),
    ];
    let (three, mut made) = rewritten(&edits);
    assert_eq!(three.large_object_bytes(), LARGE);
    for i in 0..20 {
        let (intended, latency) = (3_700_000 + 1000 * i, 5000 + i);
        let (start, end) = (intended + latency - 1, intended + latency);
        let larger = started(intended, start, end, "get", 0, 2 * LARGE, "hit");
        made.rows(1).push(larger);
    }
    let samples = Samples::read(made.text().as_bytes()).expect("the made samples read");
    let verdict = judge(&three, &samples).expect("judged");
    assert_eq!(line_of(&verdict, "hit-latency-large-p99"), (377, 372, 380));
    assert_eq!(line_of(&verdict, "hit-latency-p99").0, 5015);
}

#[test]
fn a_p99_stratum_of_367_rows_prints_no_line_and_one_of_368_prints_it() {
    let with_stratum = |count: u64| {
        let mut made = made();
        made.rows(1).clear();
        for latency in 1..=400 {
            let intended = 3_000_000 + 1000 * latency;
            let bytes = if latency <= count { LARGE } else { 4096 };
            let (start, end) = (intended + latency - 1, intended + latency);
            let hit = started(intended, start, end, "get", 0, bytes, "hit");
            made.rows(1).push(hit);
        }
        for latency in 1..=count {
            let intended = 3_500_000 + 1000 * latency;
            let (start, end) = (intended + latency - 1, intended + latency);
            let key = 8 + latency;
            let fill = started(intended, start, end, "fill", key, LARGE, "acked");
            made.rows(1).push(fill);
        }
        made.verdict().expect("judged")
    };
    let line = |name: &str, value: &str, low: &str, high: &str| {
        format!(
            "MEASURE {{\"target\": \"made.{name}\", \"value\": {value}, \"low\": {low}, \"high\": {high}}}\n"
        )
    };
    let all = line("hit-latency-p99", "0.396", "0.392", "0.400");
    let strata = ["hit-latency-large-p99", "fill-latency-p99"];
    let below = with_stratum(367);
    let text = below.text();
    assert!(text.contains(&all), "{text}");
    for name in strata {
        assert!(!text.contains(&format!("\"made.{name}\"")), "{text}");
        let note = format!("{name}: 367 rows give no upper order rank at 95 percent");
        assert!(noted(&below, &note), "{:?}", below.notes());
    }
    let at = with_stratum(368);
    let text = at.text();
    assert!(text.contains(&all), "{text}");
    for name in strata {
        let printed = line(name, "0.365", "0.360", "0.368");
        assert!(text.contains(&printed), "{text}");
        assert!(!noted(&at, &format!("{name}:")), "{:?}", at.notes());
    }
}

/// The `GETS` lines that a count over the made file's text gives: for each phase, the rows whose
/// op is `get`, and those of them whose outcome is `refused` and `error`.
fn counted_gets(made: &Made) -> String {
    let mut phases: Vec<(String, [usize; 3])> = Vec::new();
    for line in made.text().lines() {
        if let Some(opened) = line.strip_prefix("{\"phase\":\"") {
            if line.contains("\"begin_us\"") {
                let name = opened.split('"').next().unwrap_or_default();
                phases.push((name.to_owned(), [0; 3]));
            }
        } else if line.contains(",\"get\",") {
            let (_, counts) = phases.last_mut().expect("a row stands in a phase");
            counts[0] += 1;
            counts[1] += usize::from(line.ends_with("\"refused\"]"));
            counts[2] += usize::from(line.ends_with("\"error\"]"));
        }
    }
    let lines = phases.iter().map(|(name, [gets, refused, error])| {
        format!(
            "GETS {{\"phase\": \"{name}\", \"gets\": {gets}, \"refused\": {refused}, \"error\": {error}}}\n"
        )
    });
    lines.collect()
}

fn counts(verdict: &Verdict) -> Vec<(PhaseName, usize, usize, usize)> {
    let gets = verdict.gets().iter();
    gets.map(|gets| (gets.phase(), gets.gets(), gets.refused(), gets.error()))
        .collect()
}

fn copy(made: &Made) -> Made {
    Made {
        header: made.header.clone(),
        phases: made.phases.clone(),
    }
}

/// A get that ended `mismatched` refuses the file, with the first phase that holds one and that
/// phase's count, ahead of the refusal of a phase the file lacks. The same row written `error`
/// is judged, with the `MEASURE` lines of the file without it.
#[test]
fn a_get_that_ended_mismatched_refuses_the_file_with_its_phase_and_its_count() {
    let base = made();
    let lines = rendered(&base.verdict().expect("judged"));
    let steady = |outcome: &str| row(3_600_000, 3_600_100, "get", 1, LARGE, outcome);
    let mismatched = |phase, count| Err(Refusal::Mismatched { phase, count });
    let mut one = copy(&base);
    one.rows(1).push(steady("mismatched"));
    assert_eq!(one.verdict(), mismatched(PhaseName::Steady, 1));
    let said = one.verdict().expect_err("refused").to_string();
    assert!(
        said.starts_with("1 of the gets of phase steady ended mismatched: "),
        "{said}"
    );
    assert_eq!(one.within(0), mismatched(PhaseName::Steady, 1));
    let mut failed = copy(&base);
    failed.rows(1).push(steady("error"));
    assert_eq!(rendered(&failed.verdict().expect("judged")), lines);
    let mut later = copy(&base);
    for end in [5_000_200, 5_000_300] {
        let get = row(5_000_000, end, "get", 0, 1000, "mismatched");
        later.rows(2).push(get);
    }
    let restart = row(7_000_100, 7_500_000, "get", 3, LARGE, "mismatched");
    later.rows(3).push(restart);
    assert_eq!(later.verdict(), mismatched(PhaseName::Saturation, 2));
    let said = later.verdict().expect_err("refused").to_string();
    assert!(
        said.starts_with("2 of the gets of phase saturation ended mismatched: "),
        "{said}"
    );
    let mut short = copy(&one);
    short.phases.truncate(2);
    assert_eq!(short.verdict(), mismatched(PhaseName::Steady, 1));
    short.rows(1).pop();
    assert_eq!(short.verdict(), Err(Refusal::Absent(PhaseName::Saturation)));
}

#[test]
fn a_mismatched_get_in_restart_alone_past_the_span_and_the_population_refuses_the_file() {
    let mut last = made();
    let past = row(10_400_000, 10_600_000, "get", 40, LARGE, "mismatched");
    last.rows(3).push(past);
    let (phase, count) = (PhaseName::Restart, 1);
    assert_eq!(last.verdict(), Err(Refusal::Mismatched { phase, count }));
}

#[test]
fn refused_and_error_gets_are_counted_by_phase_and_change_no_measure_line() {
    let base = made();
    let before = base.verdict().expect("judged");
    let mut failed = copy(&base);
    for (at, outcome) in ["refused", "refused", "error"].into_iter().enumerate() {
        let intended = 3_700_000 + at as u64;
        let get = row(intended, 3_700_100, "get", 2, LARGE, outcome);
        failed.rows(1).push(get);
    }
    for outcome in ["refused", "error", "error"] {
        let get = row(5_000_000, 5_300_000, "get", 0, 1000, outcome);
        failed.rows(2).push(get);
    }
    for outcome in ["refused", "error"] {
        let get = row(10_400_000, 10_600_000, "get", 4, LARGE, outcome);
        failed.rows(3).push(get);
    }
    let after = failed.verdict().expect("judged");
    assert_eq!(after.lines(), before.lines());
    let (was, is) = (before.text(), after.text());
    assert_eq!(is, was);
    assert_eq!(was.lines().count(), 10);
    assert!(
        was.lines().all(|line| line.starts_with("MEASURE ")),
        "{was}"
    );
    use PhaseName::{Load, Refill, Restart, Saturation, Steady};
    let held = |steady, saturation, restart| {
        vec![
            (Load, 0, 0, 0),
            steady,
            saturation,
            restart,
            (Refill, 0, 0, 0),
        ]
    };
    assert_eq!(
        counts(&before),
        held(
            (Steady, 802, 1, 0),
            (Saturation, 12, 0, 0),
            (Restart, 8, 0, 0)
        )
    );
    assert_eq!(
        counts(&after),
        held(
            (Steady, 805, 3, 1),
            (Saturation, 15, 1, 2),
            (Restart, 10, 1, 1)
        )
    );
    assert_eq!(before.gets_text(), counted_gets(&base));
    assert_eq!(after.gets_text(), counted_gets(&failed));
    let saturation =
        "GETS {\"phase\": \"saturation\", \"gets\": 15, \"refused\": 1, \"error\": 2}\n";
    let listed = after.gets_text();
    assert!(listed.contains(saturation), "{listed}");
    for gets in after.gets() {
        assert!(gets.refused() + gets.error() <= gets.gets(), "{gets:?}");
    }
}

#[test]
fn a_file_with_no_refused_or_error_get_gives_five_gets_lines_of_0_and_the_same_measure_text() {
    let base = made();
    let mut clean = copy(&base);
    clean
        .rows(1)
        .retain(|row| !(row.contains("\"get\"") && row.contains("\"refused\"")));
    assert_eq!(clean.rows(1).len() + 1, made().rows(1).len());
    let verdict = clean.verdict().expect("judged");
    let lines: String = rendered(&base.verdict().expect("judged"))
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    let gets = "GETS {\"phase\": \"load\", \"gets\": 0, \"refused\": 0, \"error\": 0}\n\
                GETS {\"phase\": \"steady\", \"gets\": 801, \"refused\": 0, \"error\": 0}\n\
                GETS {\"phase\": \"saturation\", \"gets\": 12, \"refused\": 0, \"error\": 0}\n\
                GETS {\"phase\": \"restart\", \"gets\": 8, \"refused\": 0, \"error\": 0}\n\
                GETS {\"phase\": \"refill\", \"gets\": 0, \"refused\": 0, \"error\": 0}\n";
    assert_eq!(verdict.text(), lines);
    assert_eq!(verdict.gets_text(), gets);
    assert_eq!(gets, counted_gets(&clean));
}

/// A targets file selects `MEASURE` lines alone: the five `GETS` lines stand with a targets file
/// of no row. A verdict made of `MEASURE` lines alone, as a judged fio output's is, holds no
/// `GETS` line.
#[test]
fn a_targets_file_keeps_the_five_gets_lines_and_a_verdict_of_measure_lines_alone_holds_none() {
    let base = made();
    let judged = base.verdict().expect("judged");
    let empty = Targets::read(br#"{"kind":"made","targets":[]}"#, "made").expect("reads");
    let selected = copy(&base)
        .verdict()
        .expect("judged")
        .select(&empty)
        .expect("kinds match");
    assert_eq!(selected.gets(), judged.gets());
    assert_eq!(selected.text(), "");
    assert_eq!(selected.gets_text(), counted_gets(&base));
    assert_eq!(selected.gets_text().lines().count(), PHASES.len());
    let raw = Verdict::new("made", &MEASURES, judged.lines().to_vec(), Vec::new());
    assert!(raw.gets().is_empty());
    assert_eq!(raw.gets_text(), "");
    assert_eq!(raw.text(), judged.text());
}

#[test]
fn an_acknowledged_replace_inside_the_restart_s_span_shows_a_cold_open_and_the_line_reads_restart_span_s()
 {
    let expect = |seconds: &str| {
        format!(
            r#"MEASURE {{"target": "made.first-recovered-hit", "value": {seconds}, "low": {seconds}, "high": {seconds}}}"#
        )
    };
    let (workload, mut made) = composed();
    let line = |made: &Made, name: &str| {
        let verdict = judged(&workload, made).expect("judged");
        let line = verdict.lines().iter().find(|line| line.name() == name);
        line.expect("the line stands").render("made")
    };
    let lines = |made: &Made| -> Vec<String> {
        let verdict = judged(&workload, made).expect("judged");
        (verdict.lines().iter().map(|line| line.render("made"))).collect()
    };
    let plain = lines(&made);
    for word in ["invalidate", "replace"] {
        for outcome in ["acked", "refused", "error"] {
            made.rows(1)
                .push(row(3_000_100, 3_200_000, word, 1, LARGE, outcome));
        }
    }
    assert_eq!(
        lines(&made),
        plain,
        "the steady's rows of the two words move no line"
    );
    let before = line(&made, "origin-load");
    assert_eq!(line(&made, "first-recovered-hit"), expect("0.299950"));
    for unwritten in ["refused", "error"] {
        made.rows(3)
            .push(row(7_000_100, 7_299_999, "replace", 3, LARGE, unwritten));
        assert_eq!(
            line(&made, "first-recovered-hit"),
            expect("0.299950"),
            "{unwritten}"
        );
    }
    made.rows(3)
        .push(row(7_000_100, 7_299_999, "invalidate", 3, LARGE, "acked"));
    assert_eq!(line(&made, "first-recovered-hit"), expect("0.299950"));
    let cold = |made: &Made| {
        let verdict = judged(&workload, made).expect("judged");
        noted(&verdict, "so the open was cold and recovered no object")
    };
    made.rows(3)
        .push(row(7_000_100, 10_000_051, "replace", 7, LARGE, "acked"));
    assert_eq!(
        (line(&made, "first-recovered-hit"), cold(&made)),
        (expect("0.299950"), false),
        "a replace acknowledged one microsecond behind the span"
    );
    made.rows(3)
        .push(row(7_000_100, 10_000_050, "replace", 7, LARGE, "acked"));
    assert_eq!(
        (line(&made, "first-recovered-hit"), cold(&made)),
        (expect("3.000000"), true),
        "a replace of key 7 acknowledged at the span's end, beside hits of the keys 2, 3 and 5"
    );
    assert_eq!(
        line(&made, "origin-load"),
        before,
        "a replace answers no miss"
    );
}

#[test]
fn a_composed_load_that_acknowledges_one_key_twice_gives_no_first_recovered_hit_line_at_any_count()
{
    let first_recovered = |workload: &Workload, made: &Made| {
        let verdict = judged(workload, made).expect("judged");
        let lines = verdict.lines().iter();
        let stands = lines
            .filter(|line| line.name() == "first-recovered-hit")
            .count();
        let said = "first-recovered-hit: phase load holds more than one acknowledged fill for 1 \
                    of the 8 keys below population_objects, so the file holds the rows of more \
                    than one unit";
        (stands, noted(&verdict, said))
    };
    let twice = |made: &mut Made| {
        let load = made.rows(0);
        assert_eq!(
            load.len(),
            8,
            "the made load holds the population's 8 keys once each"
        );
        load[7] = load[0].clone();
    };
    let (workload, mut made) = composed();
    assert_eq!(first_recovered(&workload, &made), (1, false));
    twice(&mut made);
    assert_eq!(
        first_recovered(&workload, &made),
        (0, true),
        "8 acknowledged fills of 8 keys, key 0 twice and key 7 never"
    );
    let mut plain = super::tests::made();
    twice(&mut plain);
    assert_eq!(
        first_recovered(&super::tests::workload(), &plain),
        (1, false),
        "a file of a workload with no composition keeps its line"
    );
}

#[test]
fn under_a_composition_a_refill_that_holds_a_refused_fill_prints_no_refill_line_and_says_why() {
    let refused = row(12_000_100, 12_000_200, "fill", 3, LARGE, "refused");
    let said = "refill-time: 1 of the fills of phase refill ended refused; under a composition a \
                refill starts the fill of each key once, so a refill that holds a refused fill is \
                no whole refill of one unit";
    let (workload, mut made) = composed();
    assert_eq!(
        made.rows(4).iter().filter(|row| **row == refused).count(),
        1
    );
    let verdict = judged(&workload, &made).expect("judged");
    assert_eq!(refill_time(&verdict), (vec![], vec![said.to_owned()]));
    made.rows(4).retain(|row| *row != refused);
    let verdict = judged(&workload, &made).expect("judged");
    assert_eq!(
        refill_time(&verdict),
        (vec![refill_line("0.106960")], vec![])
    );
    let plain = super::tests::made().verdict().expect("judged");
    assert_eq!(
        refill_time(&plain),
        (vec![refill_line("0.106960")], vec![]),
        "a file of a workload with no composition keeps its line beside the refused fill"
    );
}

#[test]
fn a_mutation_row_under_a_workload_with_no_composition_is_refused_with_its_line() {
    for (phase, word) in [(1, "invalidate"), (3, "replace")] {
        let mut made = made();
        let at = match phase {
            1 => row(3_000_100, 3_200_000, word, 1, LARGE, "acked"),
            _ => row(7_000_100, 7_299_999, word, 3, LARGE, "acked"),
        };
        made.rows(phase).push(at.clone());
        let text = made.text();
        let line = 1 + text.lines().position(|line| line == at).expect("the row");
        let refused = made
            .verdict()
            .map(drop)
            .expect_err("a mutation of no composition");
        let article = match word {
            "invalidate" => "an invalidate",
            _ => "a replace",
        };
        assert_eq!(
            refused.to_string(),
            format!("line {line} holds {article}, and the workload holds no composition")
        );
        let (workload, mut composed) = composed();
        composed.rows(phase).push(at);
        assert!(judged(&workload, &composed).is_ok(), "{word}");
    }
}

#[test]
fn a_composed_samples_file_of_two_units_gives_no_first_recovered_hit_line_and_says_why() {
    let (workload, mut made) = composed();
    let unit = |made: &Made| {
        let verdict = judged(&workload, made).expect("judged");
        let stands = verdict
            .lines()
            .iter()
            .any(|line| line.name() == "first-recovered-hit");
        let noted = verdict
            .notes()
            .iter()
            .any(|note| note.contains("the rows of more than one unit"));
        (stands, noted)
    };
    made.rows(3)
        .push(row(7_000_100, 7_050_000, "replace", 7, LARGE, "acked"));
    assert_eq!(unit(&made), (true, false), "one unit keeps its line");
    let second: Vec<String> = made.phases[0].1.clone();
    made.rows(0).extend(second);
    assert_eq!(unit(&made), (false, true), "two units' loads in one file");
    let origin = |made: &Made| {
        let verdict = judged(&workload, made).expect("judged");
        let line = verdict
            .lines()
            .iter()
            .find(|line| line.name() == "origin-load");
        line.map(|line| line.render("made"))
    };
    assert!(origin(&made).is_some(), "origin-load counts fills alone");

    let mut pooled = super::tests::made();
    let second: Vec<String> = pooled.phases[0].1.clone();
    pooled.rows(0).extend(second);
    let verdict = pooled.verdict().expect("judged");
    let stands = verdict
        .lines()
        .iter()
        .any(|line| line.name() == "first-recovered-hit");
    assert!(
        stands,
        "a file of a workload with no composition keeps its line"
    );
}

#[test]
fn a_mutation_row_under_a_composition_is_held_to_a_share_above_0_and_to_a_loaded_key_at_its_bytes()
{
    let at = |word: &str, key: u64, bytes: u64| match word {
        "invalidate" => (1, row(3_000_100, 3_200_000, word, key, bytes, "acked")),
        _ => (3, row(7_000_100, 7_299_999, word, key, bytes, "refused")),
    };
    let refusal = |(workload, mut made): (Workload, Made), (phase, row): (usize, String)| {
        made.rows(phase).push(row.clone());
        let text = made.text();
        let line = 1 + text.lines().position(|line| line == row).expect("the row");
        let refused = judged(&workload, &made)
            .map(drop)
            .map_err(|refused| refused.to_string());
        (line, refused)
    };
    for word in ["invalidate", "replace"] {
        let article = match word {
            "invalidate" => "an invalidate",
            _ => "a replace",
        };
        let (_, admitted) = refusal(composed(), at(word, 3, LARGE));
        assert_eq!(admitted, Ok(()), "{word} of a loaded key at its bytes");
        for zero in ["0", "0.000"] {
            let unshared = match word {
                "invalidate" => shared(zero, "0.01"),
                _ => shared("0.01", zero),
            };
            let (line, refused) = refusal(unshared, at(word, 3, LARGE));
            let named = format!(
                "line {line} holds {article}, and the workload's composition states {word}_share as 0"
            );
            assert_eq!(refused, Err(named), "{word} under a share of {zero}");
            let other = match word {
                "invalidate" => shared("0.01", zero),
                _ => shared(zero, "0.01"),
            };
            let (_, admitted) = refusal(other, at(word, 3, LARGE));
            assert_eq!(
                admitted,
                Ok(()),
                "{word} under the other word's share of {zero}"
            );
        }
        for (key, bytes) in [(900, LARGE), (8, LARGE), (3, 4096)] {
            let (line, refused) = refusal(composed(), at(word, key, bytes));
            let named = format!(
                "line {line} holds {article} of key {key} at {bytes} bytes, and phase load holds no \
                 acknowledged fill of that key at those bytes below population_objects"
            );
            assert_eq!(refused, Err(named), "{word} of key {key} at {bytes} bytes");
        }
    }
}
