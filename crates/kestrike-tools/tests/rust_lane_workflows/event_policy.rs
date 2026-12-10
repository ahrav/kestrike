//! The event matrix checks the gate's expected results and the workflow job conditions.

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::verify_receipts;

use super::workflow::{
    HARDWARE_WORKFLOW, WORKFLOW, job_keys, lane_calls, read, runner, steps, workflow_jobs,
    workflow_keys,
};
use super::{EVENTS, assert_in, assert_not_in, before, find_all, matched, number, sorted};

const HEAVY_EVENTS: &str =
    "github.event_name == 'schedule' || github.event_name == 'workflow_dispatch'";
const DISABLED_BARRIERS: &str = "false && (github.event_name != 'pull_request' || \
                                 github.event.pull_request.head.repo.full_name == github.repository)";

/// An empty results map makes the verifier report every expected result and refuse the run.
fn expected_results(event: &str) -> (Object, Object) {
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
    let Some(Value::Object(pending)) = report.remove("pending") else {
        panic!("{event}: the gate reports its pending jobs");
    };
    let skipped = Value::String("skipped".into());
    for (name, _) in pending.iter() {
        let name = name.to_str().expect("job name is UTF-8");
        assert_eq!(
            expected.get(name),
            Some(&skipped),
            "{event}: pending {name}"
        );
    }
    (expected, pending)
}

#[test]
fn the_event_matrix_selects_fast_jobs_always_and_heavy_jobs_on_schedule_and_dispatch() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    for event in EVENTS {
        let (expected, _) = expected_results(event);
        for (when, job, result, condition) in [
            ("pull_request", "workspace", "success", None),
            (
                "pull_request",
                "comment-policy",
                "success",
                Some(OWN_REPOSITORY),
            ),
            ("pull_request", "loom", "skipped", Some(HEAVY_EVENTS)),
            ("push", "barriers", "skipped", Some(DISABLED_BARRIERS)),
            ("push", "kani", "skipped", Some(HEAVY_EVENTS)),
            ("schedule", "rc11", "success", Some(OWN_REPOSITORY)),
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
                job_condition(jobs.get(job)),
                Ok(condition.map(str::to_owned)),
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
    let (expected, _) = expected_results("schedule");
    assert_eq!(
        dependencies,
        sorted(
            expected
                .iter()
                .map(|(name, _)| name.to_str().expect("job name is UTF-8"))
        ),
        "rust-gate needs each verifier job exactly once"
    );
    assert_job_if(
        gate,
        "always() && (github.event_name != 'pull_request' || !cancelled())",
        "rust-gate",
    );
    assert_in("RESULTS: ${{ toJSON(needs) }}", gate);
    assert_in("EVENT_ACTION: ${{ github.event.action }}", gate);
    assert_in(
        "--event \"$GITHUB_EVENT_NAME\"\n          --action \"$EVENT_ACTION\"",
        gate,
    );
}

const FORK: &str = "github.event_name == 'pull_request' && \
                    github.event.pull_request.head.repo.full_name != github.repository";
const OWN_REPOSITORY: &str = "github.event_name != 'pull_request' || \
                              github.event.pull_request.head.repo.full_name == github.repository";

const GATE: &str = "bash scripts/tool.sh verify-receipts gate --event \"$GITHUB_EVENT_NAME\" \
                    --action \"$EVENT_ACTION\"";

fn fork_refusal(gate: &str) -> Result<(), String> {
    let job = job_keys(gate)?;
    for key in ["continue-on-error", "defaults"] {
        if job.find(key).is_some() {
            return Err(format!("the gate job holds {key}"));
        }
    }
    let steps = steps(gate)?;
    let Some((refusal, later)) = steps.split_first() else {
        return Err("rust-gate holds no step".into());
    };
    if refusal.find("continue-on-error").is_some() {
        return Err("the refusal step holds continue-on-error".into());
    }
    if let Some(key) = refusal
        .names()
        .find(|key| !["name", "if", "run"].contains(key))
    {
        return Err(format!("the refusal step holds the key {key}"));
    }
    if refusal.find("if") != Some(FORK) {
        return Err("the first step is not the fork refusal".into());
    }
    if refusal.find("run") != Some("exit 1") {
        return Err("the refusal does not run exit 1".into());
    }
    let checkout = later
        .iter()
        .position(|step| {
            step.find("uses")
                .is_some_and(|uses| uses.starts_with("actions/checkout@"))
        })
        .ok_or("no checkout follows the refusal")?;
    let results = later[checkout + 1..]
        .iter()
        .find(|step| step.find("name") == Some("Every selected Rust lane succeeded"))
        .ok_or("no verifier step follows the checkout")?;
    if let Some(key) = results
        .names()
        .find(|key| !["name", "if", "env", "run"].contains(key))
    {
        return Err(format!("the verifier step holds the key {key}"));
    }
    if results.find("if") != Some(OWN_REPOSITORY) {
        return Err("the verifier step lacks the same-repository condition".into());
    }
    if results.find("run") != Some(GATE) {
        return Err("the verifier step does not run the gate".into());
    }
    let always = format!("always() && ({OWN_REPOSITORY})");
    for (index, step) in later.iter().enumerate() {
        if !step
            .find("if")
            .is_some_and(|found| found == OWN_REPOSITORY || found == always)
        {
            return Err(format!(
                "the step {} lacks the same-repository condition",
                index + 2
            ));
        }
    }
    Ok(())
}

fn workflow_defaults(workflow: &str) -> Result<(), String> {
    if workflow_keys(workflow)?.find("defaults").is_some() {
        return Err("the workflow holds defaults".into());
    }
    Ok(())
}

#[track_caller]
fn planted(gate: &str, from: &str, to: &str) -> String {
    assert_eq!(gate.matches(from).count(), 1, "{from:?} in {gate}");
    gate.replacen(from, to, 1)
}

#[test]
fn the_gate_refuses_a_fork_before_reading_the_checkout() {
    let workflow = read(WORKFLOW);
    assert_eq!(workflow_defaults(&workflow), Ok(()));
    let jobs = workflow_jobs(&workflow);
    assert_eq!(fork_refusal(jobs.get("rust-gate")), Ok(()));
}

#[test]
fn a_refusal_step_that_tolerates_its_failure_under_a_quoted_key_is_refused() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    let run = "        run: exit 1\n";
    for key in [
        "continue-on-error",
        "'continue-on-error'",
        "\"continue-on-error\"",
    ] {
        let tolerant = planted(gate, run, &format!("{run}        {key}: true\n"));
        assert_eq!(
            fork_refusal(&tolerant),
            Err("the refusal step holds continue-on-error".into()),
            "{key}"
        );
    }
    let flow = planted(
        gate,
        "      - name: Fork pull requests run no lanes\n",
        "      - {name: Fork pull requests run no lanes, continue-on-error: true}\n",
    );
    let refused = fork_refusal(&flow).expect_err("a flow mapping is a step of another form");
    assert!(refused.contains("holds a key of another form"), "{refused}");
    let timeout = "    runs-on: ubuntu-24.04\n";
    for key in ["continue-on-error", "'continue-on-error'"] {
        let tolerant = planted(gate, timeout, &format!("{timeout}    {key}: true\n"));
        assert_eq!(
            fork_refusal(&tolerant),
            Err("the gate job holds continue-on-error".into()),
            "{key}"
        );
    }
}

#[test]
fn a_conjunct_appended_to_the_refusal_s_or_the_verifier_s_condition_is_refused() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    for (behind, refusal) in [
        (
            "!= github.repository\n        run: exit 1\n",
            "the first step is not the fork refusal",
        ),
        (
            "== github.repository\n        env:\n",
            "the verifier step lacks the same-repository condition",
        ),
    ] {
        let (condition, next) = behind.split_once('\n').expect("two lines");
        let never = planted(
            gate,
            behind,
            &format!("{condition}\n          && false\n{next}"),
        );
        assert_eq!(fork_refusal(&never), Err(refusal.into()), "{behind:?}");
    }
}

#[test]
fn a_line_that_starts_with_a_hash_inside_a_folded_command_is_read_as_the_command_s_text() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    let command = "          bash scripts/tool.sh verify-receipts gate\n";
    let disabled = planted(gate, command, &format!("          # disabled\n{command}"));
    let read = steps(&disabled).expect("the planted job reads");
    let verifier = read
        .iter()
        .find(|step| step.find("name") == Some("Every selected Rust lane succeeded"))
        .expect("the verifier step stands");
    assert!(
        verifier
            .get("run")
            .starts_with("# disabled bash scripts/tool.sh verify-receipts gate "),
        "{:?}",
        verifier.get("run")
    );
    let folded = planted(
        gate,
        "        run: exit 1\n",
        "        run: >-\n          # disabled\n          exit 1\n",
    );
    assert_eq!(
        fork_refusal(&folded),
        Err("the refusal does not run exit 1".into())
    );
}

#[test]
fn a_folded_command_broken_by_an_empty_or_a_deeper_line_is_read_with_its_line_feed() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    for broken in [
        "          exit\n\n          1\n",
        "          exit\n            1\n",
    ] {
        let folded = planted(
            gate,
            "        run: exit 1\n",
            &format!("        run: >-\n{broken}"),
        );
        assert_eq!(
            fork_refusal(&folded),
            Err("the refusal does not run exit 1".into()),
            "{broken:?}"
        );
    }
    let whole = planted(
        gate,
        "        run: exit 1\n",
        "        run: >-\n          exit\n          1\n\n",
    );
    assert_eq!(fork_refusal(&whole), Ok(()));
}

#[test]
fn a_verifier_step_whose_command_is_not_the_gate_alone_is_refused() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    let command = "          bash scripts/tool.sh verify-receipts gate\n";
    let last = "          --action \"$EVENT_ACTION\"\n";
    for (from, to) in [
        (
            command,
            "          echo bash scripts/tool.sh verify-receipts gate\n".to_owned(),
        ),
        (
            command,
            "          : bash scripts/tool.sh verify-receipts gate\n".to_owned(),
        ),
        (command, format!("          # disabled\n{command}")),
        (command, format!("{command}\n")),
        (last, format!("{last}          || true\n")),
    ] {
        assert_eq!(
            fork_refusal(&planted(gate, from, &to)),
            Err("the verifier step does not run the gate".into()),
            "{to:?}"
        );
    }
}

#[test]
fn a_verifier_step_with_a_key_beside_its_four_is_refused() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    let last = "          --action \"$EVENT_ACTION\"\n";
    for (key, value) in [
        ("shell", "bash -n {0}"),
        ("continue-on-error", "true"),
        ("'continue-on-error'", "true"),
    ] {
        let tolerant = planted(gate, last, &format!("{last}        {key}: {value}\n"));
        assert_eq!(
            fork_refusal(&tolerant),
            Err(format!(
                "the verifier step holds the key {}",
                key.trim_matches('\'')
            )),
            "{key}"
        );
    }
}

#[test]
fn a_refusal_that_runs_under_another_shell_is_refused() {
    let workflow = read(WORKFLOW);
    let jobs = workflow_jobs(&workflow);
    let gate = jobs.get("rust-gate");
    let run = "        run: exit 1\n";
    for key in ["shell", "'shell'"] {
        let checked = planted(gate, run, &format!("{run}        {key}: bash -n {{0}}\n"));
        assert_eq!(
            fork_refusal(&checked),
            Err("the refusal step holds the key shell".into()),
            "{key}"
        );
    }
    let timeout = "    runs-on: ubuntu-24.04\n";
    let defaults = planted(
        gate,
        timeout,
        &format!("{timeout}    defaults:\n      run:\n        shell: bash -n {{0}}\n"),
    );
    assert_eq!(
        fork_refusal(&defaults),
        Err("the gate job holds defaults".into())
    );
    assert_eq!(workflow_defaults(&workflow), Ok(()));
    let top = planted(
        &workflow,
        "\njobs:\n",
        "\ndefaults:\n  run:\n    shell: bash -n {0}\n\njobs:\n",
    );
    assert_eq!(
        workflow_defaults(&top),
        Err("the workflow holds defaults".into())
    );
}

#[test]
fn a_step_behind_the_refusal_that_runs_on_a_fork_is_refused() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    let checkout = "      - uses: actions/checkout@";
    for condition in ["        if: always()\n", ""] {
        let early = planted(
            gate,
            checkout,
            &format!(
                "      - name: Early checkout\n{condition}        uses: actions/checkout@v4\n{checkout}"
            ),
        );
        assert_eq!(
            fork_refusal(&early),
            Err("the step 2 lacks the same-repository condition".into()),
            "{condition:?}"
        );
    }
    let guard = "          always() && (github.event_name != 'pull_request' ||\n";
    let (first, rest) = gate.split_once(guard).expect("the checkout is guarded");
    let unguarded =
        format!("{first}          always() || (github.event_name != 'pull_request' ||\n{rest}");
    assert_eq!(
        fork_refusal(&unguarded),
        Err("the step 2 lacks the same-repository condition".into())
    );
}

fn heavy_jobs(scheduled: &Object, pending: &Object, push: &Object) -> Result<Vec<String>, String> {
    let skipped = Value::String("skipped".into());
    let success = Value::String("success".into());
    let mut heavy = Vec::new();
    for (name, state) in scheduled.iter() {
        let name = name.to_str().expect("job name is UTF-8");
        if pending.get(name).is_some() || push.get(name) != Some(&skipped) {
            continue;
        }
        if state != &success {
            return Err(format!(
                "{name} is skipped on a push and is not pending, and the schedule expects {state:?}"
            ));
        }
        heavy.push(name.to_owned());
    }
    Ok(heavy)
}

#[test]
fn a_job_skipped_on_a_push_and_on_the_schedule_that_is_not_pending_is_refused() {
    let results = |rows: &[(&str, &str)]| {
        let mut results = Object::new();
        for (name, state) in rows {
            results.insert(*name, Value::String((*state).into()));
        }
        results
    };
    let push = results(&[
        ("fast", "success"),
        ("heavy", "skipped"),
        ("held", "skipped"),
    ]);
    let pending = results(&[("held", "skipped")]);
    let scheduled = results(&[
        ("fast", "success"),
        ("heavy", "success"),
        ("held", "skipped"),
    ]);
    assert_eq!(
        heavy_jobs(&scheduled, &pending, &push),
        Ok(vec!["heavy".to_owned()])
    );
    let dropped = results(&[
        ("fast", "success"),
        ("heavy", "skipped"),
        ("held", "skipped"),
    ]);
    let refused = heavy_jobs(&dropped, &pending, &push).expect_err("the schedule skips heavy");
    assert!(
        refused.starts_with("heavy is skipped on a push"),
        "{refused}"
    );
}

#[test]
fn fast_dependencies_precede_heavy_lanes() {
    let hardware_workflow = read(HARDWARE_WORKFLOW);
    let jobs = workflow_jobs(&read(WORKFLOW)).union(workflow_jobs(&hardware_workflow));
    let early = "[comment-policy, lane-script, rust-format]";
    let after_workspace = "[preflight, workspace]";
    for (name, needs) in [
        ("comment-policy", None),
        ("lane-script", None),
        ("rust-format", None),
        ("rc11", Some(early)),
        ("preflight", None),
        ("workspace", Some("preflight")),
        ("campaigns", Some(after_workspace)),
        ("search", Some(after_workspace)),
        ("fuzz-smoke", Some("preflight")),
        ("fis-controller", Some("workspace")),
        ("quarantine", Some("preflight")),
    ] {
        assert_eq!(
            find_all(r"(?m)^    needs: (.+)$", jobs.get(name)),
            needs.as_slice(),
            "{name} dependencies"
        );
    }
    let (scheduled, pending) = expected_results("schedule");
    let (push, _) = expected_results("push");
    for (name, _) in pending.iter() {
        let name = name.to_str().expect("job name is UTF-8");
        let body = jobs.get(name);
        if name == "barriers" {
            assert_job_if(body, DISABLED_BARRIERS, name);
            assert_eq!(find_all(r"(?m)^    needs: (.+)$", body), [early]);
        } else {
            assert_job_if(body, PENDING_EVENTS, name);
            assert_eq!(find_all(r"(?m)^    needs: (.+)$", body), [after_workspace]);
        }
    }
    let heavy = heavy_jobs(&scheduled, &pending, &push).expect("the schedule runs each heavy job");
    assert!(heavy.iter().any(|name| name == "loom"), "{heavy:?}");
    for name in &heavy {
        let body = jobs.get(runner(name));
        assert_job_if(body, HEAVY_EVENTS, name);
        let needs = find_all(r"(?m)^    needs: (.+)$", body);
        assert!(
            matches!(needs.as_slice(), ["workspace" | "[preflight, workspace]"]),
            "{name} follows workspace: {needs:?}"
        );
    }
    for name in ["quarantine", "fis-controller"] {
        assert_job_if(jobs.get(name), HEAVY_EVENTS, name);
    }
    let loom = jobs.get("loom");
    assert_eq!(find_all(r"(?m)^    needs: (.+)$", loom), [after_workspace]);
    assert_in("fromJSON(needs.preflight.outputs.loom-modules)", loom);
    assert_in("      max-parallel: 2\n", loom);
    for name in ["genmc", "kani"] {
        assert_in(
            "github.event_name == 'schedule' && 'scheduled' || 'pr'",
            jobs.get(name),
        );
    }

    let triggers = before(&hardware_workflow, "\npermissions:");
    assert_eq!(
        triggers
            .split_once("\non:\n")
            .expect("hardware has triggers")
            .1,
        "  workflow_run:\n    workflows: [agent-checks]\n    types: [completed]\n",
        "hardware starts from a completed agent-checks run"
    );
    assert_not_in("pull_request", triggers);
    let gate = jobs.get("gate");
    assert_job_if(gate, HARDWARE_GATE_EVENTS, "hardware gate");
    assert_in(
        "RUN_ATTEMPT: ${{ github.event.workflow_run.run_attempt }}",
        gate,
    );
    #[cfg(target_os = "linux")]
    hardware_admission_rows(gate);

    let hardware = jobs.get("hardware");
    let fis = jobs.get("fis");
    let admitted_sha = "ref: ${{ github.event.workflow_run.head_sha }}";
    assert_eq!(admitted_jobs(hardware, fis), Ok(()));
    assert_in(admitted_sha, hardware);
    assert_not_in("needs: [preflight, workspace]", hardware);
    assert_in("fis-admitted: ${{ steps.jobs.outputs.fis-admitted }}", gate);
    assert_not_in("needs.hardware", fis);
    assert_in(admitted_sha, fis);
    assert_in(
        r#"re.search(r"(?m)^  fis\) ", lane) is not None and re.search(r"(?m)^  fis:$", text) is None"#,
        fis,
    );
    assert_eq!(
        fis.matches("if: steps.revision.outputs.split == 'true'")
            .count(),
        2
    );
    assert_in(
        "if: always() && steps.revision.outputs.split == 'true'",
        fis,
    );
    hardware_deadline_covers_close(hardware);
}

const PENDING_EVENTS: &str =
    "false && (github.event_name == 'schedule' || github.event_name == 'workflow_dispatch')";
const HARDWARE_GATE_EVENTS: &str = "(github.event.workflow_run.event == 'schedule' || \
                                    github.event.workflow_run.event == 'workflow_dispatch') && \
                                    github.event.workflow_run.conclusion != 'cancelled'";

fn admitted_jobs(hardware: &str, fis: &str) -> Result<(), String> {
    let runs_on = |body: &str, output: &str| {
        Ok::<bool, String>(
            job_keys(body)?.find("needs") == Some("gate")
                && job_condition(body)? == Some(format!("needs.gate.outputs.{output} == 'true'")),
        )
    };
    if !runs_on(hardware, "admitted")? {
        return Err("the hardware job does not run on the gate's admission alone".into());
    }
    if !runs_on(fis, "fis-admitted")? {
        return Err("the FIS job does not run on the gate's FIS admission alone".into());
    }
    Ok(())
}

#[test]
fn a_conjunct_behind_the_hardware_or_the_fis_job_s_admission_is_refused() {
    let jobs = workflow_jobs(&read(HARDWARE_WORKFLOW));
    let (hardware, fis) = (jobs.get("hardware"), jobs.get("fis"));
    assert_eq!(admitted_jobs(hardware, fis), Ok(()));
    let admitted = "    if: needs.gate.outputs.admitted == 'true'\n";
    let never = planted(hardware, admitted, &format!("{admitted}      && false\n"));
    assert_eq!(
        admitted_jobs(&never, fis),
        Err("the hardware job does not run on the gate's admission alone".into())
    );
    let admitted = "    if: needs.gate.outputs.fis-admitted == 'true'\n";
    let never = planted(fis, admitted, &format!("{admitted}      && false\n"));
    assert_eq!(
        admitted_jobs(hardware, &never),
        Err("the FIS job does not run on the gate's FIS admission alone".into())
    );
}

fn job_condition(body: &str) -> Result<Option<String>, String> {
    Ok(job_keys(body)?.find("if").map(str::to_owned))
}

#[test]
fn a_continuation_of_a_job_s_condition_is_read_at_any_depth_and_behind_an_empty_line() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let loom = jobs.get("loom");
    let last = "      github.event_name == 'workflow_dispatch'\n";
    let heavy = job_condition(loom).expect("the job reads");
    for behind in ["        && false\n", "\n      && false\n"] {
        let never = planted(loom, last, &format!("{last}{behind}"));
        assert_ne!(job_condition(&never), Ok(heavy.clone()), "{behind:?}");
    }
    let gate = jobs.get("rust-gate");
    let plain = "    if: always() && (github.event_name != 'pull_request' || !cancelled())\n";
    let never = planted(gate, plain, &format!("{plain}      && false\n"));
    assert_ne!(job_condition(&never), job_condition(gate));
}

#[track_caller]
fn assert_job_if(body: &str, condition: &str, name: &str) {
    assert_eq!(
        job_condition(body),
        Ok(Some(condition.to_owned())),
        "{name} job condition"
    );
}

#[cfg(target_os = "linux")]
fn hardware_admission_rows(gate: &str) {
    use std::{path::Path, time::Duration};

    use crate::{pre_push_checks::push::which, rust_lane::Lane};

    let python = which("python3");
    let (_, tail) = gate
        .split_once("python3 - <<'PY'\n")
        .expect("hardware gate has an admission program");
    let (body, _) = tail
        .split_once("\n          PY\n")
        .expect("the admission program has a closing delimiter");
    let script = body
        .lines()
        .map(|line| {
            if line.trim().is_empty() {
                ""
            } else {
                line.strip_prefix("          ")
                    .expect("the admission program is indented")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    let first = Some(("success", 1_u64));
    let retry = Some(("success", 2));
    let failed = Some(("failure", 1));
    let skipped = Some(("skipped", 1));
    for (states, attempt, admitted) in [
        ([first, first, first, first], 1, "true true"),
        ([first, first, retry, retry], 2, "true true"),
        ([first, first, first, retry], 2, "false true"),
        ([first, first, first, failed], 1, "true false"),
        ([first, first, first, None], 1, "true false"),
        ([first, first, first, first], 2, "false false"),
        ([first, first, failed, first], 1, "false false"),
        ([first, failed, skipped, None], 1, "false false"),
        ([first, first, None, None], 1, "false false"),
        ([failed, first, first, first], 1, "false false"),
        ([None, first, first, first], 1, "false false"),
        ([None, None, None, None], 1, "false false"),
    ] {
        let jobs = ["comment-policy", "preflight", "workspace", "fis-controller"]
            .into_iter()
            .zip(states)
            .filter_map(|(name, state)| {
                let (conclusion, run_attempt) = state?;
                let mut job = Object::new();
                job.insert("name", Value::String(name.into()));
                job.insert("conclusion", Value::String(conclusion.into()));
                job.insert("run_attempt", Value::Integer(run_attempt.into()));
                Some(Value::Object(job))
            })
            .collect();
        let mut fixture = Object::new();
        fixture.insert("jobs", Value::Array(jobs));
        let lane = Lane::new();
        lane.tree()
            .create(
                Path::new("jobs.json"),
                json::text(&Value::Object(fixture)).as_bytes(),
            )
            .expect("write an exclusive admission fixture");
        let mut command = lane.command(&python);
        command
            .args(["-I", "-B", "-c", &script])
            .current_dir(lane.dir())
            .env("RUN_ATTEMPT", attempt.to_string());
        let result = lane.run_within(command, Duration::from_secs(10));
        assert_eq!(
            (result.code, result.stdout.trim()),
            (Some(0), admitted),
            "attempt {attempt}, jobs {states:?}: {}",
            result.stderr
        );
    }
}

fn hardware_deadline_covers_close(hardware: &str) {
    use kestrike_tools::hardware_lane::{CONTROLLER_SECONDS, STOP_SECONDS, check_manifest};

    let manifest = json::parse_unique(&read("scripts/hardware-profiles.json"))
        .expect("the hardware profiles are JSON with unique keys");
    check_manifest(&manifest).expect("the hardware manifest has valid profiles and grace periods");
    let profiles = object_member(&manifest, "profiles");
    let longest = profiles
        .iter()
        .flat_map(|(_, profile)| {
            object_member(profile, "roles")
                .iter()
                .flat_map(|(_, role)| {
                    let Value::Object(role) = role else {
                        panic!("hardware role is an object");
                    };
                    let Some(Value::Array(cases)) = role.get("cases") else {
                        panic!("hardware role has cases");
                    };
                    cases.iter().map(|case| {
                        let Value::Object(case) = case else {
                            panic!("hardware case is an object");
                        };
                        let grace = case.get("grace").expect("hardware case has a grace period");
                        json::text(grace)
                            .parse::<f64>()
                            .expect("hardware grace is numeric")
                    })
                })
        })
        .max_by(f64::total_cmp)
        .expect("at least one hardware case declares a grace period");
    let deadline = matched(
        r"--kill-after=(\d+)s (\d+)m\s+bash scripts/rust-lane\.sh hardware",
        hardware,
    );
    let kill_grace: f64 = deadline[1].parse().expect("hardware kill grace is numeric");
    let close_seconds = longest + STOP_SECONDS + CONTROLLER_SECONDS + 20.0;
    assert!(
        kill_grace >= close_seconds,
        "hardware kill grace {kill_grace} s covers {close_seconds} s of close work"
    );
    let limit = matched(r"(?m)^    timeout-minutes: (\d+)$", hardware);
    assert!(
        number(&deadline[2]) * 60 + number(&deadline[1]) <= number(&limit[1]) * 60,
        "hardware budget and kill grace fit in its job timeout"
    );
}

fn object_member<'a>(value: &'a Value, name: &str) -> &'a Object {
    match value {
        Value::Object(row) => match row.get(name) {
            Some(Value::Object(member)) => member,
            _ => panic!("{name} is an object"),
        },
        _ => panic!("the parent of {name} is an object"),
    }
}

#[test]
fn nightly_verus_preserves_proof_deadlines_and_evidence() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let body = jobs.get("verus");
    assert_eq!(find_all(r"(?m)^    needs: (.+)$", body), ["workspace"]);
    assert_eq!(find_all(r"(?m)^    timeout-minutes: (.+)$", body), ["60"]);
    assert_eq!(
        lane_calls(body).collect::<Vec<_>>(),
        ["toolchains", "verus", "summary"]
    );
    assert_eq!(
        find_all(r"(--kill-after=\d+s \d+m)\b", body),
        ["--kill-after=60s 10m", "--kill-after=60s 40m"],
        "Verus toolchain and proof deadlines"
    );
    assert_in(
        "bash scripts/tool.sh verify-receipts credit --job verus",
        body,
    );
    assert_in("--receipt evidence/receipt.json --evidence evidence", body);
    assert_eq!(body.matches("if: always()").count(), 3);
    assert_in("evidence-verus-${{ github.run_id", body);
    assert_in("if-no-files-found: error", body);
    assert_not_in("continue-on-error", body);
}

/// `aggregate` is one JSON object of the verifier's lanes, built once for the test process from the
/// tool's library on the checkout. Its member `events` holds, for each event of [`EVENTS`], the
/// jobs the gate expects to succeed as `selected` and the keys of `lane_domains` over the declared
/// inventory as `lanes`. Its member `loom` holds the inventory's Loom modules.
#[cfg(target_os = "linux")]
fn aggregate() -> &'static Value {
    use std::sync::OnceLock;

    use kestrike_tools::selector;
    use kestrike_tools::verify_receipts::{declared_lanes, lane_domains, read_json};

    use crate::pre_push_checks::push::top;

    static LANES: OnceLock<Value> = OnceLock::new();
    LANES.get_or_init(|| {
        let top = top();
        let inventory = top.join(selector::INVENTORY);
        let committed = read_json(&inventory).expect("the committed inventory reads");
        let qualified: Vec<_> = declared_lanes(&committed, true)
            .expect("the inventory declares its qualified lanes")
            .into_iter()
            .cloned()
            .collect();
        let declared = selector::load_inventory(
            &inventory,
            &top.join(selector::REGISTRY),
            &top.join(selector::CATALOG),
        )
        .expect("the declared inventory loads");
        let succeeds = Value::String("success".into());
        let mut events = Object::new();
        for event in EVENTS {
            let (expected, _) = expected_results(event);
            let selected = expected
                .iter()
                .filter(|(_, result)| *result == succeeds)
                .map(|(job, _)| Value::String(job.clone()))
                .collect();
            let lanes = lane_domains(event, top, &qualified, &declared)
                .unwrap_or_else(|fault| panic!("{event}: {fault}"))
                .into_keys()
                .map(|(job, module)| {
                    Value::Array(vec![
                        Value::String(job),
                        module.map_or(Value::Null, Value::String),
                    ])
                })
                .collect();
            let mut row = Object::new();
            row.insert("selected", Value::Array(selected));
            row.insert("lanes", Value::Array(lanes));
            events.insert(event, Value::Object(row));
        }
        let Some(Value::Object(loom)) = (match &declared {
            Value::Object(inventory) => inventory.get("loom"),
            _ => None,
        }) else {
            panic!("the declared inventory holds its Loom modules");
        };
        let modules = loom
            .iter()
            .map(|(module, _)| Value::String(module.clone()))
            .collect();
        let mut whole = Object::new();
        whole.insert("events", Value::Object(events));
        whole.insert("loom", Value::Array(modules));
        Value::Object(whole)
    })
}

#[cfg(target_os = "linux")]
fn texts<'a>(value: Option<&'a Value>, name: &str) -> Result<Vec<&'a str>, String> {
    let Some(Value::Array(items)) = value else {
        return Err(format!("{name} is an array"));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => text
                .to_str()
                .ok_or_else(|| format!("{name} holds a text that is no UTF-8")),
            _ => Err(format!("{name} holds texts: {item:?}")),
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn lane_key(key: &Value) -> Option<(&str, Option<&str>)> {
    let Value::Array(pair) = key else {
        return None;
    };
    match pair.as_slice() {
        [Value::String(job), Value::Null] => Some((job.to_str()?, None)),
        [Value::String(job), Value::String(module)] => {
            Some((job.to_str()?, Some(module.to_str()?)))
        }
        _ => None,
    }
}

/// For each event of [`EVENTS`], the lanes `workflow` selects equal the lanes `aggregate` requires.
///
/// A lane of the workflow is a selected job with a credit step, or the barrier job, whose scan report
/// stands in for its receipt. The Loom job gives one lane for each module. A job whose environment picks
/// a profile by the event gives the lane of that profile.
///
/// # Errors
///
/// `lanes_agree` reports the first mismatched event and the lanes unique to each side. It also reports
/// a malformed member of `aggregate`, an empty Loom inventory, and a workflow profile choice it cannot
/// parse.
#[cfg(target_os = "linux")]
fn lanes_agree(workflow: &str, aggregate: &Value) -> Result<(), String> {
    use std::collections::BTreeSet;

    use super::compiled;

    let Value::Object(whole) = aggregate else {
        return Err("the verifier's lanes are one object".into());
    };
    let Some(Value::Object(events)) = whole.get("events") else {
        return Err("events is an object".into());
    };
    if events.len() != EVENTS.len() {
        return Err(format!("the verifier holds {} events", events.len()));
    }
    let modules = texts(whole.get("loom"), "loom")?;
    if modules.is_empty() {
        return Err("the inventory declares no Loom module".into());
    }
    let jobs = workflow_jobs(workflow);
    let choice = compiled(
        r"_PROFILE: >-\n\s+\$\{\{ github\.event_name == '(\w+)' && '(\w+)' \|\| '(\w+)' \}\}",
    );
    for event in EVENTS {
        let Some(Value::Object(row)) = events.get(event) else {
            return Err(format!("{event}: the verifier holds no row"));
        };
        let mut selected = BTreeSet::new();
        for job in texts(row.get("selected"), "selected")? {
            let body = jobs.get(job);
            let credit = format!("verify-receipts credit --job {job}");
            if job != "barriers" && !body.contains(&credit) {
                continue;
            }
            if job == "loom" {
                selected.extend(modules.iter().map(|module| (job, Some(*module))));
            } else if body.contains("_PROFILE: >-") {
                let Some(picked) = choice.captures(body) else {
                    return Err(format!("{job}: the profile is no choice by the event"));
                };
                let (_, [when, chosen, otherwise]) = picked.extract();
                selected.insert((job, Some(if event == when { chosen } else { otherwise })));
            } else {
                selected.insert((job, None));
            }
        }
        let Some(Value::Array(lanes)) = row.get("lanes") else {
            return Err(format!("{event}: lanes is an array"));
        };
        let mut required = BTreeSet::new();
        for key in lanes {
            match lane_key(key) {
                Some(lane) if required.insert(lane) => {}
                _ => {
                    return Err(format!(
                        "{event}: a lane's key is a job with a module or null, once: {key:?}"
                    ));
                }
            }
        }
        if selected != required {
            return Err(format!(
                "{event}: the workflow alone selects {:?} and the aggregate alone requires {:?}",
                selected.difference(&required).collect::<Vec<_>>(),
                required.difference(&selected).collect::<Vec<_>>()
            ));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn the_aggregate_requires_exactly_the_lanes_and_profiles_the_workflow_selects() {
    assert_eq!(lanes_agree(&read(WORKFLOW), aggregate()), Ok(()));
}

#[cfg(target_os = "linux")]
#[test]
fn a_lane_that_the_workflow_or_the_aggregate_holds_alone_is_refused() {
    let workflow = read(WORKFLOW);
    let credited = planted(
        &workflow,
        "\n  rust-format:\n",
        "\n  rust-format:\n    # verify-receipts credit --job rust-format\n",
    );
    assert_eq!(
        lanes_agree(&credited, aggregate()),
        Err(
            "pull_request: the workflow alone selects [(\"rust-format\", None)] and the aggregate \
             alone requires []"
                .to_owned()
        )
    );
    let uncredited = planted(
        &workflow,
        "verify-receipts credit --job miri ",
        "verify-receipts judge --job miri ",
    );
    assert_eq!(
        lanes_agree(&uncredited, aggregate()),
        Err(
            "schedule: the workflow alone selects [] and the aggregate alone requires \
             [(\"miri\", None)]"
                .to_owned()
        )
    );
    let scheduled = "${{ github.event_name == 'schedule' && 'scheduled' || 'pr' }}";
    let pushed = "${{ github.event_name == 'push' && 'scheduled' || 'pr' }}";
    let kani = planted(
        &workflow,
        &format!("      KANI_PROFILE: >-\n        {scheduled}"),
        &format!("      KANI_PROFILE: >-\n        {pushed}"),
    );
    assert_eq!(
        lanes_agree(&kani, aggregate()),
        Err(
            "schedule: the workflow alone selects [(\"kani\", Some(\"pr\"))] and the aggregate \
             alone requires [(\"kani\", Some(\"scheduled\"))]"
                .to_owned()
        )
    );
}
