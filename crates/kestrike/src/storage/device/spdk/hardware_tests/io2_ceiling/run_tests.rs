//! The driver over the stand-in for its tools: the words it hands them, its lines under a caller's table, and its ends at which no line is printed.

use serde_json::Value;

use super::conversion::{Table, under_targets};
use super::stand_in::{Ran, StandIn, tagged_lines};
use super::sums::Sums;

/// Two ids of one time, and a rate.
const TABLE: Table = &[
    ("first", "raw-write-p99"),
    ("second", "raw-write-p99"),
    ("carried", "raw-read-rate"),
];

fn record(ran: &Ran) -> Value {
    let records = tagged_lines(&ran.printed, "RECORD");
    let [record] = records[..] else {
        panic!("one record: {records:?}");
    };
    serde_json::from_str(record).expect("a record")
}

/// `fio-run` is handed its fourteen words, with the three names of the run and cycle in the state directory, and `fio` its eight. The three paths that lead through a descriptor of this process are the sealed copies: of the workload in both, and of the output and the receipt, whose bytes the stand-in compares.
#[test]
fn both_tools_are_handed_the_words_of_their_commands_in_order() {
    let ran = StandIn::WHOLE.ran(TABLE);
    let sealed = format!("/proc/{}/fd/", std::process::id());
    let copied = |word: &String| match word.strip_prefix(&sealed) {
        Some(number) if number.parse::<u32>().is_ok() => "SEALED".to_owned(),
        _ => word.clone(),
    };
    let words: Vec<Vec<String>> = (ran.words.iter())
        .map(|call| call.iter().map(copied).collect())
        .collect();
    let [run, judge] = &words[..] else {
        panic!("two tools: {words:?}");
    };
    let (fio, run_words) = (run[7].clone(), 14);
    assert!(fio.ends_with("/fio"), "fio's program: {fio}");
    assert_eq!(run.len(), run_words);
    assert_eq!(
        run[..],
        [
            "measure-judge",
            "fio-run",
            "--workload",
            "SEALED",
            "--device",
            "/dev/nvme1n1",
            "--fio",
            &fio,
            "--job",
            "@STATE@/cell-raw-job.made-run-1.0",
            "--output",
            "@STATE@/cell-raw-output.made-run-1.0",
            "--receipt",
            "@STATE@/cell-raw-receipt.made-run-1.0",
        ]
    );
    assert_eq!(
        judge[..],
        [
            "measure-judge",
            "fio",
            "--workload",
            "SEALED",
            "--output",
            "SEALED",
            "--receipt",
            "SEALED",
        ]
    );
    assert_eq!(ran.words[0][3], ran.words[1][3], "one copy of the workload");
}

/// A whole run prints a line for each row of the table, in its order, and exits 0, and its mark leaves. Two ids of one raw figure carry equal figures. The rate is the recorded one times 273,022 over 274,432, each figure rounded down, and `RECORD` states both forms.
#[test]
fn a_whole_run_prints_each_row_of_its_table_with_a_rate_in_body_bytes() {
    let ran = StandIn::WHOLE.ran(TABLE);
    let member = r#""members": {"warm_install_run": 1048576}}"#;
    let time = |id: &str| {
        format!(r#"{{"target": "made.{id}", "value": 3.883, "low": 3.883, "high": 3.883, {member}"#)
    };
    let rate = format!(
        r#"{{"target": "made.carried", "value": 1041108400, "low": 521594268, "high": 1251826244, {member}"#
    );
    let lines = tagged_lines(&ran.printed, "MEASURE");
    assert_eq!(lines, [time("first"), time("second"), rate]);
    assert_eq!((ran.exit, ran.proven), (0, true));
    let record = record(&ran);
    let rates = serde_json::json!({
        "bodies": 273_022,
        "blocks": 274_432,
        "raw-read-rate": {
            "fio": {"value": 1_046_485_120, "low": 524_288_000, "high": 1_258_291_200},
            "printed": {"value": 1_041_108_400, "low": 521_594_268, "high": 1_251_826_244},
        },
    });
    assert_eq!(record["raw"]["rates"], rates);
    assert_eq!(
        (&record["measures"], &record["exit"]),
        (&3.into(), &0.into())
    );
    assert_eq!(
        ran.left,
        [
            "bind.lock",
            "cell-raw-job.made-run-1.0",
            "cell-raw-output.made-run-1.0",
            "cell-raw-receipt.made-run-1.0",
        ],
        "no mark is left"
    );
}

/// An exit of `fio-run` other than 0 can leave a fio that writes: no judge starts, no line is printed, and the mark stays, stated under `unstopped`. Behind an exit 0 the writer has ended, so a receipt of a regular file and a judge that fails print no line either and leave no mark.
#[test]
fn a_run_that_did_not_hold_prints_no_line_and_keeps_its_mark_where_a_fio_can_write() {
    let whole = StandIn::WHOLE;
    let [refused, receipt, judge] = [
        StandIn {
            exits: (3, 0),
            ..whole
        },
        StandIn {
            device: "file",
            ..whole
        },
        StandIn {
            exits: (0, 3),
            ..whole
        },
    ]
    .map(|tools| tools.ran(TABLE));
    for (ran, cut, started, proven) in [
        (&refused, "measure-judge fio-run exited 3", 1, false),
        (
            &receipt,
            "the receipt names another device than the block node of the probed volume",
            1,
            true,
        ),
        (&judge, "measure-judge fio exited 3", 2, true),
    ] {
        let record = record(ran);
        assert_eq!(record["cut"], cut);
        assert_eq!((ran.exit, ran.words.len()), (1, started), "{cut}");
        assert!(tagged_lines(&ran.printed, "MEASURE").is_empty(), "{cut}");
        assert_eq!(ran.proven, proven, "{cut}");
        let marked = ran.left.iter().any(|name| name == "cell-unstopped");
        assert_eq!(marked, !proven, "{cut}: the mark");
        assert_eq!(record["unstopped"].is_string(), !proven, "{cut}");
    }
}

/// A raw figure that the judge did not print, and a rate in another form than three whole numbers, each refuse every line of the table.
#[test]
fn a_figure_that_is_missing_or_in_another_form_refuses_every_line() {
    let line = |name: &str, value: &str| {
        format!(r#"MEASURE {{"target": "made.{name}", "value": {value}, "low": 1, "high": 9}}"#)
    };
    let sums = || Sums::of(&[(4096, 1)]).expect("one class");
    let time = line("raw-write-p99", "3.883");
    let missing = under_targets(TABLE, std::slice::from_ref(&time), "made", sums(), 16);
    let why = "measure-judge printed no line of raw-read-rate";
    assert_eq!(missing, Err(why.to_owned()));
    let halved = [time, line("raw-read-rate", "4.5")];
    let formed = under_targets(TABLE, &halved, "made", sums(), 16);
    let why = "measure-judge printed raw-read-rate in another form";
    assert_eq!(formed, Err(why.to_owned()));
}
