//! Each entry's verdict on a scratch repository and on the checkout.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::tools::no_python::{LEFT_PATH, NAME, tips};

use crate::pre_push_checks::push::{BINARY, Run, ZERO, finished, spawn_with_input, top};
use crate::restart::executable;
use crate::scan_research_artifacts::Repo;

/// The line the lane script's change adds.
const LANE_LINE: &str = "  count=$(python3 -c 'print(1)')";

/// The cases use fixed port-list rows so their coverage is independent of the checkout's port
/// list.
const ROWS: [(&str, &str); 3] = [
    (
        ".github/workflows/hardware.yml",
        "          python3 - <<'PY'",
    ),
    ("scripts/rust-lane.sh", "  python3 -c 'import json, sys"),
    ("verification/reach/measure.sh", "  python3 -c '"),
];

/// `list` renders `rows` as the Rust `LEFT` declaration the rule reads.
fn list(rows: &[(&str, &str)]) -> String {
    let rows: String = rows
        .iter()
        .map(|(path, line)| format!("    (\"{path}\", r#\"{line}\"#),\n"))
        .collect();
    format!("pub const LEFT: &[(&str, &str)] = &[\n{rows}];\n")
}

/// One refused change: its name, the Git and file steps that stage it, and the tree's faults
/// behind it, each without the words that name the tree.
struct Change {
    name: &'static str,
    stage: fn(&Repo),
    faults: &'static [&'static str],
}

const CHANGES: [Change; 6] = [
    Change {
        name: "a new .py file",
        stage: |repo| added(repo, "tools/new.py", "x = 1\n"),
        faults: &["tools/new.py: the file's name is a Python file's"],
    },
    Change {
        name: "a file renamed to .py",
        stage: |repo| drop(repo.git(&["mv", "notes.txt", "notes.py"])),
        faults: &["notes.py: the file's name is a Python file's"],
    },
    Change {
        name: "a first line that names an interpreter",
        stage: |repo| added(repo, "bin/run", "#!/usr/bin/env python3\nprint(1)\n"),
        faults: &["bin/run: the file's first line names a Python interpreter"],
    },
    Change {
        name: "a workflow line that starts an interpreter",
        stage: |repo| {
            let text = "jobs:\n  a:\n    steps:\n      - run: python3 -c 'print(1)'\n";
            added(repo, ".github/workflows/ci.yml", text);
        },
        faults: &[
            ".github/workflows/ci.yml: the line starts a Python interpreter:       - run: \
             python3 -c 'print(1)'",
        ],
    },
    Change {
        name: "a new starting line in the lane script",
        stage: |repo| {
            let held = fs::read_to_string(repo.repo.join(LANE)).expect("the lane script reads");
            added(repo, LANE, &format!("{held}{LANE_LINE}\n"));
        },
        faults: &[
            "scripts/rust-lane.sh: the line starts a Python interpreter:   count=$(python3 -c \
             'print(1)')",
        ],
    },
    Change {
        name: "a Rust source that starts an interpreter",
        stage: |repo| {
            let text = "fn run() {\n    std::process::Command::new(\"python3\");\n}\n";
            added(repo, "tools/src/start.rs", text);
        },
        faults: &[
            "tools/src/start.rs: the line of Rust source names a Python interpreter as a program \
             to start:     std::process::Command::new(\"python3\");",
        ],
    },
];

pub(super) fn added(repo: &Repo, path: &str, text: &str) {
    repo.write(path.as_bytes(), text.as_bytes());
    repo.git(&["add", "--", path]);
}

/// The lane script's path. The scratch tree holds a file there whatever rows the port list has.
const LANE: &str = "scripts/rust-lane.sh";

/// `passing` commits the port list from [`ROWS`] at [`LEFT_PATH`], writes each listed path's rows
/// in list order, and includes the lane script and `notes.txt` in the same commit.
pub(super) fn passing(name: &str) -> Repo {
    let repo = Repo::new(name);
    let mut files: Vec<(&str, String)> = vec![
        ("notes.txt", "n\n".to_owned()),
        (LEFT_PATH, list(&ROWS)),
        (LANE, "set -eu\n".to_owned()),
    ];
    for (path, line) in ROWS {
        match files.iter_mut().find(|(held, _)| *held == path) {
            Some((_, text)) => *text += &format!("{line}\n"),
            None => files.push((path, format!("{line}\n"))),
        }
    }
    repo.commit(&files);
    repo
}

/// `restored` puts the index and the work tree back to the tree of `commit`.
pub(super) fn restored(repo: &Repo, commit: &str) {
    repo.git(&["reset", "-q", "--hard", commit]);
}

pub(super) fn tool(repo: &Repo, args: &[&str], input: &str) -> Run {
    let mut command = repo.command(BINARY);
    command.arg(&repo.temp).arg(NAME).args(args);
    finished(spawn_with_input(&mut command, input))
}

/// The lines the tool writes for `faults` of the tree `words` name.
pub(super) fn lines(words: &str, faults: &[&str]) -> String {
    faults
        .iter()
        .map(|fault| format!("{NAME}: {words}: {fault}\n"))
        .collect()
}

pub(super) fn passed(words: &str) -> (Option<i32>, String, String) {
    let line = format!("{NAME}: {words}: the tree holds no Python\n");
    (Some(0), line, String::new())
}

pub(super) fn read(run: Run) -> (Option<i32>, String, String) {
    (run.code, run.stdout, run.stderr)
}

#[test]
fn the_tool_refuses_each_change_in_the_index_in_a_pushed_tip_and_in_a_named_commit() {
    let repo = passing("no-python-tool");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let pushed = |tip: &str| format!("refs/heads/x {tip} refs/heads/x {ZERO}\n");
    assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
    assert_eq!(
        read(tool(&repo, &["--pushed"], &pushed(&base))),
        passed(&base)
    );
    assert_eq!(read(tool(&repo, &["--commit", "HEAD"], "")), passed(&base));
    for change in &CHANGES {
        (change.stage)(&repo);
        let refused = |words: &str| (Some(1), String::new(), lines(words, change.faults));
        assert_eq!(
            read(tool(&repo, &["--staged"], "")),
            refused("the index"),
            "{}",
            change.name
        );
        assert_eq!(
            read(tool(&repo, &["--commit", "HEAD"], "")),
            passed(&base),
            "{}: the head holds no staged change",
            change.name
        );
        let tip = repo.commit(&[] as &[(&str, &str)]);
        for (args, input) in [
            (vec!["--pushed"], pushed(&tip)),
            (
                vec!["--pushed"],
                pushed(&base) + &pushed(&tip) + &pushed(&tip),
            ),
            (vec!["--commit", "HEAD"], String::new()),
            (vec!["--commit", tip.as_str()], String::new()),
        ] {
            assert_eq!(
                read(tool(&repo, &args, &input)),
                refused(&tip),
                "{}: {args:?}",
                change.name
            );
        }
        // The commit below the tip and a push of it alone still pass: each verdict is its tree's.
        assert_eq!(read(tool(&repo, &["--commit", &base], "")), passed(&base));
        assert_eq!(
            read(tool(&repo, &["--pushed"], &pushed(&base))),
            passed(&base)
        );
        restored(&repo, &base);
        assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
    }
}

/// The launcher's stand-in of the hook cases. It starts the built tool for `no-python`, in the
/// place of the binary `scripts/tool.sh` builds. For any other tool it reads its standard input
/// to the end and appends the tool's name to `later.ran` in the repository.
const LAUNCHER: &str = r#"#!/bin/sh
if [ "$1" = no-python ]; then exec "$TOOLS_BINARY" "$TOOLS_TOP" "$@"; fi
cat > /dev/null
printf '%s\n' "$1" >> "$(dirname -- "$0")/../later.ran"
"#;

/// `hooked` puts the launcher's stand-in and a link to the checkout's comment-marker scan under
/// `scripts/` of the work tree and a copy of the checkout's two hooks under `.githooks/`, none
/// of them in the index.
fn hooked(repo: &Repo) {
    let scripts = repo.repo.join("scripts");
    executable(&scripts.join("tool.sh"), LAUNCHER);
    let scan = "scripts/forbid-comment-markers.sh";
    symlink(top().join(scan), repo.repo.join(scan)).expect("the link is made");
    fs::create_dir(repo.repo.join(".githooks")).expect("the directory is made");
    for hook in [".githooks/pre-commit", ".githooks/pre-push"] {
        let text = fs::read_to_string(top().join(hook)).expect("the hook reads");
        executable(&repo.repo.join(hook), &text);
    }
}

/// `hook` runs the copy of the hook `name` with `args` and `input` and returns its run and each
/// tool other than `no-python` that the stand-in recorded, in the order the hook started them.
fn hook(repo: &Repo, name: &str, args: &[&str], input: &str) -> (Run, String) {
    let record = repo.repo.join("later.ran");
    let _ = fs::remove_file(&record);
    let mut command = repo.command("bash");
    command
        .arg(format!(".githooks/{name}"))
        .args(args)
        .env("TOOLS_BINARY", BINARY)
        .env("TOOLS_TOP", &repo.temp);
    let run = finished(spawn_with_input(&mut command, input));
    (run, fs::read_to_string(record).unwrap_or_default())
}

#[test]
fn the_hooks_refuse_each_change_and_the_pre_push_hook_starts_no_later_check_behind_one() {
    let repo = passing("no-python-hooks");
    hooked(&repo);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let pushed = |tip: &str| format!("refs/heads/x {tip} refs/heads/x {ZERO}\n");
    let (run, _) = hook(&repo, "pre-commit", &[], "");
    assert_eq!(read(run), passed("the index"));
    let (run, later) = hook(&repo, "pre-push", &["origin", "url"], &pushed(&base));
    assert_eq!(
        (read(run), later.as_str()),
        (passed(&base), "pre-push-checks\n")
    );
    for change in &CHANGES {
        (change.stage)(&repo);
        let (run, _) = hook(&repo, "pre-commit", &[], "");
        assert_eq!(
            read(run),
            (Some(1), String::new(), lines("the index", change.faults)),
            "{}",
            change.name
        );
        let tip = repo.commit(&[] as &[(&str, &str)]);
        let (run, later) = hook(&repo, "pre-push", &["origin", "url"], &pushed(&tip));
        assert_eq!(
            (read(run), later.as_str()),
            ((Some(1), String::new(), lines(&tip, change.faults)), ""),
            "{}",
            change.name
        );
        restored(&repo, &base);
    }
}

/// `built_in` runs `cargo check --workspace` in `directory` with a target directory under the
/// repository's scratch directory, and returns its exit code and its standard error. The
/// environment names a repository and an index that do not stand, which the build script's Git
/// children must not read.
fn built_in(repo: &Repo, directory: &Path) -> (Option<i32>, String) {
    built_into(repo, directory, &repo.temp.join("target"))
}

/// `built_into` is [`built_in`] with `target` as the target directory.
pub(super) fn built_into(repo: &Repo, directory: &Path, target: &Path) -> (Option<i32>, String) {
    cargo_in(repo, directory, target, &["check"])
}

/// `cargo_in` runs `cargo` with `words` and `--workspace --offline --quiet` in `directory`.
fn cargo_in(repo: &Repo, directory: &Path, target: &Path, words: &[&str]) -> (Option<i32>, String) {
    let mut cargo = repo.command(env!("CARGO"));
    cargo
        .current_dir(directory)
        .args(words)
        .args(["--workspace", "--offline", "--quiet"])
        .env("CARGO_TARGET_DIR", target)
        .env("GIT_DIR", repo.temp.join("absent.git"))
        .env("GIT_INDEX_FILE", repo.temp.join("absent.index"))
        .env_remove("CARGO_BUILD_BUILD_DIR");
    let run = finished(spawn_with_input(&mut cargo, ""));
    (run.code, run.stderr)
}

pub(super) fn built(repo: &Repo) -> (Option<i32>, String) {
    built_in(repo, &repo.repo)
}

/// `workspaced` preserves the checkout paths that `no-python`'s build script uses to compile
/// its sources.
pub(super) fn workspaced(repo: &Repo) -> (Vec<(String, String)>, String) {
    let mut files = vec![(
        "Cargo.toml".to_owned(),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/no-python\"]\n".to_owned(),
    )];
    for path in [
        "crates/no-python/Cargo.toml",
        "crates/no-python/check-index.rs",
        "crates/no-python/src/lib.rs",
        "crates/kestrike-tools/src/tools/no_python/rule.rs",
        "crates/kestrike-tools/src/tools/no_python/tree.rs",
    ] {
        let text = fs::read_to_string(top().join(path)).expect("the source reads");
        files.push((path.to_owned(), text));
    }
    let base = repo.commit(&files);
    (files, base)
}

#[test]
fn a_build_of_the_workspace_fails_on_each_change_in_the_index_and_passes_without_one() {
    let repo = passing("no-python-build");
    let (files, base) = workspaced(&repo);
    assert_eq!(built(&repo), (Some(0), String::new()));
    for change in &CHANGES {
        (change.stage)(&repo);
        let (code, said) = built(&repo);
        assert_eq!(code, Some(101), "{}: {said}", change.name);
        for fault in change.faults {
            let line = format!("  {NAME}: the index: {fault}\n");
            assert!(said.contains(&line), "{}: {said}", change.name);
        }
        restored(&repo, &base);
        assert_eq!(built(&repo), (Some(0), String::new()), "{}", change.name);
    }
    // A copy of the workspace below the repository's top, and one outside every repository, has
    // no index of its own for the script to judge.
    let copies = [
        (repo.repo.join("below"), "is not the top of a Git work tree"),
        (repo.temp.join("outside"), "git rev-parse --show-cdup"),
    ];
    for (copy, sentence) in copies {
        for (path, text) in &files {
            let at = copy.join(path);
            fs::create_dir_all(at.parent().expect("a file has a parent"))
                .expect("the parent is made");
            fs::write(at, text).expect("the copy is written");
        }
        let (code, said) = built_in(&repo, &copy);
        assert_eq!(code, Some(101), "{copy:?}: {said}");
        let line = format!("  {NAME}: the index has no verdict: ");
        assert!(
            said.contains(&line) && said.contains(sentence),
            "{copy:?}: {said}"
        );
    }
    // A test build of the workspace runs the script as a check does.
    let tests = repo.temp.join("test-target");
    let tested = || cargo_in(&repo, &repo.repo, &tests, &["test", "--no-run"]);
    assert_eq!(tested(), (Some(0), String::new()));
    (CHANGES[0].stage)(&repo);
    let (code, said) = tested();
    assert_eq!(code, Some(101), "{said}");
    assert!(said.contains(CHANGES[0].faults[0]), "{said}");
    restored(&repo, &base);
}

/// `checkout` is a command in the checkout's top directory without the caller's `GIT_`
/// variables, so its Git children read the checkout the test executable was built from.
fn checkout(program: &str) -> Command {
    let mut command = Command::new(program);
    command.current_dir(top());
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
}

/// The checkout's index and its head pass through the tool, each by the port list it holds, so
/// the list is the tree's starting lines.
#[test]
fn the_checkout_s_index_and_head_pass_through_the_tool() {
    let ran = |args: &[&str]| {
        let mut command = checkout(BINARY);
        command.arg(top()).arg(NAME).args(args);
        finished(spawn_with_input(&mut command, ""))
    };
    assert_eq!(read(ran(&["--staged"])), passed("the index"));
    let head = ran(&["--commit", "HEAD"]);
    assert_eq!(
        (head.code, head.stderr.as_str()),
        (Some(0), ""),
        "{}",
        head.stdout
    );
}

pub(super) fn no_verdict(repo: &Repo, args: &[&str], input: &str, sentence: &str) {
    let run = tool(repo, args, input);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{args:?}: {}",
        run.stderr
    );
    assert!(run.stderr.contains(sentence), "{args:?}: {}", run.stderr);
    assert_eq!(
        run.stderr.matches('\n').count(),
        1,
        "{args:?}: {}",
        run.stderr
    );
}

#[test]
fn a_tree_the_tool_cannot_read_has_no_verdict() {
    let repo = passing("no-python-unread");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let absent = "1234567890123456789012345678901234567890";
    let line = |local: &str| format!("refs/heads/x {local} refs/heads/x {ZERO}\n");
    no_verdict(&repo, &["--commit", "absent"], "", "git rev-parse");
    no_verdict(&repo, &["--commit", "^HEAD"], "", "names no single commit");
    no_verdict(&repo, &["--pushed"], &line(absent), "git ls-tree");
    no_verdict(&repo, &["--pushed"], &line("HEAD"), "malformed ref line: ");
    no_verdict(
        &repo,
        &["--pushed"],
        "refs/heads/x\n",
        "malformed ref line: 'refs/heads/x'",
    );
    let unread = line(&head) + &format!("refs/heads/x  {head} {ZERO}\n");
    no_verdict(&repo, &["--pushed"], &unread, "malformed ref line: ");
    fs::write(repo.repo.join(".git/index"), "no index").expect("the index is overwritten");
    no_verdict(&repo, &["--staged"], "", "ls-files --stage -z");
}

#[test]
fn the_ref_lines_name_each_pushed_tip_once_and_no_deleted_ref() {
    let (a, b) = ("a".repeat(40), "b".repeat(64));
    let line = |local: &str| format!("refs/heads/x {local} refs/heads/y {ZERO}\n");
    let wide = |local: &str| format!("refs/heads/x {local} refs/heads/y {}\n", "0".repeat(64));
    assert_eq!(tips(b""), Ok(Vec::new()));
    assert_eq!(tips(line(ZERO).as_bytes()), Ok(Vec::new()));
    assert_eq!(tips(wide(&"0".repeat(64)).as_bytes()), Ok(Vec::new()));
    let input = line(&a) + &line(ZERO) + &wide(&b) + &line(&a);
    assert_eq!(tips(input.as_bytes()), Ok(vec![a.clone(), b.clone()]));
    assert_eq!(tips(line(&a).trim_end().as_bytes()), Ok(vec![a.clone()]));
    // A blank line names no ref, and an id reads in lowercase, the form Git writes.
    assert_eq!(tips((line(&a) + "\n").as_bytes()), Ok(vec![a.clone()]));
    assert_eq!(
        tips(line(&a.to_uppercase()).as_bytes()),
        Ok(vec![a.clone()])
    );
    for input in [
        format!("refs/heads/x {a} refs/heads/y\n"),
        format!("refs/heads/x {} refs/heads/y {ZERO}\n", &a[1..]),
        format!("refs/heads/x {a} refs/heads/y {}\n", &ZERO[1..]),
        format!("refs/heads/x {a} refs/heads/y {ZERO} more\n"),
        format!("refs/heads/x  {a} {ZERO}\n"),
        format!(" {a} refs/heads/y {ZERO}\n"),
        line(&a) + "refs/heads/x\n",
        line(&b),
        wide(&a),
        format!("refs/heads/x {a}  {ZERO}\n"),
        format!("refs/heads/x\t{a} refs/heads/y {ZERO}\n"),
        line(&a) + " \n",
        line(&"a".repeat(1 << 20)),
    ] {
        let refused = tips(input.as_bytes());
        assert!(
            refused
                .as_ref()
                .is_err_and(|sentence| sentence.starts_with("malformed ref line: ")),
            "{input:?}: {refused:?}"
        );
    }
}

fn with_row(path: &str, line: &str) -> String {
    let mut rows = ROWS.to_vec();
    rows.push((path, line));
    list(&rows)
}

/// A tree is held to the port list it holds itself. A row added to the tree's own list admits
/// the row's line there, though the list the tool was built with lacks it, and a tree whose
/// list lacks a row of the tool's own list fails for the line that row would admit.
#[test]
fn a_tree_is_held_to_the_port_list_at_its_own_path() {
    let repo = passing("no-python-own-list");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let lane = fs::read_to_string(repo.repo.join(LANE)).expect("the lane script reads");
    added(&repo, LANE, &format!("{lane}{LANE_LINE}\n"));
    added(&repo, LEFT_PATH, &with_row(LANE, LANE_LINE));
    assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
    let tip = repo.commit(&[] as &[(&str, &str)]);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    // The lane script goes back to the base's lines and the list keeps the row no line takes.
    added(&repo, LANE, &lane);
    let gone = format!(
        "{LANE}: the port list names a line the file does not hold; remove its row from the \
         list: {LANE_LINE}"
    );
    assert_eq!(
        read(tool(&repo, &["--staged"], "")),
        (Some(1), String::new(), lines("the index", &[&gone]))
    );
    restored(&repo, &base);
    // Two tips on the two sides of a port pass in one push, each by its own list: the second
    // drops the first row of the list and that row's line.
    let (path, line) = ROWS[0];
    let ported: String = ROWS[1..]
        .iter()
        .map(|(path, line)| format!("    (\"{path}\", r#\"{line}\"#),\n"))
        .collect();
    let held = fs::read_to_string(repo.repo.join(path)).expect("the listed file reads");
    let cut = held.replacen(&format!("{line}\n"), "", 1);
    assert_ne!(held, cut, "the listed file holds the row's line");
    added(&repo, path, &cut);
    added(
        &repo,
        LEFT_PATH,
        &format!("pub const LEFT: &[(&str, &str)] = &[\n{ported}];\n"),
    );
    let port = repo.commit(&[] as &[(&str, &str)]);
    let both = format!(
        "refs/heads/a {base} refs/heads/a {ZERO}\nrefs/heads/b {port} refs/heads/b {ZERO}\n"
    );
    let passes = passed(&base).1 + &passed(&port).1;
    assert_eq!(
        read(tool(&repo, &["--pushed"], &both)),
        (Some(0), passes, String::new())
    );
    // The row without its line, and the line without its row, fail in the index.
    added(&repo, path, &held);
    let run = tool(&repo, &["--staged"], "");
    assert_eq!(
        (run.code, run.stderr.lines().count()),
        (Some(1), 1),
        "{}",
        run.stderr
    );
    restored(&repo, &base);
    // A tree with no list at the path has no verdict.
    repo.git(&["rm", "-q", "--cached", "--", LEFT_PATH]);
    no_verdict(&repo, &["--staged"], "", "the tree holds no port list at");
    restored(&repo, &base);
    for list in [
        "pub const LEFT: &[(&str, &str)] = &[(\"a.sh\", \"python3\")];\n",
        "\u{0}",
    ] {
        added(&repo, LEFT_PATH, list);
        no_verdict(&repo, &["--staged"], "", "the port list has another form");
    }
    restored(&repo, &base);
    repo.git(&["rm", "-q", "--cached", "--", LEFT_PATH]);
    let link = repo.blob(b"elsewhere");
    repo.stage("120000", &link, LEFT_PATH.as_bytes());
    no_verdict(&repo, &["--staged"], "", "is no regular file");
}

/// The index is read whole from a directory below the work tree's top.
#[test]
fn the_index_is_read_whole_from_below_the_top() {
    let repo = passing("no-python-below");
    added(&repo, "top.py", "x = 1\n");
    let below = repo.repo.join("crates/demo/src");
    let mut command = repo.command(BINARY);
    command
        .arg(&repo.temp)
        .arg(NAME)
        .arg("--staged")
        .current_dir(below);
    let run = finished(spawn_with_input(&mut command, ""));
    let fault = ["top.py: the file's name is a Python file's"];
    let refused = (Some(1), String::new(), lines("the index", &fault));
    assert_eq!(read(run), refused);
    assert_eq!(
        read(tool(&repo, &["--staged"], "")),
        refused,
        "from the top"
    );
    // Without the file the index passes from below the top as it does from the top.
    repo.git(&["rm", "-q", "--cached", "--", "top.py"]);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(read(run), passed("the index"));
}

/// An unmerged path is read once, at the side of the branch being merged into, so the lines of
/// a listed file that both sides changed are held to the list once.
#[test]
fn an_unmerged_path_is_read_at_the_side_of_the_branch_merged_into() {
    let repo = passing("no-python-unmerged");
    let lane = fs::read_to_string(repo.repo.join(LANE)).expect("the lane script reads");
    repo.git(&["checkout", "-q", "-b", "other"]);
    added(&repo, LANE, &format!("{lane}echo other\n"));
    added(&repo, "bin/run", "#!/usr/bin/env python3\n");
    repo.commit(&[] as &[(&str, &str)]);
    repo.git(&["checkout", "-q", "main"]);
    added(&repo, LANE, &format!("{lane}echo main\n"));
    repo.commit(&[] as &[(&str, &str)]);
    let merged = repo
        .command("git")
        .args(["merge", "-q", "other"])
        .output()
        .expect("git starts");
    assert!(
        !merged.status.success(),
        "the merge leaves the lane script unmerged"
    );
    let stages = repo.git(&["ls-files", "--stage", "--", LANE]);
    assert_eq!(stages.lines().count(), 3, "{stages}");
    // The other side's script is merged cleanly into the index at stage 0 and fails; the lane
    // script's three stages give no fault.
    let fault = ["bin/run: the file's first line names a Python interpreter"];
    assert_eq!(
        read(tool(&repo, &["--staged"], "")),
        (Some(1), String::new(), lines("the index", &fault))
    );
}

/// A file the rule reads no line of is read by its first two bytes, so a large one that is no
/// script passes, and one that opens as a script is read whole.
#[test]
fn a_file_outside_the_scanned_ones_is_read_whole_only_where_it_opens_as_a_script() {
    let repo = passing("no-python-large");
    let filler = "python3 -c 1\n".repeat(100_000);
    added(&repo, "data/large.txt", &filler);
    added(&repo, "data/empty", "");
    added(&repo, "data/one", "#");
    assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
    added(&repo, "data/large.txt", &format!("#!/bin/sh\n{filler}"));
    let run = tool(&repo, &["--staged"], "");
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(1), ""),
        "{}",
        run.stderr
    );
    assert_eq!(
        run.stderr.lines().count(),
        100_000,
        "each line of the script is a fault"
    );
}

/// A stand-in `git` that writes a megabyte to standard error ahead of each `cat-file` and then
/// starts the `git` of `STAND_PATH` with its own arguments, or exits with `LOUD_EXIT` where the
/// variable is set.
const LOUD_GIT: &str = r#"#!/bin/sh
PATH=$STAND_PATH
export PATH
if [ "$3" = cat-file ]; then
  head -c 1048576 /dev/zero | tr '\0' 'e' >&2
  if [ -n "${LOUD_EXIT-}" ]; then exit "$LOUD_EXIT"; fi
fi
exec git "$@"
"#;

/// A batch whose Git writes more to standard error than a pipe holds ends with its verdict: the
/// tool reads that stream while it reads the replies.
#[test]
fn a_batch_that_fills_its_standard_error_ends_with_the_verdict() {
    let repo = passing("no-python-loud");
    let stand = crate::pre_push_checks::push::fresh(&repo.temp, "stand-in-");
    executable(&stand.join("git"), LOUD_GIT);
    let path = std::env::var_os("PATH").expect("PATH is set");
    let mut searched = vec![stand];
    searched.extend(std::env::split_paths(&path));
    let mut command = repo.command(BINARY);
    command
        .arg(&repo.temp)
        .arg(NAME)
        .arg("--staged")
        .env("STAND_PATH", &path)
        .env(
            "PATH",
            std::env::join_paths(searched).expect("the PATH joins"),
        );
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(read(run), passed("the index"));
    // The same Git, failing behind its megabyte, gives no verdict in one line that holds its words.
    let run = finished(spawn_with_input(command.env("LOUD_EXIT", "3"), ""));
    assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""));
    assert!(
        run.stderr.contains("; git cat-file --batch: eeee"),
        "the line holds Git's words"
    );
    let words = run
        .stderr
        .trim_end()
        .rsplit_once("; git cat-file --batch: ");
    let (_, words) = words.expect("the line holds Git's words");
    assert_eq!(words.len(), 65_536, "the first bytes of the megabyte");
    assert!(words.bytes().all(|byte| byte == b'e'));
    assert_eq!(run.stderr.matches('\n').count(), 1);
}

/// A link and a submodule are read by their paths alone, in the index and in a commit, and a
/// file of the work tree that the index does not hold is outside the tree.
#[test]
fn a_link_and_a_submodule_are_read_by_their_paths() {
    let repo = passing("no-python-kinds");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let target = repo.blob(b"#!/usr/bin/env python3\n");
    repo.write(b"loose.py", b"x = 1\n");
    repo.stage("120000", &target, b"bin/link");
    repo.stage("160000", &head, b"vendor/sub");
    assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
    repo.stage("120000", &target, b"link.py");
    repo.stage("160000", &head, b"sub.PY");
    let faults = [
        "link.py: the file's name is a Python file's",
        "sub.PY: the file's name is a Python file's",
    ];
    assert_eq!(
        read(tool(&repo, &["--staged"], "")),
        (Some(1), String::new(), lines("the index", &faults))
    );
    repo.git(&["commit", "-q", "-m", "kinds"]);
    let tip = repo.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        read(tool(&repo, &["--commit", "HEAD"], "")),
        (Some(1), String::new(), lines(&tip, &faults))
    );
}

/// `git commit -a` gives the hook an index of its own, which holds the work tree's change, and
/// the hook refuses the commit by that index.
#[test]
fn the_pre_commit_hook_reads_the_index_git_gives_it_for_the_commit() {
    let repo = passing("no-python-commit-a");
    hooked(&repo);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let lane = fs::read_to_string(repo.repo.join(LANE)).expect("the lane script reads");
    repo.write(LANE.as_bytes(), format!("{lane}{LANE_LINE}\n").as_bytes());
    let mut git = repo.command("git");
    git.args([
        "-c",
        "core.hooksPath=.githooks",
        "commit",
        "-q",
        "-a",
        "-m",
        "x",
    ])
    .env("TOOLS_BINARY", BINARY)
    .env("TOOLS_TOP", &repo.temp);
    let run = finished(spawn_with_input(&mut git, ""));
    let fault = format!("{LANE}: the line starts a Python interpreter: {LANE_LINE}");
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (Some(1), lines("the index", &[&fault]).as_str()),
        "{}",
        run.stdout
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), base);
    assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
}

/// The hosted job's step and the two hooks start the tool once each, by these words.
#[test]
fn the_hosted_step_and_the_hooks_start_the_tool_by_their_modes() {
    let text = |path: &str| fs::read_to_string(top().join(path)).expect("the file reads");
    let workflow = text(".github/workflows/agent-checks.yml");
    let step = "      - name: No Python\n        env:\n          NO_PYTHON_BASE: ${{ github.event_name == \
                'pull_request' && 'HEAD^1' || github.event.before || 'origin/main' }}\n          \
                RUSTUP_TOOLCHAIN: ${{ env.STABLE }}\n        run: bash scripts/tool.sh no-python \
                --commit HEAD --since \"$NO_PYTHON_BASE\"\n";
    assert!(workflow.contains(step), "the step No Python");
    assert_eq!(workflow.matches("tool.sh no-python").count(), 1);
    let commit = text(".githooks/pre-commit");
    assert!(commit.ends_with("exec bash \"$top/scripts/tool.sh\" no-python --staged\n"));
    let push = text(".githooks/pre-push");
    let tool = "send | bash \"$(dirname -- \"${BASH_SOURCE[0]}\")/../scripts/tool.sh\"";
    let first = push.find(&format!("{tool} no-python --pushed\n"));
    let second = push.find(&format!("{tool} pre-push-checks \"${{1-}}\" \"${{2-}}\"\n"));
    assert!(matches!((first, second), (Some(first), Some(second)) if first < second));
    assert_eq!(push.matches("tool.sh\" no-python").count(), 1);
}

/// A stand-in `git` for one word of a command line: where an argument is `STAND_WORD` it writes
/// the bytes of the file `STAND_REPLY` to standard output and exits with `STAND_EXIT`, and every
/// other command line goes to the `git` of `STAND_PATH`.
const ANSWERING_GIT: &str = r#"#!/bin/sh
PATH=$STAND_PATH
export PATH
for word in "$@"; do
  if [ "$word" = "$STAND_WORD" ]; then
    cat "$STAND_REPLY"
    exit "$STAND_EXIT"
  fi
done
exec git "$@"
"#;

/// `answered` runs the tool with `args` in `repo` behind the stand-in, which answers the Git
/// command line that holds `word` with `reply` and the exit status `exit`.
pub(super) fn answered(repo: &Repo, args: &[&str], word: &str, reply: &[u8], exit: u8) -> Run {
    let stand = crate::pre_push_checks::push::fresh(&repo.temp, "stand-in-");
    executable(&stand.join("git"), ANSWERING_GIT);
    fs::write(stand.join("reply"), reply).expect("the reply is written");
    let path = std::env::var_os("PATH").expect("PATH is set");
    let mut searched = vec![stand.clone()];
    searched.extend(std::env::split_paths(&path));
    let mut command = repo.command(BINARY);
    command
        .arg(&repo.temp)
        .arg(NAME)
        .args(args)
        .env("STAND_PATH", &path)
        .env("STAND_WORD", word)
        .env("STAND_REPLY", stand.join("reply"))
        .env("STAND_EXIT", exit.to_string())
        .env(
            "PATH",
            std::env::join_paths(searched).expect("the PATH joins"),
        );
    finished(spawn_with_input(&mut command, ""))
}

/// One row of the case below: the tool's arguments, the word of the Git command line the
/// stand-in answers, its reply and exit status, and the words the tool's line holds.
type Answer<'a> = (&'a [&'a str], &'a str, Vec<u8>, u8, &'a str);

/// A listing or a batch reply of another form than Git writes, and a Git child that fails, give
/// no verdict: exit 2 with one line that names the read.
#[test]
fn a_reply_of_git_of_another_form_has_no_verdict() {
    let repo = passing("no-python-replies");
    let listed = repo.git(&["ls-files", "--stage"]);
    let id = listed.split(' ').nth(1).expect("the index holds an entry");
    let record = |fields: &str| format!("{fields}\tfile\0").into_bytes();
    let another = "a record has another form";
    let header = "which is not that blob's header and bytes";
    let rows: [Answer<'_>; 13] = [
        (
            &["--staged"],
            "ls-files",
            record("100644 abc 0"),
            0,
            another,
        ),
        (
            &["--staged"],
            "ls-files",
            record(&format!("040000 {id} 0")),
            0,
            another,
        ),
        (
            &["--staged"],
            "ls-files",
            record(&format!("100644 {id} 4")),
            0,
            another,
        ),
        (
            &["--staged"],
            "ls-files",
            record(&format!("100644 {id}")),
            0,
            another,
        ),
        (
            &["--staged"],
            "ls-files",
            format!("100644 {id} 0\tfile").into_bytes(),
            0,
            another,
        ),
        (
            &["--staged"],
            "ls-files",
            format!("100644 {id} 0\t\0").into_bytes(),
            0,
            another,
        ),
        (
            &["--staged"],
            "ls-files",
            Vec::new(),
            3,
            "ls-files --stage -z --full-name -- :/: exit status: 3",
        ),
        (
            &["--commit", "HEAD"],
            "ls-tree",
            record(&format!("100644 commit {id}")),
            0,
            another,
        ),
        (
            &["--commit", "HEAD"],
            "ls-tree",
            record(&format!("160000 blob {id}")),
            0,
            another,
        ),
        (
            &["--staged"],
            "cat-file",
            format!("{id} missing\n").into_bytes(),
            0,
            header,
        ),
        (
            &["--staged"],
            "cat-file",
            format!("{id} blob 5\nab").into_bytes(),
            0,
            header,
        ),
        (
            &["--staged"],
            "cat-file",
            format!("{id} blob 99999999999999999999\n").into_bytes(),
            0,
            header,
        ),
        (
            &["--staged"],
            "cat-file",
            format!("{id} blob 9223372036854775807\n").into_bytes(),
            0,
            "is larger than the 134217728 bytes the rule holds of one file",
        ),
    ];
    for (args, word, reply, exit, sentence) in rows {
        let run = answered(&repo, args, word, &reply, exit);
        let shown = String::from_utf8_lossy(&reply);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (Some(2), ""),
            "{shown:?}: {}",
            run.stderr
        );
        assert!(run.stderr.contains(sentence), "{shown:?}: {}", run.stderr);
        assert_eq!(
            run.stderr.matches('\n').count(),
            1,
            "{shown:?}: {}",
            run.stderr
        );
    }
    // The stand-in's answers are whole listings, so the empty one is a tree with no entry, which
    // holds no port list.
    let run = answered(&repo, &["--staged"], "ls-files", b"", 0);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(
        run.stderr.contains("the tree holds no port list at"),
        "{}",
        run.stderr
    );
}

/// The command line names one tree: the help exits 0 on standard output, and a command line
/// with no mode, with two, with an unknown option or with a value on a flag is refused with
/// exit 2, the usage line and the refusal.
#[test]
fn the_command_line_names_exactly_one_mode() {
    let repo = passing("no-python-command");
    let usage = "usage: no-python [-h] (--staged | --pushed | --commit COMMIT [--since BASE])\n";
    let help = tool(&repo, &["--help"], "");
    assert_eq!((help.code, help.stderr.as_str()), (Some(0), ""));
    assert!(help.stdout.starts_with(usage) && help.stdout.contains(LEFT_PATH));
    let one = "exactly one of --staged, --pushed and --commit is required";
    let rows: [(&[&str], &str); 9] = [
        (&[], one),
        (&["--staged", "--pushed"], one),
        (&["--staged", "--commit", "HEAD"], one),
        (&["--since", "HEAD"], one),
        (
            &["--staged", "--since", "HEAD"],
            "--since goes with --commit",
        ),
        (
            &["--pushed", "--since", "HEAD"],
            "--since goes with --commit",
        ),
        (&["--tree"], "unrecognized arguments: --tree"),
        (&["--staged=1"], "ignored explicit argument '1'"),
        (&["--commit"], "expected one argument"),
    ];
    for (args, refusal) in rows {
        let run = tool(&repo, args, "");
        assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""), "{args:?}");
        assert!(
            run.stderr.starts_with(usage) && run.stderr.contains(refusal),
            "{args:?}: {}",
            run.stderr
        );
    }
}

/// A replace ref stands in for no object the tool reads: a script whose stored first line names
/// an interpreter fails though a replacement gives Git another blob for it.
#[test]
fn a_replaced_object_is_read_as_the_repository_stores_it() {
    let repo = passing("no-python-replaced");
    let stored = repo.blob(b"#!/usr/bin/env python3\n");
    let stand_in = repo.blob(b"#!/bin/sh\n");
    repo.stage("100755", &stored, b"bin/tool");
    repo.git(&["replace", &stored, &stand_in]);
    assert_eq!(repo.git(&["cat-file", "blob", &stored]), "#!/bin/sh");
    let fault = ["bin/tool: the file's first line names a Python interpreter"];
    assert_eq!(
        read(tool(&repo, &["--staged"], "")),
        (Some(1), String::new(), lines("the index", &fault))
    );
}

/// A verdict that cannot be written is exit 120: the pass line to a full device, and the
/// sentence on standard error names the stream.
#[test]
fn a_failed_write_of_the_verdict_is_exit_120() {
    let repo = passing("no-python-full");
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("the full device opens");
    let mut command = repo.command(BINARY);
    command
        .arg(&repo.temp)
        .arg(NAME)
        .arg("--staged")
        .stdin(std::process::Stdio::null())
        .stdout(full);
    let run = command.output().expect("the tool starts");
    let said = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(120), "{said}");
    assert!(said.starts_with("no-python: standard output: "), "{said}");
}

const STEP_STARTS: &str = "        run: bash scripts/tool.sh no-python ";

fn step(repo: &Repo, base: &str) -> Run {
    let workflow = fs::read_to_string(top().join(".github/workflows/agent-checks.yml"))
        .expect("the workflow reads");
    let (_, behind) = workflow
        .split_once(STEP_STARTS)
        .expect("the step's command");
    let words = behind.lines().next().expect("the command's line");
    let args: Vec<&str> = words
        .split(' ')
        .map(|word| match word {
            "\"$NO_PYTHON_BASE\"" => base,
            word => word,
        })
        .collect();
    tool(repo, &args, "")
}

const NOTHING: &[(&str, &str)] = &[];

#[test]
fn a_python_file_added_and_deleted_within_a_push_fails_the_hosted_step() {
    let repo = passing("no-python-range-file");
    let base = repo.git(&["rev-parse", "HEAD"]);
    added(&repo, "tools/new.py", "x = 1\n");
    let held = repo.commit(NOTHING);
    repo.git(&["rm", "-q", "--", "tools/new.py"]);
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    let fault = "tools/new.py: the file's name is a Python file's";
    assert_eq!(
        read(step(&repo, &base)),
        (Some(1), String::new(), lines(&held, &[fault]))
    );
}

/// A graft file gives Git other parents for a commit than the commit stores. The tip here
/// deletes a Python file that its parent added, and a graft names the base as the tip's
/// parent, so Git's own walk from the tip lists the tip alone, whose tree passes. The tool
/// starts Git with no graft file: the range holds the commit between the two and draws its
/// fault at exit 1, as it does before the graft is written. A reader whose Git children read
/// the repository's graft file judges the tip alone and passes the range at exit 0.
#[test]
fn a_graft_file_hides_no_commit_of_a_range() {
    let repo = passing("no-python-range-graft");
    let base = repo.git(&["rev-parse", "HEAD"]);
    added(&repo, "tools/new.py", "x = 1\n");
    let held = repo.commit(NOTHING);
    repo.git(&["rm", "-q", "--", "tools/new.py"]);
    let tip = repo.commit(NOTHING);
    let fault = "tools/new.py: the file's name is a Python file's";
    let judged = (Some(1), String::new(), lines(&held, &[fault]));
    assert_eq!(read(step(&repo, &base)), judged);
    let info = repo.repo.join(".git/info");
    fs::create_dir_all(&info).expect("the directory of the graft file is made");
    fs::write(info.join("grafts"), format!("{tip} {base}\n")).expect("the graft file is written");
    assert_eq!(repo.git(&["rev-list", &tip, &format!("^{base}")]), tip);
    assert_eq!(read(step(&repo, &base)), judged);
}

fn gained(path: &str, line: &str) -> String {
    format!("{path}: the port list holds a row that the first parent's list lacks: {line}")
}

#[test]
fn a_starting_line_added_together_with_its_row_fails_the_hosted_step() {
    let repo = passing("no-python-range-row");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let lane = fs::read_to_string(repo.repo.join(LANE)).expect("the lane script reads");
    added(&repo, LANE, &format!("{lane}{LANE_LINE}\n"));
    added(&repo, LEFT_PATH, &with_row(LANE, LANE_LINE));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    let fault = gained(LANE, LANE_LINE);
    assert_eq!(
        read(step(&repo, &base)),
        (Some(1), String::new(), lines(&tip, &[&fault]))
    );
    repo.git(&["checkout", "-q", "-b", "target", &base]);
    repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", &tip]);
    let merge = repo.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        read(step(&repo, "HEAD^1")),
        (Some(1), String::new(), lines(&merge, &[&fault]))
    );
}

/// A gained row shows its line within the bound of a fault's line and counts the bytes it
/// leaves out. The line here is `python3 ` and 5,000 letters, 5,008 bytes, of which the fault
/// shows the first 4,096 and counts 912 left out; the expected line is written by hand. A
/// writer that shows a gained row whole writes every letter.
#[test]
fn a_gained_row_shows_its_line_within_the_bound_and_counts_the_bytes_it_leaves_out() {
    let repo = passing("no-python-range-long-row");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let line = format!("python3 {}", "x".repeat(5_000));
    let lane = fs::read_to_string(repo.repo.join(LANE)).expect("the lane script reads");
    added(&repo, LANE, &format!("{lane}{line}\n"));
    added(&repo, LEFT_PATH, &with_row(LANE, &line));
    let tip = repo.commit(NOTHING);
    let fault = format!(
        "scripts/rust-lane.sh: the port list holds a row that the first parent's list lacks: \
         python3 {} [912 more bytes]",
        "x".repeat(4_088)
    );
    assert_eq!(
        read(step(&repo, &base)),
        (Some(1), String::new(), lines(&tip, &[&fault]))
    );
}

#[test]
fn a_range_that_only_removes_rows_passes_the_hosted_step_commit_by_commit() {
    let repo = passing("no-python-range-port");
    let base = repo.git(&["rev-parse", "HEAD"]);
    assert_eq!(read(step(&repo, &base)), passed(&base));
    let mut shells: Vec<String> = ROWS
        .iter()
        .map(|(path, _)| *path)
        .chain([LANE])
        .filter(|path| path.ends_with(".sh"))
        .map(|path| format!("{path}: the commit adds a shell file"))
        .collect();
    shells.sort();
    shells.dedup();
    let shells: Vec<&str> = shells.iter().map(String::as_str).collect();
    assert_eq!(
        read(step(&repo, &repo.base)),
        (Some(1), String::new(), lines(&base, &shells))
    );
    let (path, line) = ROWS[0];
    let ported: String = ROWS[1..]
        .iter()
        .map(|(path, line)| format!("    (\"{path}\", r#\"{line}\"#),\n"))
        .collect();
    let held = fs::read_to_string(repo.repo.join(path)).expect("the listed file reads");
    let cut = held.replacen(&format!("{line}\n"), "", 1);
    assert_ne!(held, cut, "the listed file holds the row's line");
    added(&repo, path, &cut);
    added(
        &repo,
        LEFT_PATH,
        &format!("pub const LEFT: &[(&str, &str)] = &[\n{ported}];\n"),
    );
    let port = repo.commit(NOTHING);
    let tip = repo.commit(&[("notes.txt", "m\n")]);
    let both = passed(&port).1 + &passed(&tip).1;
    assert_eq!(read(step(&repo, &base)), (Some(0), both, String::new()));
    assert_eq!(read(step(&repo, &port)), passed(&tip));
}

#[test]
fn a_second_copy_of_a_listed_row_fails_the_hosted_step_once() {
    let repo = passing("no-python-range-copy");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let (path, line) = ROWS[0];
    let held = fs::read_to_string(repo.repo.join(path)).expect("the listed file reads");
    added(&repo, path, &format!("{held}{line}\n"));
    added(&repo, LEFT_PATH, &with_row(path, line));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(
        read(step(&repo, &base)),
        (Some(1), String::new(), lines(&tip, &[&gained(path, line)]))
    );
}

#[test]
fn a_range_the_tool_cannot_read_has_no_verdict() {
    let repo = passing("no-python-range-unread");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let since = |commit: &str, base: &str, sentence: &str| {
        no_verdict(&repo, &["--commit", commit, "--since", base], "", sentence);
    };
    since("HEAD", "absent", "git rev-parse");
    since("HEAD", "^HEAD", "--since \"^HEAD\" names no single commit");
    since("^HEAD", "HEAD", "--commit \"^HEAD\" names no single commit");
    since(&repo.base, "HEAD", "the tree holds no port list at");
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let root = repo.git(&["commit-tree", "-m", "root", &tree]);
    since("HEAD", &root, "the tree holds no port list at");
    assert_eq!(
        read(tool(&repo, &["--commit", &root, "--since", &head], "")),
        passed(&root)
    );
}

/// A root commit is told by its stored header, which the tool holds within a bound: it reads
/// each line behind the first to its end and keeps at most seven bytes of it, enough to tell
/// the word `parent `, and it holds no byte of the message. The root here has a tree that
/// passes the rule, a signature of 5,000 lines in its header and a message of two megabytes,
/// and its range passes. A reader that holds the
/// commit within a count of bytes gives the range no verdict, for a reply larger than the
/// count or for a header that the count cuts.
#[test]
fn a_root_with_a_long_header_and_a_long_message_is_read_as_a_root() {
    let repo = passing("no-python-range-signed-root");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let person = "t <t@example.com> 1 +0000";
    let stored = format!(
        "tree {tree}\nauthor {person}\ncommitter {person}\ngpgsig -----BEGIN PGP SIGNATURE-----\n{} \
         -----END PGP SIGNATURE-----\n\n{}\n",
        " a line of the signature\n".repeat(5_000),
        "m".repeat(2 << 20)
    );
    let file = repo.temp.join("commit");
    fs::write(&file, stored).expect("the commit's bytes are written");
    let file = file.to_str().expect("the scratch path is UTF-8");
    let root = repo.git(&["hash-object", "-t", "commit", "-w", file]);
    assert_eq!(
        read(tool(&repo, &["--commit", &root, "--since", &head], "")),
        passed(&root)
    );
}

/// A clone of the scratch repository, made in a directory of its own. `tip` and `base` are the
/// words that `git clone` and the fetch of the branch `base` take ahead of the source, a depth
/// among them. The source is the repository's path with `--no-local`: Git copies a local
/// source whole otherwise, whatever depth the clone names.
fn clone_of(repo: &Repo, name: &str, tip: &[&str], base: &[&str]) -> PathBuf {
    let clone = repo.temp.join(name);
    let path = clone.to_str().expect("the scratch path is UTF-8");
    let source = repo.repo.to_str().expect("the scratch path is UTF-8");
    let first: &[&str] = &["clone", "-q", "--no-local"];
    repo.git(&[first, tip, &[source, path]].concat());
    let second: &[&str] = &["-C", path, "fetch", "-q"];
    repo.git(&[second, base, &["origin", "base:base"]].concat());
    clone
}

/// The tool's run with `clone` as its working directory.
fn run_in(repo: &Repo, clone: &Path, args: &[&str]) -> Run {
    let mut command = repo.command(BINARY);
    command
        .current_dir(clone)
        .arg(&repo.temp)
        .arg(NAME)
        .args(args);
    finished(spawn_with_input(&mut command, ""))
}

/// The tool's run in a clone that [`clone_of`] makes.
fn cloned(repo: &Repo, name: &str, tip: &[&str], base: &[&str], args: &[&str]) -> Run {
    run_in(repo, &clone_of(repo, name, tip, base), args)
}

/// A shallow history leaves out the parents of its boundary commits, and Git then gives such a
/// commit no parent, as it gives a root. The tip here adds a shell file against its parent:
/// with the whole history the range draws that fault. A clone of depth one holds the tip as
/// a boundary commit and, behind a fetch of the base with its history, the base whole. There
/// the range has no verdict in one line that names the commit, whose stored header names its
/// parent. A range that takes such a commit for a root reads it by its tree alone and passes
/// it. With a commit above the tip, a clone of depth two holds a range of two commits whose
/// older one stands at the boundary, and the range has no verdict in the same line: a range
/// that reads the stored header of its newest commit alone passes both.
#[test]
fn a_range_that_a_shallow_history_cuts_has_no_verdict() {
    let repo = passing("no-python-range-shallow");
    repo.git(&["branch", "base"]);
    let tip = repo.commit(&[("tools/helper.sh", "echo done\n")]);
    let range = ["--commit", "HEAD", "--since", "base"];
    let fault = lines(&tip, &["tools/helper.sh: the commit adds a shell file"]);
    assert_eq!(
        read(tool(&repo, &range, "")),
        (Some(1), String::new(), fault)
    );
    let refusal = format!(
        "{NAME}: the commit {tip} has a parent that this repository's history leaves out, so the \
         range has no verdict\n"
    );
    let depth = ["--depth", "1"];
    assert_eq!(
        read(cloned(&repo, "shallow", &depth, &[], &range)),
        (Some(2), String::new(), refusal.clone())
    );
    repo.commit(&[("notes.txt", "m\n")]);
    let depth = ["--depth", "2"];
    assert_eq!(
        read(cloned(&repo, "older", &depth, &[], &range)),
        (Some(2), String::new(), refusal)
    );
}

/// A shallow history may be cut on the base's side. Here a first commit holds the port list
/// and the file `old.py`; the tip, one child of it, removes the file, and the base, another
/// child, changes a note. With both histories whole the range of the tip since the base holds
/// the tip alone, which passes. A clone that holds the tip's history whole and fetches the
/// base at depth one leaves the base's parent out of what the base reaches, so Git lists the
/// first commit in the range. The tool gives the range no verdict in one line that names the
/// base and the first commit, the oldest listed, and asks for the base's history. A range
/// that judges what Git lists reads the first commit by its tree alone, as a root, and
/// reports `old.py` as a fault of this range at exit 1. Where the tip then joins the base as
/// its second parent, the tip reaches the cut commit and the first commit still stands
/// below the cut: the range keeps its line, and a range that asks the tip for descent in
/// the place of its oldest commit judges the first commit.
#[test]
fn a_range_whose_base_is_cut_from_its_history_has_no_verdict() {
    let repo = passing("no-python-range-base-cut");
    repo.git(&["checkout", "-q", "--orphan", "whole"]);
    let first = repo.commit(&[("old.py", "x = 1\n")]);
    repo.git(&["checkout", "-q", "-b", "base"]);
    let base = repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["checkout", "-q", "whole"]);
    repo.git(&["rm", "-q", "old.py"]);
    let tip = repo.commit(NOTHING);
    let range = ["--commit", "HEAD", "--since", "base"];
    assert_eq!(read(tool(&repo, &range, "")), passed(&tip));
    let refusal = format!(
        "{NAME}: the history of the base {base} is cut in this repository, and the commit \
         {first} may stand below the cut, so the range has no verdict: fetch the base's history \
         and run again\n"
    );
    assert_eq!(
        read(cloned(&repo, "cut", &[], &["--depth", "1"], &range)),
        (Some(2), String::new(), refusal.clone())
    );
    repo.git(&["merge", "-q", "--no-ff", "-m", "join", "base"]);
    assert_eq!(
        read(cloned(&repo, "joined", &[], &["--depth", "1"], &range)),
        (Some(2), String::new(), refusal)
    );
}

/// A shallow history that is cut below the place where the range leaves its base keeps its
/// verdict. The clone here holds the tip and the base at depth two, so both are cut at their
/// common parent. The tip descends from that boundary commit and cannot stand below it, and
/// the range gives the tip's fault at exit 1, as the whole history does. A reader that
/// refuses every base whose history is cut gives this range no verdict.
#[test]
fn a_range_above_the_cut_of_a_shallow_base_keeps_its_verdict() {
    let repo = passing("no-python-range-base-above");
    repo.git(&["checkout", "-q", "-b", "base"]);
    repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["checkout", "-q", "-"]);
    let tip = repo.commit(&[("tools/helper.sh", "echo done\n")]);
    let range = ["--commit", "HEAD", "--since", "base"];
    let fault = lines(&tip, &["tools/helper.sh: the commit adds a shell file"]);
    let judged = (Some(1), String::new(), fault);
    assert_eq!(read(tool(&repo, &range, "")), judged);
    let depth = ["--depth", "2"];
    assert_eq!(read(cloned(&repo, "above", &depth, &depth, &range)), judged);
}

/// A file of the working directory takes no verdict from a range by its name. The clone here
/// is that of the case above, cut below the place where the range leaves its base, and its
/// working directory holds a file named as the range's head and one named as its base. The
/// range gives the tip's fault at exit 1, as it does with no such file. Git refuses a revision
/// that is a file's name as well where no `--` ends the revisions: a listing of the range
/// without it gives the range no verdict by the first file, and a read of the commits at
/// which the base's history ends without it by the second.
#[test]
fn a_file_named_as_the_head_or_the_base_of_a_range_takes_no_verdict_from_it() {
    let repo = passing("no-python-range-named-ends");
    repo.git(&["checkout", "-q", "-b", "base"]);
    let base = repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["checkout", "-q", "-"]);
    let tip = repo.commit(&[("tools/helper.sh", "echo done\n")]);
    let depth = ["--depth", "2"];
    let clone = clone_of(&repo, "named", &depth, &depth);
    for name in [&tip, &base] {
        fs::write(clone.join(name), "a file\n").expect("the clone's directory takes a file");
    }
    let range = ["--commit", "HEAD", "--since", "base"];
    let fault = lines(&tip, &["tools/helper.sh: the commit adds a shell file"]);
    assert_eq!(
        read(run_in(&repo, &clone, &range)),
        (Some(1), String::new(), fault)
    );
}

/// A base's history may be cut at more than one commit, and a commit may then descend from
/// one cut and stand below another. The base here joins `late`, the last commit of a line,
/// with `early`, a commit of the same line below it; the commit between the two holds the
/// file `old.py`, which `late` removes. The tip `below` is a child of that commit and removes
/// the file as well, beside a note, so with the histories whole its range holds the tip alone
/// and passes. A
/// clone that fetches the base at depth two is cut at `late` and at `early`. Git then lists
/// the commit between them in the range of `below`: it descends from `early`, and the whole
/// history holds it below `late`. The range has no verdict, in the line that names that
/// commit. A reader that takes a commit which descends from one cut commit for one above the
/// cut reads it by its tree and reports `old.py` as this range's fault. The tip `above`, a
/// child of the base, descends from both cut commits and keeps the verdict of the whole
/// history, the line of its shell file: a reader that refuses each base which is cut at more
/// than one commit gives it none.
#[test]
fn a_range_has_a_verdict_above_each_cut_of_its_base_and_none_below_one_of_them() {
    let repo = passing("no-python-range-two-cuts");
    repo.git(&["checkout", "-q", "--orphan", "line"]);
    repo.commit(&[("notes.txt", "a\n")]);
    let early = repo.commit(&[("notes.txt", "b\n")]);
    let between = repo.commit(&[("old.py", "x = 1\n")]);
    repo.git(&["rm", "-q", "old.py"]);
    let late = repo.commit(NOTHING);
    let tree = repo.git(&["rev-parse", &format!("{late}^{{tree}}")]);
    let base = repo.git(&[
        "commit-tree",
        "-p",
        &late,
        "-p",
        &early,
        "-m",
        "join",
        &tree,
    ]);
    repo.git(&["branch", "base", &base]);
    repo.git(&["checkout", "-q", "-b", "above", &base]);
    let above = repo.commit(&[("tools/helper.sh", "echo done\n")]);
    repo.git(&["checkout", "-q", "-b", "below", &between]);
    repo.git(&["rm", "-q", "old.py"]);
    let below = repo.commit(&[("notes.txt", "c\n")]);
    let depth = ["--depth", "2"];
    let range = ["--commit", "below", "--since", "base"];
    assert_eq!(read(tool(&repo, &range, "")), passed(&below));
    let refusal = format!(
        "{NAME}: the history of the base {base} is cut in this repository, and the commit \
         {between} may stand below the cut, so the range has no verdict: fetch the base's \
         history and run again\n"
    );
    let range = ["--commit", "origin/below", "--since", "base"];
    assert_eq!(
        read(cloned(&repo, "below", &[], &depth, &range)),
        (Some(2), String::new(), refusal)
    );
    let fault = lines(&above, &["tools/helper.sh: the commit adds a shell file"]);
    let judged = (Some(1), String::new(), fault);
    let range = ["--commit", "above", "--since", "base"];
    assert_eq!(read(tool(&repo, &range, "")), judged);
    let range = ["--commit", "origin/above", "--since", "base"];
    assert_eq!(read(cloned(&repo, "above", &[], &depth, &range)), judged);
}

/// A clone may be cut on the tip's side and on the base's. The tip here is a child of the
/// commit that the base's branch left two commits ago, and the clone holds the tip and the
/// base at depth two each: the commit they share is cut from its parent, and the base is
/// cut above that commit, so Git lists the shared commit in the range and gives it no
/// parent. With the base's history whole the shared commit is no part of the range, which
/// then has the tip's verdict, so the range ends with the line that asks for the base's
/// history. A range that reads a listed commit with no parent ahead of the base's side ends
/// with the line that names the shared commit for its missing parent, whose fetch leaves
/// the base cut.
#[test]
fn a_range_cut_on_both_sides_asks_for_the_base_s_history() {
    let repo = passing("no-python-range-both-cut");
    let shared = repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["checkout", "-q", "-b", "base"]);
    repo.commit(&[("notes.txt", "b\n")]);
    let base = repo.commit(&[("notes.txt", "c\n")]);
    repo.git(&["checkout", "-q", "main"]);
    let tip = repo.commit(&[("tools/helper.sh", "echo done\n")]);
    let range = ["--commit", "HEAD", "--since", "base"];
    let fault = lines(&tip, &["tools/helper.sh: the commit adds a shell file"]);
    assert_eq!(
        read(tool(&repo, &range, "")),
        (Some(1), String::new(), fault)
    );
    let refusal = format!(
        "{NAME}: the history of the base {base} is cut in this repository, and the commit \
         {shared} may stand below the cut, so the range has no verdict: fetch the base's \
         history and run again\n"
    );
    let depth = ["--depth", "2"];
    assert_eq!(
        read(cloned(&repo, "both", &depth, &depth, &range)),
        (Some(2), String::new(), refusal)
    );
}

#[test]
fn a_shell_file_added_with_no_python_fails_the_hosted_step() {
    let repo = passing("no-python-range-shell");
    let base = repo.git(&["rev-parse", "HEAD"]);
    added(&repo, "tools/helper.sh", "echo done\n");
    added(&repo, "bin/run", "#!/usr/bin/env bash\necho done\n");
    added(&repo, "bin/tool", "#!/usr/bin/env node\n");
    added(&repo, "notes.txt", "#!/bin/sh\necho done\n");
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    let shell = |path: &str| format!("{path}: the commit adds a shell file");
    let faults = [
        shell("bin/run"),
        shell("notes.txt"),
        shell("tools/helper.sh"),
    ];
    let faults: Vec<&str> = faults.iter().map(String::as_str).collect();
    assert_eq!(
        read(step(&repo, &base)),
        (Some(1), String::new(), lines(&tip, &faults))
    );
    repo.git(&["mv", "tools/helper.sh", "tools/moved.sh"]);
    let moved = repo.commit(&[("tools/moved.sh", "echo done\necho more\n")]);
    assert_eq!(
        read(step(&repo, &tip)),
        (
            Some(1),
            String::new(),
            lines(&moved, &[&shell("tools/moved.sh")])
        )
    );
    let kept = repo.commit(&[("tools/moved.sh", "echo done\n")]);
    assert_eq!(read(step(&repo, &moved)), passed(&kept));
}

/// The line of a shell file that a commit adds shows the file's path within the bound, as a
/// fault of the tree shows its path: the path here is 4,997 letters and `.sh`, 5,000 bytes,
/// of which the line holds the first 4,096 and counts 904. The line is written by hand. A
/// range that writes the path whole holds all 5,000 bytes and no count.
#[test]
fn a_shell_file_that_a_commit_adds_shows_its_path_within_the_bound() {
    let repo = passing("no-python-range-long-shell");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let note = repo.git(&["rev-parse", "HEAD:notes.txt"]);
    repo.stage(
        "100644",
        &note,
        format!("{}.sh", "s".repeat(4_997)).as_bytes(),
    );
    let tip = repo.commit(NOTHING);
    let fault = format!(
        "{} [904 more bytes]: the commit adds a shell file",
        "s".repeat(4_096)
    );
    assert_eq!(
        read(step(&repo, &base)),
        (Some(1), String::new(), lines(&tip, &[&fault]))
    );
}

/// The range check reads a commit's first parent for the comparison alone, its port list and
/// its shell files. The parent here holds a Rust source of 4,000,014 pieces, more than the
/// limit on one source holds, so the tool has no verdict on it; the commit of the range deletes
/// that source. The hosted step passes the commit, as the tool on that commit alone does. A
/// range check that reads the parent as it reads a commit of the range ends with the parent's
/// refusal and keeps the clean commit from its verdict. A piece's slot is four words, so the
/// pieces pass the limit at 32 bytes a slot and fit it where a pointer has 32 bits.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_first_parent_whose_rust_source_passes_a_limit_keeps_no_commit_from_its_verdict() {
    let repo = passing("no-python-range-parent");
    let start = "fn run() {\n    Command::new(\"python3\");\n}\n";
    added(
        &repo,
        "src/wide.rs",
        &format!("{start}{}\n", ";".repeat(4_000_000)),
    );
    let parent = repo.commit(NOTHING);
    let refusal =
        "src/wide.rs: the pieces of the Rust source and the lists read from them take more";
    no_verdict(&repo, &["--commit", &parent], "", refusal);
    repo.git(&["rm", "-q", "--", "src/wide.rs"]);
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(read(step(&repo, &parent)), passed(&tip));
}
