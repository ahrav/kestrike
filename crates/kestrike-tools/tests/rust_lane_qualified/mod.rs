//! Each qualified lane writes its Cargo logs and evidence under its own fixture root.

#![cfg(target_os = "linux")]

mod fixture;

use std::collections::BTreeSet;

use kestrike_tools::json::Value;

use self::fixture::{Fixture, Output};
use crate::rust_lane::cancel::cancel;
use crate::rust_lane::receipt::{credit, items, member, parsed, string, words};
use crate::rust_lane_workflows::workflow::{HARDWARE_WORKFLOW, WORKFLOW, lane_commands, read};

const LANES: [&str; 4] = ["long-run", "campaigns", "search", "search-nightly"];

fn refusals(result: &Value) -> BTreeSet<String> {
    items(member(result, "refusals"))
        .iter()
        .map(|row| string(member(row, "code")))
        .collect()
}

#[test]
fn each_qualified_lane_credits_only_its_rows_passed_by_exact_id() {
    for job in LANES {
        let fixture = Fixture::new(job);
        let lane = &fixture.lane;
        let selection = &fixture.selection;
        let (step, credit) = fixture.run(Output::Passing, 0);
        assert_eq!(step.code, Some(0), "{job}: {step:?}");
        assert_eq!(
            member(&credit, "code"),
            &Value::Integer(0_u64.into()),
            "{job}: {credit:?}"
        );
        assert!(
            items(member(&credit, "refusals")).is_empty(),
            "{job}: {credit:?}"
        );
        assert_eq!(
            member(&credit, "executions"),
            &Value::Integer(selection.len().into()),
            "{job}: {credit:?}"
        );
        assert_eq!(
            words(member(&credit, "obligations")),
            fixture.obligations(),
            "{job}"
        );
        let calls = lane.read("cargo-calls.txt");
        let exact: Vec<_> = calls
            .lines()
            .filter(|call| call.contains(" --exact "))
            .collect();
        assert_eq!(exact.len(), 1, "{job}: {calls}");
        let command = fixture.command();
        let expected = format!(
            "+1.99.0 test --locked -p kestrike {command} {}",
            selection.join(" ")
        );
        assert!(exact[0].ends_with(&expected), "{job}: {exact:?}");
        assert!(
            calls.lines().all(|call| call.starts_with("encoded unset ")),
            "{job}: {calls}"
        );
        let dumped = lane.read("cargo-env.txt");
        for line in [
            "CARGO_PROFILE_DEV_OPT_LEVEL=1",
            "CARGO_PROFILE_DEV_DEBUG=line-tables-only",
        ] {
            assert!(
                dumped.lines().any(|found| found == line),
                "{job}: missing {line}"
            );
        }
        assert!(
            lane.read("evidence/pins.txt")
                .contains("SPDK 25.5.1 at spdk-commit"),
            "{job}"
        );
        assert!(
            lane.read("evidence/replay.txt")
                .contains(&format!("{command} {}", selection[0])),
            "{job}"
        );
        let receipt = parsed(&lane.read("evidence/receipt.json"));
        assert_eq!(string(member(&receipt, "completion")), "completed", "{job}");
        let mut sorted = selection.clone();
        sorted.sort_unstable();
        assert_eq!(words(member(&receipt, "executed")), sorted, "{job}");
        let selected = member(&receipt, "selection");
        assert_eq!(string(member(selected, "cfg")), "qualified", "{job}");
        assert_eq!(string(member(selected, "module")), job);
        let summary = fixture.summary();
        assert!(
            summary.contains(&format!("### {}: selection credited", fixture.title())),
            "{job}: {summary}"
        );
        let n = selection.len();
        let side = if matches!(job, "long-run" | "search-nightly") {
            "among the ignored cases of"
        } else {
            "in"
        };
        assert!(
            summary.contains(&format!(
                "- {n} of {n} selected cases executed by exact ID {side} "
            )),
            "{job}: {summary}"
        );
        let report = parsed(&lane.read("evidence/report.json"));
        for row in items(member(&report, "rows")) {
            let (id, kind) = (string(member(row, "id")), string(member(row, "kind")));
            assert!(
                summary.contains(&format!("- row {id} ({kind}): credited")),
                "{job}: {summary}"
            );
        }
        if job == "long-run" {
            assert!(
                summary.contains("- long-run: marks: device_commands 3/4, device_growth 0/0"),
                "{summary}"
            );
        }
    }
}
#[test]
fn a_qualified_lane_refuses_a_zero_selection_an_interruption_a_missing_summary_and_a_blocked_row() {
    for (example, job, output, exit, expected, blocked) in [
        (
            "zero selection",
            "long-run",
            Output::Zero,
            0,
            &["selection-refused", "zero-executions", "missing-result"][..],
            false,
        ),
        (
            "interruption",
            "long-run",
            Output::Cut,
            124,
            &["timeout", "zero-executions", "missing-result"],
            false,
        ),
        (
            "missing summary",
            "long-run",
            Output::Cut,
            0,
            &["selection-refused", "zero-executions", "missing-result"],
            false,
        ),
        (
            "failed case",
            "long-run",
            Output::Failed,
            101,
            &["selection-refused", "raw-failed", "missing-result"],
            false,
        ),
        (
            "missing witnesses",
            "campaigns",
            Output::Bare,
            0,
            &["selection-refused"],
            true,
        ),
        (
            "capped search",
            "search",
            Output::Capped,
            0,
            &["selection-refused"],
            true,
        ),
        (
            "incomplete search with its witness",
            "search",
            Output::BoundOnly,
            0,
            &["selection-refused"],
            true,
        ),
    ] {
        let fixture = Fixture::new(job);
        let (step, credit) = fixture.run(output, exit);
        assert_ne!(step.code, Some(0), "{example}: {step:?}");
        assert_eq!(
            member(&credit, "code"),
            &Value::Integer(1_u64.into()),
            "{example}: {credit:?}"
        );
        assert_eq!(
            refusals(&credit),
            expected.iter().map(|code| (*code).to_owned()).collect(),
            "{example}: {credit:?}"
        );
        let report = parsed(&fixture.lane.read("evidence/report.json"));
        assert_eq!(
            member(&report, "credited"),
            &Value::Bool(false),
            "{example}: {report:?}"
        );
        if blocked {
            assert!(
                string(member(&report, "reason")).contains("blocked rows: "),
                "{example}: {report:?}"
            );
            let summary = fixture.summary();
            let rows: Vec<_> = items(member(&report, "rows"))
                .iter()
                .filter(|row| member(row, "credited") == &Value::Bool(false))
                .collect();
            assert!(!rows.is_empty(), "{example}: {report:?}");
            if matches!(output, Output::BoundOnly) {
                let [row] = rows.as_slice() else {
                    panic!("the search bound blocks one row: {rows:?}");
                };
                assert_eq!(string(member(row, "id")), "serve-search-shallow");
                let reasons = words(member(row, "reasons"));
                assert!(
                    matches!(reasons.as_slice(), [reason] if reason.starts_with("bound incomplete: 0 lines match")),
                    "{reasons:?}"
                );
            }
            for row in rows {
                let (id, kind) = (string(member(row, "id")), string(member(row, "kind")));
                let reasons = words(member(row, "reasons")).join("; ");
                assert!(
                    summary.contains(&format!("- row {id} ({kind}): blocked: {reasons}")),
                    "{example}: {summary}"
                );
            }
        }
    }
}

#[test]
fn a_cancelled_qualified_step_leaves_no_process_and_keeps_its_first_artifacts() {
    let commands = lane_commands(&(read(WORKFLOW) + &read(HARDWARE_WORKFLOW)))
        .unwrap_or_else(|refusal| panic!("the workflows' lane steps: {refusal}"));
    for job in LANES {
        let fixture = Fixture::new(job);
        let lane = &fixture.lane;
        assert!(
            cancel(
                lane,
                job,
                commands.get(job),
                lane.dir(),
                &[("HOME", fixture.home.as_os_str())]
            )
            .is_empty(),
            "{job}"
        );
        assert_eq!(lane.read("evidence/exit.txt"), "143\n", "{job}");
        let pins = lane.read("evidence/pins.txt");
        assert!(pins.contains("rustc 1.99.0"), "{job}: {pins}");
        assert!(pins.contains("SPDK 25.5.1 at spdk-commit"), "{job}: {pins}");
        let credit = credit(lane, job);
        assert!(refusals(&credit).contains("timeout"), "{job}: {credit:?}");
    }
}
