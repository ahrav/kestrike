//! The hook compares each chaos row at the tip with its result at the selecting ref's base. The
//! contract row runs on every host, so the cases that select it alone do too. The judges' row runs
//! on Linux, with the cases that start it.

#[cfg(target_os = "linux")]
use super::chaos_checks::{CONTRACT_CHECK, JUDGES_RUN};
use super::chaos_checks::{CONTROLS, JUDGES, VALIDATOR_ROOT, contract, contract_command};
use super::push::{Fixture, finished, masked};
#[cfg(target_os = "linux")]
use super::push::{ROW_LOCK, ZERO};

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
    let old = "chaos/ledger.json: row: stale-receipt: run: old";
    let label = |base: &str| {
        format!(
            "{}: refs/heads/x: remote base {}",
            contract_command(),
            &base[..12]
        )
    };
    for (head, base, pass) in [(&tip, &one, true), (&tip, &empty, false)] {
        let run = fx.push(&[(head, base)]);
        assert_eq!(run.code, Some(i32::from(!pass)), "{}", run.stderr);
        assert_eq!(run.stderr.contains(&format!("new: {old}")), !pass);
        let marked = format!("pre-push: {}: on the base as well: {old}\n", label(base));
        assert_eq!(
            run.stderr.matches(&marked).count(),
            usize::from(pass),
            "{}",
            run.stderr
        );
        assert_eq!(run.stderr.matches(old).count(), 1, "{}", run.stderr);
        if pass {
            let counts = run
                .stderr
                .find("findings: tip 1, base 1\n")
                .expect("the push prints the line of the two counts");
            assert!(Some(counts) < run.stderr.find(&marked), "{}", run.stderr);
        }
        assert_eq!(run.stdout, "");
        let shown = masked(&run.stderr);
        let tip_end = format!("pre-push: {}: {}: N s\n", &head[..12], contract_command());
        let base_end = format!("pre-push: {}: N s\n", label(base));
        assert_eq!(
            [&tip_end, &base_end].map(|line| shown.matches(line.as_str()).count()),
            [1, 1],
            "{}",
            run.stderr
        );
        assert!(
            shown.find(&tip_end) < shown.find(&format!("{}\n", label(base)))
                && shown.find(&base_end) < shown.find("findings: tip 1"),
            "{}",
            run.stderr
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
    #[cfg(target_os = "linux")]
    assert!(
        !fx.top.join(ROW_LOCK).exists(),
        "the contract alone takes no shared lock"
    );
    assert_eq!(fx.worktrees(), 1);
    let both = fx.commit(&[
        (
            "findings",
            "row: stale-receipt: run: old\nrow: stale-receipt: run: fresh\n",
        ),
        ("validator-exit", "1"),
    ]);
    let run = fx.push(&[(&both, &one)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        run.failures(),
        [format!(
            "{}: new: chaos/ledger.json: row: stale-receipt: run: fresh",
            label(&one)
        )],
        "{}",
        run.stderr
    );
    let marked = format!("pre-push: {}: on the base as well: {old}\n", label(&one));
    assert!(run.stderr.contains(&marked), "{}", run.stderr);
    for finding in ["run: old", "run: fresh"] {
        assert_eq!(run.stderr.matches(finding).count(), 1, "{}", run.stderr);
    }
    assert_eq!(run.stdout, "");
}

/// The contract row requires each base finding to match `row: rule: detail`. The hook also rejects
/// an unavailable base commit or a partial final line. After each failure, only the fixture's
/// original worktree remains.
#[test]
fn a_contract_only_push_refuses_a_base_without_a_complete_report() {
    let fx = Fixture::new();
    contract(&fx);
    fx.git(&["rm", "-q", "--", JUDGES]);
    let bad = validator(&fx, "no row or rule\n");
    let cut = validator(&fx, "row: stale-receipt: run: old\nrow: stale-rec");
    // When the remote base is unavailable, the fallback diff starts at `origin/main`. The
    // fixture points `origin/main` at `bad`, which already contains the contract files.
    fx.git(&["update-ref", "refs/remotes/origin/main", &bad]);
    let tip = fx.commit(&[
        ("findings", ""),
        ("validator-exit", "0"),
        (CONTROLS, "changed\n"),
    ]);
    let missing = "0123456789abcdef0123456789abcdef01234567";
    for (base, reason) in [
        (bad.as_str(), "expected row: rule: detail"),
        (
            cut.as_str(),
            "incomplete validator output or unexpected exit Some(1)",
        ),
        (
            missing,
            "remote base 0123456789ab: git merge-base --is-ancestor \
             0123456789abcdef0123456789abcdef01234567",
        ),
    ] {
        let run = fx.push(&[(&tip, base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let failures = run.failures();
        assert_eq!(failures.len(), 1, "{}", run.stderr);
        assert!(
            failures[0].contains("chaos-validate-contract") && failures[0].contains(reason),
            "{}",
            run.stderr
        );
        assert_eq!(fx.worktrees(), 1);
    }
}

#[cfg(target_os = "linux")]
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
    let read = "git merge-base --is-ancestor";
    let unnamed = "selected by an input of the chaos contract or a remote commit this clone lacks";
    assert!(
        failures[0].contains(&format!("remote base 0123456789ab: {read}"))
            && failures[1].contains(&format!("remote base 0123456789ab: {unnamed}: {read}")),
        "{}",
        run.stderr
    );
    assert!(
        failures
            .iter()
            .all(|line| line.ends_with("ended with exit status: 128"))
    );
    assert_eq!(fx.worktrees(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn a_new_ref_names_its_origin_main_merge_base() {
    let mut fx = Fixture::new();
    fx.set("CARGO_PROFILE_DEV_OPT_LEVEL", "0");
    fx.set("CARGO_PROFILE_DEV_DEBUG", "full");
    fx.set("CARGO_TERM_QUIET", "true");
    fx.set("RUST_TEST_NOCAPTURE", "1");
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
    assert_eq!(
        fx.lines(".judge-profile"),
        ["1 line-tables-only false unset"; 2]
    );
    assert_eq!(fx.worktrees(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn a_malformed_base_or_tip_and_a_base_build_failure_refuse_the_row() {
    let fx = Fixture::new();
    contract(&fx);
    let bad = validator(&fx, "no row or rule\n");
    let broken = fx.commit(&[("scripts/tool.sh", "echo build-failed >&2; exit 127\n")]);
    let tip = fx.commit(&[
        ("findings", ""),
        ("validator-exit", "0"),
        ("scripts/tool.sh", REPORT),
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
    let run = fx.push(&[(&tip, &broken)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains("build-failed") && run.stderr.contains("exit Some(127)"));
    assert_eq!(fx.worktrees(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn only_newly_failing_named_cases_refuse_the_judges_row() {
    let fx = Fixture::new();
    let green = contract(&fx);
    let failed = "running 1 test\ntest chaos_case ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    let red = fx.commit(&[("case-results", failed), ("case-exit", "101")]);
    let tip = fx.commit(&[(CONTROLS, "changed\n")]);
    let same = fx.push(&[(&tip, &red)]);
    assert_eq!(same.code, Some(0), "{}", same.stderr);
    assert_eq!(same.stdout, "");
    let marked = format!(
        "pre-push: {JUDGES_RUN}: refs/heads/x: remote base {}: on the base as well: chaos_case\n",
        &red[..12]
    );
    assert_eq!(same.stderr.matches(&marked).count(), 1, "{}", same.stderr);
    let new = fx.push(&[(&tip, &green)]);
    assert_eq!(new.code, Some(1), "{}", new.stderr);
    assert!(
        !new.stderr.contains("on the base as well"),
        "{}",
        new.stderr
    );
    assert_eq!(
        new.failures(),
        [format!(
            "{JUDGES_RUN}: refs/heads/x: remote base {}: selected by {CONTROLS}: new: chaos_case",
            &green[..12]
        )],
        "{}",
        new.stderr
    );
    assert_eq!(new.stdout, failed, "a refused row replays its tip's output");
}

/// The hook starts a base's launcher only where the tip's history holds the base and the base's
/// tree holds the ledger. For a base older than the ledger and for a base outside the tip's
/// history, each finding at the tip is new.
#[test]
fn a_base_outside_the_tips_history_or_older_than_the_ledger_starts_no_launcher() {
    const STARTED: &str = "echo started >> \"$STUB_LOG.base\"\n";
    let fx = Fixture::new();
    let early = fx.commit(&[("scripts/tool.sh", STARTED)]);
    contract(&fx);
    fx.git(&["rm", "-q", "--", JUDGES, VALIDATOR_ROOT]);
    let clean = validator(&fx, "");
    let aside = fx.commit(&[("scripts/tool.sh", STARTED), (CONTROLS, "aside\n")]);
    fx.git(&["checkout", "-q", "--detach", &clean]);
    let finding = "row: stale-receipt: run: old\n";
    let found = validator(&fx, finding);
    for (base, why) in [
        (
            &early,
            "the tip adds chaos/ledger.json to this commit's tree",
        ),
        (&aside, "the tip's history ends short of this commit"),
    ] {
        let label = format!(
            "{}: refs/heads/x: remote base {}",
            contract_command(),
            &base[..12]
        );
        let skipped =
            format!("pre-push: {label}: {why}, so each finding at the tip counts as new\n");
        let run = fx.push(&[(&clean, base)]);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert!(run.stderr.contains(&skipped), "{}", run.stderr);
        assert_eq!(run.stdout, "");
        let shown = masked(&run.stderr);
        let ended = format!("pre-push: {}: {}: N s\n", &clean[..12], contract_command());
        assert_eq!(shown.matches(&ended).count(), 1, "{}", run.stderr);
        assert!(
            !shown.contains(&format!("pre-push: {label}: N s\n")),
            "{}",
            run.stderr
        );
        let run = fx.push(&[(&found, base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(run.stderr.contains(&skipped), "{}", run.stderr);
        assert_eq!(
            run.failures(),
            [format!(
                "{label}: new: chaos/ledger.json: {}",
                finding.trim_end()
            )],
            "{}",
            run.stderr
        );
        assert_eq!(run.stdout, "");
        assert_eq!(fx.worktrees(), 1);
    }
    assert_eq!(fx.lines(".base"), [""; 0], "a base's launcher started");
}

/// An entry in `$STUB_LOG.base` reveals that the hook ran the base's launcher, whose exit 2 gives
/// the base an unreadable report.
const UNPORTED: &str = "echo started >> \"$STUB_LOG.base\"\nexit 2\n";

/// Git lists the ledger alone among `chaos/ledger.json` and [`VALIDATOR_ROOT`] in the tree of the
/// commit `unported` returns.
fn unported(fx: &Fixture) -> String {
    contract(fx);
    fx.git(&["rm", "-q", "--", JUDGES, VALIDATOR_ROOT]);
    fx.commit(&[("scripts/tool.sh", UNPORTED)])
}

/// When Git lists only the ledger among `chaos/ledger.json` and [`VALIDATOR_ROOT`] in the base's
/// tree, the hook compares the tip with an empty base report and the log of the base's launcher
/// stays empty: a tip whose validator prints nothing passes, and each finding of a tip refuses
/// the push as new.
#[test]
fn a_base_that_holds_the_ledger_and_predates_the_validator_starts_no_launcher() {
    let fx = Fixture::new();
    let old = unported(&fx);
    let clean = validator(&fx, "");
    let finding = "row: stale-receipt: run: old\n";
    let found = validator(&fx, finding);
    let label = format!(
        "{}: refs/heads/x: remote base {}",
        contract_command(),
        &old[..12]
    );
    let skipped = format!(
        "pre-push: {label}: this commit's tree holds chaos/ledger.json and no entry at \
         {VALIDATOR_ROOT}, so each finding at the tip counts as new\n"
    );
    let run = fx.push(&[(&clean, &old)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains(&skipped), "{}", run.stderr);
    assert_eq!(run.stdout, "");
    assert_eq!(fx.worktrees(), 1);
    let run = fx.push(&[(&found, &old)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains(&skipped), "{}", run.stderr);
    assert_eq!(
        run.failures(),
        [format!(
            "{label}: new: chaos/ledger.json: {}",
            finding.trim_end()
        )],
        "{}",
        run.stderr
    );
    assert_eq!(run.stdout, "");
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(fx.lines(".base"), [""; 0], "the base's launcher started");
}

/// The hook requires `git ls-tree` to exit 0 and return a valid listing before it uses an empty
/// base report. A listing that exits nonzero, ends short of a record's NUL, or holds a malformed
/// record or a path twice refuses a tip whose validator prints nothing, and the log of the base's
/// launcher stays empty. A listing that holds a record at [`VALIDATOR_ROOT`] starts the base's
/// launcher, whose exit 2 refuses the row.
#[test]
fn a_listing_of_the_base_that_fails_or_is_malformed_refuses_the_row() {
    let fx = Fixture::new();
    let old = unported(&fx);
    let clean = validator(&fx, "");
    let listing = format!(
        "git ls-tree -z --full-tree {old} -- :(literal)chaos/ledger.json :(literal){VALIDATOR_ROOT}"
    );
    let ledger = format!("100644 blob {old}\\tchaos/ledger.json");
    let root = format!("100644 blob {old}\\t{VALIDATOR_ROOT}");
    for (reply, reason, started) in [
        (
            "echo cannot-list >&2; exit 3".to_owned(),
            "ended with exit status: 3",
            false,
        ),
        (
            format!("printf '{ledger}'; exit 0"),
            "the listing ends short of a record's NUL",
            false,
        ),
        (
            "printf 'chaos/ledger.json\\000'; exit 0".to_owned(),
            "unexpected record \"chaos/ledger.json\"",
            false,
        ),
        (
            format!("printf '{ledger}\\000{ledger}\\000'; exit 0"),
            "two records of chaos/ledger.json",
            false,
        ),
        (
            format!("printf '{ledger}\\000{root}\\000'; exit 0"),
            "incomplete validator output or unexpected exit Some(2)",
            true,
        ),
    ] {
        fx.wrap_git_around(&format!(
            "case \"$1:$6\" in 'ls-tree::(literal)chaos/ledger.json') {reply};; esac"
        ));
        let run = fx.push(&[(&clean, &old)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let failures = run.failures();
        assert_eq!(failures.len(), 1, "{}", run.stderr);
        assert!(
            failures[0].contains(reason) && failures[0].contains(&listing) != started,
            "{}",
            run.stderr
        );
        assert_eq!(fx.worktrees(), 1);
        assert_eq!(
            fx.lines(".base").len(),
            usize::from(started),
            "{}",
            run.stderr
        );
    }
}

/// When the base predates the judges' library, the hook runs cases only at the tip. Passing cases
/// at the tip satisfy the judges' row, and each failing case leaves the comparison incomplete. The
/// links check fails for both tips, independently of the judges' result.
#[cfg(target_os = "linux")]
#[test]
fn a_base_older_than_the_judges_library_starts_no_cases() {
    let fx = Fixture::new();
    let tip = contract(&fx);
    let label = format!("{JUDGES_RUN}: refs/heads/x: remote base {}", &fx.base[..12]);
    let skipped = format!(
        "pre-push: {label}: the tip adds {JUDGES} to this commit's tree, so each failing case at \
         the tip leaves the comparison incomplete\n"
    );
    let links = "bash scripts/tool.sh model-links check";
    let run = fx.push(&[(&tip, &fx.base)]);
    assert_eq!(run.failures(), [links], "{}", run.stderr);
    assert!(run.stderr.contains(&skipped), "{}", run.stderr);
    assert_eq!(run.stdout, "");
    assert_eq!(fx.ran(), [CONTRACT_CHECK, JUDGES_RUN]);
    let failed = "running 1 test\ntest chaos_case ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    let red = fx.commit(&[("case-results", failed), ("case-exit", "101")]);
    fx.clear();
    let run = fx.push(&[(&red, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        run.failures(),
        [
            links.to_owned(),
            format!(
                "{label}: selected by chaos/READINESS.md and 8 more: incomplete comparison: the base ran no case chaos_case, which fails at the tip"
            )
        ],
        "{}",
        run.stderr
    );
    assert_eq!(run.stdout, failed);
    assert_eq!(fx.ran(), [CONTRACT_CHECK, JUDGES_RUN]);
    assert_eq!(fx.worktrees(), 1);
}

#[cfg(target_os = "linux")]
fn summary(passed: u8, failed: u8, ignored: u8) -> String {
    let status = if failed == 0 { "ok" } else { "FAILED" };
    format!(
        "test result: {status}. {passed} passed; {failed} failed; {ignored} ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
    )
}

/// Classifying a tip failure requires a pass or failure for the same named case at the base: a
/// base pass makes the failure new, a base failure lets the push through, and an ignored or absent
/// base case leaves the comparison incomplete. The judges' row accepts a passing tip case for all
/// four base outcomes.
#[cfg(target_os = "linux")]
#[test]
fn a_failing_case_is_new_against_a_base_pass_alone_and_incomplete_against_an_ignored_or_absent_one()
{
    let fx = Fixture::new();
    let green = contract(&fx);
    let report = |line: &str, counts: String, exit: &str, mark: &str| {
        fx.commit(&[
            ("case-results", &format!("running 1 test\n{line}\n{counts}")),
            ("case-exit", exit),
            (CONTROLS, mark),
        ])
    };
    let failed = "test chaos_case ... FAILED";
    let red = report(failed, summary(0, 1, 0), "101", "red\n");
    let ignored = report(
        "test chaos_case ... ignored",
        summary(0, 0, 1),
        "0",
        "ignored\n",
    );
    let absent = report("test other_case ... ok", summary(1, 0, 0), "0", "absent\n");
    let tip = report(failed, summary(0, 1, 0), "101", "tip\n");
    let passing = report("test chaos_case ... ok", summary(1, 0, 0), "0", "passing\n");
    let judges =
        "cargo test --locked --package kestrike-tools --lib -- chaos_: refs/heads/x: remote base";
    for (base, refusal) in [
        (&red, None),
        (&green, Some("new: chaos_case")),
        (
            &ignored,
            Some("incomplete comparison: the base ignored chaos_case, which fails at the tip"),
        ),
        (
            &absent,
            Some("incomplete comparison: the base ran no case chaos_case, which fails at the tip"),
        ),
    ] {
        let run = fx.push(&[(&tip, base)]);
        let expected: Vec<String> = refusal
            .iter()
            .map(|reason| format!("{judges} {}: selected by {CONTROLS}: {reason}", &base[..12]))
            .collect();
        assert_eq!(run.failures(), expected, "{}", run.stderr);
        assert_eq!(
            run.code,
            Some(i32::from(refusal.is_some())),
            "{}",
            run.stderr
        );
        let held = format!("failing cases: tip 1, base {}", u8::from(*base == red));
        assert!(run.stderr.contains(&held), "{}", run.stderr);
        assert_eq!(fx.worktrees(), 1);
        let run = fx.push(&[(&passing, base)]);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
    }
}

/// When the base's judges' report ends before the summary is complete, the hook rejects the row:
/// the push exits with status 1, and the failure names the base by its 12-character commit prefix.
/// Only the fixture's original worktree remains, and the row's lock is free.
#[cfg(target_os = "linux")]
#[test]
fn a_truncated_base_case_report_refuses_the_row_and_leaves_no_worktree_or_held_lock() {
    let fx = Fixture::new();
    contract(&fx);
    let whole = format!(
        "\nrunning 2 tests\ntest chaos_case ... ok\n\
         test chaos_other has been running for over 60 seconds\ntest chaos_other ... ok\n\n{}",
        summary(2, 0, 0)
    );
    let judges =
        "cargo test --locked --package kestrike-tools --lib -- chaos_: refs/heads/x: remote base";
    fx.commit(&[("case-exit", "0")]);
    let above = |base: &[(&str, &str)]| {
        let base = fx.commit(base);
        let tip = fx.commit(&[("case-results", whole.as_str()), (CONTROLS, "tip\n")]);
        (base, tip)
    };
    for (at, reason) in [
        (
            whole
                .find("test result:")
                .expect("the report has a summary"),
            "incomplete case results or unexpected cargo exit Some(0)",
        ),
        (
            whole
                .find("test chaos_other ... ok")
                .expect("the slow case has an outcome"),
            "incomplete case results or unexpected cargo exit Some(0)",
        ),
        (
            whole.len() - 1,
            "incomplete case results or unexpected cargo exit Some(0)",
        ),
        ("\nrunning 2 tests\n".len(), "expected one libtest target"),
    ] {
        let (base, tip) = above(&[("case-results", &whole[..at]), (CONTROLS, "base\n")]);
        let run = fx.push(&[(&tip, &base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(
            run.failures(),
            [format!(
                "{judges} {}: selected by {CONTROLS}: {reason}",
                &base[..12]
            )],
            "{}",
            run.stderr
        );
        assert_eq!(fx.worktrees(), 1);
        assert!(
            std::fs::read_dir(fx.top.join("target/pre-push.d"))
                .expect("the tool's directory lists")
                .next()
                .is_none(),
            "both arms' worktrees are removed"
        );
        let lock = std::fs::File::open(fx.top.join(ROW_LOCK)).expect("the row's lock opens");
        // SAFETY: `flock` takes the descriptor of the open `lock` and touches no memory.
        let taken = unsafe {
            libc::flock(
                std::os::fd::AsRawFd::as_raw_fd(&lock),
                libc::LOCK_EX | libc::LOCK_NB,
            )
        };
        assert_eq!(taken, 0, "the row's lock is free once the push has ended");
        assert!(!run.stderr.contains("may still run"), "{}", run.stderr);
    }
    let (base, tip) = above(&[("case-results", whole.as_str()), (CONTROLS, "whole\n")]);
    let run = fx.push(&[(&tip, &base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
}

/// The tip's judges' Cargo stays the hook's unreaped child through the base arm, so its process id
/// names it until the row's group probe: the base arm's stand-in reads that process as a zombie.
#[cfg(target_os = "linux")]
#[test]
fn the_tips_case_leader_stays_unreaped_while_the_base_arm_runs() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let tip = fx.commit(&[(CONTROLS, "changed\n")]);
    let run = fx.push(&[(&tip, &base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let states = fx.lines(".first");
    assert_eq!(states.len(), 2, "{states:?}");
    assert!(
        matches!(states[0].as_str(), "R" | "S"),
        "the tip's stand-in reads itself as running: {states:?}"
    );
    assert_eq!(states[1], "Z", "{states:?}");
    assert!(!run.stderr.contains("may still run"), "{}", run.stderr);
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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
