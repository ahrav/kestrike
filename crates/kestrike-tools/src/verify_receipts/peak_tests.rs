//! The suite checks receipt binding, row completeness, and the inclusive 4096 MiB limit.

use std::ffi::OsStr;
use std::fs;

use super::peak::{failed_tests_exit, peak_gap, run_gap};
use crate::json::{self, Integer, Value};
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

/// The run of [`RAN`] with one failed test in the process of `net_unit`, by its outcome line
/// and its summary.
fn ran_with_a_failed_test() -> String {
    let header = "     Running tests/net_unit.rs (target/debug/deps/net_unit-1f)\n";
    assert_eq!(RAN.matches(header).count(), 1);
    let failed = "running 1 test\ntest b::case ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n\n";
    RAN.replace(header, &format!("{header}{failed}"))
}

/// A test process whose tests failed ends by an exit status other than 0, which is the run's
/// own outcome. Its row is the record's gap where the record holds no other, and a gap beside
/// it is the one named, whether it stands behind that process in the order of the processes
/// or ahead of it: a row that no `Running` line names, and the row of a process that did
/// not exit 0 and whose tests did not fail. A judgment that named the first row that did not
/// exit 0, whatever stands behind it, would name the failed tests' process for each gap
/// behind it, and a reader that passes that process's exit over would then pass the other gap
/// with it.
#[test]
fn the_exit_of_a_process_whose_tests_failed_is_the_gap_only_where_the_record_holds_no_other() {
    let log = ran_with_a_failed_test();
    let failed = WITHIN.replace("net_unit-1f\texit 0\t", "net_unit-1f\texit 101\t");
    assert_ne!(failed, WITHIN);
    let own =
        format!("{GAP}: peak-rss.txt holds a row of net_unit-1f (exit 101), which did not exit 0");
    assert_eq!(unrun("ran-failed-test", &failed, &log, true), Some(own));
    let stale = failed.replace("cell_unit-4c", "cell_unit-9a");
    assert_ne!(stale, failed);
    assert_eq!(
        unrun("ran-failed-test-stale", &stale, &log, true),
        Some(format!(
            "{GAP}: peak-rss.txt holds a row of cell_unit-9a, which no Running line of the run names"
        ))
    );
    let ahead = failed.replace("kestrike-0a1b", "kestrike-9a");
    assert_ne!(ahead, failed);
    assert_eq!(
        unrun("ran-failed-test-ahead", &ahead, &log, true),
        Some(format!(
            "{GAP}: peak-rss.txt holds a row of kestrike-9a, which no Running line of the run names"
        ))
    );
    let other = failed.replace("storage_unit-3d\texit 0\t", "storage_unit-3d\texit 7\t");
    assert_ne!(other, failed);
    assert_eq!(
        unrun("ran-failed-test-other", &other, &log, true),
        Some(format!(
            "{GAP}: peak-rss.txt holds a row of storage_unit-3d (exit 7), which did not exit 0"
        ))
    );
}

/// `tells` is [`failed_tests_exit`]'s answer for `reason` over the run `log`, which the receipt
/// binds or, with `bound` false, does not.
fn tells(name: &str, log: &str, bound: bool, reason: &str) -> bool {
    let scratch = Scratch::new(name);
    fs::write(scratch.0.join("run.txt"), log).expect("the log is written");
    let digest = python::hexdigest(if bound { log.as_bytes() } else { b"" });
    let inputs: Value =
        json::parse(&format!(r#"{{"run.txt": "{digest}"}}"#)).expect("the case's JSON");
    failed_tests_exit(&scratch.0, &inputs, reason).expect("the inputs are an object")
}

/// The gap that a reader may take for the suite's own outcome is the one of a row that names
/// a test process whose tests failed, by the run log that the receipt binds, and that an exit
/// status ended. Each other reason is none: the row of a process of which no test failed, of
/// one that a signal ended or that exited 0, an end that is no exit status as the record's
/// check takes one, a gap of another kind, the same words without the gap's own ahead of
/// them, and the row of the failed tests' process over a log that the receipt does not bind
/// or that holds no failed test. A reader that took each row that did not exit 0 for the
/// suite's outcome would pass the first four over.
#[test]
fn the_gap_of_a_failed_tests_exit_is_told_by_the_row_s_end_and_the_bound_run_s_summaries() {
    let log = ran_with_a_failed_test();
    let row = |binary: &str, end: &str| {
        format!("{GAP}: peak-rss.txt holds a row of {binary} ({end}), which did not exit 0")
    };
    let own = row("net_unit-1f", "exit 101");
    assert!(tells("tells-failed-test", &log, true, &own));
    for (name, reason) in [
        ("tells-other-process", row("storage_unit-3d", "exit 101")),
        ("tells-unrun-process", row("net_unit-9a", "exit 101")),
        ("tells-signal", row("net_unit-1f", "signal 9")),
        ("tells-exit-0", row("net_unit-1f", "exit 0")),
        ("tells-exit-padded", row("net_unit-1f", "exit 0101")),
        ("tells-exit-wide", row("net_unit-1f", "exit 256")),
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
    ] {
        assert!(!tells(name, &log, true, &reason), "{reason}");
    }
    assert!(!tells("tells-unbound", &log, false, &own));
    assert!(!tells("tells-passed", RAN, true, &own));
}
