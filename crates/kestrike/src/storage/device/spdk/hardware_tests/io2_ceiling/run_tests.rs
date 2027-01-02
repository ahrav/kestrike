//! The driver over the stand-in for its tools: the words it hands them, its lines under a caller's table, its ends at which no line is printed, and the tables it refuses.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::io::{PipeReader, PipeWriter, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::cell::binding::{BOOT, OwnerLock};
use super::super::cell::measure::{clock_us, queued};
use super::super::cell::record::Ended;
use super::super::cell::tools::{MEASURES, MEASURES_BYTES, children_awaited, sha256_of, tool};
use super::super::io2::measure::AdmittedDir;
use super::super::io2::tenure_tests::Dir;
use super::admission::raw_depth;
use super::conversion::{Table, table_admitted, under_targets};
use super::driver::{characterized, reported};
use super::left::adopting;
use super::stand_in::{LINES, NODE, OUTPUT, Ran, StandIn, tagged_lines};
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
            "@STATE@/cell-raw-node",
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

/// The writer's own open reaches the device that the admission holds, whatever the caller's name leads to by then. Behind the admission of the case the node of another volume takes that name, and the look behind the writing finds the first volume there again, so nothing but what the writer was handed keeps its writes off the other. A node of the case is a file that holds its number.
#[test]
fn the_writer_reaches_the_held_device_whatever_the_caller_s_name_leads_to() {
    let ran = StandIn::WHOLE.entered(TABLE, |state| {
        let device = state.parent().expect("the scratch directory").join("node");
        std::fs::write(device, "66306").unwrap();
    });
    let ran = ran.unwrap_or_else(|(why, _)| panic!("{why}"));
    assert_eq!(ran.reached, "66305", "the number of the held node");
    assert_eq!(ran.exit, 0);
    // `RECORD` states the caller's name and the one that the writer was handed.
    let device = &record(&ran)["device"];
    for (member, end) in [("node", "/node"), ("handed", "/state/cell-raw-node")] {
        let stated = device[member].as_str().expect("a path");
        assert!(stated.ends_with(end), "{member}: {stated}");
    }
}

/// A run that gets no node of its own is refused ahead of its mark and of every tool: where the making fails, and where an entry stands at the node's name, as one that a killed run left. That entry stays, and no caller's name is handed out in its place.
#[test]
fn a_run_that_gets_no_node_of_its_own_writes_nothing() {
    let unmade = StandIn {
        make: |_, _| Err("no node".to_owned()),
        ..StandIn::WHOLE
    };
    let Err((why, left)) = unmade.entered(TABLE, |_| ()) else {
        panic!("a run with no node");
    };
    assert_eq!(why, "KESTRIKE_CELL_STATE: cell-raw-node: no node");
    assert_eq!(left, ["bind.lock"]);
    let ran = StandIn::WHOLE.entered(TABLE, |state| {
        std::fs::write(state.join("cell-raw-node"), "another's").unwrap();
    });
    let Err((why, left)) = ran else {
        panic!("a run over another's node");
    };
    let stands = "KESTRIKE_CELL_STATE: cell-raw-node: it stands in the state directory";
    assert!(why.starts_with(stands), "{why}");
    assert_eq!(left, ["bind.lock", "cell-raw-node"]);
}

/// The run's own node leaves at every end: behind a `fio-run` that failed, a judge that failed and a run that held. One that cannot be removed ends a run that held with exit 1, no line and the reason in the cut, and it stands behind the reason of a run that did not hold. In the place of the node the case puts a directory, which no removal of a file takes.
#[test]
fn the_run_s_own_node_leaves_at_every_end_or_the_run_says_that_it_stays() {
    let whole = StandIn::WHOLE;
    let node = "cell-raw-node".to_owned();
    for exits in [(0, 0), (1, 0), (0, 3)] {
        let ran = StandIn { exits, ..whole }.ran(TABLE);
        assert!(!ran.left.contains(&node), "{exits:?}: {:?}", ran.left);
    }
    let late = r#"mv "$dir/state/cell-raw-node" "$dir/gone" && mkdir "$dir/state/cell-raw-node""#;
    let stays = "the run's own node cell-raw-node was not removed from the state directory: ";
    for (exits, cut) in [
        ((0, 0), stays.to_owned()),
        ((1, 0), format!("measure-judge fio-run exited 1; {stays}")),
    ] {
        let ran = StandIn {
            exits,
            late,
            ..whole
        }
        .ran(TABLE);
        let record = record(&ran);
        let stated = record["cut"].as_str().expect("a cut");
        assert!(stated.starts_with(&cut), "{stated}");
        assert_eq!(ran.exit, 1, "{stated}");
        assert!(tagged_lines(&ran.printed, "MEASURE").is_empty(), "{stated}");
        assert!(ran.left.contains(&node), "premise: {stated}");
    }
}

/// The receipt names the run's own node, which the writer was handed. One that names the caller's is of another call, and is refused as a receipt of another device is.
#[test]
fn a_receipt_that_names_the_caller_s_node_is_refused() {
    let ran = StandIn {
        late: r#"set -- "$1" "$2" "$3" "$4" "$5" "$dir/node" "$7" "$8" "$9" "${10}" "${11}" "${12}" "${13}" "${14}""#,
        ..StandIn::WHOLE
    }
    .ran(TABLE);
    let receipt = ran.receipt.as_deref().expect("a receipt");
    assert!(receipt.contains("/node\""), "premise: {receipt}");
    let record = record(&ran);
    let refused = "the receipt names another device than the block node of the probed volume";
    assert_eq!((&record["cut"], ran.exit), (&json!(refused), 1));
    assert!(tagged_lines(&ran.printed, "MEASURE").is_empty());
}

/// The receipt states the number of the node that the writer held, and the run holds it to the number of the node that it holds itself. Here the writer reaches the node of another volume at the name it was handed: the run is cut with no line, though both tools exit 0 and the caller's name passes its look.
#[test]
fn a_receipt_with_another_device_number_is_refused() {
    let ran = StandIn {
        make: |at, rdev| {
            let standing = (StandIn::WHOLE.make)(at, rdev)?;
            std::fs::write(at, "66306").expect("the other number");
            Ok(standing)
        },
        ..StandIn::WHOLE
    }
    .ran(TABLE);
    assert_eq!(ran.reached, "66306", "premise: the other volume");
    let refused = "the receipt names another device than the block node of the probed volume";
    assert_eq!((&record(&ran)["cut"], ran.exit), (&json!(refused), 1));
    assert!(tagged_lines(&ran.printed, "MEASURE").is_empty());
}

/// A whole run prints a line for each row of the table, in its order, and `RECORD` behind them as its last line, and exits 0. Its mark holds the boot's id when `fio-run` starts and leaves behind it. Two ids of one raw figure carry equal figures. The rate is the recorded one times 273,022 over 274,432, each figure rounded down, and `RECORD` states both forms. It states the digests of the recorded output and of the receipt that `fio-run` wrote.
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
    let last = ran.printed.lines().last().expect("a print");
    assert!(last.starts_with("RECORD "), "the print's end: {last}");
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
    let receipt = ran.receipt.expect("a receipt");
    for (member, bytes) in [("output_sha256", OUTPUT), ("receipt_sha256", &receipt)] {
        assert_eq!(record["raw"][member], sha256_of(bytes.as_bytes()));
    }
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
        let kept = (!proven).then_some(BOOT);
        assert_eq!(ran.kept.as_deref(), kept, "{cut}: the mark");
        assert_eq!(record["unstopped"].is_string(), !proven, "{cut}");
    }
}

/// The driver looks at the node's name once more behind `fio-run`. Where that look shows another number, or finds no node of the volume, the run prints no line and exits 1, no judge starts, and the cut says that the writes may have reached another device. The writer has ended at each, so the mark leaves.
#[test]
fn a_node_that_fails_its_look_behind_the_writing_ends_the_run_with_no_line() {
    let [other, gone]: [fn() -> Result<u64, String>; 2] =
        [|| Ok(NODE + 1), || Err("no node of the volume".to_owned())];
    for (node, cut) in [
        (
            other,
            "the node at the device's name shows another device number behind fio-run, so the writes may have reached another device",
        ),
        (
            gone,
            "no node of the volume, behind fio-run, so the writes may have reached another device",
        ),
    ] {
        let ran = StandIn {
            node,
            ..StandIn::WHOLE
        }
        .ran(TABLE);
        let record = record(&ran);
        assert!(tagged_lines(&ran.printed, "MEASURE").is_empty(), "{cut}");
        assert!(tagged_lines(&ran.printed, "RESULT").is_empty(), "{cut}");
        assert_eq!((ran.exit, ran.words.len()), (1, 1), "{cut}");
        assert_eq!((ran.proven, ran.kept), (true, None), "{cut}");
        assert_eq!(record["cut"], cut);
    }
}

/// `RECORD` states the requests that fio kept in flight for the two raw rates beside them: the workload's `rates.concurrency` for both, or 1 for the writes where `rates.raw_flush` is true, which it then names as what cut them. A rate at a depth of 1 is far below what the volume can do, and no other member of the record shows it.
#[test]
fn a_record_states_the_depth_of_its_raw_rates() {
    let record = record(&StandIn::WHOLE.ran(TABLE));
    let stated = json!({"reads": 2, "writes": 2, "writes_cut_by": null});
    assert_eq!(record["raw"]["depth"], stated);
    let depth = |rates: &str| raw_depth(format!(r#"{{"rates": {rates}}}"#).as_bytes());
    let flushed = depth(r#"{"concurrency": 8, "miss_share": 0.25, "raw_flush": true}"#);
    let stated = json!({"reads": 8, "writes": 1, "writes_cut_by": "rates.raw_flush"});
    assert_eq!(flushed, stated);
}

/// `RECORD` states what tells a run from one on another host or volume, and when it ran: the host's class and boot id, the serial, the number and the whole length of the volume, and the wall clock at the run's begin and at its end.
#[test]
fn a_record_states_its_host_its_volume_s_length_and_its_times() {
    let record = record(&StandIn::WHOLE.ran(TABLE));
    let host = json!({"class": "made.metal", "boot": BOOT});
    assert_eq!(record["host"], host);
    let device = ["serial", "rdev", "length"].map(|member| &record["device"][member]);
    let stated = [
        json!("vol0123456789abcde"),
        json!(66_305),
        json!(1_073_745_920),
    ];
    assert_eq!(device, stated.each_ref());
    let times = ["wall_start_us", "wall_end_us"].map(|member| &record[member]);
    let stated = [
        json!(1_700_000_000_000_000_u64),
        json!(1_700_000_600_000_000_u64),
    ];
    assert_eq!(times, stated.each_ref());
}

/// The judge's lines stand in `RECORD` only where the run prints its own. Here both tools hold and the judge prints no read rate, which a row of the table asks for, so the run is cut: a reader of `raw.lines` would take the figures of a run that is no result.
#[test]
fn a_run_with_no_line_states_no_figure_of_the_judge() {
    let whole = record(&StandIn::WHOLE.ran(TABLE));
    let lines = whole["raw"]["lines"].as_array().expect("the judge's lines");
    assert_eq!(lines.len(), 7, "premise: a run of exit 0 states each");
    let ran = StandIn {
        late: r#"grep -v raw-read-rate "$dir/lines" > "$dir/fewer" && mv "$dir/fewer" "$dir/lines""#,
        ..StandIn::WHOLE
    }
    .ran(TABLE);
    let record = record(&ran);
    assert_eq!(
        record["cut"],
        "measure-judge printed no line of raw-read-rate"
    );
    assert_eq!((ran.exit, ran.words.len()), (1, 2));
    assert_eq!(record["raw"]["lines"], Value::Null);
}

/// A raw figure that the judge did not print, a rate in another form than three whole numbers and a time in another form than one figure of three decimals each refuse every line of the table. A time of two decimals, one with no digit ahead of its point and one with a sign are in another form.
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
    let rate = |figures| line("raw-read-rate", figures);
    let whole = rate(["4", "1", "9"]);
    let formed = |lines: [String; 2]| under_targets(TABLE, &lines, "made", sums(), 16);
    let taken = formed([time.clone(), whole.clone()]).map(|(lines, _)| lines.len());
    assert_eq!(taken, Ok(3));
    let halved = formed([time, rate(["4.500", "1.000", "9.000"])]);
    let why = "measure-judge printed raw-read-rate in another form";
    assert_eq!(halved, Err(why.to_owned()));
    let why = "measure-judge printed raw-write-p99 in another form";
    for figures in [
        ["2.000", "1.000", "3.000"],
        ["2.000", "2.000", "3.000"],
        ["2", "2", "2"],
        ["2.000000"; 3],
        ["2.00"; 3],
        [".000"; 3],
        ["-2.000"; 3],
    ] {
        let formed = formed([line("raw-write-p99", figures), whole.clone()]);
        assert_eq!(formed, Err(why.to_owned()), "{figures:?}");
    }
}

/// `fio-run` can exit 0 and leave a process of fio at work. The process that the stand-in leaves here ends once it has read a word of the case's, and no time ends it. Where the driver's wait meets the limit first, the run prints no line and its mark stays, and the wait has ended with that process still at work. Where the process ends within the limit, the run is whole, its mark leaves, and no process is left behind it. The wait takes the end of every child, so the case runs in a child of its own.
#[test]
fn a_process_that_fio_run_leaves_keeps_the_mark_until_it_has_ended() {
    /// The pipe that a left process reads its one word from. Its writing end closes with the case's process, which ends such a read too.
    static WORD: LazyLock<(PipeReader, PipeWriter)> =
        LazyLock::new(|| std::io::pipe().expect("a pipe"));
    fn word_given() {
        (&WORD.1).write_all(b"\n").expect("the word");
    }
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::run_tests::",
        "a_process_that_fio_run_leaves_keeps_the_mark_until_it_has_ended",
    );
    // A child of a process that ignores `SIGCHLD` leaves no status to collect.
    assert_eq!(children_awaited(), Ok(()));
    crate::exact_child::run(id, Duration::from_secs(60), || {
        // A look with a clock at its limit, which waits for nothing.
        let look = || adopting()?.childless((&mut || Some(1), 1));
        let left = "a process that fio-run left is not known to have ended by the limit";
        // The stand-in's shell opens the pipe ahead of the process that it leaves, and ends with exit 9 where it cannot.
        let (own, pipe) = (std::process::id(), WORD.0.as_raw_fd());
        let late =
            format!("{{ head -n 1 <&3 > /dev/null 2>&1 & }} 3< /proc/{own}/fd/{pipe}").leak();
        let leaves = StandIn {
            late,
            ..StandIn::WHOLE
        };
        adopting().expect("the adoption");
        let met = StandIn {
            childless: |_| adopting()?.childless((&mut || Some(1), 1)),
            ..leaves
        }
        .ran(TABLE);
        assert_eq!(record(&met)["cut"], left);
        assert_eq!((met.exit, met.proven, met.words.len()), (1, false, 1));
        assert_eq!(met.kept.as_deref(), Some(BOOT), "the mark");
        // A wait that stayed for the process would not have come back, since its word is not given yet.
        assert_eq!(look(), Err(left.to_owned()), "the process runs on");
        word_given();
        let ended = adopting().unwrap().childless((&mut || Some(0), 1));
        assert_eq!(ended, Ok(()), "the first process ends on its word");
        let ran = StandIn {
            childless: |clock| {
                let adopted = adopting()?;
                let look = adopted.childless((&mut || Some(1), 1));
                assert!(look.is_err(), "premise: a process is left at the wait");
                word_given();
                adopted.childless(clock)
            },
            ..leaves
        }
        .ran(TABLE);
        assert_eq!((ran.exit, ran.proven, ran.kept), (0, true, None));
        assert_eq!(look(), Ok(()), "none is left");
    });
}

/// Where the state path leads to another directory behind an unproven end, `RECORD` offers no removal by hand and claims no refusal for a command given that path, whether the mark in the locked directory is the run's own or another writer's of this boot. A mark stands in the locked directory at either.
#[test]
fn no_removal_is_offered_where_the_state_path_leads_to_another_directory() {
    let own = r#"mv "$dir/state" "$dir/moved" && mkdir -m 700 "$dir/state""#;
    let another = r#"mv "$dir/state" "$dir/moved" && mkdir -m 700 "$dir/state" &&
    cp "$dir/marked" "$dir/other" && mv -f "$dir/other" "$dir/moved/cell-unstopped""#;
    for late in [own, another] {
        let moved = StandIn {
            exits: (1, 0),
            late,
            ..StandIn::WHOLE
        };
        let ran = moved.ran(TABLE);
        assert_eq!((ran.exit, ran.proven), (1, false));
        let record = record(&ran);
        assert_eq!(record["cut"], "measure-judge fio-run exited 1");
        let stated = record["unstopped"].as_str().expect("a mark that stands");
        let path = "a command given that path can read no such entry";
        assert!(stated.contains(path), "{stated}");
        assert!(!stated.contains("removal"), "{stated}");
        assert_eq!(ran.kept.as_deref(), Some(BOOT), "the mark");
    }
}

/// An entry at the name that the mark's removal takes refuses the run by the state's variable, ahead of the mark and of every tool, and stays.
#[test]
fn a_run_whose_mark_could_not_be_removed_is_refused_ahead_of_its_mark() {
    let aside = format!("cell-unstopped.{}.aside", std::process::id());
    let ran = StandIn::WHOLE.entered(TABLE, |state| {
        std::fs::write(state.join(&aside), "another's").unwrap();
    });
    let Err((why, left)) = ran else {
        panic!("a run over {aside}");
    };
    let rule =
        "it stands in the state directory, and the removal of the run's mark takes that name";
    assert_eq!(why, format!("KESTRIKE_CELL_STATE: {aside}: {rule}"));
    assert_eq!(left, ["bind.lock", &aside]);
}

/// An end of exit 0 with no line.
fn whole_end() -> Ended {
    Ended {
        exit: 0,
        measures: Vec::new(),
        record: json!({}),
    }
}

/// A standard output that takes nothing until its gate ends, keeps what it takes from then on, and tells its end.
struct Gated {
    gate: Receiver<()>,
    taken: Arc<Mutex<Vec<u8>>>,
    _done: Sender<()>,
}

impl Write for Gated {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // The gate's sender sends nothing, so this ends with that sender alone.
        let _ = self.gate.recv();
        self.taken.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The print has an hour behind the hold's end, on the command's clock, which the case sets. A reader that has taken nothing at a look one tick ahead of the bound, and the whole print behind that look, leaves the end's own exit and the whole print: a bound that fires on a slow reader ahead of its hour fails here. A reader that takes nothing to the bound leaves exit 1, one line on standard error that names the bound, which waits in the caller's queue until the locks are free, and both of the directory's locks free: a bound that never fires stays in this case. The hold runs while the print is not taken, at both. No step waits for a time, and the case has descriptor 2 of a process of its own.
#[test]
fn a_print_is_waited_for_to_its_bound_and_no_further() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::run_tests::",
        "a_print_is_waited_for_to_its_bound_and_no_further",
    );
    // A child of a process that ignores `SIGCHLD` leaves no status to collect.
    assert_eq!(children_awaited(), Ok(()));
    crate::exact_child::run(id, Duration::from_secs(60), || {
        const HOUR_US: u64 = 3_600_000_000;
        let dir = Dir::new();
        let said = dir.path().join("said");
        let state = dir.path().join("state");
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
        let printed = |slow: bool| -> (i32, String, String) {
            let errors = std::fs::File::create(&said).unwrap();
            let taken = Arc::new(Mutex::new(Vec::new()));
            let ((open, gate), (told, done)) = (channel(), channel());
            let out = Gated {
                gate,
                taken: Arc::clone(&taken),
                _done: told,
            };
            let mut read = 0;
            let mut clock = || {
                read += 1;
                match (read, slow) {
                    (1, _) => Some(5),
                    (_, false) => Some(5 + HOUR_US),
                    (_, true) => Some(5 + HOUR_US - 1),
                }
            };
            let mut open = Some(open);
            let mut pause = || {
                assert!(slow, "a wait at the bound");
                // The reader takes the print now, and the writer's end lies behind the print's result.
                drop(open.take().expect("one wait"));
                assert!(done.recv().is_err(), "the writer has ended");
            };
            let run = || {
                // The queue ends behind the locks, as the ignored case's does.
                queued(|| {
                    let exit = {
                        let _guard = AdmittedDir::at(&state).expect("the guard");
                        let _lock = OwnerLock::acquire(&state).expect("the owner lock");
                        let out = (out, || Some(5 + HOUR_US - 1));
                        reported(whole_end(), out, (&mut clock, &mut pause), || {
                            assert!(OwnerLock::acquire(&state).is_err(), "premise: held");
                            assert!(taken.lock().unwrap().is_empty(), "premise: not taken");
                        })
                    };
                    let early = std::fs::read_to_string(&said).unwrap();
                    assert_eq!(early, "", "the line waits in the caller's queue");
                    exit
                })
            };
            let exit = crate::exact_child::on_standard_error(errors.as_fd(), run);
            let exit = exit.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            assert!(AdmittedDir::at(&state).is_ok(), "the guard is free");
            assert!(OwnerLock::acquire(&state).is_ok(), "the owner lock is free");
            let text = String::from_utf8(taken.lock().unwrap().clone()).unwrap();
            (exit, text, std::fs::read_to_string(&said).unwrap())
        };
        assert_eq!(
            printed(true),
            (0, "\nRECORD {}\n".to_owned(), String::new())
        );
        let line = "characterize: standard output took no whole print within 3600 seconds behind the run, so what it took is no result\n";
        assert_eq!(printed(false), (1, String::new(), line.to_owned()));
    });
}

/// A print is whole by the bound only where its last write ended by then, on the clock that the wait reads. Each print of the case is taken between the wait's last look ahead of the bound and its first look behind it, so each look finds the same: nothing, and then a whole print. One that ends at the bound leaves the end's own exit and no line. One that ends a tick behind it, and one whose end finds no time to read, leave exit 1 and a line that says which, though standard output holds every byte of it: a wait that dates a print by its own look takes all three alike. No step waits for a time, and the case has descriptor 2 of a process of its own.
#[test]
fn a_print_that_ends_behind_its_bound_is_no_good_run() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::run_tests::",
        "a_print_that_ends_behind_its_bound_is_no_good_run",
    );
    // A child of a process that ignores `SIGCHLD` leaves no status to collect.
    assert_eq!(children_awaited(), Ok(()));
    crate::exact_child::run(id, Duration::from_secs(60), || {
        const BOUND_US: u64 = 5 + 3_600_000_000;
        let dir = Dir::new();
        let said = dir.path().join("said");
        let printed = |end: Option<u64>| -> (i32, String, String) {
            let errors = std::fs::File::create(&said).unwrap();
            let taken = Arc::new(Mutex::new(Vec::new()));
            let ((open, gate), (told, done)) = (channel(), channel());
            let out = Gated {
                gate,
                taken: Arc::clone(&taken),
                _done: told,
            };
            // The one clock of the wait and of the print's thread, which the case sets.
            let now = Arc::new(Mutex::new(Some(5)));
            let (waits, prints) = (Arc::clone(&now), Arc::clone(&now));
            let mut reads = 0;
            let mut clock = || {
                reads += 1;
                if reads == 2 {
                    *waits.lock().unwrap() = Some(BOUND_US - 1);
                }
                *waits.lock().unwrap()
            };
            let mut open = Some(open);
            let mut pause = || {
                *now.lock().unwrap() = end;
                drop(open.take().expect("one wait"));
                assert!(done.recv().is_err(), "the writer has ended");
                *now.lock().unwrap() = Some(BOUND_US + 2);
            };
            let dated = move || *prints.lock().unwrap();
            let run =
                || queued(|| reported(whole_end(), (out, dated), (&mut clock, &mut pause), || ()));
            let exit = crate::exact_child::on_standard_error(errors.as_fd(), run);
            let exit = exit.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            let text = String::from_utf8(taken.lock().unwrap().clone()).unwrap();
            (exit, text, std::fs::read_to_string(&said).unwrap())
        };
        let whole = "\nRECORD {}\n";
        let late = "characterize: standard output took no whole print within 3600 seconds behind the run, so what it took is no result\n";
        let undated = "characterize: the clock was not read at the print's end or ahead of the wait for it, so what standard output took is no result\n";
        for (end, exit, line) in [
            (Some(BOUND_US), 0, ""),
            (Some(BOUND_US + 1), 1, late),
            (None, 1, undated),
        ] {
            let expected = (exit, whole.to_owned(), line.to_owned());
            assert_eq!(printed(end), expected, "{end:?}");
        }
    });
}

/// A standard output that refuses a write gives exit 1 with no wait, behind the hold.
#[test]
fn a_print_that_is_refused_ends_with_exit_1() {
    struct Refused(Sender<()>);
    impl Write for Refused {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (told, done) = channel();
    let mut held = false;
    let mut clock = || {
        let _ = done.recv();
        Some(0)
    };
    let mut pause = || panic!("a wait");
    let out = (Refused(told), || Some(0));
    let exit = reported(whole_end(), out, (&mut clock, &mut pause), || {
        held = true;
    });
    assert_eq!((held, exit), (true, 1));
}

/// A standard output whose every write ends as `end` does. The end of its thread ends `thread`, behind the drop of each value that the print holds.
struct Ending {
    end: fn() -> std::io::Error,
    thread: Option<Sender<()>>,
}

impl Write for Ending {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        thread_local!(static THREAD: Cell<Option<Sender<()>>> = const { Cell::new(None) });
        THREAD.set(self.thread.take());
        Err((self.end)())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Holds a print whose first write ends as `end` does to exit 1 with no pause, and to `line` alone on standard error, which waits in the caller's queue until the locks are free. The first read of the clock waits for the end of the print's thread, so no step waits for a time, and the clock is out from its third read on, so a wait that goes on ends at the bound. The case `id` has descriptor 2 of a process of its own.
fn ended_at_once(id: &str, end: fn() -> std::io::Error, line: &str) {
    // A child of a process that ignores `SIGCHLD` leaves no status to collect.
    assert_eq!(children_awaited(), Ok(()));
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let dir = Dir::new();
        let said = dir.path().join("said");
        let errors = std::fs::File::create(&said).unwrap();
        let (thread, ended) = channel();
        let out = Ending {
            end,
            thread: Some(thread),
        };
        let (mut reads, mut pauses) = (0, 0);
        let mut clock = || {
            let _ = ended.recv();
            reads += 1;
            (reads < 3).then_some(0)
        };
        let mut pause = || pauses += 1;
        let run = || {
            queued(|| {
                let out = (out, || Some(0));
                let exit = reported(whole_end(), out, (&mut clock, &mut pause), || ());
                (exit, std::fs::read_to_string(&said).unwrap())
            })
        };
        let ran = crate::exact_child::on_standard_error(errors.as_fd(), run);
        let (exit, early) = ran.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        let late = std::fs::read_to_string(&said).unwrap();
        assert_eq!(
            (exit, pauses, early.as_str(), late.as_str()),
            (1, 0, "", line)
        );
    });
}

/// A line that the print's thread says itself reaches standard error while the locks are held, and fails here.
#[test]
fn the_line_of_a_refused_print_waits_in_the_caller_s_queue() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::run_tests::",
        "the_line_of_a_refused_print_waits_in_the_caller_s_queue",
    );
    let refused = || std::io::ErrorKind::BrokenPipe.into();
    ended_at_once(id, refused, "characterize: standard output: BrokenPipe\n");
}

/// A print's thread that unwinds out of a write sends no result. A driver that reads its silence as a print not yet taken pauses under both locks up to the bound's hour, and here it pauses and says the bound's line. The write unwinds past the panic hook, whose own line would stand beside the command's.
#[test]
fn a_print_whose_thread_leaves_no_result_is_waited_for_no_further() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::run_tests::",
        "a_print_whose_thread_leaves_no_result_is_waited_for_no_further",
    );
    let line = "characterize: the print's thread ended ahead of the whole print, so what standard output took is no result\n";
    ended_at_once(id, || std::panic::resume_unwind(Box::new(())), line);
}

/// A table that no run can print is refused with exit 2 ahead of every read of a variable, so no volume is written for it: one of no row, one with an id that is not made of small letters, digits and hyphens or that stands twice, and one that names a figure the judge does not print. Each figure of the judge's recorded lines passes, under two ids as well, and a run over the stand-in prints each of them.
#[test]
fn a_table_that_no_run_can_print_is_refused_ahead_of_the_admission() {
    let unread = |name: &str| -> Option<OsString> { panic!("{name} is read") };
    let refused: [(Table, &str); 7] = [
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
            &[("Fill", "raw-write-p99")],
            r#"the table of ids: "Fill" is no measure's id"#,
        ),
        (
            &[("fill.rate", "raw-write-rate")],
            r#"the table of ids: "fill.rate" is no measure's id"#,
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
    assert_eq!(LINES.lines().count(), 7, "the judge's figures");
    for (_, figure) in every {
        let named = format!("\"made.{figure}\"");
        assert!(LINES.contains(&named), "premise: the judge prints {figure}");
    }
    assert_eq!(table_admitted(every), Ok(()));
    // A run prints each of them: the times as recorded, but for the reads' 90th percentile, which the stand-in prints apart from the 99th, and each rate times 273,022 over 274,432, rounded down.
    let ran = StandIn::WHOLE.ran(every);
    let value = |line: &str| -> Value {
        let line: Value = serde_json::from_str(line).expect("a line");
        line["value"].clone()
    };
    let lines = tagged_lines(&ran.printed, "MEASURE");
    let values: Vec<Value> = lines.into_iter().map(value).collect();
    let (reads, writes) = (1_041_108_400_u64, 654_467_933_u64);
    let printed = [1.581, 2.0, 2.146, 1.974, 3.883].map(|time| json!(time));
    let rates = [reads, writes, writes].map(|rate| json!(rate));
    assert_eq!(values, [&printed[..], &rates[..]].concat());
    assert_eq!(ran.exit, 0);
}

/// The stand-in opens a name for writing only where it is one of a run's own in the state directory, so words handed in another order write no other file, the device among them. Words in their own order end with exit 0, so no other step gave the refusal. Its judge takes the output and the receipt of that run alone, each behind its own word: with the two in each other's place it ends with exit 9 and prints nothing.
#[test]
fn the_stand_in_refuses_words_in_another_order() {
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
    let [_, output, receipt] = own.each_ref().map(|path| path.as_os_str());
    for (handed, exit) in [([receipt, output], 9), ([output, receipt], 0)] {
        let words: [&OsStr; 8] = [
            "measure-judge".as_ref(),
            "fio".as_ref(),
            "--workload".as_ref(),
            inputs.workload.as_os_str(),
            "--output".as_ref(),
            handed[0],
            "--receipt".as_ref(),
            handed[1],
        ];
        let staged = (MEASURES, MEASURES_BYTES);
        let ran = tool((&inputs, &tools), &words, staged, (&mut clock_us, limit_us));
        let ended = ran.map(|(exit, lines)| (exit, lines.is_empty()));
        assert_eq!(ended, Ok((exit, exit != 0)), "{handed:?}");
    }
}
