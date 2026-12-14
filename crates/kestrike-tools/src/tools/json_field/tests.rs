use super::document::Stop;
use super::replay_support::replay;
use super::{USAGE, answer};
use std::ffi::OsString;

/// Each recorded row holds what the lane script's inline program printed for a file and its
/// keys under Python 3.9.25, and the tool's words for the same read give the same bytes and the
/// same exit code.
#[test]
fn each_recorded_read_gives_the_program_s_output_and_exit_code() {
    replay(include_str!("recorded.json"), |row| answer(&row.words()));
}

#[test]
fn a_command_line_without_a_file_and_a_key_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["--lines"],
        &["report.json"],
        &["--lines", "report.json"],
        &["--line", "report.json", "reason"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(answer(&args), Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}
