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

const CHANGES: [Change; 7] = [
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
    Change {
        name: "a Rust source whose literal execs an interpreter",
        stage: |repo| {
            let text = "fn plant() -> &'static str {\n    \"exec python3 \\\"$@\\\"\\n\"\n}\n";
            added(repo, "tools/src/plant.rs", text);
        },
        faults: &[
            "tools/src/plant.rs: the line starts a Python interpreter:     \"exec python3 \
             \\\"$@\\\"\\n\"",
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

/// `with_rows` is the port list of [`ROWS`] and `more` rows behind them.
fn with_rows(more: &[(&str, &str)]) -> String {
    list(&[&ROWS[..], more].concat())
}

fn with_row(path: &str, line: &str) -> String {
    with_rows(&[(path, line)])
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
    let second = push.find(&format!("{tool} pre-push-checks \"${{1-}}\"\n"));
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

/// The workflow of the cases on a row that enters the list, and its starting line.
const WORKFLOW: &str = ".github/workflows/demo.yml";
const START: &str = "      - run: python3 tools/demo";

/// `started` is the text of a workflow that holds [`START`] `lines` times.
fn started(lines: usize) -> String {
    format!(
        "jobs:\n  a:\n    steps:\n{}",
        format!("{START}\n").repeat(lines)
    )
}

/// The first parent's tree holds a starting line twice and lists neither, as a tree does that
/// the rule came to read only behind it. The commit that lists both passes the hosted step: a
/// comparison of the two lists alone faults each row.
#[test]
fn a_row_for_each_starting_line_the_first_parent_holds_passes_the_hosted_step() {
    let repo = passing("no-python-range-held");
    added(&repo, WORKFLOW, &started(2));
    let parent = repo.commit(NOTHING);
    let fault = format!("{WORKFLOW}: the line starts a Python interpreter: {START}");
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        (Some(1), String::new(), lines(&parent, &[&fault, &fault]))
    );
    added(
        &repo,
        LEFT_PATH,
        &with_rows(&[(WORKFLOW, START), (WORKFLOW, START)]),
    );
    let tip = repo.commit(NOTHING);
    assert_eq!(read(step(&repo, &parent)), passed(&tip));
}

/// The first parent holds the line in another file alone. The row of that file enters, and the
/// row of the file that the commit adds with its line is a fault: a comparison that asks only
/// whether the parent holds the line anywhere passes both.
#[test]
fn a_row_for_a_starting_line_the_first_parent_lacks_at_its_path_fails_the_hosted_step() {
    let repo = passing("no-python-range-lacked");
    let other = ".github/workflows/other.yml";
    added(&repo, other, &started(1));
    let parent = repo.commit(NOTHING);
    added(&repo, WORKFLOW, &started(1));
    added(
        &repo,
        LEFT_PATH,
        &with_rows(&[(other, START), (WORKFLOW, START)]),
    );
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(
        read(step(&repo, &parent)),
        (
            Some(1),
            String::new(),
            lines(&tip, &[&gained(WORKFLOW, START)])
        )
    );
}

/// The first parent holds the line once. The commit holds it twice and lists it twice, so one
/// row enters and the second is a fault: a comparison that asks only whether the parent holds
/// the line passes both.
#[test]
fn a_second_row_for_a_starting_line_the_first_parent_holds_once_fails_the_hosted_step_once() {
    let repo = passing("no-python-range-second");
    added(&repo, WORKFLOW, &started(1));
    let parent = repo.commit(NOTHING);
    added(&repo, WORKFLOW, &started(2));
    added(
        &repo,
        LEFT_PATH,
        &with_rows(&[(WORKFLOW, START), (WORKFLOW, START)]),
    );
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(
        read(step(&repo, &parent)),
        (
            Some(1),
            String::new(),
            lines(&tip, &[&gained(WORKFLOW, START)])
        )
    );
}

/// A row enters for a starting line of a shell text in a file whose name ends in `.rs`, once
/// for each time the first parent's tree holds the line there. The first parent holds such a
/// file with the line once and lists it not, so its tree fails for the line. The commit holds
/// the line twice and lists it twice: its own tree passes, one row enters and the second is a
/// fault, written by hand. A comparison that reads the first parent's file as a Rust source
/// finds no starting line in it, since the name stands with neither `exec` nor `env` ahead of
/// it, and faults both rows.
#[test]
fn a_row_for_a_starting_line_of_a_shell_text_whose_name_ends_rs_enters_once() {
    let repo = passing("no-python-range-shell-text");
    let (path, line) = ("tools/demo.rs", "python3 tools/demo");
    let text = |lines: usize| format!("#!/bin/sh\n{}", format!("{line}\n").repeat(lines));
    added(&repo, path, &text(1));
    let parent = repo.commit(NOTHING);
    let fault = format!("{path}: the line starts a Python interpreter: {line}");
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        (Some(1), String::new(), lines(&parent, &[&fault]))
    );
    added(&repo, path, &text(2));
    added(&repo, LEFT_PATH, &with_rows(&[(path, line); 2]));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(
        read(step(&repo, &parent)),
        (Some(1), String::new(), lines(&tip, &[&gained(path, line)]))
    );
}

/// A default behind a hyphen alone is a starting line, so a row names it as it names any other.
/// The first parent holds the line and no row, and its tree fails for the line. The commit that
/// adds the row alone passes by its own tree and the hosted step. The line stands between
/// single quotes and starts nothing, and the rule, which reads no quote, asks a row for it all
/// the same. A rule that takes the line for no start passes the first parent and calls the row
/// one that no line takes.
#[test]
fn a_row_for_a_default_behind_a_hyphen_alone_enters_where_the_first_parent_holds_the_line() {
    let repo = passing("no-python-range-default");
    let (path, line) = ("scripts/show", "echo '${NAME-python3}'");
    added(&repo, path, &format!("{line}\n"));
    let parent = repo.commit(NOTHING);
    let fault = format!("{path}: the line starts a Python interpreter: {line}");
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        (Some(1), String::new(), lines(&parent, &[&fault]))
    );
    added(&repo, LEFT_PATH, &with_row(path, line));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(read(step(&repo, &parent)), passed(&tip));
}

/// A row enters for a line that the first parent holds under a first line that names a shell
/// with a version, in a file whose name ends in `.rs`. The `/*` of the parent's comment opens a
/// comment of Rust that hides the line from the reading of a Rust source, so the reading by
/// lines alone finds it, and the parent's tree fails for it. The commit makes the file a Rust
/// source whose literal holds the same line and lists it: no starting line is new, and the
/// commit passes. A range check that takes the parent's file for a Rust source alone finds no
/// such line there and refuses the row.
#[test]
fn a_row_enters_for_a_line_the_first_parent_holds_under_a_shell_with_a_version() {
    let repo = passing("no-python-range-versioned-row");
    let (path, line) = ("tools/probe.rs", "echo 'exec python3'");
    added(
        &repo,
        path,
        &format!("#!/usr/bin/ksh93\n# inputs: build/*\n{line}\n"),
    );
    let parent = repo.commit(NOTHING);
    let fault = format!("{path}: the line starts a Python interpreter: {line}");
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        (Some(1), String::new(), lines(&parent, &[&fault]))
    );
    added(
        &repo,
        path,
        &format!("const HELP: &str = \"\n{line}\n\";\n"),
    );
    added(&repo, LEFT_PATH, &with_row(path, line));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(read(step(&repo, &parent)), passed(&tip));
}

/// A shell text in a file whose name ends in `.rs` can be a Rust source to the compiler, which
/// reads no token of its first line, and a start on an attribute's line of it fails the tree,
/// though the line scan takes such a line for a comment. The file is committed alone on a
/// passing tree, and the tool gives the commit one line for it, of the class on a program's
/// name: the line that the tool gave such a file while it read every file of that name as a
/// Rust source alone, written by hand. A tool that reads a shell text line by line alone
/// passes the commit.
#[test]
fn a_start_on_an_attribute_s_line_of_a_shell_text_whose_name_ends_rs_fails_its_commit() {
    let repo = passing("no-python-shell-text-source");
    let path = "tools/b.rs";
    let line = r##"#[cfg(unix)] fn run() { std::process::Command::new("python3"); }"##;
    added(&repo, path, &format!("#!/bin/sh\n{line}\n"));
    let tip = repo.commit(NOTHING);
    let fault = format!(
        "{path}: the line of Rust source names a Python interpreter as a program to start: {line}"
    );
    assert_eq!(
        read(tool(&repo, &["--commit", &tip], "")),
        (Some(1), String::new(), lines(&tip, &[&fault]))
    );
}

/// A line of a shell text in a file whose name ends in `.rs` that names an interpreter as a
/// program to start fails its tree with its row in the tree's port list, though the line scan
/// takes the line as well. A bare `--commit` of the tree gives two lines, written by hand: the
/// line's own, of the class on a program's name, and one for the row, which no starting line
/// takes. A tool that gives the line as a starting line, the finding that a row spares, passes
/// the commit. Read as a first parent, the same tree holds the line once among the lines that
/// can admit a row, since the line scan takes it: a count that leaves out each line of the class
/// gives none, and one that adds the lines of both readings gives two.
#[test]
fn a_listed_line_of_a_shell_text_that_names_an_interpreter_as_a_program_fails_its_commit() {
    use kestrike_tools::tools::no_python::{PARENT_LISTING, Tree, started_of};

    let repo = passing("no-python-shell-text-listed");
    let path = "tools/x.rs";
    let line = r#"fn run() { std::process::Command::new("python3"); }"#;
    added(&repo, path, &format!("#!/bin/sh\n{line}\n"));
    added(&repo, LEFT_PATH, &with_row(path, line));
    let tip = repo.commit(NOTHING);
    let classed = format!(
        "{path}: the line of Rust source names a Python interpreter as a program to start: {line}"
    );
    let unheld = format!(
        "{path}: the port list names a line the file does not hold; remove its row from the \
         list: {line}"
    );
    assert_eq!(
        read(tool(&repo, &["--commit", &tip], "")),
        (Some(1), String::new(), lines(&tip, &[&classed, &unheld]))
    );
    let (start, tree, paths) = (git_in(&repo), Tree::Commit(&tip), [path.as_bytes()]);
    assert_eq!(
        started_of(&start, tree, &paths, PARENT_LISTING, &mut { usize::MAX }),
        Ok(vec![(path.as_bytes().to_vec(), line.as_bytes().to_vec())])
    );
}

/// A row enters for a line of a shell text in a file whose name ends in `.rs` that the line
/// scan takes, also where the first parent's file holds a line of the class on a program's
/// name beside it. The first parent holds such a file with a start on an attribute's line,
/// which the class takes, and the bare name on the line below, which the line scan takes. The
/// commit takes the attribute's line out, keeps the line below and lists it once: its own
/// tree passes, and the hosted step passes it, since the parent held the line. A comparison
/// whose second read of the parent's file gives no line for a shell text faults the row.
#[test]
fn a_row_for_a_line_of_a_shell_text_enters_beside_a_line_of_the_class_in_the_first_parent() {
    let repo = passing("no-python-range-shell-text-classed");
    let (path, line) = ("tools/demo.rs", "python3 tools/demo");
    let attribute = r##"#[cfg(unix)] fn run() { std::process::Command::new("python3"); }"##;
    added(&repo, path, &format!("#!/bin/sh\n{attribute}\n{line}\n"));
    let parent = repo.commit(NOTHING);
    added(&repo, path, &format!("#!/bin/sh\n{line}\n"));
    added(&repo, LEFT_PATH, &with_row(path, line));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(read(step(&repo, &parent)), passed(&tip));
}

/// The first parent holds the line once and lists it. The commit indents the line by one space
/// more and rewrites its row to those bytes, so its own tree passes. The hosted step faults the
/// rewritten row, whose bytes the parent neither lists nor holds: a comparison that keys a row
/// by its path alone, or that passes over white space, admits the rewritten line with its row.
#[test]
fn a_listed_line_rewritten_together_with_its_row_fails_the_hosted_step() {
    let repo = passing("no-python-range-rewritten");
    added(&repo, WORKFLOW, &started(1));
    added(&repo, LEFT_PATH, &with_row(WORKFLOW, START));
    let parent = repo.commit(NOTHING);
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        passed(&parent)
    );
    let indented = format!(" {START}");
    added(&repo, WORKFLOW, &started(1).replace(START, &indented));
    added(&repo, LEFT_PATH, &with_row(WORKFLOW, &indented));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(
        read(step(&repo, &parent)),
        (
            Some(1),
            String::new(),
            lines(&tip, &[&gained(WORKFLOW, &indented)])
        )
    );
}

/// For a row that enters, the comparison reads of the first parent the file at the row's path
/// and no other, and it reads that parent's own tree, in the range or outside it. The first
/// parent of the range here holds the starting line three times and, beside it, a Rust source
/// of 4,000,014 pieces, more than the limit on one source holds, so the tool has no verdict on
/// it. The first commit deletes that source, holds the line twice and lists it once, so its
/// own tree fails for the line it does not list and its row enters. The second holds the line
/// three times and lists it three times, so its own tree passes; its first parent, which the
/// chain holds, lists the line once and holds it twice, so one of its two new rows enters and
/// the other is a fault, written by hand. A comparison that reads the parent's whole tree once
/// a row enters ends with the parent's refusal; one that asks a first parent of the chain for
/// its list alone faults both of the second commit's new rows; and one that reads, for a first
/// parent of the chain, the commit's own tree or the tree of the range's base, which each hold
/// the line three times, admits both. A piece's slot is four words, so the pieces pass the
/// limit at 32 bytes a slot and fit it where a pointer has 32 bits, where the tool has a
/// verdict on that parent.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_row_that_enters_has_the_first_parent_read_at_the_row_s_path_alone() {
    let repo = passing("no-python-range-entered");
    added(&repo, WORKFLOW, &started(3));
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
    added(&repo, WORKFLOW, &started(2));
    added(&repo, LEFT_PATH, &with_row(WORKFLOW, START));
    let first = repo.commit(NOTHING);
    added(&repo, WORKFLOW, &started(3));
    added(&repo, LEFT_PATH, &with_rows(&[(WORKFLOW, START); 3]));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    let fault = format!("{WORKFLOW}: the line starts a Python interpreter: {START}");
    let faults = lines(&first, &[&fault]) + &lines(&tip, &[&gained(WORKFLOW, START)]);
    assert_eq!(read(step(&repo, &parent)), (Some(1), String::new(), faults));
}

/// The lists that the comparison keeps for a row that enters stand in the room of the commit's
/// lists, the first parent's starting lines among them, which the range check reads here from
/// the parent's tree. The first parent holds the starting line twice in a workflow and lists
/// neither; the tip lists both beside the scratch tree's three rows, so both rows enter and the
/// tip passes. The tip's five rows hold 263 bytes of paths and lines and the parent's three
/// hold 149; the workflow's path and the line hold 57. Each list asks once for 32 slots: the
/// rows of a list six words a slot, with 32 bytes for each of a row's two buffers beside the
/// row's bytes, the view of the verdict four words, a count five, the rows that the parent
/// lacks four, their paths two, and the parent's starting lines six, with 32 bytes for each of
/// a line's two buffers beside its bytes. A room of the tip's rows, view and count, the
/// parent's rows and the count of them, the rows that the parent lacks and their paths, the two
/// starting lines and the count of them gives the range its verdict to the byte, and with one
/// byte less the range has no verdict. A comparison that keeps one of those lists outside the
/// room, the parent's starting lines among them, gives the verdict with one byte less.
#[test]
fn the_lists_of_a_row_that_enters_are_charged_to_the_room_of_a_commit_s_lists() {
    use std::process::Stdio;

    use kestrike_tools::tools::no_python::{FOUND, ranged};

    use super::rule::LISTS_FULL;

    let repo = passing("no-python-range-entered-room");
    added(&repo, WORKFLOW, &started(2));
    let parent = repo.commit(NOTHING);
    added(
        &repo,
        LEFT_PATH,
        &with_rows(&[(WORKFLOW, START), (WORKFLOW, START)]),
    );
    let tip = repo.commit(NOTHING);
    let start = |args: &[&str], piped: bool| {
        let input = if piped { Stdio::piped() } else { Stdio::null() };
        let mut git = repo.command("git");
        git.args(args).stdin(input);
        git.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
    };
    let since = |most: usize| ranged(&start, &tip, &parent, most, &mut { FOUND });
    let word = size_of::<usize>();
    let rows = |count: usize, bytes: usize| 32 * 6 * word + count * 2 * 32 + bytes;
    let (view, count) = (32 * 4 * word, 32 * 5 * word);
    let lacked = 32 * 4 * word + 32 * 2 * word;
    let lines = 32 * 6 * word + 2 * (2 * 32 + 57);
    let most = rows(5, 263) + view + count + rows(3, 149) + count + lacked + lines + count;
    assert_eq!(since(most), Ok(vec![(tip.clone(), Vec::new())]));
    assert_eq!(since(most - 1), Err(LISTS_FULL.to_owned()));
}

/// A row beyond those that enter draws its fault line in the room of the run's fault lines and
/// takes nothing of the room of the commit's lists. The first parent holds the starting line
/// twice in a workflow and lists it not at all; the tip holds it three times and lists it three
/// times beside the scratch tree's three rows, so its own tree passes, two rows enter and the
/// third is a fault, written by hand. The tip's six rows hold 320 bytes of paths and lines and
/// the parent's three hold 149; the workflow's path and the line hold 57. The lists are those
/// of the case above with the tip's sixth row: the tip's rows, view and count, the parent's
/// rows and the count of them, the rows that the parent lacks and their paths, the parent's two
/// starting lines and the count of them. In a room of those requests to the byte the range
/// gives the tip its one fault, and the room of the fault lines is charged for that line alone:
/// its bytes, the three words of its `String` and 32 bytes. With one byte less of the room of
/// the lists the range has no verdict, in the one line of a commit's lists, and no fault line
/// is charged. A comparison that charges its fault lines to the room of a commit's lists as
/// well has no verdict in the room of the lists alone.
#[test]
fn a_row_beyond_those_that_enter_draws_its_fault_in_the_exact_room_of_a_commit_s_lists() {
    use std::process::Stdio;

    use kestrike_tools::tools::no_python::{FOUND, ranged};

    use super::rule::LISTS_FULL;

    let repo = passing("no-python-range-third-row");
    added(&repo, WORKFLOW, &started(2));
    let parent = repo.commit(NOTHING);
    added(&repo, WORKFLOW, &started(3));
    added(&repo, LEFT_PATH, &with_rows(&[(WORKFLOW, START); 3]));
    let tip = repo.commit(NOTHING);
    let start = |args: &[&str], piped: bool| {
        let input = if piped { Stdio::piped() } else { Stdio::null() };
        let mut git = repo.command("git");
        git.args(args).stdin(input);
        git.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
    };
    let since = |most: usize| {
        let mut room = FOUND;
        let judged = ranged(&start, &tip, &parent, most, &mut room);
        (judged, FOUND - room)
    };
    let word = size_of::<usize>();
    let rows = |count: usize, bytes: usize| 32 * 6 * word + count * 2 * 32 + bytes;
    let (view, count) = (32 * 4 * word, 32 * 5 * word);
    let lacked = 32 * 4 * word + 32 * 2 * word;
    let lines = 32 * 6 * word + 2 * (2 * 32 + 57);
    let most = rows(6, 320) + view + count + rows(3, 149) + count + lacked + lines + count;
    let fault = gained(WORKFLOW, START);
    let charge = (fault.len() + 3 * word + 32) as u64;
    assert_eq!(since(most), (Ok(vec![(tip.clone(), vec![fault])]), charge));
    assert_eq!(since(most - 1), (Err(LISTS_FULL.to_owned()), 0));
}

/// The listing of a first parent's tree, which the range check asks for a row that enters, is
/// held under a cap in bytes. The first parent holds the starting line once in a workflow. The
/// bytes of its listing are counted here in the output of Git itself, by the command that the
/// read names in its refusal: under a cap of exactly those bytes the read gives the parent's
/// one starting line, and under a cap of one byte less it gives no lines and ends with the
/// standing sentence of an output above its bound, written by hand. A read that lists the tree
/// with no cap gives the line under both, and one that refuses a listing at its cap gives it
/// under neither. A run's cap is 16,777,216 bytes.
#[test]
fn the_listing_of_a_first_parent_for_a_row_that_enters_is_held_under_a_cap_in_bytes() {
    use std::process::Stdio;

    use kestrike_tools::tools::no_python::{PARENT_LISTING, Tree, started_of};

    let repo = passing("no-python-range-listing-cap");
    added(&repo, WORKFLOW, &started(1));
    let parent = repo.commit(NOTHING);
    let start = |args: &[&str], piped: bool| {
        let input = if piped { Stdio::piped() } else { Stdio::null() };
        let mut git = repo.command("git");
        git.args(args).stdin(input);
        git.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
    };
    let words = ["ls-tree", "-r", "-t", "-z", "--full-tree", parent.as_str()];
    let listing = repo.command("git").args(words).output();
    let bytes = listing.expect("Git lists the tree").stdout.len() as u64;
    let read = |most: u64| {
        let paths = [WORKFLOW.as_bytes()];
        started_of(&start, Tree::Commit(&parent), &paths, most, &mut {
            usize::MAX
        })
    };
    let line = (WORKFLOW.as_bytes().to_vec(), START.as_bytes().to_vec());
    assert_eq!(read(bytes), Ok(vec![line]));
    let above = format!(
        "git ls-tree -r -t -z --full-tree {parent}: Git wrote more than {} bytes to standard \
         output and is stopped",
        bytes - 1
    );
    assert_eq!(read(bytes - 1), Err(above));
    assert_eq!(PARENT_LISTING, 16_777_216);
}

/// The line of the cases on a first parent's line that the class on a program's name takes: a
/// start through the constant `RUNNER` with an `exec` of the interpreter in a literal behind it.
const BOTH: &str = "    Command::new(RUNNER).arg(\"exec python3 run\");";

/// A line that both readings take is a finding of the class on a program's name alone, and it
/// is a line the tree holds all the same. The first parent, outside the range, holds
/// [`BOTH`] under a constant that names the interpreter, so its own tree fails for the line by
/// the class, which no row passes. The commit changes the constant's value alone, which takes
/// the class's finding away, keeps the line and its path byte for byte and lists the line: its
/// own tree passes, and the hosted step passes it, since the parent held the line. A
/// comparison that counts of a first parent the starting lines of its read alone faults the
/// row as new. A second row for the line is still a fault, behind the tree's own fault for a
/// row that no line takes: the parent holds the line once.
#[test]
fn a_row_for_a_line_that_the_class_on_a_name_took_in_the_first_parent_enters_once() {
    let repo = passing("no-python-range-classed");
    let path = "src/run.rs";
    let source =
        |runner: &str| format!("const RUNNER: &str = \"{runner}\";\n\nfn run() {{\n{BOTH}\n}}\n");
    added(&repo, path, &source("python3"));
    let parent = repo.commit(NOTHING);
    let classed = format!(
        "{path}: the line of Rust source names a Python interpreter as a program to start: {BOTH}"
    );
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        (Some(1), String::new(), lines(&parent, &[&classed]))
    );
    added(&repo, path, &source("runner"));
    added(&repo, LEFT_PATH, &with_row(path, BOTH));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(read(step(&repo, &parent)), passed(&tip));
    restored(&repo, &parent);
    added(&repo, path, &source("runner"));
    added(&repo, LEFT_PATH, &with_rows(&[(path, BOTH), (path, BOTH)]));
    let twice = repo.commit(NOTHING);
    let unheld = format!(
        "{path}: the port list names a line the file does not hold; remove its row from the \
         list: {BOTH}"
    );
    assert_eq!(
        read(step(&repo, &parent)),
        (
            Some(1),
            String::new(),
            lines(&twice, &[&unheld, &gained(path, BOTH)])
        )
    );
}

/// The lines counted of a first parent are the lines that a form of a literal's text or of the
/// code stands on, each once, whatever the class on a program's name takes of them. The first
/// parent holds [`BOTH`] under a constant that names the interpreter in four sources. In the
/// first the line stands twice with the same bytes: in the code, where both readings take it,
/// and inside a raw literal, where the reading of a literal's text takes it alone. The second
/// holds it in one of the rule's own two directories, where no literal's text is read. The
/// third holds a start through the constant with no literal behind it, which the class alone
/// takes. The fourth opens with an interpreter line that opens a block comment for a reader
/// that cuts it as code. The read for the four paths gives the first source's two lines, the
/// fourth's one and no other. A count of the starting lines of the read alone gives one line
/// for the first source; a count that adds each line of both readings whose bytes a finding of
/// the class names gives three for it; a count of every line of the class gives the third
/// source's line, one that reads a literal's text in the rule's own directories gives the
/// second's, and one whose second read cuts a source's interpreter line as code gives none
/// for the fourth.
#[test]
fn a_first_parent_s_lines_are_those_of_a_form_once_each_whatever_the_class_takes() {
    use std::process::Stdio;

    use kestrike_tools::tools::no_python::{PARENT_LISTING, Tree, started_of};

    let repo = passing("no-python-range-classed-count");
    let runner = "const RUNNER: &str = \"python3\";\n\n";
    let (own, alone, both, headed) = (
        "crates/kestrike-tools/tests/no_python/own.rs",
        "src/alone.rs",
        "src/both.rs",
        "src/headed.rs",
    );
    added(&repo, own, &format!("{runner}fn run() {{\n{BOTH}\n}}\n"));
    let call = "fn run() {\n    Command::new(RUNNER);\n}\n";
    added(&repo, alone, &format!("{runner}{call}"));
    let text = format!("fn run() {{\n{BOTH}\n    plant(r#\"set -e\n{BOTH}\n\"#);\n}}\n");
    added(&repo, both, &format!("{runner}{text}"));
    let header = "#!/usr/bin/env -S cargo /* script\n";
    let body = format!("{runner}fn run() {{\n{BOTH}\n}}\n");
    added(&repo, headed, &format!("{header}{body}"));
    let parent = repo.commit(NOTHING);
    let start = |args: &[&str], piped: bool| {
        let input = if piped { Stdio::piped() } else { Stdio::null() };
        let mut git = repo.command("git");
        git.args(args).stdin(input);
        git.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
    };
    let paths = [
        own.as_bytes(),
        alone.as_bytes(),
        both.as_bytes(),
        headed.as_bytes(),
    ];
    let tree = Tree::Commit(&parent);
    let line = (both.as_bytes().to_vec(), BOTH.as_bytes().to_vec());
    let behind = (headed.as_bytes().to_vec(), BOTH.as_bytes().to_vec());
    assert_eq!(
        started_of(&start, tree, &paths, PARENT_LISTING, &mut { usize::MAX }),
        Ok(vec![line.clone(), line, behind])
    );
}

/// `git_in` starts Git in `repo` as a read of the range check asks for it: with pipes as its
/// standard output and standard error, and with a pipe as its standard input where `piped` is
/// set.
fn git_in(repo: &Repo) -> impl Fn(&[&str], bool) -> std::io::Result<std::process::Child> + '_ {
    move |args, piped| {
        use std::process::Stdio;
        let input = if piped { Stdio::piped() } else { Stdio::null() };
        let mut git = repo.command("git");
        git.args(args).stdin(input);
        git.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
    }
}

/// The text of a source that holds [`BOTH`] under a constant that names the interpreter, so
/// that the read of a tree gives the line as a finding of the class on a program's name alone
/// and the count of a first parent's lines reads the file a second time.
fn classed() -> String {
    format!("const RUNNER: &str = \"python3\";\n\nfn run() {{\n{BOTH}\n}}\n")
}

/// A line that the second read of a first parent's file gives is charged to the room of a
/// commit's lists, as a line of the first read is. The first parent holds the source of
/// [`classed`], so the one line it counts is a line of the second read. The list of the lines
/// asks once for 32 slots of two buffers, six words a slot, and the line takes the 10 bytes of
/// its path and its own bytes with 32 bytes for the allocator's record of each of its two
/// buffers. A room of that request and that charge holds the line and is left empty, and with
/// one byte less the read gives no line, in the one sentence of a commit's lists. A read that
/// keeps a line of the second read outside the room leaves the room as it was given.
#[test]
fn a_line_of_a_first_parent_s_second_read_is_charged_to_the_room_of_a_commit_s_lists() {
    use kestrike_tools::tools::no_python::{PARENT_LISTING, Tree, started_of};

    use super::rule::LISTS_FULL;

    let repo = passing("no-python-range-classed-room");
    let path = "src/run.rs";
    added(&repo, path, &classed());
    let parent = repo.commit(NOTHING);
    let start = git_in(&repo);
    let read = |mut spare: usize| {
        let paths = [path.as_bytes()];
        let lines = started_of(
            &start,
            Tree::Commit(&parent),
            &paths,
            PARENT_LISTING,
            &mut spare,
        );
        lines.map(|lines| (lines, spare))
    };
    let line = (path.as_bytes().to_vec(), BOTH.as_bytes().to_vec());
    let charge = 32 * 6 * size_of::<usize>() + 2 * 32 + 10 + BOTH.len();
    assert_eq!(read(charge), Ok((vec![line], 0)));
    assert_eq!(read(charge - 1), Err(LISTS_FULL.to_owned()));
}

/// Where the second read of a first parent's file fails, the count of that parent's lines ends
/// in an error and gives no line, so the comparison has no verdict: a file that cannot be read
/// is not one that holds no starting line. The first parent holds the source of [`classed`],
/// so its file is read a second time, by its id, and the Git of the case answers that one read
/// in three ways. It does not start: the count ends with the error of the start. It writes one
/// byte more than the 134,217,728 bytes that the rule holds of one file: the count ends with
/// the standing sentence of an output above its bound. It writes that source with 4,000,000
/// semicolons behind it, more pieces than the limit on one source holds: the count ends with
/// the sentence of such a source.
/// Each sentence is written by hand. A count that passes over a second read that failed, that
/// holds the read under no bound, or that takes a source it cannot cut for one with no form
/// gives an empty list in the error's place. A piece's slot is four words, so the pieces pass
/// the limit at 32 bytes a slot and fit it where a pointer has 32 bits.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_first_parent_s_file_that_cannot_be_read_a_second_time_gives_an_error_and_no_line() {
    use std::io;
    use std::process::{Child, Stdio};

    use kestrike_tools::tools::no_python::{PARENT_LISTING, Tree, started_of};

    let repo = passing("no-python-range-classed-unread");
    let path = "src/run.rs";
    added(&repo, path, &classed());
    let parent = repo.commit(NOTHING);
    let id = repo.git(&["rev-parse", &format!("{parent}:{path}")]);
    let wide = repo.blob(format!("{}{}\n", classed(), ";".repeat(4_000_000)).as_bytes());
    let git = git_in(&repo);
    let read = |again: &dyn Fn() -> io::Result<Child>| {
        let start = |args: &[&str], piped: bool| match args {
            ["cat-file", "blob", _] => again(),
            _ => git(args, piped),
        };
        let paths = [path.as_bytes()];
        started_of(
            &start,
            Tree::Commit(&parent),
            &paths,
            PARENT_LISTING,
            &mut { usize::MAX },
        )
    };
    let gone = || Err(io::Error::other("the object store is gone"));
    assert_eq!(
        read(&gone),
        Err(format!("git cat-file blob {id}: the object store is gone"))
    );
    let zeros = || {
        let mut head = repo.command("head");
        head.args(["-c", "134217729", "/dev/zero"]);
        head.stdin(Stdio::null()).stdout(Stdio::piped());
        head.stderr(Stdio::piped()).spawn()
    };
    assert_eq!(
        read(&zeros),
        Err(format!(
            "git cat-file blob {id}: Git wrote more than 134217728 bytes to standard output and \
             is stopped"
        ))
    );
    let wider = || git(&["cat-file", "blob", &wide], false);
    assert_eq!(
        read(&wider),
        Err(format!(
            "{path}: the pieces of the Rust source and the lists read from them take more than \
             the 134217728 bytes the rule holds for one file, or the memory for them is refused"
        ))
    );
}

/// A line that a literal's text makes a starting line waits in a row as every starting line
/// does, and its row enters by the same comparison: the first parent holds the line in a Rust
/// source and lists it not, and the commit that lists it passes the hosted step. A comparison
/// that reads no Rust source of a first parent for a row at its path faults the row. The
/// second range holds a commit whose list gains no row: its first parent holds, at the listed
/// path, a source of more pieces than the limit on one source holds, and the range passes the
/// commit all the same. A comparison that reads a first parent's file at each listed path,
/// and not at the paths of the rows that enter alone, ends with that source's refusal. The
/// tool has no verdict on that parent by its own tree, where the reading of a literal's text
/// alone cuts the source into its pieces: a piece's slot is four words, so the pieces pass the
/// limit at 32 bytes a slot and fit it where a pointer has 32 bits.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_row_for_a_line_of_a_literal_s_text_enters_and_a_listed_source_is_read_for_no_other_commit() {
    let repo = passing("no-python-range-literal");
    let (path, line) = ("src/plant.rs", "    script(\"exec python3\");");
    let source = format!("fn plant() {{\n{line}\n}}\n");
    added(&repo, path, &source);
    let parent = repo.commit(NOTHING);
    let fault = format!("{path}: the line starts a Python interpreter: {line}");
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        (Some(1), String::new(), lines(&parent, &[&fault]))
    );
    added(&repo, LEFT_PATH, &with_row(path, line));
    let listed = repo.commit(NOTHING);
    assert_eq!(read(step(&repo, &parent)), passed(&listed));
    added(&repo, path, &format!("{source}{}\n", ";".repeat(4_000_000)));
    let wide = repo.commit(NOTHING);
    let refusal =
        "src/plant.rs: the pieces of the Rust source and the lists read from them take more";
    no_verdict(&repo, &["--commit", &wide], "", refusal);
    added(&repo, path, &source);
    let tip = repo.commit(NOTHING);
    assert_eq!(read(step(&repo, &wide)), passed(&tip));
}

/// Where the first parent's file at the path of a row that enters passes a bound of the
/// reader, the range has no verdict: the comparison cannot tell whether the parent holds the
/// row's line. The first parent holds, at the row's path, the line in a source of more pieces
/// than the limit on one source holds, and the commit holds the line in a source the reader
/// holds and lists it, so its own tree passes. The hosted step ends with the refusal of the
/// parent's source, in one line and with no verdict on the commit. A comparison that takes a
/// file it cannot read for one that holds no starting line faults the row as new, and one
/// that takes it for one that holds the line passes the commit. A piece's slot is four words,
/// so the pieces pass the limit at 32 bytes a slot and fit it where a pointer has 32 bits.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_row_at_a_path_the_first_parent_holds_over_a_limit_leaves_the_range_without_a_verdict() {
    let repo = passing("no-python-range-refused");
    let (path, line) = ("src/plant.rs", "    script(\"exec python3\");");
    let source = format!("fn plant() {{\n{line}\n}}\n");
    added(&repo, path, &format!("{source}{}\n", ";".repeat(4_000_000)));
    let parent = repo.commit(NOTHING);
    let refusal =
        "src/plant.rs: the pieces of the Rust source and the lists read from them take more";
    no_verdict(&repo, &["--commit", &parent], "", refusal);
    added(&repo, path, &source);
    added(&repo, LEFT_PATH, &with_row(path, line));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    let run = step(&repo, &parent);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(refusal), "{}", run.stderr);
    assert_eq!(run.stderr.matches('\n').count(), 1, "{}", run.stderr);
}

/// A row for one line of a literal's text covers no start on another line of that literal. The
/// first parent holds a literal whose opening line execs the interpreter, and lists that line.
/// The commit keeps that line and its row byte for byte and adds a second start on the
/// literal's next line: its tree fails for the line that no row holds, in the tool's verdict on
/// the commit and in the hosted step alike. A reading that reports the forms of a literal once,
/// at the line on which the literal opens, passes the commit on the row that stands.
#[test]
fn a_second_start_in_a_listed_literal_fails_the_hosted_step_on_the_row_that_stands() {
    let repo = passing("no-python-range-literal-second");
    let path = "src/plant.rs";
    let opener = "    script(\"exec python3 first";
    let source = |more: &str| format!("fn plant() {{\n{opener}\n{more}\");\n}}\n");
    added(&repo, path, &source(""));
    added(&repo, LEFT_PATH, &with_row(path, opener));
    let parent = repo.commit(NOTHING);
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        passed(&parent)
    );
    let second = "env python3 second";
    added(&repo, path, &source(&format!("{second}\n")));
    let tip = repo.commit(NOTHING);
    let fault = format!("{path}: the line starts a Python interpreter: {second}");
    let refused = || (Some(1), String::new(), lines(&tip, &[&fault]));
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), refused());
    assert_eq!(read(step(&repo, &parent)), refused());
}

/// A row for a line of a literal's text stands for that line's bytes, on a later line of the
/// literal as on the first. The first parent holds a literal whose second line execs the
/// interpreter, and lists that line. The commit rewrites the command on that line and its row
/// to the new bytes and leaves the literal's opening line as it stood, so its own tree passes.
/// The hosted step faults the row, whose bytes the first parent neither lists nor holds. A
/// reading that keys the forms of a literal by the line on which the literal opens holds the
/// first parent to a row of that line, and fails the parent's own tree here.
#[test]
fn a_start_rewritten_in_a_listed_literal_together_with_its_row_fails_the_hosted_step() {
    let repo = passing("no-python-range-literal-rewritten");
    let path = "src/plant.rs";
    let source = |start: &str| format!("fn plant() {{\n    script(\"set -e\n{start}\n\");\n}}\n");
    let (first, other) = ("exec python3 first", "exec python3 other");
    added(&repo, path, &source(first));
    added(&repo, LEFT_PATH, &with_row(path, first));
    let parent = repo.commit(NOTHING);
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        passed(&parent)
    );
    added(&repo, path, &source(other));
    added(&repo, LEFT_PATH, &with_row(path, other));
    let tip = repo.commit(NOTHING);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    assert_eq!(
        read(step(&repo, &parent)),
        (Some(1), String::new(), lines(&tip, &[&gained(path, other)]))
    );
}

/// The path and the first line of the source of the two cases below, whose literal a backslash
/// at that line's end carries on to the next line of the source: the two are one line of the
/// literal's text.
const CARRIED: (&str, &str) = ("src/plant.rs", "    script(\"set -e; \\");

/// The text of the source at [`CARRIED`] whose literal goes on with `behind` on its next line.
fn carried(behind: &str) -> String {
    format!("fn plant() {{\n{}\n{behind}\n}}\n", CARRIED.1)
}

/// A row for one line of the source stands for no other line that a backslash carries the same
/// line of a literal's text on to. The first parent holds a literal whose first line of text
/// stands on two lines of the source, with an `exec` of the interpreter on the second, and
/// lists both lines: its tree passes. The commit rewrites the second line to two other starts
/// and keeps the first line and both rows byte for byte: its tree fails for the line that no
/// row holds and for the row that no line takes, in the tool's verdict on the commit and in
/// the hosted step alike. A reading that reports the forms of such a line of the text on the
/// line of the source on which it opens holds the first parent to the row of that line alone,
/// and passes the commit's start on that row.
#[test]
fn a_start_rewritten_on_a_line_that_a_listed_line_is_carried_on_to_fails_the_hosted_step() {
    let repo = passing("no-python-range-carried-rewritten");
    let (path, opener) = CARRIED;
    let first = "        exec python3 first\");";
    let other = "        exec python3 other; exec python3 third\");";
    added(&repo, path, &carried(first));
    added(
        &repo,
        LEFT_PATH,
        &with_rows(&[(path, opener), (path, first)]),
    );
    let parent = repo.commit(NOTHING);
    assert_eq!(
        read(tool(&repo, &["--commit", &parent], "")),
        passed(&parent)
    );
    added(&repo, path, &carried(other));
    let tip = repo.commit(NOTHING);
    let started = format!("{path}: the line starts a Python interpreter: {other}");
    let gone = format!(
        "{path}: the port list names a line the file does not hold; remove its row from the \
         list: {first}"
    );
    let refused = || (Some(1), String::new(), lines(&tip, &[&started, &gone]));
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), refused());
    assert_eq!(read(step(&repo, &parent)), refused());
}

/// Each line of the source that holds text of such a line needs its own row. The first parent
/// holds the two lines and lists neither. The commit lists the first of the two alone: its
/// tree fails for the second line, which no row holds, in the tool's verdict on the commit and
/// in the hosted step alike, where the one row enters for a line that the first parent holds. A
/// reading that reports the form on the first of the two lines alone passes the commit.
#[test]
fn a_line_that_a_listed_line_is_carried_on_to_fails_the_hosted_step_without_a_row_of_its_own() {
    let repo = passing("no-python-range-carried-unlisted");
    let (path, opener) = CARRIED;
    let second = "        exec python3 first\");";
    added(&repo, path, &carried(second));
    let parent = repo.commit(NOTHING);
    added(&repo, LEFT_PATH, &with_row(path, opener));
    let tip = repo.commit(NOTHING);
    let fault = format!("{path}: the line starts a Python interpreter: {second}");
    let refused = || (Some(1), String::new(), lines(&tip, &[&fault]));
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), refused());
    assert_eq!(read(step(&repo, &parent)), refused());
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

/// The hosted step asks two tests of a shell file, the one for a piece of the first line that
/// ends in `sh` and the wider one that sets a version aside, and refuses a commit where either
/// finds a shell on the commit's side alone. So the commit that adds a file under `ksh93` fails,
/// and the one that edits it there passes. The one that hands it to `sh` fails though it adds no
/// shell file, since the wider test takes an argument for a shell as well and the step cannot
/// tell the two apart: the last commit turns a Rust script with such an argument into a shell's,
/// and fails. The commit ahead of it goes back to `ksh93` and passes. Each verdict is written by
/// hand, for each commit against its parent and for the range of them all. No file holds
/// Python. A step that asks the wider test alone passes the third and the last commit, one that
/// reads the first parent with no version refuses the second, and one that asks the narrow test
/// alone passes the first.
#[test]
fn a_shell_file_by_a_version_alone_stands_for_no_shell_file_named_outright() {
    let repo = passing("no-python-range-versioned-shell");
    let (probe, script) = ("tools/probe", "tools/gen.rs");
    let cargo = "#!/usr/bin/env -S cargo -Zscript --features hash2\nfn main() {}\n";
    let base = repo.commit(&[(script, cargo)]);
    let (mut before, mut faults) = (base.clone(), String::new());
    for (path, text, adds) in [
        (probe, "#!/usr/bin/ksh93\n:\n", true),
        (probe, "#!/usr/bin/ksh93\n:\n:\n", false),
        (probe, "#!/bin/sh\n:\n", true),
        (probe, "#!/usr/bin/ksh93\n:\n", false),
        (script, "#!/bin/sh\n:\n", true),
    ] {
        let tip = repo.commit(&[(path, text)]);
        let fault = lines(&tip, &[&format!("{path}: the commit adds a shell file")]);
        let expected = match adds {
            true => (Some(1), String::new(), fault.clone()),
            false => passed(&tip),
        };
        assert_eq!(read(step(&repo, &before)), expected, "{path} {text:?}");
        faults += if adds { &fault } else { "" };
        before = tip;
    }
    assert_eq!(read(step(&repo, &base)), (Some(1), String::new(), faults));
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

/// A finding of a line copies the line, which can be as long as the bound on one file allows.
/// Where the memory for the copy is refused the tool ends with no verdict in one line, the
/// sentence of a tree whose findings pass their bound, and where it is granted with the line's
/// fault. The file here is one starting line of 64 MiB. Under no limit the tool ends with
/// that line's fault, written by hand: the line's first 4,096 bytes and the count of the
/// 67,104,776 it leaves out. The tool then runs under a limit on its address space that rises
/// by 16 MiB a run from 120 MiB, so some limits hold the file and refuse its copy, whatever
/// the process takes beside the two. A reader that copies a line through an allocation that
/// aborts on a refusal ends such a run by a signal, and one that refuses a line for its length
/// gives no fault under no limit.
#[test]
fn a_line_whose_copy_the_memory_refuses_has_no_verdict_in_one_line() {
    let repo = passing("no-python-long-line");
    repo.git(&["config", "core.bigFileThreshold", "1m"]);
    let line = format!("python3 {}", "x".repeat(64 << 20));
    added(&repo, "scripts/long", &line);
    let fault = format!(
        "scripts/long: the line starts a Python interpreter: python3 {} [67104776 more bytes]",
        "x".repeat(4_088)
    );
    assert_eq!(
        read(tool(&repo, &["--staged"], "")),
        (Some(1), String::new(), lines("the index", &[&fault]))
    );
    let refusal = format!(
        "{NAME}: the findings of the tree take more than the {} bytes the rule holds\n",
        kestrike_tools::tools::no_python::FOUND
    );
    let mut refused = 0;
    for step in 0..28 {
        let kilobytes = (122_880 + step * 16_384).to_string();
        let mut command = repo.command("sh");
        let limited = "ulimit -S -v \"$0\" && exec \"$@\"";
        command.args(["-c", limited, &kilobytes, BINARY]);
        command.arg(&repo.temp).args([NAME, "--staged"]);
        let run = finished(spawn_with_input(&mut command, ""));
        let ended = (run.code, run.stdout.as_str());
        assert!(
            matches!(ended, (Some(1 | 2), "")),
            "{kilobytes}: {ended:?}: {}",
            run.stderr
        );
        assert_eq!(run.stderr.matches('\n').count(), 1, "{kilobytes}");
        refused += usize::from(run.stderr == refusal);
    }
    assert!(refused > 0, "no limit held the file and refused its copy");
}
