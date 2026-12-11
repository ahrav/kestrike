use std::ffi::OsString;

use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds the summary file an inline program of the lane script left under
/// Python 3.9.25 for a scan's report and exit, and the tool's word for the same report leaves
/// the same bytes there and ends alike.
#[test]
fn each_recorded_summary_holds_the_program_s_lines() {
    replay(include_str!("recorded.json"), |row| answer(&row.words()));
}

#[test]
fn a_command_line_of_another_form_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["barriers"],
        &["barriers", "report.json", "summary.md"],
        &["tag-compare", "report.json", "summary.md", "0", "1"],
        &["scan", "report.json", "summary.md", "0"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(answer(&args), Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}
