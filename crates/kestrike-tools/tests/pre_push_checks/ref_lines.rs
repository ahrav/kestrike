//! The hook's cases of the ref lines and the tree a check reads, started through the tool: the checks read
//! the pushed commit, a deletion and a blank line run nothing, a malformed line, a field shaped as an
//! option among them, and a failed Git read end the push with exit 2, and a path outside ASCII is read
//! whatever the locale.

use std::fs;

use super::chaos_checks::{CONTRACT_CHECK, contract_command};
use super::push::{
    BINARY, Fixture, NO_REF_LINE, RECONCILE_FAILED, RECONCILE_PASSED, STUB, VALIDATOR,
    VERUS_SOURCE, ZERO, finished, spawn_with_input, top,
};

fn unnamed(fx: &Fixture, input: &str) -> super::push::Tool {
    let mut command = fx.command(BINARY);
    command.arg(top()).args(["pre-push-checks", ""]);
    spawn_with_input(&mut command, input)
}

/// The checks run the pushed commit's scripts, a failure there fails the push though the working tree's
/// copy passes, and the worktree is removed.
#[test]
fn checks_run_on_the_pushed_commit_not_the_working_tree() {
    let fx = Fixture::checking();
    let held = fx.commit(&[(VALIDATOR, "# exit 4\n")]);
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    fs::write(fx.repo.join(VALIDATOR), STUB).expect("the working copy is written");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        run.failures(),
        [format!(
            "{}: tip {}: incomplete validator output or unexpected exit Some(4)",
            contract_command(),
            &head[..12]
        )],
        "{}",
        run.stderr
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A deleted ref runs no check and passes, its local id the null id of either object format, 40 or 64
/// zeros: the tool starts no Git command that names the null id.
#[test]
fn a_deletion_runs_no_check() {
    let mut fx = Fixture::new();
    let trace = fx.temp.join("trace");
    fx.set("GIT_TRACE", trace.clone());
    for null in [ZERO.to_owned(), "0".repeat(64)] {
        let deletion = format!(
            "(delete) {null} refs/heads/gone {}\n",
            "1".repeat(null.len())
        );
        let run = finished(unnamed(&fx, &deletion));
        assert_eq!(run.code, Some(0), "{null}: {}", run.stderr);
        assert!(run.stderr.is_empty(), "{null}: {}", run.stderr);
        assert!(fx.ran().is_empty(), "{null}: {:?}", fx.ran());
        let traced = fs::read_to_string(&trace).unwrap_or_default();
        assert!(!traced.contains(&null), "{null}: {traced}");
    }
    fx.unset("GIT_TRACE");
}

/// A ref line of other than four fields exits 2 and names the line.
#[test]
fn a_malformed_ref_line_fails() {
    let fx = Fixture::new();
    let run = finished(unnamed(&fx, "ref-update\n"));
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert_eq!(run.stderr, "pre-push: malformed ref line: 'ref-update'\n");
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(fx.ran().is_empty());
}

/// A start whose standard input holds no ref line, none at all or blank lines alone, checks no commit:
/// Git starts the hook so for a push that sends nothing, and a person does who starts the tool without
/// the lines. The tool says so in one line on standard error and exits 0, to a named remote and to an
/// unnamed one, and runs no check. The wrong implementation ends such a start with exit 0 and no line,
/// which a caller reads as a pass of the push's checks.
#[test]
fn a_start_with_no_ref_line_says_that_no_commit_was_checked_and_exits_0() {
    let fx = Fixture::new();
    for input in ["", "\n", " \t\n\n"] {
        for run in [finished(unnamed(&fx, input)), finished(fx.start(input))] {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(0), "", NO_REF_LINE),
                "{input:?}"
            );
        }
        assert!(fx.ran().is_empty(), "{input:?}: {:?}", fx.ran());
    }
}

/// A push with a ref line whose local or remote field is shaped as an option exits 2 with the malformed
/// line's sentence, also where a line Git could have written stands before it and the destination is
/// named: the tool checks every line's form before its first Git read, so it starts no Git command,
/// creates no file and runs no check. The control is the push of the first line alone, which traces Git
/// commands and runs its checks.
#[test]
fn a_ref_line_with_an_option_as_a_field_exits_2_before_any_git_read() {
    let mut fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    let trace = fx.temp.join("trace");
    fx.set("GIT_TRACE", trace.clone());
    let valid = Fixture::input(&[(&head, &fx.base)]);
    for (local, remote) in [
        ("--output=../made", fx.base.as_str()),
        (head.as_str(), "--output=../made"),
    ] {
        let line = format!("refs/heads/x {local} refs/heads/x {remote}");
        let run = finished(fx.start(&format!("{valid}{line}\n")));
        assert_eq!(run.code, Some(2), "{line}: {}", run.stderr);
        assert_eq!(
            run.stderr,
            format!("pre-push: malformed ref line: '{line}'\n")
        );
        assert!(run.stdout.is_empty(), "{line}: {}", run.stdout);
        assert!(!trace.exists(), "{line}: a Git command started");
        assert!(!fx.temp.join("made").exists(), "{line}: a file is made");
        assert!(fx.ran().is_empty(), "{line}: {:?}", fx.ran());
    }
    let run = finished(fx.start(&valid));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(trace.exists(), "no Git command started");
    assert_eq!(fx.ran(), [CONTRACT_CHECK; 2]);
    fx.unset("GIT_TRACE");
    assert_eq!(fx.worktrees(), 1);
}

/// An `origin/main` that names a missing object exits 2 with Git's merge-base failure and prints no
/// skipped scan.
#[test]
fn an_unreadable_origin_main_fails_the_push_with_a_git_error() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let reference = fx.repo.join(".git/refs/remotes/origin/main");
    super::push::directory(reference.parent().expect("the ref has a parent"), 0o755);
    fs::write(&reference, format!("{}\n", "1".repeat(40))).expect("the ref is written");
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("pre-push: git merge-base refs/remotes/origin/main"),
        "{}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("weakened-test scan skipped"),
        "{}",
        run.stderr
    );
}

/// A source path outside ASCII that the inventory names selects reconciliation under the C locale and
/// under an ISO-8859-1 locale where the host has one installed, since the locale plays no part in what the
/// tool reads.
#[cfg(target_os = "linux")]
#[test]
fn a_non_ascii_verus_source_selects_reconciliation_under_a_non_utf8_locale() {
    let mut fx = Fixture::new();
    let source = "crates/caf\u{e9}.rs";
    let digest = "73324e1ab1db72ee9eb4fdf1c90a586d67e00ab58330d1cbfea26ecd0a77fa4d";
    let base = fx.commit(&[
        (
            "verification/verus/inventory.json",
            &format!(
                "{{\"sources\": {{\"{VERUS_SOURCE}\": \"{digest}\", \"{source}\": \"{digest}\"}}, \"rows\": \
                 [{{\"item\": \"v\", \"class\": \"excluded\", \"source\": \"{VERUS_SOURCE}\"}}, {{\"item\": \
                 \"c\", \"class\": \"excluded\", \"source\": \"{source}\"}}]}}"
            ),
        ),
        (source, "v\n"),
    ]);
    let edited = "68f01b289aedcf28e96fce1f9444365e83b9bfc7e1bf32df20f1f15966835316";
    let inventory = fs::read_to_string(fx.repo.join("verification/verus/inventory.json"))
        .expect("the inventory reads")
        .replace(
            &format!("\"{source}\": \"{digest}\""),
            &format!("\"{source}\": \"{edited}\""),
        );
    let matching = fx.commit(&[
        ("verification/verus/inventory.json", &inventory),
        (source, "edited\n"),
    ]);
    let head = fx.commit(&[(source, "stale\n")]);
    let installed = std::process::Command::new("locale")
        .arg("-a")
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    let latin = ["en_US.iso88591", "en_US.ISO-8859-1"]
        .into_iter()
        .find(|name| installed.split_whitespace().any(|line| line == *name));
    for locale in std::iter::once("C").chain(latin) {
        fx.clear();
        fx.set("LC_ALL", locale);
        let run = fx.push(&[(&matching, &base)]);
        assert_eq!(run.code, Some(0), "{locale}: {}", run.stderr);
        assert!(run.reconciled(&matching), "{locale}: {}", run.stderr);
        let passed = format!("{}{}", run.stdout, run.stderr);
        assert!(passed.contains(RECONCILE_PASSED), "{locale}: {passed}");
        fx.clear();
        let run = fx.push(&[(&head, &matching)]);
        assert_eq!(run.code, Some(1), "{locale}: {}", run.stderr);
        assert!(fx.ran().is_empty(), "{locale}: {:?}", fx.ran());
        assert!(run.reconciled(&head), "{locale}: {}", run.stderr);
        assert!(
            run.stderr.contains(RECONCILE_FAILED),
            "{locale}: {}",
            run.stderr
        );
        let refusal = format!(
            "judge-verus: inventory source {source} changed since its digest was reviewed\n"
        );
        assert!(run.stderr.contains(&refusal), "{locale}: {}", run.stderr);
    }
}
