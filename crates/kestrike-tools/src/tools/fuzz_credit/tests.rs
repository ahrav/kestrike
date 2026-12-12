use std::ffi::OsString;

use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds how an inline program of the fuzz lane ended under Python 3.9.25 for
/// a log and its operands, with the record it left, and the tool's word for the same judgment
/// ends alike and leaves the same bytes in the record.
#[test]
fn each_recorded_judgment_ends_as_the_program_did_and_leaves_its_record() {
    replay(include_str!("recorded.json"), |row| answer(&row.words()));
}

#[test]
fn a_command_line_of_another_form_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["control"],
        &["control", "log"],
        &["control", "log", "1", "2"],
        &["target", "record", "log", "campaign", "12"],
        &["judge", "log", "1"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(answer(&args), Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}
