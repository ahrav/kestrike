//! The cases of the comparison: a boundary table for both directions, worked by hand, whose
//! rows are judged together and each alone; a property over drawn rows against a predicate
//! over whole thousandths; two controls, each a planted comparison that a row of the table
//! rejects; the case that a refused number of a line is named as the record's is; the case that a
//! line of an unstated owner is noted; and the case that holds the marks to the pair program's
//! texts.

use super::{Compared, NOTED_MARK, REFUSED_MARKS, compared};
use crate::measure::tape::draw;

/// The boundary table, one row a line: the row's name, its direction, its five runs' values,
/// its figure, its spread, its noise floor, the run's value and its word. `-` stands for a
/// floor where the targets file lacks the row and for a value where the run prints no line.
/// At its floor a `below` row holds 0.4 against 0.3 and an `above` row 0.3 against 0.4, each
/// at a floor of 0.1: the decimals differ by the floor, which passes, and the nearest doubles
/// differ by more.
const TABLE: &str = "\
below-at-the-figure below 0.3,0.3,0.3,0.3,0.3 0.3 0 0.1 0.3 clear
below-at-the-floor below 0.3,0.3,0.3,0.3,0.3 0.3 0 0.1 0.4 clear
below-one-unit-past below 0.3,0.3,0.3,0.3,0.3 0.3 0 0.1 0.401 worse
below-better below 0.3,0.3,0.3,0.3,0.3 0.3 0 0.1 0.1 clear
above-at-the-figure above 0.4,0.4,0.4,0.4,0.4 0.4 0 0.1 0.4 clear
above-at-the-floor above 0.4,0.4,0.4,0.4,0.4 0.4 0 0.1 0.3 clear
above-one-unit-past above 0.4,0.4,0.4,0.4,0.4 0.4 0 0.1 0.299 worse
above-better above 0.4,0.4,0.4,0.4,0.4 0.4 0 0.1 0.9 clear
whole-at-the-floor above 450,450,450,450,450 450 0 25.0 425 clear
whole-one-unit-past above 450,450,450,450,450 450 0 25.0 424 worse
row-missing below 0.3,0.3,0.3,0.3,0.3 0.3 0 0.1 - no-line
spread-above-its-floor below 0.3,0.3,0.3,0.5,0.3 0.3 0.2 0.1 0.3 head-lead
target-missing below 0.3,0.3,0.3,0.3,0.3 0.3 0 - 0.9 no-target
target-and-row-missing above 0.4,0.4,0.4,0.4,0.4 0.4 0 - - no-target
";

/// The lines, the record and the targets file of the rows of `table`, each of the kind `k`.
/// The lines open with one line more, whose target the record lacks.
fn files(table: &str) -> [String; 3] {
    let mut lines = String::from("MEASURE {\"target\": \"k.extra\", \"value\": 1}\n");
    let (mut rows, mut sealed, mut runs) = (Vec::new(), Vec::new(), [const { Vec::new() }; 5]);
    for row in table.lines() {
        let words: Vec<&str> = row.split(' ').collect();
        let [name, direction, values, figure, spread, floor, value, _] = words[..] else {
            panic!("premise: the row {row} holds eight words");
        };
        rows.push(format!(
            "{{\"target\": \"k.{name}\", \"figure\": {figure}, \"spread\": {spread}}}"
        ));
        for (run, value) in runs.iter_mut().zip(values.split(',')) {
            run.push(format!("\"k.{name}\": {value}"));
        }
        let sealing = format!("{{\"id\": \"k.{name}\", \"direction\": \"{direction}\", ");
        sealed.extend((floor != "-").then(|| format!("{sealing}\"noise_floor\": {floor}}}")));
        let line = format!("MEASURE {{\"target\": \"k.{name}\", \"value\": {value}}}\n");
        lines.extend((value != "-").then_some(line));
    }
    let run = |(at, values): (usize, &Vec<String>)| {
        let values = values.join(", ");
        format!("{{\"id\": \"r{at}\", \"seed\": {at}, \"values\": {{{values}}}, \"sizes\": {{}}}}")
    };
    let runs: Vec<String> = runs.iter().enumerate().map(run).collect();
    let (runs, rows, digest) = (runs.join(", "), rows.join(", "), "0".repeat(64));
    let seal = format!("\"seal\": {{\"id\": \"s\", \"sha256\": \"{digest}\"}}, \"commit\": \"c\"");
    let hosts = "\"hosts\": {\"client\": \"c\", \"owner\": \"o\", \"volume\": \"v\"}";
    let gates = "\"gate_runs\": [\"1\", \"2\", \"3\", \"4\", \"5\"]";
    let head = format!("\"form\": 1, \"kind\": \"k\", {hosts}, \"workload_sha256\": \"{digest}\"");
    let rows = format!("\"rows\": [{rows}], \"floors_read_on\": \"f\"");
    let record = format!("{{{head}, {seal}, \"runs\": [{runs}], {gates}, {rows}}}");
    let targets = format!("{{\"kind\": \"k\", \"targets\": [{}]}}", sealed.join(", "));
    [lines, record, targets]
}

/// The word that `report` prints for the row `name`, where it prints the row.
fn word<'r>(report: &'r str, name: &str) -> Option<&'r str> {
    let opening = format!("COMPARE {{\"target\": \"k.{name}\", ");
    let line = report.lines().find(|line| line.starts_with(&opening))?;
    line.rsplit_once("\"word\": \"")?.1.strip_suffix("\"}")
}

type Judge = fn(&[u8], &[u8], &[u8]) -> Result<Compared, (usize, String)>;

/// The report that `judge` gives the files of the rows of `table`.
fn judged(judge: Judge, table: &str) -> Compared {
    let [lines, record, targets] = files(table);
    let report = judge(lines.as_bytes(), record.as_bytes(), targets.as_bytes());
    report.expect("premise: the three files are judged")
}

/// Fails unless `judge` gives each row of [`TABLE`] its word, counts the words in the closing
/// line, notes the line whose target the record lacks, fails the run, passes the run of the
/// table's clear rows alone, and fails the run of each row alone exactly where the row's word
/// is not `clear`.
fn each_row_of_the_table_takes_its_word(judge: Judge) {
    let report = judged(judge, TABLE);
    for row in TABLE.lines() {
        let (name, expected) = (row.split(' ').next(), row.split(' ').next_back());
        let word = word(&report.out, name.expect("a name"));
        assert_eq!(
            word,
            expected,
            "the word of the row {}",
            name.expect("a name")
        );
    }
    let closing = "COMPARED {\"rows\": 14, \"clear\": 7, \"worse\": 3, \"no_line\": 1, \
                   \"no_target\": 2, \"head_lead\": 1}";
    assert_eq!(report.out.lines().last(), Some(closing));
    assert_eq!(report.notes, ["the record holds no row for k.extra"]);
    assert!(report.failed, "a run with a row that is not clear fails");
    let clear: Vec<&str> = TABLE
        .lines()
        .filter(|row| row.ends_with(" clear"))
        .collect();
    let passed = !judged(judge, &clear.join("\n")).failed;
    assert!(passed, "a run of clear rows passes");
    for row in TABLE.lines() {
        let (name, word) = (row.split(' ').next(), row.split(' ').next_back());
        assert_eq!(
            judged(judge, row).failed,
            word != Some("clear"),
            "whether the run of the row {} alone fails",
            name.expect("a name")
        );
    }
}

/// COMPARED: each row of the boundary table takes its word, in both directions.
#[test]
fn each_row_of_the_boundary_table_takes_its_word_and_a_row_that_is_not_clear_fails_the_run() {
    each_row_of_the_table_takes_its_word(compared);
}

/// The planted comparison judges an `above` row as a `below` row: it reads a targets file
/// with each direction `above` written as `below`. It finds the row one unit past its floor
/// clear, and the assertion of [`each_row_of_the_table_takes_its_word`] fails on that row.
#[test]
#[should_panic(expected = "the word of the row above-one-unit-past")]
fn negative_control_a_comparison_with_above_rows_reversed_judges_a_worse_row_clear() {
    each_row_of_the_table_takes_its_word(|lines, record, targets| {
        let reversed = String::from_utf8_lossy(targets).replace("\"above\"", "\"below\"");
        compared(lines, record, reversed.as_bytes())
    });
}

/// The planted comparison skips a row of the record that the run has no line for: its report
/// holds no line of such a row. The assertion of [`each_row_of_the_table_takes_its_word`]
/// fails on the row with no line.
#[test]
#[should_panic(expected = "the word of the row row-missing")]
fn negative_control_a_comparison_that_skips_a_missing_row_prints_no_word_for_it() {
    each_row_of_the_table_takes_its_word(|lines, record, targets| {
        let mut report = compared(lines, record, targets)?;
        let kept = report
            .out
            .lines()
            .filter(|line| !line.contains("\"no-line\""));
        report.out = kept.map(|line| format!("{line}\n")).collect();
        Ok(report)
    });
}

/// The word of a row that the targets file holds and the run prints, by whole thousandths.
fn word_by_thousandths(above: bool, [value, figure, floor, spread]: [u64; 4]) -> &'static str {
    let past = if above {
        figure > value + floor
    } else {
        value > figure + floor
    };
    match (spread > floor, past) {
        (true, _) => "head-lead",
        (false, true) => "worse",
        (false, false) => "clear",
    }
}

/// COMPARED: each of 600 drawn rows takes the word that [`word_by_thousandths`] gives its
/// whole thousandths, and the run fails unless that word is `clear`. A row's five values lie
/// in a band of 30 thousandths, its floor below 40 and the run's value within 60 of the
/// figure, so each of the three words is drawn.
#[test]
fn each_drawn_row_takes_the_word_of_the_predicate_over_whole_thousandths() {
    let token = |thousandths: u64| format!("{}.{:03}", thousandths / 1000, thousandths % 1000);
    let mut drawn = Vec::new();
    for i in 0..600 {
        let below = |stream: u64, bound: u64| draw(7, stream, i) % bound;
        let base = 100 + below(1, 900);
        let runs = [2, 3, 4, 5, 6].map(|stream| base + below(stream, 30));
        let mut order = runs;
        order.sort_unstable();
        let (figure, spread, floor) = (order[2], order[4] - order[0], below(7, 40));
        let (value, above) = (figure + below(9, 121) - 60, below(8, 2) == 1);
        let expected = word_by_thousandths(above, [value, figure, floor, spread]);
        let (direction, runs) = (
            ["below", "above"][usize::from(above)],
            runs.map(token).join(","),
        );
        let numbers = [figure, spread, floor, value].map(token).join(" ");
        let row = format!("drawn {direction} {runs} {numbers} {expected}");
        let report = judged(compared, &row);
        assert_eq!(
            word(&report.out, "drawn"),
            Some(expected),
            "draw {i}: {row}"
        );
        assert_eq!(report.failed, expected != "clear", "draw {i}: {row}");
        drawn.push(expected);
    }
    for word in ["clear", "worse", "head-lead"] {
        let count = drawn.iter().filter(|drawn| **drawn == word).count();
        assert!(
            count >= 60,
            "premise: {word} is drawn 60 times or more: {count}"
        );
    }
}

/// A number that the reader refuses is named by its path and its reason, in a run's line as in
/// the record. It rejects a reader that says of such a line that it is no `MEASURE` line.
#[test]
fn a_refused_number_of_a_line_is_named_by_its_path_and_its_reason() {
    let [lines, record, targets] = files("latency below 0.3,0.3,0.3,0.3,0.3 0.3 0 0.1 0.4 clear");
    let refusal = |lines: &str, record: &str| {
        compared(lines.as_bytes(), record.as_bytes(), targets.as_bytes()).map(|_| ())
    };
    let long = "0.4120000000000000001";
    let reason = format!("the number {long} holds more digits than a double carries");
    let recorded = record.replacen("\"k.latency\": 0.3", &format!("\"k.latency\": {long}"), 1);
    assert_eq!(
        refusal(&lines, &recorded),
        Err((1, format!("runs[0].values.k.latency: {reason}")))
    );
    let stated = |value: &str| lines.replace("\"value\": 0.4}", value);
    for (value, why) in [
        (
            format!("\"value\": {long}}}"),
            format!("line 2.value: {reason}"),
        ),
        (
            "\"value\": \"0.4\"}".to_owned(),
            "line 2.value: is not a number".to_owned(),
        ),
        (
            "\"valued\": 0.4}".to_owned(),
            "line 2: is no MEASURE line".to_owned(),
        ),
    ] {
        assert_eq!(refusal(&stated(&value), &record), Err((0, why)), "{value}");
    }
}

/// A line whose run states no patches of its owner is compared as any other and has a note, each
/// marked line one of its own and beside the note of a row that the record lacks. It rejects a
/// comparison that drops the mark, one that notes the first marked line alone, and one that gives a
/// line no more than one note.
#[test]
fn a_clear_row_of_a_run_that_states_no_patches_of_its_owner_has_a_note() {
    let [lines, record, targets] = files("latency below 0.3,0.3,0.3,0.3,0.3 0.3 0 0.1 0.4 clear");
    let marked = lines.replace("}\n", ", \"members\": {\"owner_unstated\": 1}}\n");
    let [plain, marked] = [lines, marked].map(|lines| {
        let report = compared(lines.as_bytes(), record.as_bytes(), targets.as_bytes());
        report.expect("premise: the three files are judged")
    });
    assert_eq!(word(&plain.out, "latency"), Some("clear"));
    assert_eq!(
        (&marked.out, marked.failed),
        (&plain.out, false),
        "the mark changes no row and no status"
    );
    assert_eq!(plain.notes, ["the record holds no row for k.extra"]);
    assert_eq!(
        marked.notes,
        [
            "the record holds no row for k.extra",
            "the line of k.extra carries the mark owner_unstated: its run states no patches of the owner",
            "the line of k.latency carries the mark owner_unstated: its run states no patches of the owner",
        ]
    );
}

/// The two marks that refuse a line are the pair program's marks of a writer that linked no
/// native install and of a form that states no digests, and the mark that is noted is its mark of
/// a header that states no pair for the owner, by the texts of its declarations.
#[test]
fn the_marks_that_refuse_a_line_are_the_pair_program_s_texts() {
    let source = include_str!("../measure_pair/run.rs");
    let names = ["NO_INSTALL", "NO_DIGESTS", "OWNER_UNSTATED"];
    for (name, mark) in names
        .into_iter()
        .zip(REFUSED_MARKS.into_iter().chain([NOTED_MARK]))
    {
        let declared = format!("pub(super) const {name}: &str = \"{mark}\";");
        let stands = source.lines().filter(|line| *line == declared).count();
        assert_eq!(stands, 1, "{declared}");
    }
}
