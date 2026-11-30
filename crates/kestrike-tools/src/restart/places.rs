//! In each restarting unit test, a role runs only after its process claims the token for its start.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use super::claimed_line;
use super::token::{expect_child, unclaimed};
use crate::paths::tests::{Scratch, names_in};
use crate::process::{Interrupt, captured_within};

const LIMIT: Duration = Duration::from_secs(120);

struct Place {
    case: &'static str,
    start: &'static str,
    inputs: &'static [&'static str],
}

const fn place(case: &'static str, start: &'static str, inputs: &'static [&'static str]) -> Place {
    Place {
        case,
        start,
        inputs,
    }
}

const ROWS: &[Place] = &[
    place(
        "chaos_replay::tests::an_empty_scratch_parent_stops_the_replay_and_the_working_directory_gains_no_entry",
        "KESTRIKE_CHAOS_REPLAY_EMPTY_PARENT_ROLE",
        &["KESTRIKE_CHAOS_REPLAY_EMPTY_PARENT_UNDER"],
    ),
    place(
        "chaos_replay::tests::a_judge_reads_the_null_device_where_the_caller_s_standard_input_is_closed",
        "KESTRIKE_CHAOS_REPLAY_CLOSED_STDIN_ROLE",
        &[],
    ),
    place(
        "fis_controller::whole::tests::the_partial_file_has_mode_0644_and_keeps_it_at_the_name",
        "KESTRIKE_TOOLS_FIS_WHOLE_CHILD",
        &[],
    ),
    place(
        "fis_controller::whole::tests::a_relative_path_is_written_from_the_working_directory",
        "KESTRIKE_TOOLS_FIS_WHOLE_CHILD",
        &[],
    ),
    place(
        "fis_controller::whole::tests::a_write_past_the_file_size_limit_fails_with_efbig_and_leaves_the_previous_version",
        "KESTRIKE_TOOLS_FIS_WHOLE_CHILD",
        &[],
    ),
    place(
        "hook::tests::a_plan_holds_the_push_environment_and_debug_leaves_it_out",
        "KESTRIKE_HOOK_PLAN_ROLE",
        &[],
    ),
    place(
        "links::tests::a_start_under_an_auto_reaped_sigchld_is_refused_before_any_child",
        "KESTRIKE_LINKS_SIGCHLD_STARTED",
        &["KESTRIKE_LINKS_SIGCHLD_ROLE"],
    ),
    place(
        "process::tests::a_blocked_signal_is_recorded_once_the_mask_is_set_back",
        "KESTRIKE_PROCESS_BLOCKED_ROLE",
        &[],
    ),
    place(
        "tools::weaken_orderings::execute::tests::an_interrupted_command_leaves_no_process_behind",
        "KESTRIKE_WEAKEN_EXECUTE_STARTED",
        &["KESTRIKE_WEAKEN_EXECUTE_ROLE"],
    ),
    place(
        "tools::weaken_orderings::execute::tests::a_child_takes_sigxfsz_at_its_default_action",
        "KESTRIKE_WEAKEN_CHILD_FSIZE_STARTED",
        &["KESTRIKE_WEAKEN_CHILD_FSIZE_ROLE"],
    ),
    place(
        "tools::weaken_orderings::run::tests::a_plant_that_cannot_be_written_reads_as_a_changed_plant",
        "KESTRIKE_WEAKEN_PLANT_FSIZE_STARTED",
        &["KESTRIKE_WEAKEN_PLANT_FSIZE_ROLE"],
    ),
];

const ROLES: &[Place] = &[
    place(
        "gameday::judge::record_tests::empty_evidence_role",
        "KESTRIKE_TOOLS_GAMEDAY_EMPTY_EVIDENCE_STARTED",
        &["KESTRIKE_TOOLS_GAMEDAY_EMPTY_EVIDENCE_ROLE"],
    ),
    place(
        "gameday::judge::record_tests::umask_role",
        "KESTRIKE_TOOLS_GAMEDAY_UMASK_STARTED",
        &["KESTRIKE_TOOLS_GAMEDAY_UMASK_ROLE"],
    ),
    place(
        "measurement_frame::child::tests::role_of_the_isolated_cases",
        "KESTRIKE_MEASUREMENT_CHILD_STARTED",
        &["KESTRIKE_MEASUREMENT_CHILD_ROLE"],
    ),
    place(
        "hardware_host::custody::tests::descriptor_probe",
        "KESTRIKE_TOOLS_HARDWARE_HOST_PROBE_STARTED",
        &["KESTRIKE_TOOLS_HARDWARE_HOST_PROBE"],
    ),
];

struct Ran {
    output: Output,
    shown: String,
    left: Vec<String>,
}

impl Ran {
    fn passed(&self) -> String {
        let stdout = String::from_utf8_lossy(&self.output.stdout).into_owned();
        assert!(self.output.status.success(), "{}", self.shown);
        assert!(
            stdout.contains("test result: ok. 1 passed"),
            "{}",
            self.shown
        );
        assert_eq!(self.left, Vec::<String>::new(), "{}", self.shown);
        stdout
    }
}

fn ran(place: &Place, arguments: &[&str], named: &Path) -> Ran {
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args(arguments)
        .env(place.start, named)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for input in place.inputs {
        command.env(input, named);
    }
    let child = command.spawn().expect("the test executable starts");
    let output = match captured_within(child, LIMIT, &Interrupt::new()) {
        Ok(Ok(Some(output))) => output,
        other => panic!(
            "{} was not captured within {LIMIT:?}: {other:?}",
            place.case
        ),
    };
    let shown = format!(
        "{}: {}\n{}{}",
        place.case,
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ran {
        output,
        shown,
        left: names_in(named),
    }
}

/// A claim requires a token in the directory named by `place.start`.
#[test]
fn a_case_runs_its_own_rows_where_its_variables_name_a_directory_without_a_token() {
    for place in ROWS {
        let named = Scratch::new("no-token");
        let arguments = ["--exact", place.case, "--nocapture", "--test-threads=1"];
        let ran = ran(place, &arguments, &named.0);
        let stdout = ran.passed();
        assert!(stdout.contains(&claimed_line(place.start)), "{}", ran.shown);
    }
}

/// Control: with a token in the directory, the same run removes the token.
#[test]
fn a_role_runs_only_in_the_process_that_claims_the_token_of_its_start() {
    for place in ROLES {
        let arguments = ["--exact", place.case, "--test-threads=1"];
        let named = Scratch::new("no-token");
        ran(place, &arguments, &named.0).passed();
        let named = Scratch::new("token");
        expect_child(&named.0);
        let ran = ran(place, &arguments, &named.0);
        assert!(!unclaimed(&named.0), "{}", ran.shown);
    }
}
