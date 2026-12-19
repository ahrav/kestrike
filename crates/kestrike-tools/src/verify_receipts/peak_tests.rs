//! The suite checks receipt binding, row completeness, and the inclusive 4096 MiB limit.

use std::ffi::OsStr;
use std::fs;

use super::peak::peak_gap;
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

const GAP: &str = "the library's test process has no peak within its bound of 4096 MiB in the \
                   peak-rss.txt the receipt binds";

/// 4,194,304 KiB is 4096 MiB, the bound itself.
const WITHIN: &str = "kestrike-0a1b\texited\t4194304\nnet_unit-1f\texited\t1024\n\
                      failover_unit-2e\texited\t2048\nstorage_unit-3d\texited\t4096\n\
                      cell_unit-4c\texited\t512\n";

/// `gap` writes `record` as the lane's `peak-rss.txt` and judges it under the digest of `bound`.
fn gap(name: &str, record: &str, bound: &str) -> Option<String> {
    let scratch = Scratch::new(name);
    fs::write(scratch.0.join("peak-rss.txt"), record).expect("the record is written");
    let digest = python::hexdigest(bound.as_bytes());
    let inputs: Value =
        json::parse(&format!(r#"{{"peak-rss.txt": "{digest}"}}"#)).expect("the case's JSON");
    let processes = PROCESSES.map(OsStr::new);
    peak_gap(&scratch.0, &inputs, &processes, &Integer::from(4096u64))
        .expect("the inputs are an object")
        .map(|gap| gap.to_string())
}

#[test]
fn a_bound_record_with_each_process_at_or_below_the_bound_leaves_no_gap() {
    assert_eq!(gap("peak-within", WITHIN, WITHIN), None);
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
    let record = "kestrike-0a1b\texited\t1\nfailover_unit-2e\texited\t4194305\n\
                  net_unit-1f\texited\t4194305\nstorage_unit-3d\texited\t1\n\
                  cell_unit-4c\texited\t1\n";
    assert_eq!(
        gap("peak-above", record, record),
        Some(format!(
            "{GAP}: the library's test process net_unit-1f (exited) peaked at 4097 MiB \
             resident, above its bound of 4096 MiB"
        ))
    );
}

#[test]
fn a_process_without_a_row_and_a_row_cut_short_are_gaps() {
    let absent = "kestrike-0a1b\texited\t1\nnet_unit-1f\texited\t1\nstorage_unit-3d\texited\t1\n\
                  cell_unit-4c\texited\t1\n";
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
fn the_process_of_storage_unit_past_the_bound_or_without_a_row_is_a_gap() {
    let over = WITHIN.replace(
        "storage_unit-3d\texited\t4096",
        "storage_unit-3d\texited\t4194305",
    );
    assert_eq!(
        gap("peak-storage-above", &over, &over),
        Some(format!(
            "{GAP}: the library's test process storage_unit-3d (exited) peaked at 4097 MiB \
             resident, above its bound of 4096 MiB"
        ))
    );
    let absent = WITHIN.replace("storage_unit-3d\texited\t4096\n", "");
    assert_eq!(
        gap("peak-storage-absent", &absent, &absent),
        Some(format!(
            "{GAP}: no peak resident memory recorded for a test process named \
             storage_unit-[0-9a-f]+ in peak-rss.txt"
        ))
    );
}

#[test]
fn the_process_of_cell_unit_past_the_bound_or_without_a_row_is_a_gap() {
    let over = WITHIN.replace("cell_unit-4c\texited\t512", "cell_unit-4c\texited\t4194305");
    assert_eq!(
        gap("peak-cell-above", &over, &over),
        Some(format!(
            "{GAP}: the library's test process cell_unit-4c (exited) peaked at 4097 MiB \
             resident, above its bound of 4096 MiB"
        ))
    );
    let absent = WITHIN.replace("cell_unit-4c\texited\t512\n", "");
    assert_eq!(
        gap("peak-cell-absent", &absent, &absent),
        Some(format!(
            "{GAP}: no peak resident memory recorded for a test process named \
             cell_unit-[0-9a-f]+ in peak-rss.txt"
        ))
    );
}
