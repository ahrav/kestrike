//! A failed `git ls-tree` lookup (for example, when the clone lacks an intervening tree) ends the plan
//! with the listing's command and Git's error, for a row's file, the links registry and the Verus
//! inventory. A blob this clone lacks ends the plan with the `git cat-file blob` command and Git's
//! error for the registry, the inventory, the receipt verifier's argument rules and a changed Rust file, and leaves a
//! row planned when the missing blob belongs to the row's file. In the same clone a tip whose tree
//! lacks the file plans, and a deleted ref reads no tip.

use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::hook::{Check, Failure, Plan};

use super::admit_base::{taught, words};
use super::lines::{fixture, line};
use super::push::{
    ADMISSION, ADMIT, ARGUMENTS, Fixture, LINKS_REGISTRY, STUB, ZERO, directory, finished,
    spawn_with_input,
};
use super::repository::{Repository, child, id};
use super::sent::tracks_an_unrelated_root;

const JUDGES: &str = "chaos/tests/test_judges.py";
const SOURCE: &str = "crates/campaign-supervisor/src/campaign/seeds.rs";
const REGISTRY: &str = "verification/models/links.json";
const INVENTORY: &str = "verification/verus/inventory.json";
const IGNORED: &str = "#[test]\n#[ignore]\nfn t() {}\n";

/// The options the plan puts ahead of each Git command that takes a path as an argument.
const AS_WRITTEN: &str = "-c core.precomposeUnicode=false";

fn listing(tip: &str, path: &str) -> String {
    format!("{AS_WRITTEN} ls-tree -z --full-tree {tip} -- :(literal){path}")
}

fn printing(tip: &str, path: &str) -> String {
    format!("{AS_WRITTEN} cat-file blob {tip}:{path}")
}

/// The shell text of a stand-in Git that logs each argument of a command on a line of its own and an
/// empty line behind the command, so two arguments and one argument that holds a space log differently.
const VECTORS: &str = r#"printf '%s\n' "$@" '' >> "$STUB_LOG.git""#;

/// `vectors` is the argument vector of each Git command that the stand-in of [`VECTORS`] logged.
fn vectors(fx: &Fixture) -> Vec<Vec<String>> {
    fx.lines(".git")
        .split(String::is_empty)
        .filter(|command| !command.is_empty())
        .map(<[String]>::to_vec)
        .collect()
}

fn listed(commit: &str, paths: &[&str]) -> Vec<String> {
    let mut vector: Vec<String> = AS_WRITTEN
        .split(' ')
        .chain(["ls-tree", "-z", "--full-tree", commit, "--"])
        .map(str::to_owned)
        .collect();
    vector.extend(paths.iter().map(|path| format!(":(literal){path}")));
    vector
}

fn lists(command: &[String]) -> bool {
    command
        .windows(2)
        .any(|pair| pair[0] == "ls-tree" && pair[1] == "-z")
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
/// tip's argument rules take one.
#[test]
fn a_file_git_cannot_read_at_a_tip_ends_the_plan_with_git_s_error() {
    if child().is_some() {
        return outcome();
    }
    let test = id(
        module_path!(),
        "a_file_git_cannot_read_at_a_tip_ends_the_plan_with_git_s_error",
    );
    let rules = taught();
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
            "rules",
            ADMISSION,
            &[(ADMISSION, &rules)],
            ["scripts/test-inventory.json", "[]", "{}"],
            ADMISSION,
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
        let named = (name == "rules").then_some(main.as_str());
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
    tracks_an_unrelated_root(|args| repository.git(args));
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
/// with every object in place. For a change to `scripts/test-inventory.json`, a tip whose argument
/// rules take a base names that base, and a tip without the rules plans the test selection's check
/// alone. A Rust file that the tip adds with an ignored test, and one that the tip
/// removes, select the selection checks, and an added Rust file without an ignore selects nothing.
#[test]
fn a_file_absent_at_the_tip_or_at_its_base_plans_as_an_absent_file() {
    if child().is_some() {
        return outcome();
    }
    let (repository, main) = fixture("unread-absent");
    let taught = repository.commit(&[(ADMISSION, &taught())]);
    let based = repository.commit(&[("scripts/test-inventory.json", "[]")]);
    repository.git(&["rm", "-q", "--", ADMISSION]);
    let bare = repository.commit(&[]);
    let unbased = repository.commit(&[("scripts/test-inventory.json", "{}")]);
    let added = repository.commit(&[("crates/t.rs", IGNORED)]);
    repository.git(&["rm", "-q", "--", "crates/t.rs"]);
    let removed = repository.commit(&[]);
    let plain = repository.commit(&[("crates/u.rs", "fn u() {}\n")]);
    let admitted: &[Check] = &[Check::SelectTests, Check::Admit];
    let selected: &[Check] = &[Check::SelectTests];
    let expected = [
        (based.as_str(), admitted, Some(main.as_str())),
        (&unbased, selected, None),
        (&added, selected, None),
        (&removed, selected, None),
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
/// no single well-formed record at the asked path ends the push with exit 2 and the form's sentence:
/// one without a NUL or a tab, a record at another path, a record at a path of the one byte 0xff, two
/// records for the asked path, a mode without
/// a kind, a short object id, a full record with no NUL at its end, a submodule's mode with a blob's
/// kind, and two submodule's records for the asked path.
#[test]
fn a_push_ends_where_git_cannot_read_a_tip_s_tree_and_plans_an_absent_file() {
    let fx = Fixture::admitting();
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
        let scan = "-literal-pathspecs ";
        reads.retain(|read| !read.contains(scan) && paths.iter().any(|path| read.contains(path)));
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
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    run.admitted(&[ADMIT]);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(naming(&["crates/t.rs"]), [listing(&older, "crates/t.rs")]);
    fx.clear();
    let run = fx.push(&[(ZERO, &head)]);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(fx.lines(".git"), ["remote"]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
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
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    run.admitted(&[ADMIT]);
    assert_eq!(run.failures(), [ADMIT], "{}", run.stderr);
    assert_eq!(fx.ran(), ["test_judges.py"]);
    assert!(run.reconciled(&head), "{}", run.stderr);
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
        r#"printf '100644 blob %s\tother\000' "$6""#,
        r#"printf '100644 blob %s\t\377\000' "$6""#,
        r#"printf '100644 blob %s\t%s\000100644 blob %s\t%s\000' "$6" "$path" "$6" "$path""#,
        r#"printf '160000 broken\t%s\000' "$path""#,
        r#"printf '100644 blob %s\t%s\000' short "$path""#,
        r#"printf '100644 blob %s\t%s' "$6" "$path""#,
        r#"printf '160000 blob %s\t%s\000' "$6" "$path""#,
        r#"printf '160000 commit %s\t%s\000160000 commit %s\t%s\000' "$6" "$path" "$6" "$path""#,
    ] {
        fx.wrap_git_around(&format!(
            "if [ \"$3 $4\" = 'ls-tree -z' ]; then path=${{8#:(literal)}}; {printed}; exit 0; fi"
        ));
        let run = fx.push(&[(&head, &held)]);
        assert_eq!(run.code, Some(2), "{printed}: {}", run.stderr);
        let formed = run.stderr.starts_with(&form) && run.stderr.ends_with(" has another form\n");
        assert!(formed, "{printed}: {}", run.stderr);
    }
}

/// A push that adds Rust files whose path arguments together pass 65,536 bytes passes with no check and
/// starts two listings of its base, which together name each added path once, in the order of the
/// paths. Each path lies below two directories named with a two-byte letter, so its bytes outnumber
/// its characters. 90 paths of 655 bytes and 22 of 507 follow in Git's order, each counted with its
/// `:(literal)` prefix: the first 100 take 65,020 bytes, and the next path would take the run to
/// 65,537, one byte past the bound, so it starts the second listing. Over a base that holds a path of
/// the second listing as a blob this clone lacks, the hook lists the same two path groups at that base
/// and the push exits with status 2 and reports the `git cat-file blob` command for that path. The
/// single-file control is the case above, which adds one Rust file and starts one listing.
#[test]
fn a_push_lists_the_rust_files_it_adds_in_runs_of_bounded_length() {
    let fx = Fixture::new();
    let wide = "\u{e9}".repeat(100);
    let below = format!("crates/{wide}/{wide}");
    let long = (0..90).map(|at| format!("{below}/{}{at:03}.rs", "a".repeat(240)));
    let short = (0..22).map(|at| format!("{below}/{}{at:03}.rs", "b".repeat(92)));
    let names: Vec<String> = long.chain(short).collect();
    let seed = fx.commit(&[(&names[105], "fn g() {}\n")]);
    for name in &names {
        let path = fx.repo.join(name);
        directory(path.parent().expect("a file has a parent"), 0o755);
        fs::write(path, "fn f() {}\n").expect("the file is written");
    }
    fx.git(&["add", "--", "crates"]);
    let head = fx.commit(&[]);
    fx.wrap_git_around(VECTORS);
    let named = |commit: &str| -> Vec<Vec<String>> {
        let asked = listed(commit, &[]);
        let mut runs = vectors(&fx);
        runs.retain(|command| lists(command) && command.iter().any(|word| word.contains(&wide)));
        let paths = runs.iter().map(|command| {
            let paths = command
                .strip_prefix(&asked[..])
                .expect("the commit is listed");
            let literal = paths.iter().map(|word| word.strip_prefix(":(literal)"));
            literal.map(|path| path.expect("a path is literal").to_owned())
        });
        paths.map(Iterator::collect).collect()
    };
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let runs = named(&fx.base);
    assert_eq!(runs.iter().map(Vec::len).collect::<Vec<_>>(), [100, 12]);
    assert_eq!(runs.concat(), names);
    let taken = |paths: &[String]| -> usize {
        let bytes = paths.iter().map(|path| ":(literal)".len() + path.len());
        bytes.sum()
    };
    assert_eq!(runs.iter().map(|run| taken(run)).max(), Some(65_020));
    assert_eq!(taken(&runs[0]) + taken(&runs[1][..1]), 65_536 + 1);
    let held = fx.git(&["rev-parse", &format!("{seed}:{}", names[105])]);
    let [blob, away] = lost(&fx.repo, &held);
    let unprinted = sentence(fx.command("git"), &printing(&seed, &names[105]));
    fx.clear();
    let run = fx.push(&[(&head, &seed)]);
    assert_eq!(
        (run.code, run.stderr),
        (Some(2), format!("pre-push: {unprinted}\n"))
    );
    assert_eq!(named(&seed).concat(), names);
    fs::rename(&away, &blob).expect("the blob is put back");
}

/// A Rust path that is a file at one commit of a line and a directory at the other plans in both
/// directions. The directory holds a Rust file, a submodule's entry with a Rust name and a file with
/// another name. The listing of the directory's commit asks for the directory and for the submodule's
/// entry below it, the two paths the batch read gave no bytes for, Git lists each entry of the
/// directory, and the records of the two files that were not asked are passed over. The push back to the file passes with no check. The push forward to the directory
/// plans no check either, and ends with exit 1 on the scan's refusal of a Rust path that is no file.
/// The push back passes too from a commit whose directory holds one more entry, an empty tree named
/// by the one byte 0xff, which no diff names and the listing gives as a record below the asked path.
/// Where the clone lacks the blob of the Rust file below the directory, or the blob of the file at the
/// directory's path, the push back ends with exit 2 and the `git cat-file blob` command for that path.
#[test]
fn a_rust_path_that_is_a_directory_at_one_commit_plans_in_both_directions() {
    let fx = Fixture::new();
    let file = fx.commit(&[("bundle.rs", "fn b() {}\n")]);
    fx.git(&["rm", "-q", "--", "bundle.rs"]);
    let entry = format!("160000,{},bundle.rs/vendor.rs", fx.base);
    fx.git(&["update-index", "--add", "--cacheinfo", &entry]);
    let tree = fx.commit(&[
        ("bundle.rs/note.txt", "n\n"),
        ("bundle.rs/inner.rs", "fn i() {}\n"),
    ]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    fx.wrap_git_around(VECTORS);
    let asked = listed(&tree, &["bundle.rs", "bundle.rs/vendor.rs"]);
    let scan = format!(
        "pre-push: {}: tool.sh scan-weakened-tests --base {}\n",
        &tree[..12],
        &file[..12]
    );
    let refused = format!(
        "{scan}scan-weakened-tests: bundle.rs at {} is not a file\n\
         pre-push: {}: tool.sh scan-research-artifacts\n\
         pre-push: failed: scripts/tool.sh scan-weakened-tests --base {file} --head {tree}\n",
        &tree[..12],
        &tree[..12]
    );
    let back = fx.push(&[(&file, &tree)]);
    assert_eq!(back.code, Some(0), "{}", back.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(vectors(&fx).contains(&asked), "{:?}", vectors(&fx));
    fx.clear();
    let forward = fx.push(&[(&tree, &file)]);
    assert_eq!((forward.code, forward.stderr), (Some(1), refused));
    assert!(vectors(&fx).contains(&asked), "{:?}", vectors(&fx));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let made = |entries: &[u8]| {
        let mut git = fx.command("git");
        let tree = finished(spawn_with_input(git.args(["mktree", "-z"]), entries));
        assert_eq!(tree.code, Some(0), "{}", tree.stderr);
        tree.stdout.trim().to_owned()
    };
    let empty = fx.git(&["hash-object", "-t", "tree", "-w", "/dev/null"]);
    let below = format!("{tree}:bundle.rs");
    let mut entries = fx.git(&["ls-tree", "-z", &below]).into_bytes();
    entries.extend(format!("040000 tree {empty}\t").bytes());
    entries.extend([0xff, 0]);
    let top = fx.git(&["ls-tree", "-z", &tree]);
    let top = top.replace(&fx.git(&["rev-parse", &below]), &made(&entries));
    let message = ["-m", "a name of one byte"];
    let odd = fx.git(
        &[
            &["commit-tree", &made(top.as_bytes()), "-p", &file],
            &message[..],
        ]
        .concat(),
    );
    fx.clear();
    let run = fx.push(&[(&file, &odd)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let asked = listed(&odd, &["bundle.rs", "bundle.rs/vendor.rs"]);
    assert!(vectors(&fx).contains(&asked), "{:?}", vectors(&fx));
    for (commit, path) in [(&tree, "bundle.rs/inner.rs"), (&file, "bundle.rs")] {
        let [blob, away] = lost(
            &fx.repo,
            &fx.git(&["rev-parse", &format!("{commit}:{path}")]),
        );
        let unprinted = sentence(fx.command("git"), &printing(commit, path));
        let run = fx.push(&[(&file, &tree)]);
        assert_eq!(
            (run.code, run.stderr),
            (Some(2), format!("pre-push: {unprinted}\n")),
            "{path}"
        );
        fs::rename(&away, &blob).expect("the blob is put back");
    }
}

/// A line that adds two Rust files and removes two starts, behind the registry's listing, exactly two
/// listings: the base's with the two paths the tip adds, then the tip's with the two paths it removes.
#[test]
fn a_line_that_adds_and_removes_rust_files_lists_its_base_and_then_its_tip_once_each() {
    let fx = Fixture::new();
    let two = fx.commit(&[
        ("crates/r1.rs", "fn a() {}\n"),
        ("crates/r2.rs", "fn b() {}\n"),
    ]);
    fx.git(&["rm", "-q", "--", "crates/r1.rs", "crates/r2.rs"]);
    let tip = fx.commit(&[
        ("crates/a1.rs", "fn c() {}\n"),
        ("crates/a2.rs", "fn d() {}\n"),
    ]);
    fx.wrap_git_around(VECTORS);
    let run = fx.push(&[(&tip, &two)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let mut asked = vectors(&fx);
    asked.retain(|command| lists(command));
    let expected = [
        listed(&tip, &[REGISTRY]),
        listed(&two, &["crates/a1.rs", "crates/a2.rs"]),
        listed(&tip, &["crates/r1.rs", "crates/r2.rs"]),
    ];
    assert_eq!(asked, expected);
}

/// The bytes of the second read reach the selector: where the batch read answers `missing` for the
/// tip's Rust file, which holds a new ignore attribute, and `git cat-file blob` prints the file, the
/// push runs the selection checks. The batch read also misses a later tip whose
/// file gains a function and keeps its ignore span: `git cat-file blob` prints it, and the push plans
/// no check.
#[test]
fn a_rust_file_the_batch_read_misses_is_read_again_and_its_ignore_selects_the_checks() {
    let fx = Fixture::admitting();
    let tip = fx.commit(&[("crates/plain.rs", IGNORED)]);
    let equal = fx.commit(&[("crates/plain.rs", &format!("{IGNORED}fn u() {{}}\n"))]);
    for (tip, base, admits) in [(&tip, &fx.base, true), (&equal, &tip, false)] {
        fx.wrap_git_around(&format!(
            "printf '%s\\n' \"$*\" >> \"$STUB_LOG.git\"\n\
             if [ \"$1 $2\" = 'cat-file --batch' ]; then\n\
             while IFS= read -r name; do\n\
             if [ \"$name\" = '{tip}:crates/plain.rs' ]; then\n\
             printf '%s missing\\n' \"$name\" | tee -a \"$STUB_LOG.git\"\n\
             else printf '%s\\n' \"$name\" | \"${{0%/*}}/../delegate/git\" cat-file --batch; fi\n\
             done; exit 0; fi"
        ));
        fx.clear();
        let run = fx.push(&[(tip, base)]);
        assert_eq!(run.code, Some(i32::from(admits)), "{}", run.stderr);
        run.admitted(&[ADMIT][..usize::from(admits)]);
        assert!(fx.ran().is_empty(), "{:?}", fx.ran());
        let log = fx.lines(".git");
        let at = |line: String| log.iter().position(|logged| *logged == line);
        let missed = at(format!("{tip}:crates/plain.rs missing"));
        let again = at(printing(tip, "crates/plain.rs"));
        assert!(missed.is_some() && missed < again, "{log:?}");
    }
}

/// `stored` is `bytes` as a zlib stream of one stored block, the form of a loose object's file.
fn stored(bytes: &[u8]) -> Vec<u8> {
    let length = u16::try_from(bytes.len()).expect("the object fits one stored block");
    let (mut low, mut high) = (1u32, 0u32);
    for byte in bytes {
        low = (low + u32::from(*byte)) % 65521;
        high = (high + low) % 65521;
    }
    let mut stream = vec![0x78, 0x01, 0x01];
    stream.extend(length.to_le_bytes());
    stream.extend((!length).to_le_bytes());
    stream.extend(bytes);
    stream.extend(((high << 16) | low).to_be_bytes());
    stream
}

/// Argument rules whose loose object ends before the size its header declares, at a point ahead
/// of the quoted base option, end the push with exit 2 and the batch read's refusal of the short
/// reply, and no check starts. The control is the same push with the object whole, which admits with
/// the base.
#[test]
fn an_admission_script_shorter_than_its_declared_size_ends_the_push() {
    let fx = Fixture::admitting();
    let rules = taught();
    let taught = fx.commit(&[(ADMISSION, &rules)]);
    let head = fx.commit(&[("scripts/test-registry.json", "[]")]);
    let based = words(&fx.base);
    let run = fx.push(&[(&head, &taught)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    run.admitted(&[&based]);
    let blob = fx.git(&["rev-parse", &format!("{head}:{ADMISSION}")]);
    let [file, away] = lost(&fx.repo, &blob);
    let mut object = format!("blob {}\0", rules.len()).into_bytes();
    object.extend(ARGUMENTS.as_bytes());
    assert!(rules.starts_with(ARGUMENTS) && !ARGUMENTS.contains("--base"));
    fs::write(&file, stored(&object)).expect("the short object is written");
    let run = fx.push(&[(&head, &taught)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let last = run.stderr.lines().last().unwrap_or_default();
    let refused = "pre-push: git cat-file --batch: the reply ends before its answer";
    assert!(last.starts_with(refused), "{}", run.stderr);
    run.admitted(&[]);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fs::rename(&away, &file).expect("the object is put back");
}
