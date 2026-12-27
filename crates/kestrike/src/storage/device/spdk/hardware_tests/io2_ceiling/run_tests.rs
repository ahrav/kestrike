//! The driver over the stand-in for its tools: the words it hands them, its lines under a caller's table, its ends at which no line is printed, and the tables it refuses.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::time::Duration;

use serde_json::{Value, json};

use super::super::cell::binding::BOOT;
use super::super::cell::measure::clock_us;
use super::super::cell::record::Ended;
use super::super::cell::tools::{MEASURES_BYTES, tool};
use super::super::io2::tenure_tests::Dir;
use super::conversion::{Table, table_admitted, under_targets};
use super::driver::{characterized, reported};
use super::left::{adopting, childless};
use super::notes::MOVED_NOTE;
use super::stand_in::{LINES, Ran, StandIn, tagged_lines};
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

/// `fio-run` is handed its fourteen words, with the three names of the run and cycle in the state directory, and `fio` its eight. The three paths that lead through a descriptor of this process are the sealed copies: of the workload in both, and of the output and the receipt, whose bytes the stand-in compares, so its exit 0 tells the two apart.
#[test]
fn both_tools_are_handed_the_words_of_their_commands_in_order() {
    let ran = StandIn::WHOLE.ran(TABLE);
    assert_eq!(ran.exit, 0, "the judge took the output and the receipt");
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
    assert_eq!(
        run[..],
        [
            "measure-judge",
            "fio-run",
            "--workload",
            "SEALED",
            "--device",
            "@ROOT@/node",
            "--fio",
            "@ROOT@/fio",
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

/// A whole run prints a line for each row of the table, in its order, and exits 0. Its mark holds the boot's id when `fio-run` starts and leaves behind it. Two ids of one raw figure carry equal figures. The rate is the recorded one times 273,022 over 274,432, each figure rounded down, and `RECORD` states both forms.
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
    assert_eq!(ran.marked.as_deref(), Some(BOOT), "the mark at the start");
    let record = record(&ran);
    let rates = json!({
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

/// An exit of `fio-run` other than 0 can leave a fio that writes: no judge starts, no line is printed, and the mark that stood at its start stays, stated under `unstopped`. Behind an exit 0 with no process left the writer has ended, so a receipt of a regular file and a judge that fails print no line either and leave no mark.
#[test]
fn a_run_that_did_not_hold_prints_no_line_and_keeps_its_mark_where_a_fio_can_write() {
    let whole = StandIn::WHOLE;
    let [refused, receipt, judge] = [
        StandIn {
            exits: (1, 0),
            ..whole
        },
        StandIn {
            device: "regular",
            ..whole
        },
        StandIn {
            exits: (0, 3),
            ..whole
        },
    ]
    .map(|tools| tools.ran(TABLE));
    for (ran, cut, started, proven) in [
        (&refused, "measure-judge fio-run exited 1", 1, false),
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
        assert_eq!(ran.marked.as_deref(), Some(BOOT), "{cut}: at the start");
        let marked = ran.left.iter().any(|name| name == "cell-unstopped");
        assert_eq!(marked, !proven, "{cut}: the mark");
        assert_eq!(record["unstopped"].is_string(), !proven, "{cut}");
    }
}

/// A raw figure that the judge did not print, and a rate in another form than three whole numbers, each refuse every line of the table.
#[test]
fn a_figure_that_is_missing_or_in_another_form_refuses_every_line() {
    let line = |name: &str, [value, low, high]: [&str; 3]| {
        format!(
            r#"MEASURE {{"target": "made.{name}", "value": {value}, "low": {low}, "high": {high}}}"#
        )
    };
    let sums = || Sums::of(&[(4096, 1)]).expect("one class");
    let time = line("raw-write-p99", ["3.883"; 3]);
    let missing = under_targets(TABLE, std::slice::from_ref(&time), "made", sums(), 16);
    let why = "measure-judge printed no line of raw-read-rate";
    assert_eq!(missing, Err(why.to_owned()));
    let halved = [time, line("raw-read-rate", ["4.500", "1.000", "9.000"])];
    let formed = under_targets(TABLE, &halved, "made", sums(), 16);
    let why = "measure-judge printed raw-read-rate in another form";
    assert_eq!(formed, Err(why.to_owned()));
}

/// `fio-run` can exit 0 and leave a process of fio at work. Where the driver's wait meets the limit first, the run prints no line and its mark stays. Where the process ends within the limit, the run is whole, its mark leaves, and no process is left behind it. The wait takes the end of every child, so the case runs in a child of its own.
#[test]
fn a_process_that_fio_run_leaves_keeps_the_mark_until_it_has_ended() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::run_tests::",
        "a_process_that_fio_run_leaves_keeps_the_mark_until_it_has_ended",
    );
    crate::exact_child::run(id, Duration::from_secs(60), || {
        assert_eq!(adopting(), Ok(()));
        let leaves = StandIn {
            late: "sleep 1 < /dev/null > /dev/null 2>&1 &",
            childless,
            ..StandIn::WHOLE
        };
        let met = StandIn {
            childless: |_| childless((&mut || Some(1), 1)),
            ..leaves
        }
        .ran(TABLE);
        let cut = "a process that fio-run left still runs at the limit";
        assert_eq!(record(&met)["cut"], cut);
        assert_eq!((met.exit, met.proven, met.words.len()), (1, false, 1));
        assert!(met.left.contains(&"cell-unstopped".to_owned()), "the mark");
        let ran = leaves.ran(TABLE);
        assert_eq!((ran.exit, ran.proven), (0, true));
        assert!(!ran.left.contains(&"cell-unstopped".to_owned()), "no mark");
        assert_eq!(childless((&mut || Some(1), 1)), Ok(()), "none is left");
    });
}

/// Where the state path leads to another directory behind an unproven end, `RECORD` offers no removal by hand: an entry at that path is another run's. The run's own mark stands in the directory that its lock holds.
#[test]
fn no_removal_is_offered_where_the_state_path_leads_to_another_directory() {
    let moved = StandIn {
        exits: (1, 0),
        late: r#"mv "$dir/state" "$dir/moved" && mkdir -m 700 "$dir/state""#,
        ..StandIn::WHOLE
    };
    let ran = moved.ran(TABLE);
    assert_eq!((ran.exit, ran.proven), (1, false));
    let record = record(&ran);
    let stated = record["unstopped"].as_str().expect("a mark that stands");
    let lift = "a reboot of the host alone lifts this run's";
    assert!(stated.ends_with(lift), "{stated}");
    assert!(!stated.contains("removal"), "{stated}");
    assert!(ran.left.contains(&"cell-unstopped".to_owned()), "the mark");
}

/// The hold of an unproven end runs while standard output takes nothing: the print ends only behind the hold.
#[test]
fn a_print_that_is_not_taken_keeps_no_hold_waiting() {
    struct Behind(std::sync::mpsc::Receiver<()>);
    impl Write for Behind {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            match self.0.recv_timeout(Duration::from_secs(20)) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    Err(std::io::ErrorKind::TimedOut.into())
                }
                _ => Ok(bytes.len()),
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let ended = Ended {
        exit: 0,
        measures: Vec::new(),
        record: json!({}),
    };
    let (held, waits) = std::sync::mpsc::channel();
    let exit = reported(&ended, &mut Behind(waits), || drop(held));
    assert_eq!(exit, 0, "the print was taken behind the hold");
}

/// A table that no run can print is refused with exit 2 ahead of every read of a variable, so no volume is written for it: one of no row, one with an id that a printed line cannot hold or that stands twice, and one that names a figure the judge does not print. Each figure of the judge's recorded lines passes, under two ids as well.
#[test]
fn a_table_that_no_run_can_print_is_refused_ahead_of_the_admission() {
    let unread = |name: &str| -> Option<OsString> { panic!("{name} is read") };
    let refused: [(Table, &str); 5] = [
        (&[], "the table of ids holds no row"),
        (
            &[("", "raw-write-p99")],
            r#"the table of ids: "" is no measure's id"#,
        ),
        (
            &[("a\"b", "raw-write-p99")],
            r#"the table of ids: "a\"b" is no measure's id"#,
        ),
        (
            &[("one", "raw-write-p99"), ("one", "raw-read-p99")],
            "the table of ids: one stands twice",
        ),
        (
            &[("one", "raw-write-p50")],
            "the table of ids: measure-judge fio prints no raw-write-p50",
        ),
    ];
    for (table, why) in refused {
        assert_eq!(table_admitted(table), Err(why.to_owned()));
        assert_eq!(characterized(table, &unread), 2, "{why}");
    }
    let every: Table = &[
        ("a", "raw-read-p50"),
        ("b", "raw-read-p90"),
        ("c", "raw-read-p99"),
        ("d", "raw-read-large-p99"),
        ("e", "raw-write-p99"),
        ("f", "raw-read-rate"),
        ("g", "raw-write-rate"),
        ("h", "raw-write-rate"),
    ];
    for (_, figure) in every {
        let named = format!("\"made.{figure}\"");
        assert!(LINES.contains(&named), "premise: the judge prints {figure}");
    }
    assert_eq!(table_admitted(every), Ok(()));
}

/// The stand-in opens a name for writing only where it is one of a run's own in the state directory, so words handed in another order write no other file, the device among them. Words in their own order end with exit 0, so no other step gave the refusal.
#[test]
fn the_stand_in_writes_no_name_that_is_not_the_run_s_own() {
    let dir = Dir::new();
    let (inputs, tools) = StandIn::WHOLE.written(dir.path());
    // The script keeps a copy of the run's mark, so it takes no run without one.
    std::fs::write(inputs.state.join("cell-unstopped"), BOOT).unwrap();
    let device = dir.path().join("node");
    std::fs::write(&device, "kept").unwrap();
    let own =
        ["job", "output", "receipt"].map(|name| inputs.state.join(format!("cell-raw-{name}")));
    let limit_us = clock_us().unwrap() + 600_000_000;
    for (changed, exit) in [(Some(0), 9), (Some(1), 9), (Some(2), 9), (None, 0)] {
        let mut handed = own.each_ref().map(|path| path.as_os_str());
        if let Some(at) = changed {
            handed[at] = device.as_os_str();
        }
        let [job, output, receipt] = handed;
        let words: [&OsStr; 14] = [
            "measure-judge".as_ref(),
            "fio-run".as_ref(),
            "--workload".as_ref(),
            inputs.workload.as_os_str(),
            "--device".as_ref(),
            device.as_os_str(),
            "--fio".as_ref(),
            "fio".as_ref(),
            "--job".as_ref(),
            job,
            "--output".as_ref(),
            output,
            "--receipt".as_ref(),
            receipt,
        ];
        let staged = ("cell-raw", MEASURES_BYTES);
        let ran = tool((&inputs, &tools), &words, staged, (&mut clock_us, limit_us));
        assert_eq!(ran, Ok((exit, String::new())), "{changed:?}");
        assert_eq!(std::fs::read_to_string(&device).unwrap(), "kept");
    }
}
