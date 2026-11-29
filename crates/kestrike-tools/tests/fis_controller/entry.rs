use std::ffi::OsString;
use std::fs;

use kestrike_tools::fis_controller::read;
use kestrike_tools::json::Text;

use crate::fis_support::Inputs;
use crate::fis_support::entered::{Entered, enter, script, table_args, table_expected};
use crate::fis_support::process::Fixture;
use crate::fis_support::rejections::REJECTIONS;

fn no_call(fixture: &Fixture, case: &str) {
    assert_eq!(fixture.calls(), Vec::<String>::new(), "{case}: no call was made");
    fixture.no_failed_role();
    assert!(!fixture.at("artifacts").exists(), "{case}: no case was started");
}

/// When multiple chosen profiles fail validation, the campaign reports the first failing profile in
/// file order.
const CAMPAIGN_ORDER: [(&str, &str); 2] = [
    (
        "two chosen profiles out of document order whose phases both pass their cases",
        "rejected input: Rejected: profile fis-read-latency needs up to 5075 s before its case ends, past its 1800 s case; lower effect_timeout_seconds\n",
    ),
    (
        "two chosen profiles out of document order whose cleanups both pass the grace",
        "rejected input: Rejected: profile fis-read-latency needs up to 590 s of cleanup and close-out after a signal, past the 589 s kill grace; lower effect_timeout_seconds or --aws-seconds\n",
    ),
];

#[test]
fn each_row_of_the_rejection_table_is_rejected_input_from_the_entry() {
    let fixture = Fixture::new("entry-table");
    let environ = fixture.environ(&[]);
    for row in REJECTIONS {
        let inputs = Inputs::changed(row.changes);
        let args = table_args(&fixture, &inputs);
        let entered = enter(&args, &environ);
        match table_expected(row, &inputs) {
            Ok(line) => {
                let line = CAMPAIGN_ORDER
                    .iter()
                    .find(|(case, _)| *case == row.case)
                    .map_or(line, |(_, line)| (*line).to_owned());
                assert_eq!(
                    (entered.code, entered.out.as_str(), entered.err.as_str()),
                    (Some(2), line.as_str(), ""),
                    "{}",
                    row.case
                );
            }
            Err(words) => {
                assert_eq!(entered.code, Some(2), "{}: {entered:?}", row.case);
                assert_eq!(entered.out, "", "{}", row.case);
                assert_eq!(entered.error_line(), Some(words.as_str()), "{}", row.case);
            }
        }
        no_call(&fixture, row.case);
    }
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn each_row_of_the_rejection_table_gives_the_script_s_streams_and_code() {
    let mut fixture = Fixture::new("entry-table-script");
    let environ = fixture.environ(&[]);
    let mut differences = Vec::new();
    for row in REJECTIONS {
        let inputs = Inputs::changed(row.changes);
        let args = table_args(&fixture, &inputs);
        let entered = enter(&args, &environ);
        let scripted = script(&mut fixture, &args, &environ);
        let same = entered.code == scripted.code
            && entered.out == scripted.out
            && entered.error_line() == scripted.error_line();
        if !same {
            differences.push(format!("{}:\n  entry {entered:?}\n  script {scripted:?}", row.case));
        }
        no_call(&fixture, row.case);
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn the_default_lane_command_survives_a_space_in_the_interpreter_s_path() {
    let top = std::path::Path::new("/opt/o'brien tools/checkout");
    let args: Vec<OsString> = ["episode", "--operator", "o.json", "--profile", "p"]
        .iter()
        .map(OsString::from)
        .collect();
    let kestrike_tools::args::Parsed::Run(command) = read(top, &Vec::new(), &args) else {
        panic!("the words are read");
    };
    let words = kestrike_tools::shell::split(command.lane()).expect("the default splits");
    assert_eq!(
        words,
        [
            Text::from("python3"),
            Text::from("/opt/o'brien tools/checkout/scripts/hardware-lane.py"),
        ]
    );
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn each_row_of_the_entry_s_own_rejections_gives_the_script_s_streams_and_code() {
    for row in crate::fis_support::entry_rejections::rows() {
        let mut fixture = Fixture::new("entry-own-script");
        let (args, environ) = (row.arrange)(&fixture);
        let entered = enter(&args, &environ);
        let scripted = script(&mut fixture, &args, &environ);
        crate::fis_support::entry_rejections::unlocked(&fixture);
        let norm = |entered: &Entered| (entered.code, fixture.scratch.norm(&entered.out));
        assert_eq!(norm(&scripted), (Some(2), row.out.to_owned()), "{}: {scripted:?}", row.case);
        let expected = row.entry.unwrap_or(row.out);
        assert_eq!(norm(&entered), (Some(2), expected.to_owned()), "{}", row.case);
        assert_eq!(scripted.err.is_empty(), entered.err.is_empty(), "{}", row.case);
    }
}

#[test]
fn each_row_of_the_entry_s_own_rejections_is_rejected_input_with_no_call() {
    for row in crate::fis_support::entry_rejections::rows() {
        let fixture = Fixture::new("entry-own");
        let (args, environ) = (row.arrange)(&fixture);
        let entered = enter(&args, &environ);
        crate::fis_support::entry_rejections::unlocked(&fixture);
        let expected = row.entry.unwrap_or(row.out);
        assert_eq!(
            (entered.code, fixture.scratch.norm(&entered.out), entered.err.as_str()),
            (Some(2), expected.to_owned(), ""),
            "{} (line {})",
            row.case,
            row.line
        );
        assert_eq!(fixture.calls(), Vec::<String>::new(), "{}: no call was made", row.case);
        fixture.no_failed_role();
        assert!(!fixture.at("artifacts").join("fis-e1.case.log").exists(), "{}", row.case);
    }
}
