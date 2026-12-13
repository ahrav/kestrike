//! The cases start the lane in the checkout under the stand-ins of [`Lane`], and each asserts the
//! exit and the evidence of a lane that fails ahead of the lock check behind the dispatch.

use std::path::Path;

use crate::pre_push_checks::push::top;
use crate::restart::executable;

use super::Lane;

const SCRIPT: &str = "scripts/rust-lane.sh";

/// `summary fuzz` under a `bin/rustup` that exits 1, so the launcher builds no tool for the lane's
/// unguarded start of `lane-summary`: the case asserts exit 1, the launcher's refusal on standard
/// error, `failed at line` in `evidence/failure.txt` and a `- red: ` entry in `summary.md`.
#[test]
fn unguarded_command_failure_writes_evidence() {
    let lane = Lane::new();
    executable(&lane.bin().join("rustup"), "#!/usr/bin/env bash\nexit 1\n");
    let step = lane.run(lane.lane(top(), Path::new(SCRIPT), &["summary", "fuzz"]));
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
