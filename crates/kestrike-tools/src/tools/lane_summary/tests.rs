use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::report::{Host, command};
use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::{Row, replay, rerun_with_open_input};

/// The tool's ending on a row's words, with the row's directory as the summary's working
/// directory, the row's `env` as its environment and the stand-ins of the row's `bin/` as the
/// commands it starts.
fn ended(row: &Row<'_>) -> Result<String, Stop> {
    let run = |words: &[&OsStr]| {
        let stand_in = row.dir.join("bin").join(words[0]);
        let mut started = vec![stand_in.as_os_str()];
        started.extend(&words[1..]);
        command(row.dir, &started)
    };
    let host = Host {
        top: row.dir,
        env: &|name| row.env(name).map(OsString::from),
        run: &run,
    };
    answer(&row.words(), &host)
}

fn nowhere() -> Host<'static> {
    Host {
        top: Path::new("."),
        env: &|_| None,
        run: &|_| panic!("a refused command line starts no command"),
    }
}

/// Each recorded row holds the summary file an inline program of the lane script left under
/// Python 3.9.25 for a scan's report and exit, and the tool's word for the same report leaves
/// the same bytes there and ends alike.
#[test]
fn each_recorded_summary_holds_the_program_s_lines() {
    replay(include_str!("recorded.json"), ended);
}

#[test]
fn a_command_line_of_another_form_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["barriers"],
        &["barriers", "report.json", "summary.md"],
        &["tag-compare", "report.json", "summary.md", "0", "1"],
        &["scan", "report.json", "summary.md", "0"],
        &["report", "workspace", "evidence"],
        &["report", "workspace", "evidence", "", "more"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(
            answer(&args, &nowhere()),
            Err(Stop::exit(2, USAGE)),
            "{words:?}"
        );
    }
}

/// Each recorded row holds what the lane script's summary program printed under Python 3.9.25
/// for a lane, its evidence directory and its module, with stand-ins for `git`, for the
/// launcher's `select-tests inventory` and for `cargo`, and the tool's `report` word prints the
/// same bytes and ends alike.
#[test]
fn each_recorded_lane_summary_prints_the_program_s_lines() {
    replay(include_str!("report_recorded.json"), ended);
}

/// A command the summary starts reads the end of input at once, as under the inline program,
/// whose commands inherited its exhausted here-document: the summary's own standard input, an
/// open pipe here, does not reach the command.
#[test]
fn a_started_command_reads_the_end_of_input() {
    let name = "a_started_command_reads_the_end_of_input";
    if let Some(second) = rerun_with_open_input(module_path!(), name) {
        if let Err(report) = second {
            panic!("{report}");
        }
        return;
    }
    let words = ["/bin/sh", "-c", "read -r line; echo $?"].map(OsStr::new);
    let ran = command(Path::new("."), &words).expect("the shell starts");
    assert_eq!((ran.code, ran.stdout.as_str()), (0, "1\n"));
}

/// If `name` matches zero tests, the second run exits 0, but `rerun_with_open_input` returns
/// `Some(Err(report))`.
#[test]
fn a_second_run_that_starts_no_test_is_a_fault() {
    let second = rerun_with_open_input(module_path!(), "a_test_of_another_name");
    let report = second
        .expect("this run is the first")
        .expect_err("a run of zero tests is a fault");
    assert!(
        report.contains("passed another count of tests than one") && report.contains("0 passed"),
        "{report}"
    );
}
