//! The suite checks receipt binding, row completeness, and the inclusive 4096 MiB limit.

use std::ffi::OsStr;
use std::fs;

use super::peak::{failed_tests_exit, peak_gap, run_gap};
use crate::json::{self, Integer, Text, Value};
use crate::paths::tests::Scratch;
use crate::python;

const PROCESSES: [&str; 5] = [
    "kestrike-[0-9a-f]+",
    "net_unit-[0-9a-f]+",
    "failover_unit-[0-9a-f]+",
    "storage_unit-[0-9a-f]+",
    "cell_unit-[0-9a-f]+",
];

const GAP: &str =
    "no peak-rss.txt that the receipt binds shows each library test process within its bounds";

/// The 4,194,304 KiB own peak and 11,534,336 KiB tree peak exercise the inclusive 4096 MiB and 11264 MiB
/// bounds, respectively.
const WITHIN: &str = "kestrike-0a1b\texit 0\t4194304\t4194304\nnet_unit-1f\texit 0\t11534336\t1024\n\
                      failover_unit-2e\texit 0\t2048\t2048\nstorage_unit-3d\texit 0\t4096\t4096\n\
                      cell_unit-4c\texit 0\t512\t512\n";

/// `gap` writes `record` as the lane's `peak-rss.txt` and judges it under the digest of `bound`.
fn gap(name: &str, record: &str, bound: &str) -> Option<String> {
    gap_under(name, record, bound, true)
}

fn gap_under(name: &str, record: &str, bound: &str, declared: bool) -> Option<String> {
    let scratch = Scratch::new(name);
    fs::write(scratch.0.join("peak-rss.txt"), record).expect("the record is written");
    let digest = python::hexdigest(bound.as_bytes());
    let inputs: Value =
        json::parse(&format!(r#"{{"peak-rss.txt": "{digest}"}}"#)).expect("the case's JSON");
    let processes = PROCESSES.map(OsStr::new);
    let (own, tree) = (Integer::from(4096u64), Integer::from(11264u64));
    peak_gap(
        &scratch.0,
        &inputs,
        &processes,
        &own,
        declared.then_some(&tree),
    )
    .expect("the inputs are an object")
    .map(|gap| gap.to_string())
}

fn above(process: &str, own: u64, tree: u64) -> String {
    let relation = |mib: u64, bound: u64| if mib > bound { "above" } else { "within" };
    format!(
        "{GAP}: the library's test process {process} (exit 0) peaked at {own} MiB resident, {} its \
         bound of 4096 MiB, and the largest process of its tree at {tree} MiB resident, {} that \
         tree's bound of 11264 MiB",
        relation(own, 4096),
        relation(tree, 11264)
    )
}

#[test]
fn a_bound_record_with_each_process_at_or_below_both_bounds_leaves_no_gap() {
    assert_eq!(gap("peak-within", WITHIN, WITHIN), None);
}

#[test]
fn a_lane_script_that_declares_no_bound_of_the_tree_is_a_gap_on_a_record_within_both() {
    assert_eq!(
        gap_under("peak-undeclared", WITHIN, WITHIN, false),
        Some(format!(
            "{GAP}: scripts/rust-lane.sh declares no LIBRARY_TREE_PEAK_MIB, the bound of the \
             largest process of a test process's tree"
        ))
    );
}

#[test]
fn an_empty_list_of_processes_is_a_gap_on_a_bound_record() {
    let scratch = Scratch::new("peak-unlisted");
    fs::write(scratch.0.join("peak-rss.txt"), WITHIN).expect("the record is written");
    let digest = python::hexdigest(WITHIN.as_bytes());
    let inputs: Value =
        json::parse(&format!(r#"{{"peak-rss.txt": "{digest}"}}"#)).expect("the case's JSON");
    let (own, tree) = (Integer::from(4096u64), Integer::from(11264u64));
    let gap = peak_gap(&scratch.0, &inputs, &[], &own, Some(&tree)).expect("the inputs read");
    assert_eq!(
        gap.map(|gap| gap.to_string()),
        Some(format!(
            "{GAP}: scripts/rust-lane.sh lists no test process in UNIT_TEST_PROCESSES"
        ))
    );
}

#[test]
fn a_record_the_receipt_does_not_bind_is_a_gap_whatever_it_holds() {
    let other = WITHIN.replace("1024", "1025");
    assert_eq!(gap("peak-unbound", WITHIN, &other), Some(GAP.to_owned()));
}

/// `net_unit` and `failover_unit` both stand one KiB past the bound, which rounds up to 4097
/// MiB. The gap carries the line of `net_unit`, the earlier pattern.
#[test]
fn the_first_process_past_the_bound_gives_the_gap_its_verdict_s_line() {
    let record = "kestrike-0a1b\texit 0\t1\t1\nfailover_unit-2e\texit 0\t4194305\t4194305\n\
                  net_unit-1f\texit 0\t4194305\t4194305\nstorage_unit-3d\texit 0\t1\t1\n\
                  cell_unit-4c\texit 0\t1\t1\n";
    assert_eq!(
        gap("peak-above", record, record),
        Some(above("net_unit-1f", 4097, 4097))
    );
}

#[test]
fn a_tree_is_held_to_its_own_bound_and_a_row_with_no_own_peak_is_a_gap() {
    let row = "net_unit-1f\texit 0\t11534336\t1024";
    assert_eq!(WITHIN.matches(row).count(), 1);
    let compiler = WITHIN.replace(row, "net_unit-1f\texit 0\t4194305\t1024");
    assert_eq!(gap("peak-tree-within", &compiler, &compiler), None);
    let over = WITHIN.replace(row, "net_unit-1f\texit 0\t11534337\t1024");
    assert_eq!(
        gap("peak-tree-above", &over, &over),
        Some(above("net_unit-1f", 1, 11265))
    );
    let alone = WITHIN.replace(row, "net_unit-1f\texit 0\t1024");
    assert_eq!(
        gap("peak-no-own", &alone, &alone),
        Some(format!(
            "{GAP}: the library's test process net_unit-1f (exit 0) has no own peak in its row \
             beside the 1 MiB resident of its tree's largest process; the runner records none \
             for a process that a signal ended or that ran no exit handler, or where it made or \
             read no file for the figure"
        ))
    );
}

#[test]
fn a_process_without_a_row_and_a_row_cut_short_are_gaps() {
    let absent = "kestrike-0a1b\texit 0\t1\t1\nnet_unit-1f\texit 0\t1\t1\n\
                  storage_unit-3d\texit 0\t1\t1\ncell_unit-4c\texit 0\t1\t1\n";
    assert_eq!(
        gap("peak-absent", absent, absent),
        Some(format!(
            "{GAP}: no peak resident memory recorded for a test process named \
             failover_unit-[0-9a-f]+ in peak-rss.txt"
        ))
    );
    let cut = WITHIN.trim_end();
    let line = gap("peak-cut", cut, cut).expect("a row cut short is refused");
    assert!(
        line.starts_with(&format!("{GAP}: peak-rss.txt line 5 ends with no newline")),
        "{line}"
    );
}

#[test]
fn the_process_of_storage_unit_or_of_cell_unit_past_the_bound_or_without_a_row_is_a_gap() {
    for (target, process, within) in [
        ("storage_unit", "storage_unit-3d", "4096\t4096"),
        ("cell_unit", "cell_unit-4c", "512\t512"),
    ] {
        let row = format!("{process}\texit 0\t{within}");
        assert_eq!(WITHIN.matches(&row).count(), 1, "{row}");
        let over = WITHIN.replace(&row, &format!("{process}\texit 0\t4194305\t4194305"));
        assert_eq!(
            gap(&format!("peak-{target}-above"), &over, &over),
            Some(above(process, 4097, 4097))
        );
        let absent = WITHIN.replace(&format!("{row}\n"), "");
        assert_eq!(
            gap(&format!("peak-{target}-absent"), &absent, &absent),
            Some(format!(
                "{GAP}: no peak resident memory recorded for a test process named \
                 {target}-[0-9a-f]+ in peak-rss.txt"
            ))
        );
    }
}

const RAN: &str = "     Running unittests src/lib.rs (target/debug/deps/kestrike-0a1b)\n\
                   \x20    Running tests/net_unit.rs (target/debug/deps/net_unit-1f)\n\
                   \x20    Running tests/failover_unit.rs (target/debug/deps/failover_unit-2e)\n\
                   test a::case ... ok\n\
                   \x20    Running tests/storage_unit.rs (target/debug/deps/storage_unit-3d)\n\
                   \x20    Running tests/cell_unit.rs (target/debug/deps/cell_unit-4c)\n\
                   \x20  Doc-tests kestrike\n";

fn unrun(name: &str, record: &str, log: &str, bound: bool) -> Option<String> {
    let scratch = Scratch::new(name);
    fs::write(scratch.0.join("peak-rss.txt"), record).expect("the record is written");
    fs::write(scratch.0.join("run.txt"), log).expect("the log is written");
    let digest = |text: &str| python::hexdigest(text.as_bytes());
    let log = if bound { digest(log) } else { digest("") };
    let inputs: Value = json::parse(&format!(
        r#"{{"peak-rss.txt": "{}", "run.txt": "{log}"}}"#,
        digest(record)
    ))
    .expect("the case's JSON");
    run_gap(&scratch.0, &inputs, &PROCESSES.map(OsStr::new))
        .expect("the inputs are an object")
        .map(|gap| gap.to_string())
}

#[test]
fn a_listed_process_that_did_not_exit_0_is_a_gap_beside_a_log_that_names_it() {
    let failed = WITHIN.replace("net_unit-1f\texit 0\t", "net_unit-1f\texit 101\t");
    assert_ne!(failed, WITHIN);
    assert_eq!(gap("peak-failed", &failed, &failed), None);
    assert_eq!(
        unrun("ran-failed", &failed, RAN, true),
        Some(format!(
            "{GAP}: peak-rss.txt holds a row of net_unit-1f (exit 101), which did not exit 0"
        ))
    );
    let other = format!("{WITHIN}sim_worker-5b\texit 101\t9\t9\n");
    assert_eq!(unrun("ran-failed-unlisted", &other, RAN, true), None);
}

#[test]
fn the_rows_of_the_listed_processes_are_the_executables_the_bound_run_log_names() {
    assert_eq!(unrun("ran-each", WITHIN, RAN, true), None);
    let other = format!("{WITHIN}sim_worker-5b\texit 0\t9\t9\n");
    assert_eq!(unrun("ran-unlisted", &other, RAN, true), None);
    assert_eq!(
        unrun("ran-unbound", WITHIN, RAN, false),
        Some(format!(
            "{GAP}: the receipt binds no run.txt that names the executables the run started"
        ))
    );
    let stale = WITHIN.replace("net_unit-1f", "net_unit-9a");
    assert_eq!(
        unrun("ran-stale", &stale, RAN, true),
        Some(format!(
            "{GAP}: peak-rss.txt holds a row of net_unit-9a, which no Running line of the run names"
        ))
    );
    let second =
        format!("{RAN}     Running unittests src/main.rs (target/debug/deps/kestrike-77)\n");
    assert_eq!(
        unrun("ran-rowless", WITHIN, &second, true),
        Some(format!(
            "{GAP}: peak-rss.txt holds no row of kestrike-77, which a Running line of the run names"
        ))
    );
    let twice = format!("{WITHIN}net_unit-1f\texit 0\t9\t9\n");
    assert_eq!(
        unrun("ran-two-rows", &twice, RAN, true),
        Some(format!(
            "{GAP}: peak-rss.txt names net_unit-1f in 2 rows, and the Running lines of the run \
             name it 1 times"
        ))
    );
    let again = format!("{RAN}     Running tests/net_unit.rs (target/debug/deps/net_unit-1f)\n");
    assert_eq!(
        unrun("ran-two-headers", WITHIN, &again, true),
        Some(format!(
            "{GAP}: peak-rss.txt names net_unit-1f in 1 rows, and the Running lines of the run \
             name it 2 times"
        ))
    );
    assert_eq!(unrun("ran-two-each", &twice, &again, true), None);
    let header = "     Running tests/net_unit.rs (target/debug/deps/net_unit-9a)\n";
    let both = format!("{twice}net_unit-9a\texit 0\t9\t9\n");
    assert_eq!(
        unrun(
            "ran-crossed",
            &both,
            &format!("{RAN}{header}{header}"),
            true
        ),
        Some(format!(
            "{GAP}: peak-rss.txt names net_unit-1f in 2 rows, and the Running lines of the run \
             name it 1 times"
        ))
    );
    let level = format!("{again}{header}");
    assert_eq!(unrun("ran-level", &both, &level, true), None);
    let colored = RAN.replace("     Running", "\u{1b}[1m\u{1b}[32m     Running\u{1b}[0m");
    assert_eq!(unrun("ran-colored", WITHIN, &colored, true), None);
    let returned = RAN.replace("test a::case ... ok\n", "test a::case ... ok\r");
    assert_eq!(unrun("ran-returned", WITHIN, &returned, true), None);
    for parted in ["\u{b}", "\u{c}", "\u{1c}", "\u{85}", "\u{2028}"] {
        let behind = again.replace(
            "-tests kestrike\n     Running",
            &format!("-tests kestrike{parted}Running"),
        );
        assert_ne!(behind, again);
        assert_eq!(
            unrun("ran-parted", WITHIN, &behind, true),
            Some(format!(
                "{GAP}: peak-rss.txt names net_unit-1f in 1 rows, and the Running lines of the run \
                 name it 2 times"
            )),
            "{parted:?}"
        );
        assert_eq!(unrun("ran-parted-each", &twice, &behind, true), None);
        let split = RAN.replace(
            "debug/deps/net_unit-1f)",
            &format!("debug{parted}/deps/net_unit-1f)"),
        );
        assert_ne!(split, RAN);
        assert_eq!(
            unrun("ran-split", WITHIN, &split, true),
            Some(format!(
                "{GAP}: peak-rss.txt holds a row of net_unit-1f, which no Running line of the run \
                 names"
            )),
            "{parted:?}"
        );
    }
    let edged = RAN.replace("net_unit-1f)", "net_unit-1f)\u{1f}");
    assert_eq!(unrun("ran-edged", WITHIN, &edged, true), None);
    let words = format!("{RAN}Running the cases of a suite (net_unit-9a)\n");
    assert_eq!(unrun("ran-words", WITHIN, &words, true), None);
    let real = "     Running tests/net_unit.rs (target/debug/deps/net_unit-1f)\n";
    assert_eq!(words.matches(real).count(), 1);
    assert_eq!(
        unrun("ran-words-stale", &stale, &words.replace(real, ""), true),
        Some(format!(
            "{GAP}: peak-rss.txt holds a row of net_unit-9a, which no Running line of the run names"
        ))
    );
    let other = [RAN.as_bytes(), b"\xff\n"].concat();
    let scratch = Scratch::new("ran-undecoded");
    fs::write(scratch.0.join("peak-rss.txt"), WITHIN).expect("the record is written");
    fs::write(scratch.0.join("run.txt"), &other).expect("the log is written");
    let inputs: Value = json::parse(&format!(
        r#"{{"peak-rss.txt": "{}", "run.txt": "{}"}}"#,
        python::hexdigest(WITHIN.as_bytes()),
        python::hexdigest(&other)
    ))
    .expect("the case's JSON");
    let gap = run_gap(&scratch.0, &inputs, &PROCESSES.map(OsStr::new)).expect("the inputs read");
    assert_eq!(
        gap.map(|gap| gap.to_string()),
        Some(format!(
            "{GAP}: the bound run.txt is no text that the selection judge reads"
        ))
    );
    let quoted = RAN.replace(
        "     Running tests/cell_unit.rs (target/debug/deps/cell_unit-4c)\n",
        "test b::case ... ok (target/debug/deps/cell_unit-4c)\n",
    );
    assert_eq!(
        unrun("ran-no-header", WITHIN, &quoted, true),
        Some(format!(
            "{GAP}: peak-rss.txt holds a row of cell_unit-4c, which no Running line of the run names"
        ))
    );
}

/// `tells` is [`failed_tests_exit`]'s answer for the gap of a row that did not exit 0, over
/// `record` and the run `log`, which the receipt binds or, with `bound` false, does not, and
/// over `failed`, the targets under which the run failed a name.
fn tells(name: &str, record: &str, log: &str, bound: bool, failed: &[&str]) -> bool {
    let reason =
        format!("{GAP}: peak-rss.txt holds a row of net_unit-1f (exit 101), which did not exit 0");
    told(name, record, log, bound, failed, &reason)
}

/// `told` is [`tells`] for the refusal's words `reason`.
fn told(name: &str, record: &str, log: &str, bound: bool, failed: &[&str], reason: &str) -> bool {
    let scratch = Scratch::new(name);
    fs::write(scratch.0.join("peak-rss.txt"), record).expect("the record is written");
    fs::write(scratch.0.join("run.txt"), log).expect("the log is written");
    let digest = |text: &str| python::hexdigest(text.as_bytes());
    let log = if bound { digest(log) } else { digest("") };
    let inputs: Value = json::parse(&format!(
        r#"{{"peak-rss.txt": "{}", "run.txt": "{log}"}}"#,
        digest(record)
    ))
    .expect("the case's JSON");
    let failed: Vec<Text> = failed.iter().copied().map(Text::from).collect();
    failed_tests_exit(&scratch.0, &inputs, reason, &failed).expect("the inputs are an object")
}

/// The record of [`WITHIN`] with the exit status 101 for the process of `net_unit`.
fn failed_once() -> String {
    let failed = WITHIN.replace("net_unit-1f\texit 0\t", "net_unit-1f\texit 101\t");
    assert_ne!(failed, WITHIN);
    failed
}

/// The exit of a test process is the suite's own outcome where the record agrees with the
/// run's log row for row and the one row that did not exit 0 names a program that the log
/// starts once, under a target that the log starts once and that holds a failed name by the
/// reading the caller hands over. The failed names are that reading's and not the log's: a
/// target that it names is told though the log shows no failed line, and a target that it
/// does not name is not told though the log shows one. A reading that took the log's lines
/// would answer both the other way.
#[test]
fn the_exit_of_a_failed_test_s_process_is_told_by_the_failed_names_handed_over() {
    let record = failed_once();
    assert!(tells("tells-failed", &record, RAN, true, &["net_unit"]));
    let header = "     Running tests/net_unit.rs (target/debug/deps/net_unit-1f)\n";
    assert_eq!(RAN.matches(header).count(), 1);
    let failed = "running 1 test\ntest b::case ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n\n";
    let shown = RAN.replace(header, &format!("{header}{failed}"));
    assert!(!tells("tells-console-alone", &record, &shown, true, &[]));
    assert!(!tells(
        "tells-other-target",
        &record,
        RAN,
        true,
        &["cell_unit"]
    ));
    assert!(!tells(
        "tells-no-such-row",
        WITHIN,
        RAN,
        true,
        &["net_unit"]
    ));
}

/// One exit is passed over only where one run of one program holds the failed test. Two
/// programs of one target, one program that the log starts twice, a second row that did not
/// exit 0 under a target with no failed name, and a process that a signal ended each leave
/// the row a fault of the record. A reading that told a failed test by its target alone
/// would take the second program's exit, or the second run's, for the suite's outcome.
#[test]
fn an_exit_that_two_rows_or_two_runs_could_mean_is_not_the_suite_s_outcome() {
    let record = failed_once();
    let header = "     Running tests/net_unit.rs (target/debug/deps/net_unit-1f)\n";
    let second = "     Running tests/net_unit.rs (target/debug/deps/net_unit-9a)\n";
    let two_programs = RAN.replace(header, &format!("{header}{second}"));
    for (name, end) in [
        ("tells-second-passed", "exit 0"),
        ("tells-second-failed", "exit 7"),
    ] {
        let rows = format!("{record}net_unit-9a\t{end}\t1024\t1024\n");
        assert!(
            !tells(name, &rows, &two_programs, true, &["net_unit"]),
            "{end}"
        );
    }
    let twice = RAN.replace(header, &format!("{header}{header}"));
    for (name, end) in [
        ("tells-twice-passed", "exit 0"),
        ("tells-twice-failed", "exit 101"),
    ] {
        let rows = format!("{record}net_unit-1f\t{end}\t1024\t1024\n");
        assert!(!tells(name, &rows, &twice, true, &["net_unit"]), "{end}");
    }
    let other = record.replace("storage_unit-3d\texit 0\t", "storage_unit-3d\texit 7\t");
    assert_ne!(other, record);
    assert!(!tells("tells-other-exit", &other, RAN, true, &["net_unit"]));
    assert!(tells(
        "tells-both-failed",
        &other,
        RAN,
        true,
        &["net_unit", "storage_unit"]
    ));
    let row = "net_unit-1f\texit 101\t11534336\t1024\n";
    assert_eq!(record.matches(row).count(), 1);
    let signalled = record.replace(row, "net_unit-1f\tsignal 9\t11534336\n");
    assert!(!tells("tells-signal", &signalled, RAN, true, &["net_unit"]));
}

/// A gap beside the failed test's exit stays one: a row that no `Running` line names, a
/// started executable with no row, two counts that differ, a record that is torn or that the
/// receipt does not bind, and a log that the receipt does not bind. The refusal's words are
/// the gap's own for a row that did not exit 0, and no other words are told. A reading that
/// looked at the row of the failed test's process alone would pass each other gap with it.
#[test]
fn a_gap_beside_the_exit_of_a_failed_test_s_process_is_not_the_suite_s_outcome() {
    let record = failed_once();
    let failed = ["net_unit"];
    let stale = record.replace("cell_unit-4c", "cell_unit-9a");
    assert_ne!(stale, record);
    assert!(!tells("tells-stale-row", &stale, RAN, true, &failed));
    let absent = record.replace("cell_unit-4c\texit 0\t512\t512\n", "");
    assert_ne!(absent, record);
    assert!(!tells("tells-absent-row", &absent, RAN, true, &failed));
    let twice = format!("{record}cell_unit-4c\texit 0\t512\t512\n");
    assert!(!tells("tells-two-rows", &twice, RAN, true, &failed));
    let torn = format!("{record}cell_unit");
    assert!(!tells("tells-torn", &torn, RAN, true, &failed));
    let short = format!("{record}cell_unit-4c\texit 0\n");
    assert!(!tells("tells-short-row", &short, RAN, true, &failed));
    assert!(!tells("tells-unbound-log", &record, RAN, false, &failed));
    let scratch = Scratch::new("tells-unbound-record");
    fs::write(scratch.0.join("peak-rss.txt"), &record).expect("the record is written");
    fs::write(scratch.0.join("run.txt"), RAN).expect("the log is written");
    let inputs: Value = json::parse(&format!(
        r#"{{"peak-rss.txt": "{}", "run.txt": "{}"}}"#,
        python::hexdigest(b""),
        python::hexdigest(RAN.as_bytes())
    ))
    .expect("the case's JSON");
    let row =
        format!("{GAP}: peak-rss.txt holds a row of net_unit-1f (exit 101), which did not exit 0");
    let named = [Text::from("net_unit")];
    let told_unbound = failed_tests_exit(&scratch.0, &inputs, &row, &named);
    assert!(!told_unbound.expect("the inputs are an object"));
    for (name, reason) in [
        (
            "tells-other-gap",
            format!(
                "{GAP}: peak-rss.txt holds a row of net_unit-1f, which no Running line of the run names"
            ),
        ),
        (
            "tells-bare",
            "peak-rss.txt holds a row of net_unit-1f (exit 101), which did not exit 0".to_owned(),
        ),
        ("tells-gap-alone", GAP.to_owned()),
    ] {
        assert!(
            !told(name, &record, RAN, true, &failed, &reason),
            "{reason}"
        );
    }
}
