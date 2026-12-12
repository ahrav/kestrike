use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::report::{Host, Ran, command};
use super::{USAGE, answer};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::{Row, replay, rerun_with_open_input};

/// The tool's ending on a row's words, with the row's directory as the summary's working
/// directory, the row's `env` as its environment and the stand-ins of the row's `bin/` as the
/// commands it starts.
fn ended(row: &Row<'_>) -> Result<String, Stop> {
    let environ: Environ = std::env::vars_os().collect();
    let run = |words: &[&OsStr]| {
        let stand_in = row.dir.join("bin").join(words[0]);
        let mut started = vec![stand_in.as_os_str()];
        started.extend(&words[1..]);
        command(row.dir, &environ, &started)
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

/// `ten_slowest` returns `<index> <seconds>` entries in Kani summary order, for a credited
/// report whose harness `h<index>` holds `seconds[index]`.
fn ten_slowest(seconds: &[&str]) -> Vec<String> {
    let harnesses: Vec<String> = seconds
        .iter()
        .enumerate()
        .map(|(place, seconds)| {
            format!(r#""h{place:02}": {{"checks": 1, "covers": 1, "seconds": {seconds}}}"#)
        })
        .collect();
    let report = format!(
        r#"{{"credited": true, "harnesses": {{{}}}}}"#,
        harnesses.join(", ")
    );
    let scratch = Scratch::new("kani-ranking");
    let evidence = scratch.0.join("evidence");
    std::fs::create_dir(&evidence).expect("the evidence directory is made");
    std::fs::write(evidence.join("report.json"), report).expect("the report is written");
    let revision = |_: &[&OsStr]| {
        Ok(Ran {
            code: 0,
            stdout: "0123456789abcdef0123456789abcdef01234567\n".to_owned(),
            stderr: String::new(),
        })
    };
    let host = Host {
        top: &scratch.0,
        env: &|_| None,
        run: &revision,
    };
    let words = ["report", "kani", "evidence", "pr"].map(OsString::from);
    let printed = answer(&words, &host).expect("the summary prints");
    let listed = printed.lines().filter_map(|line| {
        let (name, counts) = line.strip_prefix("- h")?.split_once(':')?;
        let took = counts.strip_prefix(" 1 checks, 1 covers, ")?;
        Some(format!("{name} {}", took.strip_suffix(" s")?))
    });
    listed.collect()
}

/// The Kani summary ranks numeric `seconds` in descending order, followed by `NaN` harnesses in
/// report order.
#[test]
fn the_kani_ranking_places_nan_seconds_behind_every_number() {
    let one = [
        "98.9", "57.4", "3.0", "26.0", "NaN", "46.5", "36.7", "45.0", "98.7", "98.2", "94.1",
        "52.3", "67.7", "19.0", "18.3", "38.3", "16.0", "59.7", "87.1", "41.7", "7.7",
    ];
    assert_eq!(
        ten_slowest(&one),
        [
            "00 98.9", "08 98.7", "09 98.2", "10 94.1", "18 87.1", "12 67.7", "17 59.7", "01 57.4",
            "11 52.3", "05 46.5",
        ]
    );
    let most = [
        "98.9", "NaN", "NaN", "26.0", "NaN", "46.5", "NaN", "NaN", "98.7", "98.2", "NaN", "NaN",
        "67.7", "NaN", "NaN", "NaN", "NaN", "59.7", "NaN", "NaN", "7.7",
    ];
    assert_eq!(
        ten_slowest(&most),
        [
            "00 98.9", "08 98.7", "09 98.2", "12 67.7", "17 59.7", "05 46.5", "03 26.0", "20 7.7",
            "01 nan", "02 nan",
        ]
    );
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
    let environ: Environ = std::env::vars_os().collect();
    let ran = command(Path::new("."), &environ, &words).expect("the shell starts");
    assert_eq!((ran.code, ran.stdout.as_str()), (0, "1\n"));
}

/// For a program name without a `/`, `command` searches the supplied `PATH`, and the program
/// reads `HANDED_MARK` from the supplied environment. With this process's own environment,
/// `command` returns a `Stop` with code 1 for the same words.
#[test]
fn a_bare_name_starts_from_the_path_of_the_handed_environment_and_reads_its_variables() {
    let scratch = Scratch::new("handed-environment");
    script(
        &scratch.0.join("handed-probe"),
        "#!/bin/sh\nprintf '%s' \"$HANDED_MARK\"\n",
    );
    assert_eq!(std::env::var_os("HANDED_MARK"), None);
    let environ: Environ = vec![
        ("PATH".into(), scratch.0.clone().into_os_string()),
        ("HANDED_MARK".into(), "handed".into()),
    ];
    let words = [OsStr::new("handed-probe")];
    let ran = command(Path::new("."), &environ, &words).expect("the stand-in starts");
    assert_eq!((ran.code, ran.stdout.as_str()), (0, "handed"));
    let own: Environ = std::env::vars_os().collect();
    let missed = command(Path::new("."), &own, &words).err();
    let missed = missed.expect("this process's PATH holds no such program");
    assert!(
        missed.code == 1 && missed.stderr.starts_with("handed-probe cannot start: "),
        "{missed:?}"
    );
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
