//! The cases start the lane in the checkout under the stand-ins of [`Lane`], and each asserts the
//! exit and the evidence of a lane that fails ahead of the lock check behind the dispatch.

use std::path::Path;

use crate::pre_push_checks::push::top;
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
/// each row checks for exit 1, `DPDK metadata unavailable in <pkgconfig path>` and the line of
/// the tool's word `answer` in `evidence/failure.txt`, which names the lane's first query and its
/// exit status and holds the diagnostic behind them, and a `- red: ` entry in `summary.md`.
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
        let said = if diagnostic.is_empty() {
            String::new()
        } else {
            format!(": {diagnostic}")
        };
        let reason = format!(
            "{reason}: native-install: pkg-config --print-errors --exists libdpdk ended with \
             status 1 (row A1 of the table of an answer in crates/spdk-sys/native/answer.rs){said}"
        );
        assert_eq!(failure, format!("{reason}\n"));
        let summary = lane.read("summary.md");
        assert!(summary.contains("- red: "), "{diagnostic:?}: {summary}");
        let red = format!("- red: {reason}\n");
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
