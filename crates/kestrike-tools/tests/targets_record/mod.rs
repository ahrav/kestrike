#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

//! These cases cover the record accompanying the `ebs` targets file: the runs the targets cite,
//! the cell those runs ran on, and the verdicts on the targets.

mod exact;
mod files;
mod rules;

use std::path::Path;

use kestrike_tools::measure::{input, sha256};

use exact::Exact;
use files::{CELL, Fault, RUNS, TARGETS, VERDICTS};
use rules::{RULES, Record, judged};

const DIRECTORY: &str = "verification/measurement/targets";
const LIMIT: u64 = 1 << 20;
const HEAD_ROW: &str = "ebs.hit-latency-p50 at 7f901c208b3e";

#[derive(Clone)]
struct Committed {
    targets: String,
    runs: String,
    cell: String,
    verdicts: String,
    rules: String,
}

impl Committed {
    fn read() -> Committed {
        let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let file = |path: &Path| {
            let bytes = input::file(path, LIMIT);
            let bytes = bytes.unwrap_or_else(|reason| panic!("{}: {reason}", path.display()));
            String::from_utf8(bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        };
        let beside = |name: &str| file(&top.join(DIRECTORY).join(name));
        Committed {
            targets: beside(TARGETS),
            runs: beside(RUNS),
            cell: beside(CELL),
            verdicts: beside(VERDICTS),
            rules: file(&top.join(RULES)),
        }
    }

    fn record(&self) -> Record<'_> {
        Record {
            targets: self.targets.as_bytes(),
            runs: &self.runs,
            cell: &self.cell,
            verdicts: &self.verdicts,
            rules: &self.rules,
        }
    }
}

fn replaced(text: &str, from: &str, to: &str) -> String {
    let planted = text.replacen(from, to, 1);
    assert_ne!(planted, text, "{from:?} stands in the text");
    planted
}

fn line_of<'t>(text: &'t str, run: &str) -> &'t str {
    let mark = format!("\"run\": \"{run}\"");
    let mut lines = text.lines().filter(|line| line.contains(&mark));
    match (lines.next(), lines.next()) {
        (Some(line), None) => line,
        _ => panic!("one line holds {mark}"),
    }
}

fn in_run(text: &str, run: &str, from: &str, to: &str) -> String {
    let line = line_of(text, run);
    replaced(text, line, &replaced(line, from, to))
}

#[test]
fn the_committed_record_recomputes_the_sealed_rows_and_the_verdict() {
    let committed = Committed::read();
    let tally = judged(&committed.record()).unwrap_or_else(|fault| panic!("{fault:?}"));
    let sealed = (tally.targets, tally.run_pointers, tally.file_pointers);
    assert_eq!(sealed, (10, 150, 10), "{tally:?}");
    assert!(
        tally.verdict_rows >= 10 && tally.verdict_rows.is_multiple_of(10),
        "{tally:?}"
    );
    assert_eq!(tally.runs, 15 + tally.verdict_rows / 2, "{tally:?}");
    assert_eq!(tally.host_members, 5 * tally.runs, "{tally:?}");
}

#[test]
fn a_planted_edit_of_the_record_fails_with_the_fault_it_plants() {
    let base = Committed::read();
    let runs = |runs: String| Committed {
        runs,
        ..base.clone()
    };
    let verdicts = |from: &str, to: &str| Committed {
        verdicts: replaced(&base.verdicts, from, to),
        ..base.clone()
    };
    let differs = |row: &str, figure, written: &str, computed: &str| Fault::Differs {
        row: row.to_owned(),
        figure,
        written: written.to_owned(),
        computed: computed.to_owned(),
    };
    let cell = |run: &str, written: &str, recorded: &str| Fault::Cell {
        run: run.to_owned(),
        member: "host_cpus".to_owned(),
        written: written.to_owned(),
        recorded: recorded.to_owned(),
    };
    let p90 = "\"target\": \"ebs.hit-latency-p90\", \"value\": 5.502}";
    let p90_moved = "\"target\": \"ebs.hit-latency-p90\", \"value\": 5.503}";
    let p50 = "\"target\": \"ebs.hit-latency-p50\", \"value\": 0.346}";
    let p50_moved = "\"target\": \"ebs.hit-latency-p50\", \"value\": 0.345}";
    let origin_load = "{\"high\": 0, \"low\": 0, \"target\": \"ebs.origin-load\", \"value\": 0}, ";
    let first = line_of(&base.runs, "series-ebs-2-2");
    let cited = format!("{}\n", line_of(&base.runs, "noise-ebs-2-e3"));
    let last = base.verdicts.lines().last().expect("a last row");
    let five = "candidate-ebs-H-1 candidate-ebs-H-2 candidate-ebs-H-3 candidate-ebs-H-4";
    let outside = in_run(
        &base.runs,
        "series-ebs-2-2",
        "\"target\": \"ebs.hit-latency-p90\", \"value\": 5.504}",
        "\"target\": \"ebs.hit-latency-p90\", \"value\": 5.505}",
    );
    let moved = line_of(&base.runs, "candidate-ebs-H-5")
        .replace("candidate-ebs-H-5", "candidate-ebs-J-1")
        .replace("7f901c208b3e", "000000000000");
    let unexplained = base.cell.replace("`anchor`", "anchor");
    assert_ne!(unexplained, base.cell);
    let planted = [
        (
            runs(in_run(&base.runs, "series-ebs-2-4", p90, p90_moved)),
            differs("ebs.hit-latency-p90", "value", "5.528", "5.529"),
        ),
        (
            runs(in_run(&base.runs, "noise-ebs-2-e3", p90, p90_moved)),
            differs("ebs.hit-latency-p90", "noise_floor", "0.013", "0.014"),
        ),
        (
            runs(replaced(&base.runs, &cited, "")),
            Fault::Unresolved {
                by: "ebs.hit-latency-p50".to_owned(),
                pointer: "noise-ebs-2-e3".to_owned(),
            },
        ),
        (
            runs(replaced(&base.runs, first, &format!("{first}\n{first}"))),
            Fault::Repeated("series-ebs-2-2".to_owned()),
        ),
        (
            runs(in_run(&base.runs, "series-ebs-2-2", origin_load, "")),
            Fault::NoValue {
                run: "series-ebs-2-2".to_owned(),
                target: "ebs.origin-load".to_owned(),
            },
        ),
        (
            Committed {
                cell: replaced(&base.cell, "`96`", "`64`"),
                ..base.clone()
            },
            cell("series-ebs-2-2", "64", "96"),
        ),
        (
            runs(in_run(
                &base.runs,
                "candidate-ebs-H-3",
                "\"host_cpus\": 96",
                "\"host_cpus\": 64",
            )),
            cell("candidate-ebs-H-3", "96", "64"),
        ),
        (
            runs(in_run(&base.runs, "candidate-ebs-H-3", p50, p50_moved)),
            differs(
                HEAD_ROW,
                "values",
                "0.345 0.345 0.346 0.347 0.346",
                "0.345 0.345 0.345 0.347 0.346",
            ),
        ),
        (
            verdicts("`candidate-ebs-H-5`", "`noise-ebs-2-e1`"),
            differs(
                HEAD_ROW,
                "runs",
                &format!("{five} noise-ebs-2-e1"),
                &format!("{five} candidate-ebs-H-5"),
            ),
        ),
        (
            verdicts("0.347 0.346 | 0.346 |", "0.347 0.345 | 0.346 |"),
            differs(
                HEAD_ROW,
                "values",
                "0.345 0.345 0.346 0.347 0.345",
                "0.345 0.345 0.346 0.347 0.346",
            ),
        ),
        (
            verdicts("| 0.346 | at or under 0.343", "| 0.345 | at or under 0.343"),
            differs(HEAD_ROW, "median", "0.345", "0.346"),
        ),
        (
            verdicts("at or under 0.343", "at or under 0.347"),
            differs(
                HEAD_ROW,
                "met line",
                "at or under 0.347",
                "at or under 0.343",
            ),
        ),
        (
            verdicts(
                "| at or under 0.343 | missed |",
                "| at or under 0.343 | met |",
            ),
            differs(HEAD_ROW, "state", "met", "missed"),
        ),
        (
            verdicts(&format!("{last}\n"), ""),
            Fault::Form {
                file: VERDICTS,
                reason: "the rows at 7f901c208b3e are no one row a target".to_owned(),
            },
        ),
        (
            runs(format!("{}{moved}\n", base.runs)),
            Fault::Form {
                file: RUNS,
                reason: "no target and no verdict reads candidate-ebs-J-1".to_owned(),
            },
        ),
        (
            Committed {
                cell: unexplained,
                ..base.clone()
            },
            Fault::Form {
                file: CELL,
                reason: "the file explains no `anchor`".to_owned(),
            },
        ),
        (
            Committed {
                rules: format!("{}\n", base.rules),
                ..base.clone()
            },
            Fault::Unresolved {
                by: "ebs.hit-latency-p50".to_owned(),
                pointer: RULES.to_owned(),
            },
        ),
        (
            runs(outside.clone()),
            differs(
                RUNS,
                "sha256",
                &sha256::hex(base.runs.as_bytes()),
                &sha256::hex(outside.as_bytes()),
            ),
        ),
    ];
    assert_eq!(judged(&base.record()).map(|tally| tally.targets), Ok(10));
    for (at, (record, fault)) in planted.iter().enumerate() {
        assert_eq!(judged(&record.record()).as_ref(), Err(fault), "edit {at}");
    }
}

#[test]
fn a_decimal_reads_rounds_and_takes_its_median_in_decimal_digits() {
    let read = |token: &str| Exact::read(token).unwrap_or_else(|| panic!("{token} reads"));
    for refused in [
        "",
        ".5",
        "5.",
        "-1",
        "+1",
        "1e3",
        "01",
        "1.0000000001",
        " 1",
    ] {
        assert_eq!(Exact::read(refused), None, "{refused:?}");
    }
    assert_eq!(Exact::read(&"9".repeat(19)), None);
    assert_eq!(read("194000.0"), read("194000"));
    assert_eq!(read("0.50"), Exact::HALF);
    let texts = [
        "0",
        "0.0495",
        "169600000",
        "1.564341",
        "999999999999999999.999999999",
    ];
    for text in texts {
        assert_eq!(read(text).text(), text);
    }
    let up = |token: &str| read(token).digits(3, true).map(Exact::text);
    assert_eq!(up("193495.5").as_deref(), Some("194000"));
    assert_eq!(up("0.032414").as_deref(), Some("0.0325"));
    assert_eq!(up("0.0495").as_deref(), Some("0.0495"));
    assert_eq!(up("999.1").as_deref(), Some("1000"));
    let nearest = |token: &str| read(token).digits(4, false).map(Exact::text);
    assert_eq!(nearest("169564990").as_deref(), Some("169600000"));
    assert_eq!(nearest("400.453126").as_deref(), Some("400.5"));
    assert_eq!(nearest("0.12345").as_deref(), Some("0.1235"));
    assert_eq!(nearest("0.123449").as_deref(), Some("0.1234"));
    let negative = read("1")
        .less(read("1.23455"))
        .and_then(|value| value.digits(4, false));
    assert_eq!(negative.map(Exact::text).as_deref(), Some("-0.2346"));
    let median = |tokens: &[&str]| {
        let values: Vec<Exact> = tokens.iter().map(|token| read(token)).collect();
        Exact::median(&values).map(Exact::text)
    };
    assert_eq!(median(&["3", "1", "2"]).as_deref(), Some("2"));
    assert_eq!(
        median(&["6.823", "6.816", "1", "9"]).as_deref(),
        Some("6.8195")
    );
    assert_eq!(median(&["0.000000001", "0.000000002"]), None);
    assert_eq!(median(&[]), None);
    assert_eq!(read("5.489").distance(read("5.502")), Some(read("0.013")));
    assert_eq!(read("999999999999999999").times(i128::MAX), None);
}
