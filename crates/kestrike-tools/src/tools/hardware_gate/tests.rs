use std::ffi::OsString;
use std::path::Path;

use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds how an inline program of the hardware workflow ended under Python
/// 3.9.25 over a run's jobs or a revision's workflow and lane script, with the `GITHUB_ENV` and
/// `GITHUB_OUTPUT` files it left, and the tool's word ends alike and leaves the same bytes.
#[test]
fn each_recorded_step_ends_as_the_program_did_and_leaves_its_files() {
    replay(include_str!("recorded.json"), |row| {
        answer(&row.words(), row.dir, &|name| {
            row.env(name).map(OsString::from)
        })
    });
}

#[test]
fn a_command_line_of_another_form_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["admission"],
        &["admission", "jobs.json", "more"],
        &["revision"],
        &["revision", "workspace"],
        &["gate", "jobs.json"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let refused = answer(&args, Path::new("."), &|_| None);
        assert_eq!(refused, Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}
