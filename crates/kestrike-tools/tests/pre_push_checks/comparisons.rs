use super::chaos_checks::{CONTROLS, JUDGES, contract};
use super::push::{Fixture, ROW_LOCK, ZERO, finished};

const REPORT: &str = "cat findings; exit \"$(cat validator-exit)\"\n";

fn validator(fx: &Fixture, findings: &str) -> String {
    fx.commit(&[
        ("findings", findings),
        (
            "validator-exit",
            if findings.is_empty() { "0" } else { "1" },
        ),
        ("scripts/tool.sh", REPORT),
    ])
}

#[test]
fn each_destination_compares_complete_findings_with_its_own_base() {
    let fx = Fixture::new();
    contract(&fx);
    fx.git(&["rm", "-q", "--", JUDGES]);
    let empty = validator(&fx, "");
    let one = validator(&fx, "row: stale-receipt: run: old\n");
    let tip = fx.commit(&[(CONTROLS, "changed\n")]);
    for (head, base, pass) in [(&tip, &one, true), (&tip, &empty, false)] {
        let run = fx.push(&[(head, base)]);
        assert_eq!(run.code, Some(i32::from(!pass)), "{}", run.stderr);
        assert_eq!(
            run.stderr
                .contains("new: chaos/ledger.json: row: stale-receipt: run: old"),
            !pass
        );
    }
    let input = format!("HEAD {tip} refs/heads/one {one}\nHEAD {tip} refs/heads/two {empty}\n");
    let run = finished(fx.start(&input));
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(run.failures().len(), 1, "{}", run.stderr);
    assert!(run.failures()[0].contains("refs/heads/two"));
    let removed = fx.commit(&[
        ("findings", ""),
        ("validator-exit", "0"),
        (CONTROLS, "removed\n"),
    ]);
    let run = fx.push(&[(&removed, &tip)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        !fx.top.join(ROW_LOCK).exists(),
        "the contract alone takes no shared lock"
    );
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn an_unavailable_old_tip_refuses_even_when_origin_main_equals_the_tip() {
    let fx = Fixture::new();
    let tip = contract(&fx);
    fx.git(&["update-ref", "refs/remotes/origin/main", &tip]);
    let missing = "0123456789abcdef0123456789abcdef01234567";
    let run = fx.push(&[(&tip, missing)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let failures = run.failures();
    assert_eq!(failures.len(), 2, "{}", run.stderr);
    assert!(
        failures
            .iter()
            .all(|line| line.contains("remote base 0123456789ab: checkout failed"))
    );
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn a_new_ref_names_its_origin_main_merge_base() {
    let mut fx = Fixture::new();
    fx.set("CARGO_PROFILE_DEV_OPT_LEVEL", "0");
    fx.set("CARGO_PROFILE_DEV_DEBUG", "full");
    contract(&fx);
    let base = validator(&fx, "r: rule: message\n");
    fx.git(&["update-ref", "refs/remotes/origin/main", &base]);
    let tip = fx.commit(&[(CONTROLS, "changed\n")]);
    let run = fx.push(&[(&tip, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr
            .contains(&format!("new ref, origin/main merge base {}", &base[..12]))
    );
    let targets = fx.targets();
    assert_eq!(targets.len(), 2);
    assert_ne!(targets[0], targets[1]);
    assert_eq!(fx.lines(".judge-profile"), ["1 line-tables-only"; 2]);
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn a_malformed_base_or_tip_and_a_base_build_failure_refuse_the_row() {
    let fx = Fixture::new();
    contract(&fx);
    let bad = validator(&fx, "no row or rule\n");
    let tip = fx.commit(&[
        ("findings", ""),
        ("validator-exit", "0"),
        (CONTROLS, "changed\n"),
    ]);
    for (head, base) in [(&tip, &bad), (&bad, &tip)] {
        let run = fx.push(&[(head, base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(
            run.failures()
                .iter()
                .any(|line| line.contains("expected row: rule: detail"))
        );
        assert_eq!(fx.worktrees(), 1);
    }
    let broken = fx.commit(&[("scripts/tool.sh", "echo build-failed >&2; exit 127\n")]);
    let run = fx.push(&[(&tip, &broken)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains("build-failed") && run.stderr.contains("exit Some(127)"));
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn only_newly_failing_named_cases_refuse_the_judges_row() {
    let fx = Fixture::new();
    let green = contract(&fx);
    let failed = "running 1 test\ntest chaos_case ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    let red = fx.commit(&[("case-results", failed), ("case-exit", "101")]);
    let tip = fx.commit(&[(CONTROLS, "changed\n")]);
    let same = fx.push(&[(&tip, &red)]);
    assert_eq!(same.code, Some(0), "{}", same.stderr);
    let new = fx.push(&[(&tip, &green)]);
    assert_eq!(new.code, Some(1), "{}", new.stderr);
    assert!(new.failures()[0].ends_with("new: chaos_case"));
}

#[test]
fn cancelling_the_base_validator_removes_both_worktrees_and_ends_its_child() {
    use super::push::{group_ended, process_id, signal};
    let fx = Fixture::new();
    contract(&fx);
    let base = fx.commit(&[("scripts/tool.sh", "sleep 600 &\nprintf '%s\\n' \"$$\" > \"$STUB_LOG.base.tmp\" && mv \"$STUB_LOG.base.tmp\" \"$STUB_LOG.base\"\nwait\n")]);
    let tip = fx.commit(&[("scripts/tool.sh", "exit 0\n")]);
    let tool = fx.start(&Fixture::input(&[(&tip, &base)]));
    let leader = process_id(&fx.logged(".base"));
    let trees = fx.worktrees();
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    assert_eq!(trees, 3);
    assert_eq!(run.code, Some(143), "{}", run.stderr);
    assert!(group_ended(leader));
    assert_eq!(fx.worktrees(), 1);
    assert!(
        std::fs::read_dir(fx.top.join("target/pre-push.d"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn the_contract_runs_under_the_tips_lock_only_on_a_mixed_push() {
    let fx = Fixture::new();
    contract(&fx);
    let probe = r#"lock="$STUB_TOP/target/tools/pre-push.lock"
if [ -e "$lock" ]; then
    flock -n -E 23 "$lock" true
    case $? in 0) echo free;; 23) echo held;; *) exit 2;; esac >> "$STUB_LOG.observed"
else
    echo absent >> "$STUB_LOG.observed"
fi
"#;
    let held = fx.commit(&[("scripts/tool.sh", probe)]);
    let tip = fx.commit(&[(CONTROLS, "change\n")]);
    let run = fx.push(&[(&tip, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.lines(".observed"), ["held"; 2]);
    fx.git(&["rm", "-q", "--", JUDGES]);
    let plain = fx.commit(&[]);
    let tip = fx.commit(&[(CONTROLS, "change again\n")]);
    let run = fx.push(&[(&tip, &plain)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.lines(".observed"), ["held", "held", "free", "free"]);
}
