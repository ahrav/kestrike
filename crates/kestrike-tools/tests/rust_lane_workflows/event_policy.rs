//! The event matrix checks the gate's expected results and the workflow job conditions.

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::verify_receipts;

use super::workflow::{WORKFLOW, read, run_values, workflow_jobs};
use super::{EVENTS, assert_in, find_all, sorted};

const SAME_REPOSITORY: &str = "    if: >-\n      github.event_name != 'pull_request' ||\n      \
                               github.event.pull_request.head.repo.full_name == github.repository";
const HEAVY_EVENTS: &str = "    if: >-\n      github.event_name == 'schedule' ||\n      \
                            github.event_name == 'workflow_dispatch'";
const DISABLED_BARRIERS: &str = "    if: >-\n      false && (github.event_name != 'pull_request' ||\n      \
                                 github.event.pull_request.head.repo.full_name == github.repository)";

/// An empty results map makes the verifier report every expected result and refuse the run.
fn expected_results(event: &str) -> Object {
    let action = if event == "pull_request" {
        "opened"
    } else {
        ""
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let status = verify_receipts::run(
        &["gate", "--event", event, "--action", action].map(Into::into),
        Some(b"{}"),
        &mut out,
        &mut err,
    );
    assert_eq!(status, 1, "{event}: {}", String::from_utf8_lossy(&err));
    let out = std::str::from_utf8(&out).expect("the gate report is UTF-8");
    let Ok(Value::Object(mut report)) = json::parse_unique(out) else {
        panic!("{event}: the gate reports a JSON object with unique fields");
    };
    let Some(Value::Object(expected)) = report.remove("expected") else {
        panic!("{event}: the gate reports the expected job results");
    };
    expected
}

#[test]
fn the_event_matrix_selects_fast_jobs_always_and_heavy_jobs_on_schedule_and_dispatch() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    for event in EVENTS {
        let expected = expected_results(event);
        for (when, job, result, condition) in [
            ("pull_request", "workspace", "success", None),
            (
                "pull_request",
                "comment-policy",
                "success",
                Some(SAME_REPOSITORY),
            ),
            ("pull_request", "loom", "skipped", Some(HEAVY_EVENTS)),
            ("push", "barriers", "skipped", Some(DISABLED_BARRIERS)),
            ("push", "kani", "skipped", Some(HEAVY_EVENTS)),
            ("schedule", "rc11", "success", Some(SAME_REPOSITORY)),
            ("schedule", "loom", "success", Some(HEAVY_EVENTS)),
            ("workflow_dispatch", "fuzz", "success", Some(HEAVY_EVENTS)),
        ] {
            if event != when {
                continue;
            }
            assert_eq!(
                expected.get(job),
                Some(&Value::String(result.into())),
                "{event}: {job}"
            );
            assert_eq!(
                find_all(r"(?m)^(    if: .+(?:\n      \S[^\n]*)*)$", jobs.get(job)),
                condition.as_slice(),
                "{event}: {job} job condition"
            );
        }
    }
}

#[test]
fn gate_uses_all_named_dependencies_and_preserves_quarantine_exclusion() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    let fields = find_all(r"(?m)^    needs: (.+)$", gate);
    let [needs] = fields.as_slice() else {
        panic!("rust-gate has one needs field: {fields:?}");
    };
    let needs = needs
        .strip_prefix('[')
        .and_then(|needs| needs.strip_suffix(']'))
        .expect("rust-gate has an inline needs list");
    let dependencies = sorted(needs.split(", "));
    assert!(
        !dependencies.contains(&"quarantine"),
        "quarantine stays outside the gate"
    );
    let expected = expected_results("schedule");
    assert_eq!(
        dependencies,
        sorted(
            expected
                .iter()
                .map(|(name, _)| name.to_str().expect("job name is UTF-8"))
        ),
        "rust-gate needs each verifier job exactly once"
    );
    assert_eq!(
        find_all(r"(?m)^    if: (.+)$", gate),
        ["always() && (github.event_name != 'pull_request' || !cancelled())"]
    );
    assert_in("RESULTS: ${{ toJSON(needs) }}", gate);
    assert_in("EVENT_ACTION: ${{ github.event.action }}", gate);
    assert_in(
        "--event \"$GITHUB_EVENT_NAME\"\n          --action \"$EVENT_ACTION\"",
        gate,
    );
}

#[test]
fn the_gate_refuses_a_fork_before_reading_the_checkout() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let steps: Vec<_> = jobs.get("rust-gate").split("\n      - ").collect();
    let [_, refusal, checkout, results, ..] = steps.as_slice() else {
        panic!("rust-gate has refusal, checkout and results steps");
    };
    assert!(
        checkout.starts_with("uses: actions/checkout@"),
        "checkout follows the refusal"
    );
    assert_in(
        "        if: >-\n          github.event_name == 'pull_request' &&\n          github.event.pull_request.head.repo.full_name != github.repository\n",
        refusal,
    );
    assert_eq!(
        run_values(refusal),
        ["exit 1"],
        "the gate refuses the fork before checkout"
    );
    assert!(results.starts_with("name: Every selected Rust lane succeeded\n"));
    assert_in(
        "        if: >-\n          github.event_name != 'pull_request' ||\n          github.event.pull_request.head.repo.full_name == github.repository\n",
        results,
    );
    assert_in("python3 scripts/verify-receipts.py gate", results);
}
