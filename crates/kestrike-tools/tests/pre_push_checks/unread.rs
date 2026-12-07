//! A failed `git ls-tree` lookup (for example, when the clone lacks an intervening tree) ends the plan
//! with the listing's command and Git's error, for a row's file, the links registry and the Verus
//! inventory. A blob this clone lacks ends the plan with the `git cat-file blob` command and Git's
//! error for the registry, the inventory, the admission script and a changed Rust file, and leaves a
//! row planned when the missing blob belongs to the row's file. In the same clone a tip whose tree
//! lacks the file plans, and a deleted ref reads no tip.

use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::hook::{Check, Failure, Plan};

use super::admit_base::{SCRIPT, taught};
use super::lines::{fixture, line};
use super::push::{Fixture, LINKS_REGISTRY, STUB, ZERO, directory, finished};
use super::repository::{Repository, child, id};

const JUDGES: &str = "chaos/tests/test_judges.py";
const SOURCE: &str = "crates/campaign-supervisor/src/campaign/seeds.rs";
const REGISTRY: &str = "verification/models/links.json";
const INVENTORY: &str = "verification/verus/inventory.json";
const IGNORED: &str = "#[test]\n#[ignore]\nfn t() {}\n";

fn listing(tip: &str, path: &str) -> String {
    format!("ls-tree -z --full-tree {tip} -- :(literal){path}")
}

fn printing(tip: &str, path: &str) -> String {
    format!("cat-file blob {tip}:{path}")
}

fn lost(top: &Path, object: &str) -> [PathBuf; 2] {
    let hex = object.bytes().all(|byte| byte.is_ascii_hexdigit());
    assert!(hex && matches!(object.len(), 40 | 64), "{object:?}");
    let file = top
        .join(".git/objects")
        .join(&object[..2])
        .join(&object[2..]);
    let away = file.with_extension("away");
    fs::rename(&file, &away).expect("the object is a loose file");
    [file, away]
}

fn sentence(mut git: std::process::Command, read: &str) -> String {
    let refused = git.args(read.split(' ')).output().expect("git starts");
    assert!(
        !refused.status.success() && !refused.stderr.is_empty(),
        "{refused:?}"
    );
    let error = String::from_utf8_lossy(&refused.stderr);
    format!("git {read}: {}", error.trim())
}

/// `outcome` is the child of each row of this file: it plans the lines of `ROW_LINES` in order and
/// compares `ROW_OUTCOME` with the text of the first [`Failure::Git`], or with each planned tip, its
/// checks and its admission's base.
fn outcome() {
    let row = child().expect("the row's child reads its values");
    let mut plan = Plan::new("origin".as_ref(), || Ok(())).expect("the plan starts");
    let mut failed = None;
    for pair in row.get("LINES").split(';') {
        let (local, remote) = pair.split_once(' ').expect("a pair is two commits");
        match plan.line(&line(local, remote), |_| {}) {
            Ok(()) => {}
            Err(Failure::Git(error)) => {
                failed = Some(error.to_string());
                break;
            }
            Err(other) => panic!("{other:?}"),
        }
    }
    let planned: Vec<(String, Vec<Check>, Option<String>)> = plan
        .checks()
        .into_iter()
        .map(|(tip, checks)| {
            let base = plan.admission_base(tip).map(ToString::to_string);
            (tip.to_string(), checks, base)
        })
        .collect();
    assert_eq!(
        failed.unwrap_or_else(|| format!("{planned:?}")),
        row.get("OUTCOME")
    );
}

/// `plans` starts the child of `test` for `lines` of (local, remote) and fails unless its outcome is
/// `expected`.
fn plans(repository: &Repository, test: &str, lines: &[(&str, &str)], expected: &str) {
    let lines: Vec<String> = lines
        .iter()
        .map(|(local, remote)| format!("{local} {remote}"))
        .collect();
    repository.in_child(test, &[("LINES", &lines.join(";")), ("OUTCOME", expected)]);
}

fn planned(tip: &str, checks: &[Check], base: Option<&str>) -> String {
    format!("{:?}", [(tip, checks, base)])
}

/// A row of the case below: its name, the file the plan reads, the files its base holds beside the
/// fixture's, the changed file with its text at the base and at the tip, the path at the tip of the
/// object the clone lacks, whether the failing read is the listing, and the checks the control plans.
type Unread<'a> = (
    &'a str,
    &'a str,
    &'a [(&'a str, &'a str)],
    [&'a str; 3],
    &'a str,
    bool,
    &'a [Check],
);

/// Each row plans a tip over its parent in a clone that lacks one object the tip's tree names, and the
/// tip changes a file that selects the row's checks only through the file Git cannot read. The plan
/// ends as [`Failure::Git`] with the read the row names, the listing or the `git cat-file blob` command,
/// and the error Git prints for that command in the row's repository. The last row's Rust file has a
/// name that starts with a colon, which Git reads as a path. A worktree entry named
/// `<tip>:<path>` stands beside each read, in a checkout of the fixture's first commit, which names no
/// object the row moves away, and no read takes it for the tip's file. The control puts
/// the object back, and the same line plans the row's checks, with the admission's base where the
/// script takes one.
#[test]
fn a_file_git_cannot_read_at_a_tip_ends_the_plan_with_git_s_error() {
    if child().is_some() {
        return outcome();
    }
    let test = id(
        module_path!(),
        "a_file_git_cannot_read_at_a_tip_ends_the_plan_with_git_s_error",
    );
    let script = taught();
    let admitted = [Check::SelectTests, Check::Admit];
    let rows: [Unread<'_>; 6] = [
        (
            "row",
            JUDGES,
            &[(JUDGES, STUB)],
            [SOURCE, "a\n", "b\n"],
            "chaos/tests",
            true,
            &[Check::Judges],
        ),
        (
            "registry",
            REGISTRY,
            &[(REGISTRY, LINKS_REGISTRY)],
            ["crates/cited.rs", "a\n", "b\n"],
            REGISTRY,
            false,
            &[Check::Links],
        ),
        (
            "inventory",
            INVENTORY,
            &[(INVENTORY, r#"{"sources": {"crates/v.rs": "e"}}"#)],
            ["crates/v.rs", "a\n", "b\n"],
            "verification/verus",
            true,
            &[Check::Reconcile],
        ),
        (
            "script",
            SCRIPT,
            &[(SCRIPT, &script)],
            ["scripts/test-inventory.json", "[]", "{}"],
            SCRIPT,
            false,
            &admitted,
        ),
        (
            "rust",
            "crates/t.rs",
            &[],
            ["crates/t.rs", "#[test]\nfn t() {}\n", IGNORED],
            "crates/t.rs",
            false,
            &admitted,
        ),
        (
            "colon",
            ":t.rs",
            &[],
            ["./:t.rs", "#[test]\nfn t() {}\n", IGNORED],
            ":t.rs",
            false,
            &admitted,
        ),
    ];
    for (name, file, kept, [changed, before, after], object, listed, checks) in rows {
        let (repository, main) = fixture(&format!("unread-{name}"));
        assert_eq!(repository.git(&["config", "maintenance.auto"]), "false");
        repository.commit(kept);
        let base = repository.commit(&[(changed, before)]);
        let head = repository.commit(&[(changed, after)]);
        repository.git(&["checkout", "-q", "--detach", &main]);
        let named = repository.top.join(format!("{head}:{file}"));
        directory(named.parent().expect("a file has a parent"), 0o755);
        fs::write(named, "{}").expect("the worktree entry is written");
        let [lost, away] = lost(
            &repository.top,
            &repository.git(&["rev-parse", &format!("{head}:{object}")]),
        );
        let read = if listed {
            listing(&head, file)
        } else {
            printing(&head, file)
        };
        let refused = sentence(repository.command("git"), &read);
        plans(&repository, &test, &[(&head, &base)], &refused);
        fs::rename(&away, &lost).expect("the object is put back");
        let named = (name == "script").then_some(main.as_str());
        let control = planned(&head, checks, named);
        plans(&repository, &test, &[(&head, &base)], &control);
    }
}

/// The entry at a path decides whether a tip holds a file, and its bytes do not. A change to a source the
/// judges' test reads plans the test at a tip with a blob at the test's path whose bytes the clone
/// lacks, with a tree there and with a symbolic link there. It plans no check at a tip with a
/// submodule's entry there, though the clone holds the commit the entry names. A submodule's entry at
/// the registry's path that names the fixture's first commit, which Git can print whole, reads as
/// a tip without a registry, with a comparison base and without one: an
/// unrelated change plans nothing over its parent, and the same tip as a new branch with no
/// `origin/main` plans the checks of every such tip and the judges' test its tree holds, without the
/// links check. With a comparison base the same holds for an entry that names a commit the clone
/// lacks. A tree at the registry's path plans the links check for an unrelated change.
#[test]
fn the_entry_at_a_path_and_not_its_bytes_decides_what_a_tip_holds() {
    if child().is_some() {
        return outcome();
    }
    let (repository, main) = fixture("unread-entries");
    let held = repository.commit(&[(JUDGES, STUB), (SOURCE, "a\n")]);
    let blob = repository.commit(&[(SOURCE, "b\n")]);
    let gitlink = |path: &str, commit: &str| {
        let entry = format!("160000,{commit},{path}");
        repository.git(&["update-index", "--add", "--cacheinfo", &entry]);
        repository.commit(&[])
    };
    repository.git(&["rm", "-q", "--", JUDGES]);
    let linked = gitlink(JUDGES, &held);
    let submodule = repository.commit(&[(SOURCE, "c\n")]);
    repository.git(&["rm", "-q", "--cached", "--", JUDGES]);
    let treed = repository.commit(&[(&format!("{JUDGES}/inner"), "x\n")]);
    let tree = repository.commit(&[(SOURCE, "d\n")]);
    let pointed = repository.link(JUDGES, "inner");
    let link = repository.commit(&[(SOURCE, "e\n")]);
    let registered = gitlink(REGISTRY, &main);
    let unrelated = repository.commit(&[("crates/plain.rs", "edited\n")]);
    let dangling = gitlink(REGISTRY, &"1".repeat(40));
    let beside = repository.commit(&[("crates/plain.rs", "more\n")]);
    repository.git(&["rm", "-q", "--cached", "--", REGISTRY]);
    let directory = repository.commit(&[(&format!("{REGISTRY}/inner"), "x\n")]);
    let under = repository.commit(&[("crates/plain.rs", "again\n")]);
    repository.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    lost(
        &repository.top,
        &repository.git(&["rev-parse", &format!("{blob}:{JUDGES}")]),
    );
    let judges: &[Check] = &[Check::Judges];
    let every: &[Check] = &[
        Check::SelectTests,
        Check::Admit,
        Check::Reconcile,
        Check::Judges,
    ];
    let expected = [
        (blob.as_str(), judges, None::<&str>),
        (&tree, judges, None),
        (&link, judges, None),
        (&unrelated, every, None),
        (&under, &[Check::Links], None),
    ];
    plans(
        &repository,
        &id(
            module_path!(),
            "the_entry_at_a_path_and_not_its_bytes_decides_what_a_tip_holds",
        ),
        &[
            (&blob, &held),
            (&submodule, &linked),
            (&tree, &treed),
            (&link, &pointed),
            (&unrelated, &registered),
            (&unrelated, ZERO),
            (&beside, &dangling),
            (&under, &directory),
        ],
        &format!("{expected:?}"),
    );
}

/// A file a tip or its base lacks plans as a file Git read as absent, in the clone of the rows above
/// with every object in place. A tip whose script takes a base names it, and a tip without the script
/// admits without one. A Rust file that the tip adds with an ignored test, and one that the tip
/// removes, select the selection checks, and an added Rust file without an ignore selects nothing.
#[test]
fn a_file_absent_at_the_tip_or_at_its_base_plans_as_an_absent_file() {
    if child().is_some() {
        return outcome();
    }
    let (repository, main) = fixture("unread-absent");
    let taught = repository.commit(&[(SCRIPT, &taught())]);
    let based = repository.commit(&[("scripts/test-inventory.json", "[]")]);
    repository.git(&["rm", "-q", "--", SCRIPT]);
    let bare = repository.commit(&[]);
    let unbased = repository.commit(&[("scripts/test-inventory.json", "{}")]);
    let added = repository.commit(&[("crates/t.rs", IGNORED)]);
    repository.git(&["rm", "-q", "--", "crates/t.rs"]);
    let removed = repository.commit(&[]);
    let plain = repository.commit(&[("crates/u.rs", "fn u() {}\n")]);
    let admitted: &[Check] = &[Check::SelectTests, Check::Admit];
    let expected = [
        (based.as_str(), admitted, Some(main.as_str())),
        (&unbased, admitted, None),
        (&added, admitted, None),
        (&removed, admitted, None),
    ];
    plans(
        &repository,
        &id(
            module_path!(),
            "a_file_absent_at_the_tip_or_at_its_base_plans_as_an_absent_file",
        ),
        &[
            (&based, &taught),
            (&unbased, &bare),
            (&added, &unbased),
            (&removed, &added),
            (&plain, &removed),
        ],
        &format!("{expected:?}"),
    );
}

/// Through the tool, a push whose tip holds the judges' test in a clone that lacks the tree above it
/// ends with exit 2 and the listing's command and Git's error before any scan or check. In the same
/// clone the pushes of tips whose trees lack a file pass, and the Git commands that name the file are
/// exactly the ones listed: for a tip older than the test, over its parent and as a new branch, one
/// `git cat-file blob` and one listing for the registry, one `git cat-file blob` for the inventory and
/// one listing for the test, beside a worktree entry named `<tip>:<registry>` that no read takes for
/// the tip's file; for a tip without the inventory, one `git cat-file blob` and one listing; for a tip
/// that adds a Rust file, one listing at its base. A deleted ref starts `git remote` alone. With no
/// `origin/main`, the tip as a new branch ends with the skipped-scan note and the listing's refusal,
/// the listing its last Git command, and with the tree back runs every check its tree holds; with the
/// tree above the registry's path gone it ends at the registry's listing ahead of the note. With every
/// object back, the first push started from a subdirectory runs the test. A listing that exits 0 and is
/// no single well-formed record at the asked path ends the push with exit 2 and the form's sentence.
#[test]
fn a_push_ends_where_git_cannot_read_a_tip_s_tree_and_plans_an_absent_file() {
    let fx = Fixture::new();
    assert_eq!(fx.git(&["config", "maintenance.auto"]), "false");
    fx.git(&["rm", "-q", "--", INVENTORY]);
    let bare = fx.commit(&[]);
    let plain = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let older = fx.commit(&[(SOURCE, "a\n")]);
    let added = fx.commit(&[("crates/t.rs", IGNORED)]);
    let held = fx.commit(&[(JUDGES, STUB)]);
    let head = fx.commit(&[(SOURCE, "b\n")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let named = fx.repo.join(format!("{older}:{REGISTRY}"));
    directory(named.parent().expect("a file has a parent"), 0o755);
    fs::write(named, "{}").expect("the worktree entry is written");
    let gone = |path: &str| lost(&fx.repo, &fx.git(&["rev-parse", &format!("{head}:{path}")]));
    let [tree, away] = gone("chaos/tests");
    let refused = sentence(fx.command("git"), &listing(&head, JUDGES));
    fx.wrap_git_around(r#"printf '%s\n' "$*" >> "$STUB_LOG.git""#);
    let naming = |paths: &[&str]| -> Vec<String> {
        let mut reads = fx.lines(".git");
        let scan = "--no-literal-pathspecs ";
        reads.retain(|read| {
            !read.starts_with(scan) && paths.iter().any(|path| read.ends_with(path))
        });
        reads
    };
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(
        (run.code, run.stderr),
        (Some(2), format!("pre-push: {refused}\n"))
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    for remote in [fx.base.as_str(), ZERO] {
        fx.clear();
        let run = fx.push(&[(&older, remote)]);
        assert_eq!(run.code, Some(0), "{remote}: {}", run.stderr);
        assert!(fx.ran().is_empty(), "{remote}: {:?}", fx.ran());
        let expected = [
            printing(&older, REGISTRY),
            listing(&older, REGISTRY),
            printing(&older, INVENTORY),
            listing(&older, JUDGES),
        ];
        assert_eq!(naming(&[REGISTRY, INVENTORY, JUDGES]), expected, "{remote}");
    }
    fx.clear();
    let run = fx.push(&[(&plain, &bare)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let expected = [printing(&plain, INVENTORY), listing(&plain, INVENTORY)];
    assert_eq!(naming(&[INVENTORY]), expected);
    fx.clear();
    let run = fx.push(&[(&added, &older)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        ["test-select-tests.py", "verify-receipts.py admit"]
    );
    assert_eq!(naming(&["crates/t.rs"]), [listing(&older, "crates/t.rs")]);
    fx.clear();
    let run = fx.push(&[(ZERO, &head)]);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(fx.lines(".git"), ["remote"]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    fx.clear();
    let run = fx.push(&[(&head, ZERO)]);
    let note = format!(
        "pre-push: {}: no comparison base; weakened-test scan skipped\n",
        &head[..12]
    );
    assert_eq!(
        (run.code, run.stderr),
        (Some(2), format!("{note}pre-push: {refused}\n"))
    );
    assert_eq!(fx.lines(".git").last(), Some(&listing(&head, JUDGES)));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fs::rename(&away, &tree).expect("the tree is put back");
    fx.clear();
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let every = [
        "test-select-tests.py",
        "verify-receipts.py admit",
        "judge-verus.py reconcile",
        "test_judges.py",
    ];
    assert_eq!(fx.ran(), every);
    let [tree, away] = gone("verification");
    let refused = sentence(fx.command("git"), &listing(&head, REGISTRY));
    fx.clear();
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(
        (run.code, run.stderr),
        (Some(2), format!("pre-push: {refused}\n"))
    );
    assert_eq!(fx.lines(".git").last(), Some(&listing(&head, REGISTRY)));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fs::rename(&away, &tree).expect("the tree is put back");
    fx.clear();
    let input = Fixture::input(&[(&head, &held)]);
    let run = finished(fx.start_in(&fx.repo.join("crates"), &input, &[]));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), ["test_judges.py"]);
    let form = format!("pre-push: git ls-tree at {}: the record ", &head[..12]);
    for printed in [
        "echo x",
        r"printf 'x\000'",
        r#"printf '100644 blob %s\tother\000' "$4""#,
        r#"printf '100644 blob %s\t%s\000100644 blob %s\t%s\000' "$4" "${6#:(literal)}" "$4" "${6#:(literal)}""#,
        r#"printf '160000 broken\t%s\000' "${6#:(literal)}""#,
        r#"printf '100644 blob %s\t%s\000' short "${6#:(literal)}""#,
    ] {
        fx.wrap_git_around(&format!(
            "if [ \"$1 $2\" = 'ls-tree -z' ]; then {printed}; exit 0; fi"
        ));
        let run = fx.push(&[(&head, &held)]);
        assert_eq!(run.code, Some(2), "{printed}: {}", run.stderr);
        let formed = run.stderr.starts_with(&form) && run.stderr.ends_with(" has another form\n");
        assert!(formed, "{printed}: {}", run.stderr);
    }
}

/// A push that adds Rust files whose path arguments together pass 65,536 bytes passes with no check and
/// starts two listings of its base, which together name each added path once, in the order of the
/// paths. The control is the push of
/// the case above that adds one Rust file and starts one listing.
#[test]
fn a_push_lists_the_rust_files_it_adds_in_runs_of_bounded_length() {
    let fx = Fixture::new();
    let long = "d".repeat(200);
    let names: Vec<String> = (0..110)
        .map(|at| format!("crates/{long}/{long}/{long}{at:03}.rs"))
        .collect();
    for name in &names {
        let path = fx.repo.join(name);
        directory(path.parent().expect("a file has a parent"), 0o755);
        fs::write(path, "fn f() {}\n").expect("the file is written");
    }
    fx.git(&["add", "--", "crates"]);
    let head = fx.commit(&[]);
    fx.wrap_git_around(r#"printf '%s\n' "$*" >> "$STUB_LOG.git""#);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let mut listed = fx.lines(".git");
    listed.retain(|read| read.starts_with("ls-tree -z ") && read.contains(&long));
    let base = format!("ls-tree -z --full-tree {} --", fx.base);
    let named: Vec<Vec<&str>> = listed
        .iter()
        .map(|read| {
            let paths = read.strip_prefix(&base).expect("the base is listed");
            paths.split(" :(literal)").skip(1).collect()
        })
        .collect();
    assert_eq!(named.iter().map(Vec::len).collect::<Vec<_>>(), [104, 6]);
    assert_eq!(named.concat(), names);
}
