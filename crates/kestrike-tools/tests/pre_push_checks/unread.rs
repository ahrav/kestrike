//! When a tip's tree names a file and this clone lacks an object needed to read it, the plan ends with
//! the Git command and Git's error, for a row's file, the links registry and the Verus inventory. In the
//! same clone a tip whose tree lacks the file plans, and a deleted ref reads no tip.

use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::hook::{Check, Failure, Plan};

use super::lines::{assert_plan, fixture, line, plan_row};
use super::push::{Fixture, LINKS_REGISTRY, STUB, ZERO};
use super::repository::{child, id};

const JUDGES: &str = "chaos/tests/test_judges.py";
const SOURCE: &str = "crates/campaign-supervisor/src/campaign/seeds.rs";
const REGISTRY: &str = "verification/models/links.json";
const INVENTORY: &str = "verification/verus/inventory.json";

fn lost(top: &Path, object: &str) -> [PathBuf; 2] {
    let file = top
        .join(".git/objects")
        .join(&object[..2])
        .join(&object[2..]);
    let away = file.with_extension("away");
    fs::rename(&file, &away).expect("the object is a loose file");
    [file, away]
}

fn sentence(mut git: std::process::Command, args: &[String]) -> String {
    let refused = git.args(args).output().expect("git starts");
    assert!(
        !refused.status.success() && !refused.stderr.is_empty(),
        "{refused:?}"
    );
    let error = String::from_utf8_lossy(&refused.stderr);
    format!("git {}: {}", args.join(" "), error.trim())
}

/// Each row plans a tip over its parent in a clone that lacks one object the tip's tree names: the tree
/// above the judges' test, the registry's blob, and the tree above the Verus inventory. The tip changes a
/// file that selects the row's check only through the file Git cannot read, and the plan ends as
/// [`Failure::Git`] with the listing's command, or the `git show` command for the blob, and Git's error.
/// The control puts the object back, and the same line plans the row's check.
#[test]
fn a_file_git_cannot_read_at_a_tip_ends_the_plan_with_git_s_error() {
    if let Some(row) = child() {
        let mut plan = Plan::new("origin".as_ref(), || Ok(())).expect("the plan starts");
        let outcome = match plan.line(&line(&row.get("HEAD"), &row.get("REMOTE")), |_| {}) {
            Ok(()) => format!("{:?}", plan.checks()),
            Err(Failure::Git(error)) => error.to_string(),
            Err(other) => panic!("{other:?}"),
        };
        assert_eq!(outcome, row.get("OUTCOME"));
        return;
    }
    let test = id(
        module_path!(),
        "a_file_git_cannot_read_at_a_tip_ends_the_plan_with_git_s_error",
    );
    let listing = |head: &str, path: &str| format!("ls-tree -z --full-tree {head} -- {path}");
    for (name, held, changed, object, check) in [
        ("row", (JUDGES, STUB), SOURCE, "chaos/tests", Check::Judges),
        (
            "registry",
            (REGISTRY, LINKS_REGISTRY),
            "crates/cited.rs",
            REGISTRY,
            Check::Links,
        ),
        (
            "inventory",
            ("crates/kept.rs", "k\n"),
            "crates/v.rs",
            "verification/verus",
            Check::Reconcile,
        ),
    ] {
        let (repository, _) = fixture(&format!("unread-{name}"));
        let base = repository.commit(&[held, (changed, "a\n")]);
        let head = repository.commit(&[(changed, "b\n")]);
        let [file, away] = lost(
            &repository.top,
            &repository.git(&["rev-parse", &format!("{head}:{object}")]),
        );
        let read = match check {
            Check::Judges => listing(&head, JUDGES),
            Check::Links => format!("show {head}:{REGISTRY}"),
            _ => listing(&head, INVENTORY),
        };
        let args: Vec<String> = read.split(' ').map(str::to_owned).collect();
        let refused = sentence(repository.command("git"), &args);
        let row = |outcome: &str| {
            let values = [("HEAD", &*head), ("REMOTE", &*base), ("OUTCOME", outcome)];
            repository.in_child(&test, &values);
        };
        row(&refused);
        fs::rename(&away, &file).expect("the object is put back");
        row(&format!("[('{head}', [{check:?}])]"));
    }
}

/// A push whose tip holds the judges' test, in a clone that lacks the tree above it, ends with exit 2 and
/// the listing's command and Git's error before any scan or check, where a push that changes a source
/// the test reads runs the test. In the same clone a tip older than the test, pushed over its parent and
/// as a new branch, passes with no check: its line starts the listing once for the registry and once for
/// the test, which its tree lacks, and no listing for the inventory, which `git show` prints. A deleted
/// ref starts no read of a tip. The control puts the tree back, and the first push runs the test. A
/// listing of another form than one entry at the path ends the push with exit 2 and the listing's text.
#[test]
fn a_push_ends_where_git_cannot_read_a_tip_s_tree_and_plans_an_absent_file() {
    let fx = Fixture::new();
    let older = fx.commit(&[(SOURCE, "a\n")]);
    let held = fx.commit(&[(JUDGES, STUB)]);
    let head = fx.commit(&[(SOURCE, "b\n")]);
    let [file, away] = lost(
        &fx.repo,
        &fx.git(&["rev-parse", &format!("{head}:chaos/tests")]),
    );
    let listing = |tip: &str, path: &str| format!("ls-tree -z --full-tree {tip} -- {path}");
    let args: Vec<String> = listing(&head, JUDGES)
        .split(' ')
        .map(str::to_owned)
        .collect();
    let refused = sentence(fx.command("git"), &args);
    fx.wrap_git_around(r#"printf '%s\n' "$*" >> "$STUB_LOG.git""#);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert_eq!(run.stderr, format!("pre-push: {refused}\n"));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    for remote in [fx.base.as_str(), ZERO] {
        fx.clear();
        let run = fx.push(&[(&older, remote)]);
        assert_eq!(run.code, Some(0), "{remote}: {}", run.stderr);
        assert!(fx.ran().is_empty(), "{remote}: {:?}", fx.ran());
        let mut reads = fx.lines(".git");
        reads.retain(|read| read.starts_with("show ") || read.starts_with("ls-tree -z "));
        let expected = [
            format!("show {older}:{REGISTRY}"),
            listing(&older, REGISTRY),
            format!("show {older}:{INVENTORY}"),
            listing(&older, JUDGES),
        ];
        assert_eq!(reads, expected, "{remote}");
    }
    fx.clear();
    let run = fx.push(&[(ZERO, &head)]);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(fx.lines(".git"), ["remote"]);
    fs::rename(&away, &file).expect("the tree is put back");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), ["test_judges.py"]);
    fx.wrap_git_around(r#"if [ "$1 $2" = 'ls-tree -z' ]; then echo x; exit 0; fi"#);
    let run = fx.push(&[(&head, &held)]);
    let form = "the record 'x\\n' has another form";
    let refused = format!("pre-push: git ls-tree at {}: {form}\n", &head[..12]);
    assert_eq!((run.code, run.stderr), (Some(2), refused));
}

/// A submodule's entry at the path of the judges' test reads as a tip that lacks the test: a change to a
/// source the test reads plans no check there. The control is the first line, whose tip holds a blob at
/// that path and plans the test for the same change.
#[test]
fn a_submodule_s_entry_at_a_row_s_path_reads_as_a_tip_that_lacks_the_file() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("unread-submodule");
    let held = repository.commit(&[(JUDGES, STUB), (SOURCE, "a\n")]);
    let blob = repository.commit(&[(SOURCE, "b\n")]);
    repository.git(&["rm", "-q", "--", JUDGES]);
    let entry = format!("160000,{},{JUDGES}", "1".repeat(40));
    repository.git(&["update-index", "--add", "--cacheinfo", &entry]);
    let linked = repository.commit(&[]);
    let submodule = repository.commit(&[(SOURCE, "c\n")]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "a_submodule_s_entry_at_a_row_s_path_reads_as_a_tip_that_lacks_the_file",
        ),
        &[(&blob, &held), (&submodule, &linked)],
        &[(&blob, &[Check::Judges])],
    );
}
