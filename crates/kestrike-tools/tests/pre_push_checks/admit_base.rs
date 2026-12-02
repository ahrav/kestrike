use super::push::{Fixture, STUB, ZERO};

const SCRIPT: &str = "scripts/verify-receipts.py";
const SELECTION: [&str; 2] = ["test-select-tests.py", "verify-receipts.py admit"];
const EVERY: [&str; 3] = [
    "test-select-tests.py",
    "verify-receipts.py admit",
    "judge-verus.py reconcile",
];
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const REFUSED: &str = "echo 'fatal: refused by the stand-in' >&2; exit 128";

/// The pre-push tool reads the quoted `"--base"` in this script as the sign that its `admit` takes
/// `--base`.
fn taught() -> String {
    format!("{STUB}BASE = \"--base\"\n")
}

fn words(base: &str) -> String {
    format!("python3 scripts/verify-receipts.py admit --base {base}")
}

fn admitted(base: &str) -> Vec<String> {
    vec![
        "test-select-tests.py".to_owned(),
        format!("verify-receipts.py admit --base {base}"),
    ]
}

fn first_and_head(fx: &Fixture) -> (String, String) {
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let first = fx.commit(&[(SCRIPT, &taught())]);
    let head = fx.commit(&[("verification/obligations.json", "{}")]);
    (first, head)
}

#[test]
fn admit_names_the_tips_merge_base_with_origin_main_at_a_tip_whose_script_takes_a_base() {
    let fx = Fixture::new();
    let plain = fx.commit(&[("verification/control-less.json", "{}")]);
    let run = fx.push(&[(&plain, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    let (first, head) = first_and_head(&fx);
    let lacked = "2".repeat(40);
    let announced = format!("pre-push: {}: {}", &head[..12], words(&fx.base));
    for remote in [fx.base.as_str(), &first, ZERO, &lacked] {
        fx.clear();
        let run = fx.push(&[(&head, remote)]);
        assert_eq!(run.code, Some(0), "{remote}: {}", run.stderr);
        assert_eq!(fx.ran(), admitted(&fx.base), "{remote}");
        assert!(
            run.stderr.lines().any(|line| line == announced),
            "{remote}: {}",
            run.stderr
        );
    }
}

#[test]
fn a_failed_admission_with_a_base_is_listed_with_its_base() {
    let fx = Fixture::new();
    let (first, head) = first_and_head(&fx);
    let run = fx.push_with(&[(&head, &first)], &[("verify_receipts", 4)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
    let lines: Vec<&str> = run.stderr.lines().collect();
    let announced = format!("pre-push: {}: {}", &head[..12], words(&fx.base));
    let failed = format!("pre-push: failed: {}", words(&fx.base));
    assert!(lines.contains(&announced.as_str()), "{}", run.stderr);
    assert!(lines.contains(&failed.as_str()), "{}", run.stderr);
}

#[test]
fn the_admission_names_the_merge_base_with_origin_main_where_it_stands() {
    let fx = Fixture::new();
    let ahead = fx.commit(&[("crates/plain.rs", "ahead\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &ahead]);
    let (first, head) = first_and_head(&fx);
    let run = fx.push(&[(&head, &first)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
    fx.git(&["merge", "-q", "--no-edit", &ahead]);
    let merged = fx.git(&["rev-parse", "HEAD"]);
    fx.clear();
    let run = fx.push(&[(&merged, &head)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), Vec::<String>::new());
    let tip = fx.commit(&[("verification/intake/a-row.json", "{}")]);
    fx.clear();
    let run = fx.push(&[(&tip, &merged)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&ahead));
    fx.clear();
    let run = fx.push(&[(&merged, &head), (&merged, &first)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&ahead));
    fx.clear();
    let run = fx.push(&[(&head, &first)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
}

#[test]
fn admit_names_no_base_without_origin_main_a_shared_history_or_a_script_that_takes_one() {
    let fx = Fixture::new();
    let untaught = fx.commit(&[("verification/obligations.json", "{}")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let single = fx.commit(&[(SCRIPT, &format!("{STUB}BASE = '--base'\n"))]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let first = fx.commit(&[(SCRIPT, &taught())]);
    let run = fx.push(&[(&untaught, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    fx.clear();
    let run = fx.push(&[(&first, &untaught)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
    fx.clear();
    let run = fx.push(&[(&single, &untaught)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    let root = fx.git(&["commit-tree", EMPTY_TREE, "-m", "an unrelated root"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &root]);
    fx.clear();
    let run = fx.push(&[(&first, &untaught)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    fx.clear();
    let run = fx.push(&[(&first, &untaught)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    fx.clear();
    let run = fx.push(&[(&first, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), EVERY);
}

#[test]
fn admit_with_a_base_keeps_its_place_between_selection_and_reconciliation() {
    let fx = Fixture::new();
    let head = fx.commit(&[(SCRIPT, &taught()), ("crates/v.rs", "edited\n")]);
    let mut every = admitted(&fx.base);
    every.push(EVERY[2].to_owned());
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), every);
    fx.clear();
    let run = fx.push(&[(&head, &fx.base), (&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), every);
}

#[test]
fn a_failed_read_of_the_base_ends_the_push_before_any_check() {
    let rows = [
        ("cat-file --batch", "git cat-file --batch: "),
        (
            "for-each-ref",
            "git for-each-ref --format=%(refname) refs/remotes/origin/main: ",
        ),
        ("", "git merge-base origin/main "),
    ];
    for (refused, failed) in rows {
        let fx = Fixture::new();
        let t = fx.commit(&[(SCRIPT, &taught())]);
        let child = fx.commit(&[("notes.txt", "n\n")]);
        let run = fx.push(&[(&t, &fx.base)]);
        assert_eq!(run.code, Some(0), "{refused:?}: {}", run.stderr);
        assert_eq!(fx.ran(), admitted(&fx.base), "{refused:?}");
        fx.clear();
        if refused.is_empty() {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            fx.git(&["update-ref", "refs/remotes/origin/main/child", &fx.base]);
        } else {
            fx.wrap_git_around(&format!(
                "case \" $* \" in *' {refused} '*) {REFUSED};; esac"
            ));
        }
        let run = fx.push(&[(&t, &fx.base)]);
        assert_eq!(run.code, Some(2), "{refused:?}: {}", run.stderr);
        let last = run.stderr.lines().last().unwrap_or_default();
        let expected = if refused.is_empty() {
            format!("pre-push: {failed}{t}: ")
        } else {
            format!("pre-push: {failed}fatal: refused by the stand-in")
        };
        assert!(last.starts_with(&expected), "{refused:?}: {}", run.stderr);
        assert_eq!(fx.ran(), Vec::<String>::new(), "{refused:?}");
        let run = fx.push(&[(&child, &t)]);
        assert_eq!(run.code, Some(0), "{refused:?}: {}", run.stderr);
        assert_eq!(fx.ran(), Vec::<String>::new(), "{refused:?}");
    }
    let fx = Fixture::new();
    let t = fx.commit(&[(SCRIPT, &taught())]);
    let read = fx.logged(".batch");
    fx.wrap_git_around(&format!(
        "case \" $* \" in *' cat-file --batch '*) if [ -e '{}' ]; then {REFUSED}; fi; : > '{}';; esac",
        read.display(),
        read.display()
    ));
    let run = fx.push(&[(&t, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
    fx.clear();
    std::fs::remove_file(&read).expect("the first batch read left its mark");
    let run = fx.push(&[(&t, &fx.base), (&t, ZERO)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let last = run.stderr.lines().last().unwrap_or_default();
    assert!(
        last.starts_with("pre-push: git cat-file --batch: fatal: refused by the stand-in"),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
}
