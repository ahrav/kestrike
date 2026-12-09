//! The hook's cases of which checks a push runs, started through the tool: each pushes ref lines over the
//! self-test's repository and asserts the stand-in's log, the exit code and the failure lines.

use std::fs;

use super::chaos_checks::{CONTROLS, JUDGES_RAN, JUDGES_TEST};
#[cfg(target_os = "linux")]
use super::push::STUB;
use super::push::{
    Fixture, RECONCILE_FAILED, VERUS_INVENTORY, VERUS_PACKAGE, ZERO, reconcile_line,
    verus_inventory,
};
#[cfg(target_os = "linux")]
use super::push::{LINKS_ANSWERS, LINKS_REGISTRY};
use super::sent::tracks_an_unrelated_root;

const SELECTION: [&str; 1] = ["verify-receipts.py admit"];
const EVERY: [&str; 1] = SELECTION;

fn strings(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

/// A `python3` that marks its start stands first in the part of `PATH` behind the fixture's two
/// directories. With the stand-in gone the search ends at the guard, which records each check's
/// arguments and fails the check. With the guard gone too the search reaches the later `python3`. The
/// fixture's drop then panics over the guard's record.
#[test]
fn a_push_without_the_stand_in_starts_the_guard_in_place_of_a_later_python3() {
    use super::push::{executable, fresh, probed_root};
    let later = fresh(probed_root(), "later-python3-");
    executable(
        &later.join("python3"),
        "#!/bin/sh\n: > \"$0.ran\"\nexit 0\n",
    );
    let ran = later.join("python3.ran");
    let host = std::env::var_os("PATH").unwrap_or_default();
    let path = format!("{}:{}", later.display(), host.to_string_lossy());
    let fx = Fixture::with(&[("PATH", &path)]);
    let held = fx.commit(&[(JUDGES_TEST, super::push::STUB)]);
    let head = fx.commit(&[
        ("scripts/test-registry.json", r#"{"rows": []}"#),
        (CONTROLS, "edited\n"),
    ]);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [SELECTION[0], JUDGES_RAN]);
    assert!(!fx.logged(".unguarded").exists() && !ran.exists());
    fx.clear();
    fs::remove_file(fx.bin.join("python3")).expect("the stand-in is removed");
    let run = fx.push(&[(&head, &held)]);
    let guarded = fs::read_to_string(fx.logged(".unguarded")).expect("the guard's record reads");
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        guarded,
        "scripts/verify-receipts.py admit\n-I chaos/tests/test_judges.py\n"
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(!ran.exists(), "the guard stands ahead of the later python3");
    fs::remove_file(fx.temp.join("guard/python3")).expect("the guard is removed");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(ran.exists(), "the search reaches the later python3");
    let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(fx)));
    fs::remove_dir_all(&later).expect("the later directory is removed");
    let message = dropped.expect_err("the drop refuses the guard's record");
    assert_eq!(
        message.downcast_ref::<String>().map(String::as_str),
        Some(
            "python3 started with no stand-in first on PATH: scripts/verify-receipts.py admit\n\
             -I chaos/tests/test_judges.py\n"
        )
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_group_reads_alive_by_an_adopted_member_and_ended_once_the_member_is_reaped() {
    use super::push::{group_alive, group_ended, process_id};
    use crate::process_support::Pinned;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let fx = Fixture::new();
    let body = "( n=0; while [ ! -e \"$STUB_LOG.release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; \
                n=$((n + 1)); done ) > /dev/null 2>&1 < /dev/null &\n\
                printf '%s\\n' \"$!\" > \"$STUB_LOG.member.tmp\" && \
                mv \"$STUB_LOG.member.tmp\" \"$STUB_LOG.member\"\n";
    let mut leader = fx
        .command("/bin/sh")
        .args(["-c", body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("the leader starts");
    let group = libc::pid_t::try_from(leader.id()).expect("a process id fits pid_t");
    let status = leader.wait().expect("the leader is reaped");
    let member = process_id(&fx.logged(".member"));
    let pinned =
        Pinned::carrying(member, "STUB_LOG", fx.log.as_os_str()).expect("the member is pinned");
    let alive = group_alive(group);
    let running = !pinned.ended();
    fs::write(fx.logged(".release"), "").expect("the member is released");
    let ended = group_ended(group);
    let reaped = pinned.reaped();
    assert!(status.success(), "the leader ended with {status}");
    assert_ne!(
        member, group,
        "the member is another process than the leader"
    );
    assert!(running, "the member runs while the group is read");
    assert!(alive, "the group reads alive by its adopted member");
    assert!(ended, "the group reads ended once the member ends");
    assert!(reaped, "the helper reaped the member");
}

#[cfg(target_os = "linux")]
#[test]
fn a_tip_without_a_base_asks_git_once_whether_it_holds_the_registry() {
    let fx = Fixture::new();
    let base = links(&fx);
    let head = fx.commit(&[("crates/cited.rs", "fn a() { 3; }\n")]);
    fx.wrap_git_around("printf '%s\\n' \"$*\" >> \"$STUB_LOG.git\"");
    let asked = || -> Vec<String> {
        let mut named = fx.lines(".git");
        named.retain(|line| line.contains(REGISTRY));
        named
    };
    let run = fx.push(&[(&head, &base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let printed = format!("-c core.precomposeUnicode=false cat-file blob {head}:{REGISTRY}");
    assert_eq!(asked(), [printed], "with a base");
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    fx.clear();
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let listed = format!(
        "-c core.precomposeUnicode=false ls-tree -z --full-tree {head} -- :(literal){REGISTRY}"
    );
    assert_eq!(asked(), [listed], "without a base");
}

/// Changing `scripts/test-registry.json` runs `python3 scripts/verify-receipts.py admit`. When the
/// admission exits 3, the push exits 1 and standard error names the failed command.
#[test]
fn an_inventory_change_runs_selection_checks_and_a_failure_blocks() {
    let fx = Fixture::new();
    let head = fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    let run = fx.push_with(&[(&head, &fx.base)], &[("verify_receipts", 3)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), strings(&SELECTION));
    assert!(
        run.stderr
            .contains("failed: python3 scripts/verify-receipts.py admit"),
        "{}",
        run.stderr
    );
    assert!(
        run.stdout.is_empty(),
        "the tool writes its lines to standard error: {}",
        run.stdout
    );
}

/// The hook prints `SELECT_TESTS` in the selection check's announcement and in its failure line.
#[cfg(target_os = "linux")]
const SELECT_TESTS: &str = "bash scripts/tool.sh select-tests check";

/// `answered` returns true if standard output or standard error holds a line, outside the hook's
/// `pre-push: ` lines, that starts with `select-tests: `, the prefix of output of the hook's image
/// started with `select-tests` as its tool word.
#[cfg(target_os = "linux")]
fn answered(run: &super::push::Run) -> bool {
    run.stderr
        .lines()
        .chain(run.stdout.lines())
        .filter(|line| !line.starts_with("pre-push: "))
        .any(|line| line.starts_with("select-tests: "))
}

/// A push that adds `scripts/test-inventory.json` announces `SELECT_TESTS` once, ahead of the
/// admission, and starts the tool's own image with the words `select-tests check`. The image emits a
/// diagnostic for the fixture's tree and exits nonzero, so the push exits 1 with `SELECT_TESTS` as its
/// sole failure. The admission still runs. The control arm pushes the removal of the file, a change of
/// the same path at a tip that lacks it: the push passes, the stand-ins log the same checks, and
/// neither stream names `select-tests`. Both arms run with a comparison base and then as new branches
/// in a clone without `origin/main`, where the Verus reconciliation runs as well and passes.
#[cfg(target_os = "linux")]
#[test]
fn a_tip_that_holds_the_test_inventory_starts_the_selection_check_with_the_tool_s_image() {
    let fx = Fixture::new();
    let inventory = "scripts/test-inventory.json";
    let held = fx.commit(&[(inventory, "{}")]);
    fx.git(&["rm", "-q", "--", inventory]);
    fx.git(&["commit", "-q", "-m", "remove"]);
    let lacking = fx.git(&["rev-parse", "HEAD"]);
    let announced = format!("pre-push: {}: {SELECT_TESTS}\n", &held[..12]);
    let admission = format!(
        "pre-push: {}: python3 scripts/verify-receipts.py admit\n",
        &held[..12]
    );
    let failed = format!("pre-push: failed: {SELECT_TESTS}");
    for based in [true, false] {
        if !based {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            tracks_an_unrelated_root(|args| fx.git(args));
        }
        let (over_held, over_lacking) = if based {
            (fx.base.as_str(), held.as_str())
        } else {
            (ZERO, ZERO)
        };
        fx.clear();
        let run = fx.push(&[(&held, over_held)]);
        assert_eq!(run.code, Some(1), "{based}: {}", run.stderr);
        let first = run.stderr.find(&announced);
        assert!(
            first.is_some() && first < run.stderr.find(&admission),
            "{based}: {}",
            run.stderr
        );
        assert_eq!(
            run.stderr.matches(announced.as_str()).count(),
            1,
            "{based}: {}",
            run.stderr
        );
        let failures: Vec<&str> = run
            .stderr
            .lines()
            .filter(|line| line.starts_with("pre-push: failed: "))
            .collect();
        assert_eq!(failures, [failed.as_str()], "{based}: {}", run.stderr);
        assert!(answered(&run), "{based}: {} {}", run.stdout, run.stderr);
        assert_eq!(fx.ran(), SELECTION, "{based}");
        assert_eq!(run.reconciled(&held), !based, "{based}: {}", run.stderr);
        fx.clear();
        let run = fx.push(&[(&lacking, over_lacking)]);
        assert_eq!(run.code, Some(0), "{based}: {}", run.stderr);
        assert!(
            !run.stderr.contains("select-tests") && !run.stdout.contains("select-tests"),
            "{based}: {} {}",
            run.stdout,
            run.stderr
        );
        assert_eq!(fx.ran(), SELECTION, "{based}");
        assert_eq!(run.reconciled(&lacking), !based, "{based}: {}", run.stderr);
    }
}

/// A file under `verification/intake/`, a line feed in its name included, runs the selection checks, and a
/// sibling directory whose name only starts the same runs none.
#[test]
fn an_intake_row_change_runs_selection_checks() {
    let fx = Fixture::new();
    for path in [
        "verification/intake/dsw-4.json",
        "verification/intake/exclusions/old/notes.md",
        "verification/intake/old\nrow.md",
    ] {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &fx.base]);
        let head = fx.commit(&[(path, "{}\n")]);
        let run = fx.push(&[(&head, &fx.base)]);
        assert_eq!(run.code, Some(0), "{path:?}: {}", run.stderr);
        assert_eq!(fx.ran(), strings(&SELECTION), "{path:?}");
    }
    fx.clear();
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let head = fx.commit(&[("verification/intake-old/dsw-4.json", "{}\n")]);
    assert_eq!(fx.push(&[(&head, &fx.base)]).code, Some(0));
    assert!(fx.ran().is_empty());
}

/// A change to a source the Verus inventory names runs reconciliation.
#[cfg(target_os = "linux")]
#[test]
fn a_verus_source_change_runs_reconciliation() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/v.rs", "edited\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(run.reconciled(&head), "{}", run.stderr);
    assert!(run.stderr.contains(RECONCILE_FAILED), "{}", run.stderr);
    let refusal =
        "judge-verus: inventory source crates/v.rs changed since its digest was reviewed\n";
    assert!(run.stderr.contains(refusal), "{}", run.stderr);
    fx.clear();
    let reviewed = fx.commit(&[(VERUS_INVENTORY, &verus_inventory(b"edited\n"))]);
    let run = fx.push(&[(&reviewed, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), strings(&SELECTION));
    assert!(run.reconciled(&reviewed), "{}", run.stderr);
}

/// A change to a file no check reads runs no check.
#[test]
fn an_unrelated_change_runs_no_check() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty());
    assert!(!run.reconciled(&head), "{}", run.stderr);
}

/// A new branch compares its tip with its merge base with `origin/main`.
#[test]
fn a_new_branch_compares_against_origin_main() {
    let fx = Fixture::new();
    let head = fx.commit(&[(VERUS_PACKAGE, "// edited\n")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(run.reconciled(&head), "{}", run.stderr);
}

/// A new branch in a clone without `origin/main` runs every check its tip holds.
#[test]
fn a_new_branch_without_origin_main_runs_every_check() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), strings(&EVERY));
    assert!(run.reconciled(&head), "{}", run.stderr);
}

#[cfg(target_os = "linux")]
const REGISTRY: &str = "verification/models/links.json";
#[cfg(target_os = "linux")]
const LINKS: [&str; 1] = ["links child"];
#[cfg(target_os = "linux")]
const LINKS_RUN: &str =
    "cargo test --locked --package kestrike-tools --lib --test tools -- links:: model_links::";
#[cfg(target_os = "linux")]
const LINKS_FAILED: &str = "failed: bash scripts/tool.sh model-links check";
#[cfg(target_os = "linux")]
const LINKS_MODULE: &str = "crates/kestrike-tools/src/links/mod.rs";
#[cfg(target_os = "linux")]
const LINKS_CASES: &str = "crates/kestrike-tools/tests/model_links/mod.rs";

/// `links` writes the stand-in child's answers, then commits [`LINKS_REGISTRY`], its model, its cited
/// file, the control model `tla/Other.tla`, and the runner and the second judge as stubs, and returns the
/// commit.
#[cfg(target_os = "linux")]
fn links(fx: &Fixture) -> String {
    fs::write(fx.logged(".answers"), LINKS_ANSWERS).expect("the answers are written");
    fx.commit(&[
        (REGISTRY, LINKS_REGISTRY),
        ("tla/Lifecycle.tla", "Next == A\n"),
        ("tla/Other.tla", "o\n"),
        ("crates/cited.rs", "fn a() {}\n"),
        ("tla/check.py", STUB),
        ("scripts/judge-rc11.py", STUB),
    ])
}

/// A change to a file a registry row cites runs the links check. A registry the check refuses fails the
/// push before the check starts its child, and the links check also blocks the push when the child's
/// answers leave action `A` out of every completing case. The test keeps the passing tip checked out to
/// show that the links check reads each pushed tip's tree.
#[cfg(target_os = "linux")]
#[test]
fn a_cited_file_change_runs_the_links_check_and_a_failure_blocks() {
    let fx = Fixture::new();
    let base = links(&fx);
    let head = fx.commit(&[("crates/cited.rs", "fn a() { 1; }\n")]);
    let run = fx.push(&[(&head, &base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), LINKS);
    fx.clear();
    let refused = fx.commit(&[(REGISTRY, r#"{"models": [], "rows": []}"#)]);
    fx.git(&["checkout", "-q", "--detach", &head]);
    let run = fx.push(&[(&refused, &head)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(
        run.stderr.contains(
            "model-links: verification/models/links.json: tla/Lifecycle.tla is not enrolled for \
             action rows\n"
        ),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(LINKS_FAILED), "{}", run.stderr);
    fx.clear();
    fs::write(
        fx.logged(".answers"),
        LINKS_ANSWERS.replace("\"n\": 3, \"ok\": [[\"A\"]]", "\"n\": 3, \"ok\": [[]]"),
    )
    .expect("the answers are written");
    let uncovered = fx.commit(&[("crates/cited.rs", "fn a() { 2; }\n")]);
    fx.git(&["checkout", "-q", "--detach", &head]);
    let run = fx.push(&[(&uncovered, &head)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), LINKS);
    assert!(
        run.stderr.contains(
            "\nmodel-links: tla/Lifecycle.tla: action A of Next is in no completing case's \
             coverage in tla/check.py\n"
        ),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(LINKS_FAILED), "{}", run.stderr);
}

/// Each input of the links check runs it, and a model or file the registry names nowhere runs no check. A
/// change under the links module or the tool's root runs the check and the links cases, a change to
/// `crates/kestrike-tools/src/classes.rs` runs the links check alone, and a change under the tool's cases
/// runs the links cases alone.
#[cfg(target_os = "linux")]
#[test]
fn each_links_input_runs_its_checks() {
    let fx = Fixture::new();
    let base = links(&fx);
    let loaded: Vec<String> = strings(&SELECTION)
        .into_iter()
        .chain(strings(&LINKS))
        .collect();
    let rules: Vec<String> = strings(&LINKS)
        .into_iter()
        .chain(strings(&[LINKS_RUN]))
        .collect();
    let cases: [(&str, Vec<String>); 11] = [
        (REGISTRY, strings(&LINKS)),
        ("tla/Lifecycle.tla", strings(&LINKS)),
        ("tla/Other.tla", vec![]),
        ("crates/plain.rs", vec![]),
        ("tla/check.py", loaded.clone()),
        ("scripts/judge-verus.py", loaded.clone()),
        ("scripts/judge-rc11.py", loaded),
        ("crates/kestrike-tools/src/links/check.rs", rules.clone()),
        (
            "crates/kestrike-tools/src/tools/model_links/command.rs",
            rules,
        ),
        ("crates/kestrike-tools/src/classes.rs", strings(&LINKS)),
        (LINKS_CASES, strings(&[LINKS_RUN])),
    ];
    for (path, expected) in cases {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &base]);
        let text = fs::read_to_string(fx.repo.join(path)).unwrap_or_default();
        let head = fx.commit(&[(path, &format!("{text}\n"))]);
        let run = fx.push(&[(&head, &base)]);
        assert_eq!(run.code, Some(0), "{path}: {}", run.stderr);
        assert_eq!(fx.ran(), expected, "{path}");
    }
}

/// A registry that is not JSON, not an object, or whose model lacks its path runs the links check, which
/// refuses it with one line before its child starts.
#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_links_registry_runs_the_links_check() {
    let fx = Fixture::new();
    let base = links(&fx);
    for (content, line) in [
        (
            "not json",
            "unreadable verification/models/links.json: expected a value at byte 0",
        ),
        (
            "[]",
            "verification/models/links.json: the registry is not an object with ['models', \
             'rows'] among ['models', 'rows']",
        ),
        (
            r#"{"models": [{}], "rows": []}"#,
            "verification/models/links.json: model 0 is not an object with ['kinds', 'path'] \
             among ['kinds', 'path']",
        ),
    ] {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &base]);
        let remote = fx.commit(&[(REGISTRY, content)]);
        let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
        let run = fx.push(&[(&head, &remote)]);
        assert_eq!(run.code, Some(1), "{content}: {}", run.stderr);
        assert!(fx.ran().is_empty(), "{content}: {:?}", fx.ran());
        assert!(
            run.stderr.contains(LINKS_FAILED),
            "{content}: {}",
            run.stderr
        );
        assert!(
            run.stderr.contains(&format!("\nmodel-links: {line}\n")),
            "{content}: {}",
            run.stderr
        );
    }
}

/// A change to the links module under a registry that is not JSON runs the check, which refuses the
/// registry, and the links cases.
#[cfg(target_os = "linux")]
#[test]
fn a_script_change_under_an_unreadable_links_registry_runs_the_self_test() {
    let fx = Fixture::new();
    links(&fx);
    let base = fx.commit(&[(REGISTRY, "not json")]);
    let head = fx.commit(&[(LINKS_MODULE, "\n")]);
    let run = fx.push(&[(&head, &base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), [LINKS_RUN]);
    assert!(run.stderr.contains(LINKS_FAILED), "{}", run.stderr);
}

/// A push that deletes or renames the registry runs the links check, which refuses the tip, also where
/// the push removes the links module with the registry and so runs the links cases too.
#[cfg(target_os = "linux")]
#[test]
fn a_push_that_removes_the_links_registry_runs_the_links_check_of_a_tip_that_keeps_it() {
    let fx = Fixture::new();
    links(&fx);
    let base = fx.commit(&[(LINKS_MODULE, "")]);
    let removals: [(&[&str], Vec<String>); 3] = [
        (&["rm", "-q", "--", REGISTRY], vec![]),
        (&["mv", REGISTRY, "verification/models/old.json"], vec![]),
        (
            &["rm", "-q", "--", REGISTRY, LINKS_MODULE],
            strings(&[LINKS_RUN]),
        ),
    ];
    for (removal, expected) in removals {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &base]);
        fx.git(removal);
        fx.git(&["commit", "-q", "-m", "remove"]);
        let head = fx.git(&["rev-parse", "HEAD"]);
        let run = fx.push(&[(&head, &base)]);
        assert_eq!(run.code, Some(1), "{removal:?}: {}", run.stderr);
        assert_eq!(fx.ran(), expected, "{removal:?}");
        assert!(
            run.stderr
                .contains("model-links: unreadable verification/models/links.json"),
            "{removal:?}: {}",
            run.stderr
        );
        assert!(
            run.stderr.contains(LINKS_FAILED),
            "{removal:?}: {}",
            run.stderr
        );
    }
}

/// Without `origin/main`, a tip that holds the registry and the tool's cases runs every check and both
/// links rows.
#[cfg(target_os = "linux")]
#[test]
fn a_new_branch_without_origin_main_runs_the_links_checks_of_a_tip_with_a_registry() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    links(&fx);
    let head = fx.commit(&[(LINKS_CASES, "")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let expected: Vec<String> = strings(&EVERY)
        .into_iter()
        .chain(strings(&LINKS))
        .chain(strings(&[LINKS_RUN]))
        .collect();
    assert_eq!(fx.ran(), expected);
    assert!(run.reconciled(&head), "{}", run.stderr);
}

/// Without `origin/main`, a tip that holds the links tool and its cases without the registry runs both
/// links rows, and the check refuses the tip.
#[cfg(target_os = "linux")]
#[test]
fn a_new_branch_without_origin_main_runs_the_links_checks_of_a_tip_that_keeps_only_the_check() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    links(&fx);
    fx.commit(&[
        ("crates/kestrike-tools/src/tools/model_links/mod.rs", ""),
        (LINKS_CASES, ""),
    ]);
    fx.git(&["rm", "-q", "--", REGISTRY]);
    fx.git(&["commit", "-q", "-m", "remove"]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains(LINKS_FAILED), "{}", run.stderr);
    let expected: Vec<String> = strings(&EVERY)
        .into_iter()
        .chain(strings(&[LINKS_RUN]))
        .collect();
    assert_eq!(fx.ran(), expected);
    assert!(run.reconciled(&head), "{}", run.stderr);
}

/// The links check's child stays in the process group the hook gives the row, so a SIGTERM to the hook
/// while the child waits ends the whole group, and the hook exits 143.
#[cfg(target_os = "linux")]
#[test]
fn a_sigterm_to_the_hook_while_the_links_child_holds_ends_the_row_s_group_and_the_child() {
    use super::push::{LIMIT, finished, group_ended, signal, waited};
    use crate::process_support::{Pinned, Stat, marker, records};
    let mut fx = Fixture::new();
    let base = links(&fx);
    fx.set("STUB_LINKS_HOLD", "1");
    let head = fx.commit(&[("crates/cited.rs", "fn a() { 2; }\n")]);
    let tool = fx.start(&Fixture::input(&[(&head, &base)]));
    assert!(
        waited(|| fx.logged(".links").exists()),
        "the child publishes its id"
    );
    let pid = marker(&fx.logged(".links")).expect("the child's id reads");
    let pid = String::from_utf8(pid).expect("the child's id is text");
    let pid: libc::pid_t = pid.trim().parse().expect("a process id");
    let child = Pinned::carrying(pid, "STUB_LOG", fx.log.as_os_str()).expect("the child is pinned");
    let own = records(&fx.logged(".links-stat")).expect("the child's record reads");
    assert!(
        child.wrote(&own[0]).expect("the child's record is read"),
        "the stat record is the pinned child's own"
    );
    let group = own[0].group;
    assert_ne!(group, pid, "the child stays in the row's process group");
    assert_eq!(own[0].parent, group, "the child's parent leads the group");
    let leader = Stat::read(group)
        .expect("the row's record reads")
        .expect("the row stands");
    assert_eq!(
        u32::try_from(leader.parent).ok(),
        Some(tool.id()),
        "the row's parent is the hook"
    );
    let sent = std::time::Instant::now();
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    let elapsed = sent.elapsed();
    assert_eq!(run.code, Some(143), "{}", run.stderr);
    assert!(
        elapsed < LIMIT,
        "the hook and the holders of its streams end {elapsed:?} after the signal"
    );
    assert!(group_ended(group), "the row's group {group} ends");
    assert!(waited(|| child.reaped()), "the child {pid} is gone");
}

/// The changed files are counted from the remote commit, so a change the remote already holds runs no check.
#[test]
fn the_diff_starts_at_the_remote_commit() {
    let fx = Fixture::new();
    let first = fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    assert_eq!(fx.push(&[(&head, &first)]).code, Some(0));
    assert!(fx.ran().is_empty());
}

/// A change in an earlier pushed commit selects its checks though the tip changes another file.
#[test]
fn the_diff_covers_every_pushed_commit_not_only_the_tip() {
    let fx = Fixture::new();
    fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    assert_eq!(fx.push(&[(&head, &fx.base)]).code, Some(0));
    assert_eq!(fx.ran(), strings(&SELECTION));
}

/// A remote commit this clone lacks compares the tip with its merge base with `origin/main`.
#[test]
fn an_unknown_remote_commit_compares_against_origin_main() {
    let fx = Fixture::new();
    let head = fx.commit(&[(VERUS_PACKAGE, "// edited\n")]);
    let run = fx.push(&[(&head, &"2".repeat(40))]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(run.reconciled(&head), "{}", run.stderr);
}

/// `ran_selection` pushes a commit of `crates/plain.rs` holding `text` over the base and asserts that the
/// selection checks alone ran.
fn ran_selection(text: &str) {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", text)]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), strings(&SELECTION));
}

/// An added `#[ignore]` attribute runs the selection checks.
#[test]
fn an_ignore_attribute_change_runs_selection_checks() {
    ran_selection("#[ignore = \"slow\"]\nfn t() {}\n");
}

/// A new judge script runs the selection checks.
#[test]
fn a_judge_script_change_runs_selection_checks() {
    let fx = Fixture::new();
    let head = fx.commit(&[("scripts/judge-kani.py", "x = 1\n")]);
    assert_eq!(fx.push(&[(&head, &fx.base)]).code, Some(0));
    assert_eq!(fx.ran(), strings(&SELECTION));
}

/// Every admission input runs the selection checks. Changes to `verification/verus/inventory.json` also run
/// reconciliation, and a change to `crates/kestrike-tools/src/tools/classify_atomics.rs` also runs the links
/// check.
#[test]
fn each_admission_input_runs_its_checks() {
    let fx = Fixture::new();
    let respelled = format!("{}\n", verus_inventory(b"v\n"));
    let cases: [(&str, &str, bool); 5] = [
        ("tla/check.py", "x = 1\n", false),
        ("quint/check.py", "x = 1\n", false),
        (
            "verification/atomics/census.json",
            r#"{"surfaces": []}"#,
            false,
        ),
        ("verification/control-less.json", "[]\n", false),
        (VERUS_INVENTORY, &respelled, true),
    ];
    for (path, content, reconciles) in cases {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &fx.base]);
        let head = fx.commit(&[(path, content)]);
        let run = fx.push(&[(&head, &fx.base)]);
        assert_eq!(run.code, Some(0), "{path}: {}", run.stderr);
        assert_eq!(fx.ran(), strings(&SELECTION), "{path}");
        assert_eq!(run.reconciled(&head), reconciles, "{path}: {}", run.stderr);
    }
    #[cfg(target_os = "linux")]
    {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &fx.base]);
        let base = links(&fx);
        let path = "crates/kestrike-tools/src/tools/classify_atomics.rs";
        let head = fx.commit(&[(path, "fn x() {}\n")]);
        let run = fx.push(&[(&head, &base)]);
        assert_eq!(run.code, Some(0), "{path}: {}", run.stderr);
        let expected: Vec<String> = strings(&SELECTION)
            .into_iter()
            .chain(strings(&LINKS))
            .collect();
        assert_eq!(fx.ran(), expected, "{path}");
    }
}

/// `ran_after` pushes `crates/plain.rs` from `before` to `after` and asserts the checks that ran.
fn ran_after(before: &str, after: &str, expected: &[&str]) {
    let fx = Fixture::new();
    let ignored = fx.commit(&[("crates/plain.rs", before)]);
    let head = fx.commit(&[("crates/plain.rs", after)]);
    let run = fx.push(&[(&head, &ignored)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), strings(expected));
}

/// Renaming an ignored test changes the span from its attribute to its fn name and runs the selection.
#[test]
fn renaming_an_ignored_test_runs_selection_checks() {
    ran_after(
        "#[test]\n#[ignore = \"slow\"]\nfn churn() {}\n",
        "#[test]\n#[ignore = \"slow\"]\nfn churn_renamed() {}\n",
        &SELECTION,
    );
}

/// The span skips another attribute between the ignore and the fn, so a string in it stands for no name.
#[test]
fn renaming_an_ignored_test_behind_another_attribute_runs_selection_checks() {
    let attributes = "#[ignore = \"slow\"]\n#[should_panic(expected = \"fn sentinel\")]\n";
    ran_after(
        &format!("{attributes}fn churn() {{}}\n"),
        &format!("{attributes}fn churn_renamed() {{}}\n"),
        &SELECTION,
    );
}

/// Deleting a file that holds an ignored test runs the selection checks.
#[test]
fn deleting_a_file_with_an_ignored_test_runs_selection_checks() {
    let fx = Fixture::new();
    let ignored = fx.commit(&[("crates/plain.rs", "#[ignore = \"slow\"]\nfn churn() {}\n")]);
    fx.git(&["rm", "-q", "crates/plain.rs"]);
    fx.git(&["commit", "-q", "-m", "delete"]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    assert_eq!(fx.push(&[(&head, &ignored)]).code, Some(0));
    assert_eq!(fx.ran(), strings(&SELECTION));
}

/// An edit beside an ignored test leaves every span equal and runs no check.
#[test]
fn an_edit_beside_an_ignored_test_runs_no_check() {
    ran_after(
        "#[ignore = \"slow\"]\nfn churn() {}\n",
        "fn helper() {}\n\n#[ignore = \"slow\"]\nfn churn() { helper() }\n",
        &[],
    );
}

/// An inventory that is not JSON runs reconciliation on any change, and one that is no object too.
#[cfg(target_os = "linux")]
#[test]
fn a_malformed_verus_inventory_runs_reconciliation() {
    let fx = Fixture::new();
    let head = fx.commit(&[
        ("verification/verus/inventory.json", "not json"),
        ("crates/plain.rs", "edited\n"),
    ]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), strings(&EVERY));
    assert!(run.reconciled(&head), "{}", run.stderr);
    assert!(run.stderr.contains(RECONCILE_FAILED), "{}", run.stderr);
    fx.clear();
    fx.git(&["checkout", "-q", "-b", "other", &fx.base]);
    let remote = fx.commit(&[("verification/verus/inventory.json", "[]")]);
    let later = fx.commit(&[("crates/plain.rs", "again\n")]);
    let run = fx.push(&[(&later, &remote)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(run.reconciled(&later), "{}", run.stderr);
    assert!(run.stderr.contains(RECONCILE_FAILED), "{}", run.stderr);
}

/// A tip pushed on several lines runs each of its checks once.
#[test]
fn every_pushed_ref_is_checked_once_per_commit() {
    let fx = Fixture::new();
    let plain = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let head = fx.commit(&[(VERUS_PACKAGE, "// edited\n")]);
    let run = fx.push(&[(&plain, &fx.base), (&head, &plain), (&head, &plain)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(run.stderr.matches(&reconcile_line(&head)).count(), 1);
}

/// One commit pushed to two refs runs the union of the two lines' checks.
#[test]
fn one_commit_pushed_to_two_refs_runs_the_union_of_their_checks() {
    let fx = Fixture::new();
    let head = fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    let run = fx.push(&[(&head, &head), (&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), strings(&SELECTION));
}

/// An added ignore under `cfg_attr` for Miri runs the selection checks.
#[test]
fn a_miri_ignore_change_runs_selection_checks() {
    // The split keeps `cfg_attr(` and `miri` apart in this file's text, which the checkout's count of Miri
    // ignore attributes reads.
    ran_selection(concat!(
        "#[cfg_attr(",
        "miri, ignore = \"slow\")]\nfn t() {}\n"
    ));
}

/// An ignore under a nested predicate runs the selection checks.
#[test]
fn a_nested_predicate_ignore_change_runs_selection_checks() {
    ran_selection("#[cfg_attr(not(miri), ignore = \"slow\")]\nfn t() {}\n");
}

/// A `cfg_attr` ignore across lines runs the selection checks.
#[test]
fn a_multiline_miri_ignore_change_runs_selection_checks() {
    ran_selection("#[cfg_attr(\n    miri,\n    ignore = \"slow\"\n)]\nfn t() {}\n");
}

/// Ignores with no fn after them span to the end of the file, so a change after them runs the selection.
#[test]
fn ignores_with_no_fn_after_them_select_the_checks_when_their_suffix_changes() {
    ran_after(
        "#[ignore]\n#[ignore]\nconst N: u8 = 1;\n",
        "#[ignore]\n#[ignore]\nconst N: u8 = 2;\n",
        &SELECTION,
    );
}
