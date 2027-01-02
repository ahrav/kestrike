//! The hook's cases of which checks a push runs, started through the tool: each pushes ref lines over the
//! self-test's repository and asserts the stand-in's log, the exit code and the failure lines.

use std::fs;

use super::admit_base::words;
use super::chaos_checks::{CONTRACT_CHECK, JUDGES_RUN};
use super::push::{
    ADMISSION, ADMIT, ARGUMENTS, Fixture, RECONCILE_FAILED, VERUS_INVENTORY, VERUS_PACKAGE, ZERO,
    reconcile_line, verus_inventory,
};
use super::sent::tracks_an_unrelated_root;
#[cfg(target_os = "linux")]
use crate::links::support::{abstraction_row, anchors, declared_models, object, rows};

fn strings(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

/// A `check-runner` that marks its start stands first in the part of `PATH` behind the fixture's two
/// directories. With the stand-in gone the search ends at the guard, which records each check's
/// arguments and fails the check. With the guard gone too the search reaches the later `check-runner`. The
/// fixture's drop then panics over the guard's record. The judges' Cargo row, one of the checks, runs
/// on Linux alone, so the case does too.
#[cfg(target_os = "linux")]
#[test]
fn a_push_without_the_stand_in_starts_the_guard_in_place_of_a_later_python3() {
    use super::push::{executable, fresh, probed_root};
    let later = fresh(probed_root(), "later-check-runner-");
    executable(
        &later.join("check-runner"),
        "#!/bin/sh\n: > \"$0.ran\"\nexit 0\n",
    );
    let ran = later.join("check-runner.ran");
    let host = std::env::var_os("PATH").unwrap_or_default();
    let path = format!("{}:{}", later.display(), host.to_string_lossy());
    let fx = Fixture::with(&[("PATH", &path)]);
    let (held, head) = fx.checks("");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        [CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN, JUDGES_RUN]
    );
    assert!(!fx.logged(".unguarded").exists() && !ran.exists());
    fx.clear();
    fs::remove_file(fx.bin.join("check-runner")).expect("the stand-in is removed");
    let run = fx.push(&[(&head, &held)]);
    let guarded = fs::read_to_string(fx.logged(".unguarded")).expect("the guard's record reads");
    let record = format!("chaos/tools/{CONTRACT_CHECK}\n");
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(guarded, record);
    assert_eq!(fx.ran(), [JUDGES_RUN; 2]);
    assert!(
        !ran.exists(),
        "the guard stands ahead of the later check-runner"
    );
    fs::remove_file(fx.temp.join("guard/check-runner")).expect("the guard is removed");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(ran.exists(), "the search reaches the later check-runner");
    let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(fx)));
    fs::remove_dir_all(&later).expect("the later directory is removed");
    let message = dropped.expect_err("the drop refuses the guard's record");
    assert_eq!(
        message.downcast_ref::<String>(),
        Some(&format!(
            "check-runner started with no stand-in first on PATH: {record}"
        ))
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
    let checks = asked();
    assert_eq!(checks.len(), 2, "{checks:?}");
    assert_eq!(checks[0], printed);
    assert!(
        checks[1].contains("ls-tree") && checks[1].contains("tla/Lifecycle.tla"),
        "{checks:?}"
    );
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    fx.clear();
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let listed = format!(
        "-c core.precomposeUnicode=false ls-tree -z --full-tree {head} -- :(literal){REGISTRY} :(literal)verification :(literal)verification/models"
    );
    assert_eq!(asked(), [listed], "without a base");
}

/// Changing `scripts/test-registry.json` at a tip that holds the verifier's argument rules runs the
/// receipt admission in the tool's image. The image exits 2 at the fixture's tree, so the push exits 1
/// and standard error names the failed command. The hook writes its own lines to standard error, and
/// standard output holds the image's one document.
#[test]
fn an_inventory_change_runs_selection_checks_and_a_failure_blocks() {
    let fx = Fixture::admitting();
    let head = fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let admit = words(&fx.base);
    run.admitted(&[&admit]);
    assert_eq!(run.failures(), [admit.as_str()], "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let documents: Vec<&str> = run.stdout.lines().collect();
    assert!(
        matches!(documents[..], [document] if document.starts_with(r#"{"command": "admit", "code": 2, "#)),
        "the hook writes its lines to standard error: {}",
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
/// diagnostic for the fixture's tree and exits nonzero, as the admission's image does, so the push
/// exits 1 with `SELECT_TESTS` and the admission as its failures, in that order. The control arm
/// pushes the removal of the file, a change of the same path at a tip that lacks it: the admission is
/// the push's one failure, the stand-ins log the same checks, and neither stream names
/// `select-tests`. Both arms run with a comparison base and then as new branches in a clone without
/// `origin/main`.
#[cfg(target_os = "linux")]
#[test]
fn a_tip_that_holds_the_test_inventory_starts_the_selection_check_with_the_tool_s_image() {
    let fx = Fixture::admitting();
    let inventory = "scripts/test-inventory.json";
    let held = fx.commit(&[(inventory, "{}")]);
    fx.git(&["rm", "-q", "--", inventory]);
    fx.git(&["commit", "-q", "-m", "remove"]);
    let lacking = fx.git(&["rev-parse", "HEAD"]);
    let announced = format!("pre-push: {}: {SELECT_TESTS}\n", &held[..12]);
    for based in [true, false] {
        let admit = if based {
            words(&fx.base)
        } else {
            ADMIT.to_owned()
        };
        let admission = format!("pre-push: {}: {admit}\n", &held[..12]);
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
        assert_eq!(
            run.failures(),
            [SELECT_TESTS, admit.as_str()],
            "{based}: {}",
            run.stderr
        );
        run.admitted(&[&admit]);
        assert!(answered(&run), "{based}: {} {}", run.stdout, run.stderr);
        assert!(fx.ran().is_empty(), "{based}: {:?}", fx.ran());
        assert_eq!(run.reconciled(&held), !based, "{based}: {}", run.stderr);
        fx.clear();
        let run = fx.push(&[(&lacking, over_lacking)]);
        assert_eq!(run.code, Some(1), "{based}: {}", run.stderr);
        assert_eq!(run.failures(), [admit.as_str()], "{based}: {}", run.stderr);
        run.admitted(&[&admit]);
        assert!(
            !run.stderr.contains("select-tests") && !run.stdout.contains("select-tests"),
            "{based}: {} {}",
            run.stdout,
            run.stderr
        );
        assert!(fx.ran().is_empty(), "{based}: {:?}", fx.ran());
        assert_eq!(run.reconciled(&lacking), !based, "{based}: {}", run.stderr);
    }
}

/// A registry change at a tip that holds the root of the tool `verify-receipts` announces the
/// admission once and starts the tool's own image with the words `verify-receipts admit`. The image
/// refuses the fixture's tree, so the push exits 1 with the admission as its one failure. The control
/// arm pushes the same change at a tip that lacks the root and holds the verifier's argument rules,
/// as a tip cut ahead of the tool does: the push passes and neither stream names `verify-receipts`. Both arms run with a comparison base and then as new branches in a clone without
/// `origin/main`, where the image reconciles each tip as well.
#[test]
fn a_tip_that_holds_the_verifier_s_argument_rules_starts_the_admission_with_the_tool_s_image() {
    let fx = Fixture::new();
    let registry = ("scripts/test-registry.json", r#"{"rows": []}"#);
    let rules = "crates/kestrike-tools/src/verify_receipts/arguments.rs";
    let ruled = fx.commit(&[(rules, ARGUMENTS)]);
    let lacking = fx.commit(&[registry]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let with = fx.commit(&[(ADMISSION, ARGUMENTS)]);
    let held = fx.commit(&[registry]);
    for based in [true, false] {
        if !based {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            tracks_an_unrelated_root(|args| fx.git(args));
        }
        let (over_held, over_lacking) = if based {
            (with.as_str(), ruled.as_str())
        } else {
            (ZERO, ZERO)
        };
        fx.clear();
        let admit = if based {
            words(&fx.base)
        } else {
            ADMIT.to_owned()
        };
        let run = fx.push(&[(&held, over_held)]);
        assert_eq!(run.code, Some(1), "{based}: {}", run.stderr);
        run.admitted(&[&admit]);
        assert_eq!(run.failures(), [admit.as_str()], "{based}: {}", run.stderr);
        assert!(fx.ran().is_empty(), "{based}: {:?}", fx.ran());
        assert_eq!(run.reconciled(&held), !based, "{based}: {}", run.stderr);
        fx.clear();
        let run = fx.push(&[(&lacking, over_lacking)]);
        assert_eq!(run.code, Some(0), "{based}: {}", run.stderr);
        assert!(
            !run.stderr.contains("verify-receipts") && !run.stdout.contains("verify-receipts"),
            "{based}: {} {}",
            run.stdout,
            run.stderr
        );
        assert!(fx.ran().is_empty(), "{based}: {:?}", fx.ran());
        assert_eq!(run.reconciled(&lacking), !based, "{based}: {}", run.stderr);
    }
}

/// A file under `verification/intake/`, a line feed in its name included, runs the selection checks, and a
/// sibling directory whose name only starts the same runs none.
#[test]
fn an_intake_row_change_runs_selection_checks() {
    let fx = Fixture::admitting();
    for path in [
        "verification/intake/dsw-4.json",
        "verification/intake/exclusions/old/notes.md",
        "verification/intake/old\nrow.md",
    ] {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &fx.base]);
        let head = fx.commit(&[(path, "{}\n")]);
        let run = fx.push(&[(&head, &fx.base)]);
        assert_eq!(run.code, Some(1), "{path:?}: {}", run.stderr);
        run.admitted(&[&words(&fx.base)]);
        assert!(fx.ran().is_empty(), "{path:?}: {:?}", fx.ran());
    }
    fx.clear();
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let head = fx.commit(&[("verification/intake-old/dsw-4.json", "{}\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    run.admitted(&[]);
    assert!(fx.ran().is_empty());
}

/// A change to a source the Verus inventory names runs reconciliation.
#[cfg(target_os = "linux")]
#[test]
fn a_verus_source_change_runs_reconciliation() {
    let fx = Fixture::admitting();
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
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let admit = words(&fx.base);
    run.admitted(&[&admit]);
    assert_eq!(run.failures(), [admit.as_str()], "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(run.reconciled(&reviewed), "{}", run.stderr);
}

/// A change to a file no check reads runs no check.
#[test]
fn an_unrelated_change_runs_no_check() {
    let fx = Fixture::admitting();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    run.admitted(&[]);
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

fn ahead(run: &super::push::Run, tip: &str) -> bool {
    let admission = run
        .stderr
        .find(&format!("pre-push: {}: {ADMIT}", &tip[..12]));
    admission.is_some() && admission < run.stderr.find(&reconcile_line(tip))
}

/// A new branch in a clone without `origin/main` runs every check its tip holds: the admission, whose
/// image refuses the fixture's tree, and then the reconciliation.
#[test]
fn a_new_branch_without_origin_main_runs_every_check() {
    let fx = Fixture::admitting();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    run.admitted(&[ADMIT]);
    assert_eq!(run.failures(), [ADMIT], "{}", run.stderr);
    assert!(ahead(&run, &head), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(run.reconciled(&head), "{}", run.stderr);
}

#[cfg(target_os = "linux")]
const REGISTRY: &str = "verification/models/links.json";
#[cfg(target_os = "linux")]
const LINKS_RUN: &str =
    "cargo test --locked --package kestrike-tools --lib --test tools -- links:: model_links::";
#[cfg(target_os = "linux")]
const LINKS_FAILED: &str = "failed: bash scripts/tool.sh model-links check";
#[cfg(target_os = "linux")]
const LINKS_MODULE: &str = "crates/kestrike-tools/src/links/mod.rs";
#[cfg(target_os = "linux")]
const LINKS_CASES: &str = "crates/kestrike-tools/tests/model_links/mod.rs";

#[cfg(target_os = "linux")]
fn links(fx: &Fixture) -> String {
    let (models, registry) = declared_models("crates/cited.rs", "fn a(", None);
    let mut files: Vec<_> = models
        .iter()
        .map(|(path, body)| (path.as_str(), body.as_str()))
        .collect();
    files.extend([
        (REGISTRY, registry.as_str()),
        ("tla/Other.fixture", "o\n"),
        ("crates/cited.rs", "fn a() {}\n"),
    ]);
    fx.commit(&files)
}

/// A change to a file a registry row cites runs the links check. A registry the check refuses fails the
/// push with a diagnostic naming the registry and the unenrolled model. A model action outside the
/// compiled coverage also blocks the push.
#[cfg(target_os = "linux")]
#[test]
fn a_cited_file_change_runs_the_links_check_and_a_failure_blocks() {
    let fx = Fixture::new();
    let base = links(&fx);
    let head = fx.commit(&[("crates/cited.rs", "fn a() { 1; }\n")]);
    let run = fx.push(&[(&head, &base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.linked(&head), "{}", run.stderr);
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
    fx.git(&["checkout", "-q", "--detach", &head]);
    let model_path = "tla/Lifecycle.tla";
    let model = fs::read_to_string(fx.repo.join(model_path)).expect("the model reads");
    let registry = fs::read_to_string(fx.repo.join(REGISTRY)).expect("the registry reads");
    let mut action = String::from("Planted");
    while model.contains(&action) || registry.contains(&action) {
        action.push('X');
    }
    let model = model.replacen(
        "Next == ",
        &format!("{action} == TRUE\nNext == {action} \\/ "),
        1,
    );
    let mut registry = kestrike_tools::json::parse_unique(&registry).expect("the registry parses");
    rows(&mut registry).push(abstraction_row(model_path, &action));
    let uncovered = fx.commit(&[
        (model_path, &model),
        (REGISTRY, &kestrike_tools::json::line(&registry)),
    ]);
    fx.git(&["checkout", "-q", "--detach", &head]);
    let run = fx.push(&[(&uncovered, &head)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.linked(&uncovered), "{}", run.stderr);
    assert_eq!(
        run.stderr
            .lines()
            .filter(|line| line.starts_with("model-links: "))
            .collect::<Vec<_>>(),
        [format!(
            "model-links: {model_path}: action {action} of Next is in no completing case's coverage in the TLC runner"
        )],
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(LINKS_FAILED), "{}", run.stderr);
}

/// The last registry cites no model: each of its rows gives up its anchor on the model, so the alias stands
/// in the enrollment alone. A planner that reads the cited paths and not the enrolled ones starts no check
/// for that push. The check refuses such rows, and its line shows that it ran.
#[cfg(target_os = "linux")]
#[test]
fn a_backing_file_change_for_an_enrolled_alias_runs_the_links_check() {
    let fx = Fixture::new();
    let ordinary = links(&fx);
    let model = "tla/Lifecycle.tla";
    let backing = "models/Body.tla";
    let source = fs::read_to_string(fx.repo.join(model)).unwrap();
    fx.commit(&[(backing, &source)]);
    let base = fx.link(model, "../models/Body.tla");
    let control = fx.commit(&[(backing, &format!("{source}\n"))]);
    fx.git(&["checkout", "-q", "--detach", &ordinary]);
    let run = fx.push(&[(&control, &base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stdout
            .contains("maps every action of its enrolled models")
    );
    fx.clear();
    fx.git(&["checkout", "-q", "--detach", &control]);
    let changed = source.replacen("Next == ", "PanelOnly == TRUE\nNext == PanelOnly \\/ ", 1);
    let tip = fx.commit(&[(backing, &changed)]);
    fx.git(&["checkout", "-q", "--detach", &ordinary]);
    let run = fx.push(&[(&tip, &control)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.linked(&tip));
    assert!(run.stderr.contains(
        "tla/Lifecycle.tla: action PanelOnly of Next is in no completing case's coverage"
    ));

    fx.clear();
    fx.git(&["checkout", "-q", "--detach", &control]);
    let registry = fs::read_to_string(fx.repo.join(REGISTRY)).unwrap();
    fx.commit(&[("models/links.json", &registry)]);
    let base = fx.link("verification/models", "../models");
    let tip = fx.commit(&[(backing, &changed)]);
    fx.git(&["checkout", "-q", "--detach", &ordinary]);
    let run = fx.push(&[(&tip, &base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.linked(&tip));
    assert!(run.stderr.contains(
        "tla/Lifecycle.tla: action PanelOnly of Next is in no completing case's coverage"
    ));

    fx.clear();
    fx.git(&["checkout", "-q", "--detach", &control]);
    let mut uncited = kestrike_tools::json::parse_unique(&registry).expect("the registry parses");
    for row in rows(&mut uncited) {
        let row = object(row);
        anchors(row).pop();
        if anchors(row).is_empty() {
            row.remove("anchors");
        }
    }
    let base = fx.commit(&[(REGISTRY, &kestrike_tools::json::line(&uncited))]);
    let tip = fx.commit(&[(backing, &format!("{source}\n\n"))]);
    fx.git(&["checkout", "-q", "--detach", &ordinary]);
    let run = fx.push(&[(&tip, &base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.linked(&tip), "{}", run.stderr);
    assert!(
        run.stderr.contains(
            ": no anchor on tla/Lifecycle.tla records the digest of the action's definition;"
        ),
        "{}",
        run.stderr
    );
}

#[cfg(target_os = "linux")]
#[test]
fn links_checks_registry_parent_removal_and_unbased_presence() {
    for (parent, backup, link) in [
        ("verification/models", "saved/links.json", "../saved"),
        ("verification", "saved/models/links.json", "saved"),
    ] {
        let fx = Fixture::new();
        links(&fx);
        let registry = fs::read_to_string(fx.repo.join(REGISTRY)).unwrap();
        fx.commit(&[(backup, &registry)]);
        let linked = fx.link(parent, link);
        fx.git(&["rm", "-q", "--", parent]);
        fx.git(&["commit", "-q", "-m", "remove alias"]);
        let absent = fx.git(&["rev-parse", "HEAD"]);
        let run = fx.push(&[(&absent, &linked)]);
        assert!(run.linked(&absent), "{}", run.stderr);
        assert!(
            run.stderr
                .contains("unreadable verification/models/links.json"),
            "{}",
            run.stderr
        );
        assert_eq!(run.code, Some(1));
        fx.clear();
        fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
        tracks_an_unrelated_root(|args| fx.git(args));
        let run = fx.push(&[(&linked, ZERO)]);
        assert!(run.linked(&linked), "{}", run.stderr);
        assert!(
            run.stdout
                .contains("maps every action of its enrolled models"),
            "{}",
            run.stderr
        );
        let run = fx.push(&[(&absent, ZERO)]);
        assert!(!run.linked(&absent), "{}", run.stderr);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn checkout_attributes_for_a_registry_dependency_run_links() {
    let fx = Fixture::new();
    let base = links(&fx);
    let tip = fx.commit(&[(
        "verification/models/.gitattributes",
        "links.json working-tree-encoding=UTF-16\n",
    )]);
    let run = fx.push(&[(&tip, &base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.linked(&tip), "{}", run.stderr);
    let named = "its worktree holds \"verification/models/links.json\" otherwise than ";
    assert!(run.stderr.contains(named), "{}", run.stderr);
}

/// Among the TLA fixtures, only enrolled models select a links row. The links module and the
/// tool root select both links rows; `acceptance/mod.rs` selects the links check alone.
#[cfg(target_os = "linux")]
#[test]
fn each_links_input_runs_its_checks() {
    let fx = Fixture::admitting();
    let base = links(&fx);
    let cases = [
        (REGISTRY, false, vec![], true),
        ("tla/Lifecycle.tla", true, vec![], true),
        ("tla/Identity.tla", true, vec![], true),
        ("tla/Recovery.tla", true, vec![], true),
        ("tla/Device.tla", true, vec![], true),
        ("tla/Other.fixture", true, vec![], false),
        ("crates/plain.rs", false, vec![], false),
        (
            "crates/kestrike-tools/src/links/check.rs",
            false,
            strings(&[LINKS_RUN]),
            true,
        ),
        (
            "crates/kestrike-tools/src/tools/model_links/command.rs",
            false,
            strings(&[LINKS_RUN]),
            true,
        ),
        ("crates/kestrike-tools/src/classes.rs", false, vec![], true),
        (
            "crates/kestrike-tools/src/acceptance/mod.rs",
            false,
            vec![],
            true,
        ),
        (LINKS_CASES, false, strings(&[LINKS_RUN]), false),
        (
            "crates/kestrike-tools/tests/chaos_receipt_replay/streams.rs",
            false,
            strings(&[LINKS_RUN]),
            false,
        ),
        (
            "crates/kestrike-tools/tests/pre_push_checks/file_size.rs",
            false,
            strings(&[LINKS_RUN]),
            false,
        ),
        (
            "crates/kestrike-tools/tests/pre_push_checks/push.rs",
            false,
            strings(&[LINKS_RUN]),
            false,
        ),
    ];
    for (path, admits, expected, links) in cases {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &base]);
        let text = fs::read_to_string(fx.repo.join(path)).unwrap_or_default();
        let head = fx.commit(&[(path, &format!("{text}\n"))]);
        let run = fx.push(&[(&head, &base)]);
        assert_eq!(run.code, Some(i32::from(admits)), "{path}: {}", run.stderr);
        run.admitted(&[words(&fx.base).as_str()][..usize::from(admits)]);
        assert_eq!(
            run.failures().len(),
            usize::from(admits),
            "{path}: {}",
            run.stderr
        );
        assert_eq!(fx.ran(), expected, "{path}");
        assert_eq!(run.linked(&head), links, "{path}: {}", run.stderr);
        let passes = run.stdout.lines().filter(|line| *line == "model-links: verification/models/links.json maps every action of its enrolled models").count();
        assert_eq!(passes, usize::from(links), "{path}: {}", run.stdout);
    }
}

/// A registry that is not JSON, not an object, or whose model lacks its path runs the links check, which
/// refuses it with one line.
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
/// links rows. The admission's image refuses the fixture's tree and is the push's one failure.
#[cfg(target_os = "linux")]
#[test]
fn a_new_branch_without_origin_main_runs_the_links_checks_of_a_tip_with_a_registry() {
    let fx = Fixture::admitting();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    links(&fx);
    let head = fx.commit(&[(LINKS_CASES, "")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    run.admitted(&[ADMIT]);
    assert_eq!(run.failures(), [ADMIT], "{}", run.stderr);
    assert!(ahead(&run, &head), "{}", run.stderr);
    assert_eq!(fx.ran(), [LINKS_RUN]);
    assert!(run.linked(&head), "{}", run.stderr);
    assert!(run.reconciled(&head), "{}", run.stderr);
}

/// Without `origin/main`, a tip that holds the links tool and its cases without the registry runs both
/// links rows, and the check refuses the tip.
#[cfg(target_os = "linux")]
#[test]
fn a_new_branch_without_origin_main_runs_the_links_checks_of_a_tip_that_keeps_only_the_check() {
    let fx = Fixture::admitting();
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
    run.admitted(&[ADMIT]);
    assert_eq!(run.failures().len(), 2, "{}", run.stderr);
    assert!(ahead(&run, &head), "{}", run.stderr);
    assert_eq!(fx.ran(), [LINKS_RUN]);
    assert!(run.reconciled(&head), "{}", run.stderr);
}

/// The changed files are counted from the remote commit, so a change the remote already holds runs no check.
#[test]
fn the_diff_starts_at_the_remote_commit() {
    let fx = Fixture::admitting();
    let first = fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, &first)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    run.admitted(&[]);
    assert!(fx.ran().is_empty());
}

/// `admitted_alone` asserts that the receipt admission is the one check of the push `run`: the hook
/// announced it once with the fixture's base, the image's refusal of the fixture's tree is the
/// push's one failure, the push exits 1 and the stand-ins logged no check.
#[track_caller]
fn admitted_alone(fx: &Fixture, run: &super::push::Run) {
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let admit = words(&fx.base);
    run.admitted(&[&admit]);
    assert_eq!(run.failures(), [admit.as_str()], "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// A change in an earlier pushed commit selects its checks though the tip changes another file.
#[test]
fn the_diff_covers_every_pushed_commit_not_only_the_tip() {
    let fx = Fixture::admitting();
    fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    admitted_alone(&fx, &fx.push(&[(&head, &fx.base)]));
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
    let fx = Fixture::admitting();
    let head = fx.commit(&[("crates/plain.rs", text)]);
    admitted_alone(&fx, &fx.push(&[(&head, &fx.base)]));
}

/// An added `#[ignore]` attribute runs the selection checks.
#[test]
fn an_ignore_attribute_change_runs_selection_checks() {
    ran_selection("#[ignore = \"slow\"]\nfn t() {}\n");
}

/// A new judge script runs the selection checks.
#[test]
fn a_judge_script_change_runs_selection_checks() {
    let fx = Fixture::admitting();
    let head = fx.commit(&[("scripts/judge-kani.py", "plain words\n")]);
    admitted_alone(&fx, &fx.push(&[(&head, &fx.base)]));
}

/// Each listed input triggers receipt admission. `verification/verus/inventory.json` also triggers
/// reconciliation, and `crates/kestrike-tools/src/tools/classify_atomics.rs` also triggers the links
/// check.
#[test]
fn each_admission_input_runs_its_checks() {
    let fx = Fixture::admitting();
    let respelled = format!("{}\n", verus_inventory(b"v\n"));
    let cases: [(&str, &str, bool); 4] = [
        ("quint/session.qnt", "module session {}\n", false),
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
        assert_eq!(run.code, Some(1), "{path}: {}", run.stderr);
        let admit = words(&fx.base);
        run.admitted(&[&admit]);
        assert_eq!(run.failures(), [admit.as_str()], "{path}: {}", run.stderr);
        assert_eq!(ahead(&run, &head), reconciles, "{path}: {}", run.stderr);
        assert_eq!(run.reconciled(&head), reconciles, "{path}: {}", run.stderr);
        assert!(fx.ran().is_empty(), "{path}: {:?}", fx.ran());
    }
    #[cfg(target_os = "linux")]
    {
        fx.clear();
        fx.git(&["checkout", "-q", "--detach", &fx.base]);
        let base = links(&fx);
        let path = "crates/kestrike-tools/src/tools/classify_atomics.rs";
        let head = fx.commit(&[(path, "fn x() {}\n")]);
        let run = fx.push(&[(&head, &base)]);
        assert_eq!(run.code, Some(1), "{path}: {}", run.stderr);
        let admit = words(&fx.base);
        run.admitted(&[&admit]);
        assert_eq!(run.failures(), [admit.as_str()], "{path}: {}", run.stderr);
        assert!(fx.ran().is_empty(), "{path}: {:?}", fx.ran());
        assert!(run.linked(&head), "{path}: {}", run.stderr);
    }
}

/// `ran_after` pushes `crates/plain.rs` from `before` to `after` and asserts the checks that ran: the
/// receipt admission alone where `admits` holds.
fn ran_after(before: &str, after: &str, admits: bool) {
    let fx = Fixture::admitting();
    let ignored = fx.commit(&[("crates/plain.rs", before)]);
    let head = fx.commit(&[("crates/plain.rs", after)]);
    let run = fx.push(&[(&head, &ignored)]);
    if admits {
        admitted_alone(&fx, &run);
    } else {
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        run.admitted(&[]);
        assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    }
}

/// Renaming an ignored test changes the span from its attribute to its fn name and runs the selection.
#[test]
fn renaming_an_ignored_test_runs_selection_checks() {
    ran_after(
        "#[test]\n#[ignore = \"slow\"]\nfn churn() {}\n",
        "#[test]\n#[ignore = \"slow\"]\nfn churn_renamed() {}\n",
        true,
    );
}

/// The span skips another attribute between the ignore and the fn, so a string in it stands for no name.
#[test]
fn renaming_an_ignored_test_behind_another_attribute_runs_selection_checks() {
    let attributes = "#[ignore = \"slow\"]\n#[should_panic(expected = \"fn sentinel\")]\n";
    ran_after(
        &format!("{attributes}fn churn() {{}}\n"),
        &format!("{attributes}fn churn_renamed() {{}}\n"),
        true,
    );
}

/// Deleting a file that holds an ignored test runs the selection checks.
#[test]
fn deleting_a_file_with_an_ignored_test_runs_selection_checks() {
    let fx = Fixture::admitting();
    let ignored = fx.commit(&[("crates/plain.rs", "#[ignore = \"slow\"]\nfn churn() {}\n")]);
    fx.git(&["rm", "-q", "crates/plain.rs"]);
    fx.git(&["commit", "-q", "-m", "delete"]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    admitted_alone(&fx, &fx.push(&[(&head, &ignored)]));
}

/// An edit beside an ignored test leaves every span equal and runs no check.
#[test]
fn an_edit_beside_an_ignored_test_runs_no_check() {
    ran_after(
        "#[ignore = \"slow\"]\nfn churn() {}\n",
        "fn helper() {}\n\n#[ignore = \"slow\"]\nfn churn() { helper() }\n",
        false,
    );
}

/// An inventory that is not JSON runs reconciliation on any change, and one that is no object too.
#[cfg(target_os = "linux")]
#[test]
fn a_malformed_verus_inventory_runs_reconciliation() {
    let fx = Fixture::admitting();
    let head = fx.commit(&[
        ("verification/verus/inventory.json", "not json"),
        ("crates/plain.rs", "edited\n"),
    ]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    run.admitted(&[&words(&fx.base)]);
    assert_eq!(run.failures().len(), 2, "{}", run.stderr);
    assert!(run.stderr.contains(RECONCILE_FAILED), "{}", run.stderr);
    assert!(ahead(&run, &head), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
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
    let fx = Fixture::admitting();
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
    let fx = Fixture::admitting();
    let head = fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    admitted_alone(&fx, &fx.push(&[(&head, &head), (&head, &fx.base)]));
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
        true,
    );
}
