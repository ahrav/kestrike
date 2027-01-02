//! The tests check whether the run's evidence belongs to a single commit.

use std::fs;
use std::path::{Path, PathBuf};

use crate::pre_push_checks::push::{Run, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane_deadline::{cut as functions_of, lane_script};

use super::fixture::{git, git_env};
use super::tool::supervising;
use super::{Lane, made};

pub(super) const SCRIPT: &str = "scripts/rust-lane.sh";
const IDENTITY: [&str; 4] = [
    "-c",
    "user.name=lane",
    "-c",
    "user.email=lane@example.invalid",
];

const HEAD_OF: &str = "set -Eeuo pipefail\nexport EVIDENCE=$PWD/evidence\nLAUNCHER=$PWD/scripts/tool.sh LANE_COMMIT= LOCK_PATH=\n\
    fail() { printf 'failed: %s\\n' \"$1\"; exit 1; }\ndeadline() { shift; \"$@\"; }\n";

fn cut(names: &[&str]) -> String {
    format!("{HEAD_OF}{}", functions_of(&lane_script(), names))
}

fn program(between: &str) -> String {
    let functions = cut(&["commit_changes", "commit_record", "commit_check"]);
    format!("{functions}commit_record\n{between}\ncommit_check\n")
}

pub(super) fn checkout(lane: &Lane, name: &str) -> PathBuf {
    let root = lane.dir().join(name);
    made(&root);
    made(&root.join("evidence"));
    git(lane, &root, &["init", "-q", "-b", "main", "--template="]);
    fs::write(root.join("tracked.txt"), "tracked\n").expect("the tracked file is written");
    fs::write(root.join(".gitignore"), "evidence/\n").expect("the ignore rule is written");
    git(lane, &root, &["add", "-A"]);
    git(lane, &root, &["commit", "-q", "-m", "the lane's commit"]);
    root
}

/// A repository by [`checkout`] with one package, which tracks a build script under a name of another case.
fn packaged(lane: &Lane, name: &str) -> PathBuf {
    let root = checkout(lane, name);
    fs::create_dir_all(root.join("crates/part")).expect("the package is made");
    fs::write(root.join("crates/part/Build.rs"), "").expect("the tracked file is written");
    git(lane, &root, &["add", "-A"]);
    git(lane, &root, &["commit", "-q", "-m", "a package"]);
    root
}

fn ran(lane: &Lane, start: &Path, between: &str) -> Run {
    started(lane, start, &program(between), &[])
}

fn started(lane: &Lane, start: &Path, program: &str, variables: &[(&str, &str)]) -> Run {
    let mut command = lane.command("bash");
    git_env(&mut command);
    command.args(["-c", program]).current_dir(start);
    command.envs(variables.iter().copied());
    lane.run(command)
}

pub(super) fn record(start: &Path) -> Option<String> {
    fs::read_to_string(start.join("evidence/commit.txt")).ok()
}

#[test]
fn a_lane_in_a_checkout_at_one_commit_records_that_commit_and_passes_its_check() {
    let lane = Lane::new();
    let root = checkout(&lane, "clean");
    let head = git(&lane, &root, &["rev-parse", "HEAD"]);
    assert_eq!(head.len(), 40, "{head}");
    fs::write(
        root.join("evidence/commit.txt"),
        "an earlier run's record\n",
    )
    .expect("a record");
    fs::write(root.join("notes.txt"), "untracked\n").expect("an untracked file");
    made(&root.join("evidence/.cargo"));
    fs::write(root.join("evidence/.cargo/config.toml"), "").expect("an ignored file");
    made(&root.join(".git/info"));
    fs::write(root.join(".git/info/exclude"), "/crates/\n").expect("the rule");
    for beside in [
        "part/notes.rs",
        "part/target/src/made.rs",
        "gone/target/made",
    ] {
        let beside = root.join("crates").join(beside);
        fs::create_dir_all(beside.parent().expect("a directory")).expect("the directory");
        fs::write(beside, "").expect("an ignored file");
    }
    let step = ran(&lane, &root, ":");
    assert_eq!(
        (step.code, step.stdout.as_str(), step.stderr.as_str()),
        (Some(0), "", ""),
        "{step:?}"
    );
    assert_eq!(record(&root), Some(format!("{head}\n")));
}

/// The status that goes by the repository's ignore rules takes its own say of case, so a rule written in another
/// case keeps a build cache out of it. A stale `.git` in a tracked package has Git list each file below the
/// package, and the cache among them is no input.
#[test]
fn an_ignored_cache_passes_by_the_repository_s_own_case_and_beside_a_stale_mark_of_git() {
    let lane = Lane::new();
    for (name, stale) in [("folded-rule", false), ("stale-mark", true)] {
        let root = packaged(&lane, name);
        git(&lane, &root, &["config", "core.ignoreCase", "true"]);
        made(&root.join(".git/info"));
        fs::write(root.join(".git/info/exclude"), "TARGET/\n").expect("the rule");
        fs::create_dir_all(root.join("crates/part/target")).expect("the cache");
        fs::write(root.join("crates/part/target/made"), "").expect("the cache's file");
        if stale {
            fs::write(root.join("crates/part/.git"), "no repository\n").expect("the mark");
        }
        let head = git(&lane, &root, &["rev-parse", "HEAD"]);
        let step = ran(&lane, &root, ":");
        let shown = (step.code, step.stdout.as_str(), step.stderr.as_str());
        assert_eq!(shown, (Some(0), "", ""), "{name}: {step:?}");
        assert_eq!(record(&root), Some(format!("{head}\n")), "{name}");
    }
}

#[test]
fn a_new_commit_s_record_stands_beside_no_result_of_a_run_on_another_commit() {
    let lane = Lane::new();
    let another = format!("{}\n", "a".repeat(40));
    for (name, own, earlier, kept) in [
        ("same", true, None, true),
        ("another", false, Some(another.as_str()), false),
        ("unrecorded", false, None, false),
    ] {
        let root = checkout(&lane, name);
        let head = format!("{}\n", git(&lane, &root, &["rev-parse", "HEAD"]));
        let evidence = root.join("evidence");
        if let Some(earlier) = own.then_some(head.as_str()).or(earlier) {
            fs::write(evidence.join("commit.txt"), earlier).expect("an earlier run's record");
        }
        for file in ["exit.txt", "report.json", "run.txt"] {
            fs::write(evidence.join(file), "an earlier run's\n").expect("an earlier run's file");
        }
        let step = ran(&lane, &root, ":");
        assert_eq!((step.code, step.stdout.as_str()), (Some(0), ""), "{name}");
        assert_eq!(record(&root), Some(head), "{name}");
        let stands =
            ["exit.txt", "report.json", "run.txt"].map(|file| evidence.join(file).exists());
        assert_eq!(stands, [kept, kept, true], "{name}");
    }

    let held = checkout(&lane, "held");
    made(&held.join("evidence/report.json"));
    let step = ran(&lane, &held, ":");
    let reason = "failed: the lane could not unlink exit.txt or report.json in the evidence, the result of a run on another commit\n";
    assert_eq!((step.code, step.stdout.as_str()), (Some(1), reason));
    assert_eq!(
        record(&held),
        None,
        "no new commit beside an earlier result"
    );
}

#[test]
fn a_head_that_moves_or_a_tracked_file_that_changes_during_the_lane_fails_its_check() {
    let lane = Lane::new();
    let moved = checkout(&lane, "moved");
    let started = git(&lane, &moved, &["rev-parse", "HEAD"]);
    let step = ran(&lane, &moved, &moving());
    let head = git(&lane, &moved, &["rev-parse", "HEAD"]);
    assert_ne!(started, head);
    let reason = format!(
        "failed: the checkout left the commit the lane started on, {started}: HEAD names {head}; the run's evidence is of no one commit\n"
    );
    assert_eq!(
        (step.code, step.stdout.as_str()),
        (Some(1), reason.as_str())
    );
    assert_eq!(
        record(&moved),
        None,
        "a run of no one commit keeps no record"
    );

    let changed = checkout(&lane, "changed");
    let started = git(&lane, &changed, &["rev-parse", "HEAD"]);
    let step = ran(&lane, &changed, "echo changed >> tracked.txt");
    let reason = format!(
        "failed: the checkout left the commit the lane started on, {started}: HEAD names {started}, and git status shows  M tracked.txt; the run's evidence is of no one commit\n"
    );
    assert_eq!(
        (step.code, step.stdout.as_str()),
        (Some(1), reason.as_str())
    );

    for (name, between, names, why) in [
        (
            "unborn-later",
            "git update-ref -d HEAD",
            "no commit",
            "git status shows A  .gitignore",
        ),
        (
            "unread-index",
            "echo torn > .git/index",
            "",
            "the checkout's status or index does not read",
        ),
    ] {
        let root = checkout(&lane, name);
        let started = git(&lane, &root, &["rev-parse", "HEAD"]);
        let step = ran(&lane, &root, between);
        let names = if names.is_empty() { &started } else { names };
        let reason = format!(
            "failed: the checkout left the commit the lane started on, {started}: HEAD names {names}, and {why}; the run's evidence is of no one commit\n"
        );
        assert_eq!(
            (step.code, step.stdout.as_str()),
            (Some(1), reason.as_str()),
            "{name}"
        );
    }
}

/// `deadline` starts each of the lane's Git reads of its commit and gives it 60 seconds. The stand-in
/// hands its limit to the program that it starts, and the `git` ahead of the system's own on the path
/// notes the limit of each call, or `none`. A read that passes its deadline leaves no record at the start and fails the check.
#[test]
fn each_git_read_of_the_lane_s_commit_runs_under_a_deadline() {
    let lane = Lane::new();
    let functions = cut(&["commit_changes", "commit_record", "commit_check"]);
    let system = shell_word(&which("git"));
    let noted = format!(
        "#!/bin/sh\necho \"${{HELD:-none}}\" >> \"$EVIDENCE/held\"\nexec {system} \"$@\"\n"
    );
    made(&lane.path("noted"));
    executable(&lane.path("noted/git"), &noted);
    let held_reads = "unset HELD\nPATH=$NOTED:$PATH\ndeadline() { local limit=$1; shift; HELD=$limit \"$@\"; }\n";
    let late = "deadline() { return 124; }\n";

    let held = checkout(&lane, "held");
    let head = git(&lane, &held, &["rev-parse", "HEAD"]);
    let program = format!("{functions}{held_reads}commit_record\ncommit_check\n");
    let noted = lane.path("noted");
    let noted = noted.to_str().expect("the path is text");
    let step = started(&lane, &held, &program, &[("NOTED", noted)]);
    assert_eq!((step.code, step.stderr.as_str()), (Some(0), ""), "{step:?}");
    assert_eq!(record(&held), Some(format!("{head}\n")));
    let limits = fs::read_to_string(held.join("evidence/held")).expect("the reads are noted");
    assert_eq!(limits, "60s\n".repeat(9));

    let stalled = checkout(&lane, "stalled-start");
    let step = started(
        &lane,
        &stalled,
        &format!("{functions}{late}commit_record\n"),
        &[],
    );
    assert_eq!(step.code, Some(0), "{step:?}");
    assert_eq!(record(&stalled), None);

    let stalled = checkout(&lane, "stalled-check");
    let program = format!("{functions}commit_record\n{late}commit_check\n");
    let step = started(&lane, &stalled, &program, &[]);
    let why = "HEAD names no commit, and the checkout's status or index does not read";
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(step.stdout.contains(why), "{step:?}");
    assert_eq!(record(&stalled), None);
}

/// The lane filters the listings of Git three times. A filter that fails has read nothing: the start writes no record, and
/// the check fails the lane, as where Git itself fails.
#[test]
fn a_filter_of_the_listings_that_fails_is_no_clean_checkout() {
    let lane = Lane::new();
    for (name, words) in [
        ("entries", "*^H*"),
        ("settings", "*cargo*"),
        ("inputs", "*src*"),
    ] {
        let why = "the checkout's status or index does not read";
        let broken =
            format!("grep() {{ [[ \"$*\" != {words} ]] || return 2; command grep \"$@\"; }}\n");
        let functions = cut(&["commit_changes", "commit_record", "commit_check"]);
        let root = checkout(&lane, name);
        let step = started(
            &lane,
            &root,
            &format!("{functions}{broken}commit_record\n"),
            &[],
        );
        assert_eq!(step.code, Some(0), "{name}: {step:?}");
        assert!(
            step.stderr.ends_with(&format!(": {why}\n")),
            "{name}: {step:?}"
        );
        assert_eq!(record(&root), None, "{name}");
        let program = format!("{functions}commit_record\n{broken}commit_check\n");
        let step = started(&lane, &root, &program, &[]);
        assert_eq!(step.code, Some(1), "{name}: {step:?}");
        assert!(step.stdout.contains(why), "{name}: {step:?}");
        assert_eq!(record(&root), None, "{name}");
    }
}

/// An older GNU `grep` takes options from its caller's environment, and a quiet one prints no line that it finds. The
/// stand-in does so too, and a changed file is named still. It notes a name of the function that reaches its environment:
/// the listings reach no child, also where the caller exports their names and where its shell exports each name that an
/// assignment sets.
#[test]
fn a_tracked_change_is_named_under_a_grep_that_takes_its_caller_s_options_and_no_child_gets_a_listing()
 {
    let lane = Lane::new();
    let system = shell_word(&which("grep"));
    made(&lane.path("older"));
    executable(
        &lane.path("older/grep"),
        &format!(
            "#!/bin/sh\n[ -z \"$status$marks$others\" ] || echo held >> \"$EVIDENCE/listed\"\nexec {system} $GREP_OPTIONS \"$@\"\n"
        ),
    );
    let older = lane.path("older");
    let older = older.to_str().expect("the path is text");
    let variables = [
        ("OLDER", older),
        ("GREP_OPTIONS", "--quiet"),
        ("status", ""),
        ("marks", ""),
        ("others", ""),
    ];
    let functions = cut(&["commit_changes", "commit_record", "commit_check"]);
    let root = checkout(&lane, "changed");
    let change = "PATH=$OLDER:$PATH\necho changed >> tracked.txt\n";
    let program = format!("{functions}{change}commit_record\n");
    let step = started(&lane, &root, &program, &variables);
    let named = step.stderr.ends_with(": git status shows  M tracked.txt\n");
    assert!(step.code == Some(0) && named, "{step:?}");
    assert_eq!(record(&root), None);
    let root = checkout(&lane, "changed-later");
    let program = format!("{functions}commit_record\n{change}commit_check\n");
    let step = started(&lane, &root, &program, &variables);
    let named = step.stdout.contains("git status shows  M tracked.txt");
    assert!(step.code == Some(1) && named, "{step:?}");
    assert_eq!(record(&root), None);
    let root = checkout(&lane, "changed-exporting");
    let program = format!("{functions}set -a\n{change}commit_record\n");
    let step = started(&lane, &root, &program, &variables[..2]);
    let named = step.stderr.ends_with(": git status shows  M tracked.txt\n");
    assert!(step.code == Some(0) && named, "{step:?}");
    assert_eq!(record(&root), None);
    let listed = ["changed", "changed-later", "changed-exporting"]
        .map(|name| lane.path(name).join("evidence/listed"));
    assert!(
        listed.iter().all(|note| !note.exists()),
        "a child got a listing"
    );
}

/// A startup file can hold a name readonly, can have `local` take a value or an attribute of its caller's, can make a
/// path mode of Git a name reference to an input, and can put a function in the place of `local`. The separator is not
/// changed for the names of the inputs, and the filter starts from nothing of the caller's: a text that would quote its
/// first bar and an attribute that would turn the names to another case change nothing, and the reference goes without the
/// input it leads to. Beside each of these an ignored fixture is refused by its name, below the second input for the
/// separator and below the first for the others. Where a local name is readonly, and where such a function leaves the
/// list of the inputs empty beside a Git that answers, the read ends as where Git fails. Each state stands ahead of the
/// lane's start, and then between its start and its check.
#[test]
fn a_start_up_file_s_state_leaves_the_names_of_the_inputs_whole_or_ends_the_read() {
    const LISTED: &str =
        "git ls-files marks an entry as other than a plain tracked file, ? crates/part/";
    const UNREAD: &str = "the checkout's status or index does not read";
    let lane = Lane::new();
    let functions = cut(&["commit_changes", "commit_record", "commit_check"]);
    for (name, state, leaf, listed) in [
        ("separator", "readonly IFS", "tests/held", true),
        (
            "value",
            "shopt -s localvar_inherit\nnamed='none\\'",
            "src/held",
            true,
        ),
        (
            "attribute",
            "shopt -s localvar_inherit\ndeclare -u input",
            "src/held",
            true,
        ),
        (
            "reference",
            "declare -n GIT_LITERAL_PATHSPECS='package_inputs[0]'",
            "src/held",
            true,
        ),
        ("filter", "readonly named=none", "src/held", false),
        ("input", "readonly input=none", "src/held", false),
        ("names", "readonly package_inputs=none", "src/held", false),
        (
            "list",
            "top=$PWD why= earlier= own=()\nlocal() { package_inputs=(); }",
            "src/held",
            false,
        ),
    ] {
        let why = match listed {
            true => format!("{LISTED}{leaf}"),
            false => UNREAD.to_owned(),
        };
        let root = packaged(&lane, name);
        made(&root.join(".git/info"));
        fs::write(root.join(".git/info/exclude"), "held\n").expect("the rule");
        let fixture = root.join("crates/part").join(leaf);
        made(fixture.parent().expect("the input's directory"));
        fs::write(&fixture, "").expect("the ignored fixture");
        let program = format!("{functions}{state}\ncommit_record\n");
        let step = started(&lane, &root, &program, &[]);
        assert_eq!(step.code, Some(0), "{name}: {step:?}");
        assert!(
            step.stderr.ends_with(&format!(": {why}\n")),
            "{name}: {step:?}"
        );
        assert_eq!(record(&root), None, "{name}");
        fs::remove_file(&fixture).expect("the fixture goes");
        let laid = format!(": > crates/part/{leaf}");
        let program = format!("{functions}commit_record\n{laid}\n{state}\ncommit_check\n");
        let step = started(&lane, &root, &program, &[]);
        assert_eq!(step.code, Some(1), "{name}: {step:?}");
        assert!(step.stdout.contains(&why), "{name}: {step:?}");
        assert_eq!(record(&root), None, "{name}");
    }
}

/// Each package holds a cache of 64 directories, one of them a package that left the tree, and the lane writes its
/// record. The listings name each cache and nothing below one. A Git that says for each listing how many directories it
/// visited says fewer than a cache holds. An older one says no number, and the case then rests on the names.
#[test]
fn no_listing_of_the_lane_s_commit_walks_a_build_cache() {
    const CACHE: u64 = 64;
    let lane = Lane::new();
    let root = packaged(&lane, "cached");
    made(&root.join(".git/info"));
    fs::write(root.join(".git/info/exclude"), "target/\n").expect("the rule");
    for package in ["part", "gone"] {
        for directory in 0..CACHE {
            let cache = root.join(format!("crates/{package}/target/{directory}"));
            fs::create_dir_all(&cache).expect("the cache's directory");
            fs::write(cache.join("made"), "").expect("the cache's file");
        }
    }
    let traced = lane.path("traced");
    let events = [(
        "GIT_TRACE2_EVENT",
        traced.to_str().expect("the path is text"),
    )];
    let (system, listings) = (shell_word(&which("git")), lane.path("listings"));
    made(&lane.path("noting"));
    let noted = shell_word(&listings);
    executable(
        &lane.path("noting/git"),
        &format!(
            "#!/bin/sh\n{system} \"$@\" > {noted}.one\ncode=$?\ncat {noted}.one >> {noted}\ncat {noted}.one\nexit $code\n"
        ),
    );
    let noting = shell_word(&lane.path("noting"));
    let program = format!("PATH={noting}:$PATH\n{}", program(":"));
    let step = started(&lane, &root, &program, &events);
    assert_eq!((step.code, step.stderr.as_str()), (Some(0), ""), "{step:?}");
    let listed = fs::read_to_string(&listings).expect("the listings are noted");
    for package in ["part", "gone"] {
        let cache = format!("crates/{package}/target/");
        let named: Vec<_> = listed
            .lines()
            .filter(|line| line.contains(&cache))
            .collect();
        let alone = format!("!! {cache}");
        let walked = named.is_empty() || named.iter().any(|&line| line != alone);
        assert!(!walked, "a listing walks the cache: {named:?}");
    }
    let events = fs::read_to_string(&traced).unwrap_or_default();
    let visited: Vec<u64> = events
        .lines()
        .filter_map(|line| {
            line.split_once("\"directories-visited\",\"value\":\"")?
                .1
                .split_once('"')?
                .0
                .parse()
                .ok()
        })
        .collect();
    if visited.is_empty() {
        eprintln!("this Git counts no directory that a listing visits");
    }
    assert!(visited.iter().all(|&count| count < CACHE), "{visited:?}");
}

#[test]
fn a_start_that_is_no_checkout_at_one_commit_records_none() {
    let lane = Lane::new();
    let above = lane.dir().to_str().expect("the scratch path is UTF-8");
    let unrecorded = |shows: &str, start: &Path, between: &str, why: &str| {
        let ceiling = [("GIT_CEILING_DIRECTORIES", above)];
        let step = started(&lane, start, &program(between), &ceiling);
        let said = format!(
            "the lane writes no commit.txt, so verify-receipts credits no run of this evidence: {why}\n"
        );
        assert_eq!(
            (step.code, step.stdout.as_str(), step.stderr.as_str()),
            (Some(0), "", said.as_str()),
            "{shows}: {step:?}"
        );
        assert_eq!(record(start), None, "{shows}");
    };
    let dirty = checkout(&lane, "dirty");
    fs::write(dirty.join("tracked.txt"), "changed\n").expect("a tracked change");
    unrecorded(
        "a tracked change at the start",
        &dirty,
        "echo again >> tracked.txt",
        "git status shows  M tracked.txt",
    );

    let torn = checkout(&lane, "torn");
    fs::write(torn.join(".git/index"), "torn\n").expect("an index Git cannot read");
    unrecorded(
        "an index that Git cannot read",
        &torn,
        ":",
        "the checkout's status or index does not read",
    );

    let below = checkout(&lane, "below").join("part");
    made(&below);
    made(&below.join("evidence"));
    unrecorded(
        "a start below a repository's top",
        &below,
        ":",
        "the lane starts below the top of its repository",
    );

    let bare = lane.dir().join("no-repository");
    made(&bare);
    made(&bare.join("evidence"));
    unrecorded(
        "a start in no repository",
        &bare,
        ":",
        "Git reads no repository at the lane's start",
    );

    let unborn = lane.dir().join("unborn");
    made(&unborn);
    made(&unborn.join("evidence"));
    git(&lane, &unborn, &["init", "-q", "-b", "main", "--template="]);
    unrecorded(
        "a repository with no commit",
        &unborn,
        ":",
        "HEAD names no commit",
    );
}

#[test]
fn a_trace_or_a_path_mode_of_git_from_the_caller_fails_no_check_of_an_unchanged_checkout() {
    let lane = Lane::new();
    for (name, variable) in [
        ("traced", "GIT_TRACE"),
        ("globbed", "GIT_GLOB_PATHSPECS"),
        ("folded", "GIT_ICASE_PATHSPECS"),
    ] {
        let root = checkout(&lane, name);
        let head = git(&lane, &root, &["rev-parse", "HEAD"]);
        let step = started(&lane, &root, &program(":"), &[(variable, "1")]);
        let shown = (step.code, step.stdout.as_str());
        assert_eq!(shown, (Some(0), ""), "{name}: {step:?}");
        assert_eq!(record(&root), Some(format!("{head}\n")), "{name}");
    }
}

/// Each of these is a change that Git's status of the tracked files leaves out. The row `raw-byte` shows that a quoted
/// name comes through the filter of the metadata files, and no more. The row `another-case` needs a file system that
/// tells names apart by case, and holds nothing on another.
#[test]
fn a_change_that_git_s_status_leaves_out_records_no_commit_and_fails_the_check() {
    let lane = Lane::new();
    let replaced = format!(
        "echo replaced >> tracked.txt && git add tracked.txt && git replace HEAD \"$(git {} commit-tree -m replaced \"$(git write-tree)\")\"",
        IDENTITY.join(" ")
    );
    for (name, hide, why) in [
        (
            "marked",
            "git update-index --assume-unchanged tracked.txt && echo hidden >> tracked.txt",
            "git ls-files marks an entry as other than a plain tracked file, h tracked.txt",
        ),
        (
            "mode",
            "git config core.fileMode false && chmod +x tracked.txt",
            "git status shows  M tracked.txt",
        ),
        ("replaced", &replaced, "git status shows M  tracked.txt"),
        (
            "cargo",
            "mkdir -p part/.cargo && echo '[build]' > part/.cargo/config",
            "git status shows ?? part/.cargo/config",
        ),
        (
            "attributes",
            "echo '* text eol=crlf' > .gitattributes",
            "git status shows ?? .gitattributes",
        ),
        (
            "source",
            "mkdir -p crates/part/tests && echo > crates/part/tests/extra.rs",
            "git status shows ?? crates/part/tests/extra.rs",
        ),
        (
            "beside-the-inputs",
            "mkdir -p crates/part && echo > crates/part/notes.rs",
            "git status shows ?? crates/part/notes.rs",
        ),
        (
            "linked-package",
            "mkdir -p .git/info crates/part && echo /crates/ > .git/info/exclude && ln -s part crates/linked",
            "git ls-files marks an entry as other than a plain tracked file, ? crates/linked",
        ),
        (
            "own-repository",
            "mkdir -p .git/info && echo /crates/ > .git/info/exclude && git init -q crates/own",
            "git ls-files marks an entry as other than a plain tracked file, ? crates/own/",
        ),
        (
            "repository-of-packages",
            "mkdir -p .git/info crates/part/src && echo /crates/ > .git/info/exclude && git init -q crates \
             && echo > crates/part/src/extra.rs",
            "git ls-files marks an entry as other than a plain tracked file, ? crates/",
        ),
        (
            "another-case",
            "mkdir -p .git/info && echo /crates/part/build.rs > .git/info/exclude && git config core.ignoreCase true \
             && echo > crates/part/build.rs",
            "git ls-files marks an entry as other than a plain tracked file, ? crates/part/build.rs",
        ),
        (
            "raw-byte",
            "export LC_ALL=C.UTF-8 && git config core.quotePath false && mkdir -p part$'\\xff'/.cargo \
             && echo > part$'\\xff'/.cargo/config",
            "git status shows ?? \"part\\377/.cargo/config\"",
        ),
        (
            "ignored-source",
            "mkdir -p .git/info crates/part/src && echo /crates/ > .git/info/exclude && echo > crates/part/src/extra.rs",
            "git ls-files marks an entry as other than a plain tracked file, ? crates/part/src/extra.rs",
        ),
        (
            "ignored-test",
            "mkdir -p .git/info crates/part/tests && echo extra.rs > .git/info/exclude && echo > crates/part/tests/extra.rs",
            "git ls-files marks an entry as other than a plain tracked file, ? crates/part/tests/extra.rs",
        ),
        (
            "ignored-manifest",
            "mkdir -p .git/info crates/part && echo Cargo.toml > .git/info/exclude && echo > crates/part/Cargo.toml",
            "git ls-files marks an entry as other than a plain tracked file, ? crates/part/Cargo.toml",
        ),
        (
            "ignored-build-script",
            "mkdir -p .git/info crates/part && echo build.rs > .git/info/exclude && echo > crates/part/build.rs",
            "git ls-files marks an entry as other than a plain tracked file, ? crates/part/build.rs",
        ),
        (
            "ignore",
            "mkdir part && echo target > part/.gitignore",
            "git status shows ?? part/.gitignore",
        ),
        (
            "hidden",
            "mkdir -p part/.cargo && echo '*' > part/.gitignore && echo '[build]' > part/.cargo/config",
            "git status shows !! part/.cargo/",
        ),
    ] {
        let fresh = |root: &str| match name {
            "another-case" => packaged(&lane, root),
            _ => checkout(&lane, root),
        };
        let shown = |root: &Path| {
            let words = ["status", "--porcelain", "--untracked-files=no"];
            assert_eq!(git(&lane, root, &words), "", "{name}: Git's status alone");
        };
        let hidden = fresh(name);
        if name == "another-case" && hidden.join("crates/part/build.rs").exists() {
            continue;
        }
        let step = started(&lane, &hidden, &format!("{hide}\n{}", program(":")), &[]);
        assert_eq!((step.code, step.stdout.as_str()), (Some(0), ""), "{step:?}");
        assert!(step.stderr.ends_with(&format!(": {why}\n")), "{step:?}");
        assert_eq!(record(&hidden), None, "{name}");
        shown(&hidden);

        let later = fresh(&format!("{name}-later"));
        let started_on = git(&lane, &later, &["rev-parse", "HEAD"]);
        let step = ran(&lane, &later, hide);
        let reason = format!(
            "failed: the checkout left the commit the lane started on, {started_on}: HEAD names {started_on}, and {why}; the run's evidence is of no one commit\n"
        );
        assert_eq!(
            (step.code, step.stdout.as_str()),
            (Some(1), reason.as_str())
        );
        assert_eq!(record(&later), None, "{name}");
        shown(&later);
    }
}

const TOOL: &str = "#!/bin/bash\ncase \"$1 ${2-}\" in\n  \"lane-read tlc-prefix\") echo 0123456789abcdef-0123456789abcdef ;;\n  \
    \"json-field \"*) if [ \"${3-}\" = workers ]; then echo 1; else echo a reason; fi ;;\n  \
    \"select-tests run\") echo selected >> \"$EVIDENCE/selector-ran\"; echo '{\"credited\": false}' ;;\n  \
    \"lane-supervise \"*) shift 2; exec \"$@\" ;;\n  \"lane-summary report\") eval \"${AT_SUMMARY-:}\" ;;\n  \
    \"fuzz-credit target\") echo credited >> \"$3\" ;;\n  \
    \"tla-check \"*) eval \"${AT_CHECK-:}\" ;;\n  \
    \"judge-tlc judge\") echo judged >> \"$EVIDENCE/judge-ran\"; eval \"${AT_JUDGE-:}\" ;;\nesac\n";

pub(super) fn tooled(lane: &Lane, name: &str) -> PathBuf {
    let root = checkout(lane, name);
    made(&root.join("scripts"));
    executable(&root.join("scripts/tool.sh"), &supervising(TOOL));
    let entry = root.join("home/.cache/kestrike-tlc/0123456789abcdef-0123456789abcdef");
    fs::create_dir_all(entry.join("jdk/bin")).expect("the cache entry");
    fs::write(entry.join("tla2tools.jar"), "a jar\n").expect("the jar");
    root
}

pub(super) fn moving() -> String {
    format!(
        "git {} commit -q --allow-empty -m moved",
        IDENTITY.join(" ")
    )
}

#[test]
fn a_checkout_that_moves_during_a_failing_suite_leaves_no_report_of_it() {
    let lane = Lane::new();
    let functions = cut(&["commit_changes", "commit_record", "commit_check", "judge"]);
    let program = format!(
        "{functions}commit_record\nRUN=(bash -c \"$SUITE\")\njudge 1m --cfg loom --module m\ncommit_check\n"
    );
    let exists = |root: &Path, name: &str| root.join("evidence").join(name).exists();
    let unmoved = tooled(&lane, "suite-fails");
    let step = started(&lane, &unmoved, &program, &[("SUITE", "exit 101")]);
    assert_eq!(step.code, Some(0), "{step:?}");
    assert!(exists(&unmoved, "report.json") && exists(&unmoved, "selector-ran"));
    let moved = tooled(&lane, "suite-fails-and-moves");
    let suite = format!("{}; exit 101", moving());
    let step = started(&lane, &moved, &program, &[("SUITE", &suite)]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let reason = "failed: the checkout left the commit the lane started on, ";
    assert!(step.stdout.contains(reason), "{step:?}");
    assert!(!exists(&moved, "report.json") && !exists(&moved, "selector-ran"));
    let exit = fs::read_to_string(moved.join("evidence/exit.txt")).expect("the suite's exit");
    assert_eq!(exit, "101\n");
}

#[test]
fn a_checkout_that_moves_during_a_guest_or_a_fuzz_run_leaves_no_whole_evidence_of_it() {
    let lane = Lane::new();
    let qemu = functions_of(&lane_script(), &["qemu"]);
    let (_, guest) = qemu
        .split_once("\n  deadline \"$((QEMU_RUN_MINUTES + 1))m\" ")
        .expect("the qemu lane starts its guest");
    let guest = format!(
        "guest() {{\n  local code=0 record executable=case\n  deadline 1m {guest}RUN=(bash -c \"$MOVE\")\nguest\n"
    );
    let worker = "#!/bin/bash\neval \"$MOVE\"\necho 'INFO: seed corpus: files: 1 min: 1b'\n\
        echo 'Done 500 runs in 2 second(s)'\n";
    let fuzzed = format!(
        "{}target_run wire \"$PWD/evidence/worker\" 2 257\n",
        functions_of(&lane_script(), &["target_run"])
    );
    for (name, run, whole) in [
        ("guest", guest, "report.json"),
        ("fuzzed", fuzzed, "fuzz.json"),
    ] {
        let program = format!(
            "{}commit_record\n{run}",
            cut(&["commit_changes", "commit_record", "commit_check"])
        );
        for (moves, code) in [(":", Some(0)), (moving().as_str(), Some(1))] {
            let root = tooled(&lane, &format!("{name}-{}", code == Some(0)));
            let evidence = root.join("evidence");
            executable(&evidence.join("worker"), worker);
            made(&evidence.join("guest"));
            made(&evidence.join("wire-seeds"));
            fs::write(evidence.join("wire-seeds/one"), "one").expect("a seed");
            let step = started(&lane, &root, &program, &[("MOVE", moves)]);
            assert_eq!(step.code, code, "{name}: {step:?}");
            assert_eq!(evidence.join(whole).exists(), code == Some(0), "{name}");
            assert_eq!(record(&root).is_some(), code == Some(0), "{name}");
        }
    }
}
