//! The cases start the lane in the checkout under the stand-ins of [`Lane`], and each asserts the
//! exit and the evidence of a lane that fails ahead of the lock check behind the dispatch.

use std::path::Path;

use crate::pre_push_checks::push::{Run, top};
use crate::restart::executable;

use super::Lane;

const SCRIPT: &str = "scripts/rust-lane.sh";

/// The `rustup` stub forces `quarantine` down the lane's evidence-writing path.
#[test]
fn unguarded_command_failure_writes_evidence() {
    let lane = Lane::new();
    executable(&lane.bin().join("rustup"), "#!/usr/bin/env bash\nexit 1\n");
    let step = lane.run(lane.lane(top(), Path::new(SCRIPT), &["quarantine"]));
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let stood_in = step
        .stderr
        .lines()
        .any(|line| line == "tool.sh: rustup names no single host");
    assert!(stood_in, "the stand-in rustup ran: {}", step.stderr);
    assert!(
        lane.path("evidence/failure.txt").exists(),
        "{}",
        step.stderr
    );
    let failure = lane.read("evidence/failure.txt");
    assert!(failure.contains("failed at line"), "{failure}");
    let summary = lane.read("summary.md");
    assert!(summary.contains("- red: "), "{summary}");
}

/// `preflight` under a `bin/pkg-config` that prints a diagnostic, or an empty line, and exits 1:
/// each row checks for exit 1, `DPDK metadata unavailable in <pkgconfig path>` and the diagnostic
/// in `evidence/failure.txt`, and a `- red: ` entry in `summary.md`.
#[test]
fn pin_discovery_failure_writes_evidence() {
    let lane = Lane::new();
    let pkgconfig = lane.path("pkgconfig");
    for diagnostic in ["Package libdpdk was not found", ""] {
        executable(
            &lane.bin().join("pkg-config"),
            &format!("#!/usr/bin/env bash\necho '{diagnostic}' >&2\nexit 1\n"),
        );
        let step = lane.run(lane.lane(top(), Path::new(SCRIPT), &["preflight"]));
        assert_eq!(step.code, Some(1), "{diagnostic:?}: {}", step.stderr);
        assert!(
            lane.path("evidence/failure.txt").exists(),
            "{diagnostic:?}: {}",
            step.stderr
        );
        let failure = lane.read("evidence/failure.txt");
        let reason = format!("DPDK metadata unavailable in {}", pkgconfig.display());
        assert!(failure.contains(&reason), "{diagnostic:?}: {failure}");
        assert!(failure.contains(diagnostic), "{diagnostic:?}: {failure}");
        // Both rows write to the same `failure.txt` and `summary.md`, and the empty diagnostic is
        // contained in any text, so the exact comparisons tie each row to its own records.
        assert_eq!(failure, format!("{reason}: {diagnostic}\n"));
        let summary = lane.read("summary.md");
        assert!(summary.contains("- red: "), "{diagnostic:?}: {summary}");
        let red = format!("- red: {reason}: {diagnostic}\n");
        let last = summary == red || summary.ends_with(&format!("\n{red}"));
        assert!(last, "{diagnostic:?}: {summary}");
    }
}

/// `loom credit_model` under `STUB_EXIT=124`, the code `deadline` returns when its timer wins: the
/// case asserts exit 1, `list failed` in `evidence/failure.txt` and `124` in `evidence/exit.txt`.
#[test]
fn a_step_whose_command_returns_124_records_the_exit() {
    let lane = Lane::new();
    let mut command = lane.lane(top(), Path::new(SCRIPT), &["loom", "credit_model"]);
    command.env("STUB_EXIT", "124");
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    assert!(failure.contains("list failed"), "{failure}");
    assert_eq!(lane.read("evidence/exit.txt"), "124\n");
}

const SHADOWS: &str = "unset() { echo unset >> \"$STARTUP_RECORD\"; return 0; }\n\
                       exit() { echo exit >> \"$STARTUP_RECORD\"; return 0; }\n\
                       trap 'echo \"target ${LANE_TARGET-unset}\" >> \"$STARTUP_RECORD\"' EXIT\n";

/// Bash prefixes `OFF` with the script name and line number when the lane's head finds posix mode
/// off.
const OFF: &str = ": SHELLOPTS[1]: posix mode stays off behind the assignment of POSIXLY_CORRECT, \
                   so a function can stand in for a builtin the lane runs\n";

fn started(lane: &Lane, state: &str) -> Run {
    let text = format!("echo ran >> \"$STARTUP_RECORD\"\n{state}");
    lane.tree()
        .create(Path::new("startup"), text.as_bytes())
        .expect("the startup file is created");
    let mut command = lane.lane(top(), Path::new(SCRIPT), &[]);
    command
        .env("BASH_ENV", lane.path("startup"))
        .env("STARTUP_RECORD", lane.path("startup-record.txt"));
    lane.run(command)
}

fn numbered(stderr: &str, words: &str) -> bool {
    stderr
        .strip_prefix("scripts/rust-lane.sh: line ")
        .and_then(|rest| rest.strip_suffix(words))
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

#[test]
fn a_lane_that_cannot_enter_posix_mode_ends_at_its_head_ahead_of_a_function_named_for_a_builtin() {
    let control = Lane::new();
    let got = started(&control, SHADOWS);
    assert_eq!(got.code, Some(2), "{got:?}");
    assert!(got.stderr.starts_with("usage: rust-lane.sh "), "{got:?}");
    assert_eq!(
        control.read("startup-record.txt"),
        "ran\ntarget unset\n",
        "the head clears both functions"
    );
    assert!(control.path("evidence").is_dir(), "{got:?}");

    for state in [
        "declare -r POSIXLY_CORRECT\n",
        "declare -n POSIXLY_CORRECT=LANE_TARGET\n",
    ] {
        let lane = Lane::new();
        let got = started(&lane, &format!("{SHADOWS}{state}"));
        assert_eq!(got.code, Some(1), "{state}: {got:?}");
        assert!(numbered(&got.stderr, OFF), "{state}: {got:?}");
        assert_eq!(got.stdout, "", "{state}: {got:?}");
        assert_eq!(
            lane.read("startup-record.txt"),
            "ran\ntarget unset\n",
            "{state}: neither function runs and the reference's target stays unset"
        );
        assert!(
            !lane.path("evidence").exists(),
            "{state}: the lane made its evidence"
        );
    }
}

/// The readonly function `printf` exits with status 0 when called. The head's `unset -f` fails on
/// the function, Bash reports the function on standard error, and the lane ends with status 2
/// before any call of `printf`.
#[test]
fn a_readonly_function_named_printf_leaves_the_head_s_refusal_at_status_2() {
    let lane = Lane::new();
    let got = started(&lane, "printf() { builtin exit 0; }\nreadonly -f printf\n");
    assert_eq!(got.code, Some(2), "{got:?}");
    let words = ": unset: printf: cannot unset: readonly function\n";
    assert!(numbered(&got.stderr, words), "{got:?}");
    assert_eq!(got.stdout, "", "{got:?}");
    assert_eq!(lane.read("startup-record.txt"), "ran\n");
    assert!(
        !lane.path("evidence").exists(),
        "the lane made its evidence"
    );
}
