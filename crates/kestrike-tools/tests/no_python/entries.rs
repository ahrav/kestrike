//! Each entry's verdict on a scratch repository and on the checkout.
//!
//! [`passing`] commits one file for each path of the port list, holding that path's rows, so the
//! scratch tree passes by the list the tool holds. Each [`Change`] then adds one refused thing
//! to the index, and to a commit: a new `.py` file, a file renamed to `.py`, a script whose
//! first line names an interpreter, a workflow line that starts one, and a new starting line in
//! the lane script. An entry is judged on the passing tree first, so its refusal of a change is
//! the change's doing.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use kestrike_tools::tools::no_python::{LEFT, NAME, Start, Tree, judged, tips};

use crate::pre_push_checks::push::{BINARY, Run, ZERO, finished, spawn_with_input, top};
use crate::restart::executable;
use crate::scan_research_artifacts::Repo;

/// The line the lane script's change adds.
const LANE_LINE: &str = "  count=$(python3 -c 'print(1)')";

/// One refused change: its name, the Git and file steps that stage it, and the tree's faults
/// behind it, each without the words that name the tree.
struct Change {
    name: &'static str,
    stage: fn(&Repo),
    faults: &'static [&'static str],
}

const CHANGES: [Change; 5] = [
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
            let lane = "scripts/rust-lane.sh";
            let held = fs::read_to_string(repo.repo.join(lane)).expect("the lane script reads");
            added(repo, lane, &format!("{held}{LANE_LINE}\n"));
        },
        faults: &[
            "scripts/rust-lane.sh: the line starts a Python interpreter:   count=$(python3 -c \
             'print(1)')",
        ],
    },
];

fn added(repo: &Repo, path: &str, text: &str) {
    repo.write(path.as_bytes(), text.as_bytes());
    repo.git(&["add", "--", path]);
}

/// `passing` makes a repository whose head holds, for each path of the port list, a file of that
/// path's rows in the list's order, and the file `notes.txt`.
fn passing(name: &str) -> Repo {
    let repo = Repo::new(name);
    let mut files: Vec<(&str, String)> = vec![("notes.txt", "n\n".to_owned())];
    for (path, line) in LEFT {
        match files.iter_mut().find(|(held, _)| held == path) {
            Some((_, text)) => *text += &format!("{line}\n"),
            None => files.push((path, format!("{line}\n"))),
        }
    }
    repo.commit(&files);
    repo
}

/// `restored` puts the index and the work tree back to the tree of `commit`.
fn restored(repo: &Repo, commit: &str) {
    repo.git(&["reset", "-q", "--hard", commit]);
}

fn tool(repo: &Repo, args: &[&str], input: &str) -> Run {
    let mut command = repo.command(BINARY);
    command.arg(&repo.temp).arg(NAME).args(args);
    finished(spawn_with_input(&mut command, input))
}

/// The lines the tool writes for `faults` of the tree `words` name.
fn lines(words: &str, faults: &[&str]) -> String {
    faults
        .iter()
        .map(|fault| format!("{NAME}: {words}: {fault}\n"))
        .collect()
}

fn passed(words: &str) -> (Option<i32>, String, String) {
    let line = format!("{NAME}: {words}: the tree holds no Python\n");
    (Some(0), line, String::new())
}

fn read(run: Run) -> (Option<i32>, String, String) {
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

/// `hook` runs the copy of the hook `name` with `args` and `input` and returns its run and the
/// tools the stand-in recorded behind `no-python`.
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
/// repository's scratch directory, and returns its exit code and its standard error.
fn built_in(repo: &Repo, directory: &Path) -> (Option<i32>, String) {
    let mut cargo = repo.command(env!("CARGO"));
    cargo
        .current_dir(directory)
        .args(["check", "--workspace", "--offline", "--quiet"])
        .env("CARGO_TARGET_DIR", repo.temp.join("target"))
        .env_remove("CARGO_BUILD_BUILD_DIR");
    let run = finished(spawn_with_input(&mut cargo, ""));
    (run.code, run.stderr)
}

fn built(repo: &Repo) -> (Option<i32>, String) {
    built_in(repo, &repo.repo)
}

/// The workspace of the scratch repository is the package `no-python` alone, with the three
/// source files its build script compiles at the paths the script names, each a copy of the
/// checkout's file.
#[test]
fn a_build_of_the_workspace_fails_on_each_change_in_the_index_and_passes_without_one() {
    let repo = passing("no-python-build");
    let mut files = vec![(
        "Cargo.toml".to_owned(),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/no-python\"]\n".to_owned(),
    )];
    for path in [
        "crates/no-python/Cargo.toml",
        "crates/no-python/build.rs",
        "crates/no-python/src/lib.rs",
        "crates/kestrike-tools/src/tools/no_python/left.rs",
        "crates/kestrike-tools/src/tools/no_python/rule.rs",
        "crates/kestrike-tools/src/tools/no_python/tree.rs",
    ] {
        let text = fs::read_to_string(top().join(path)).expect("the source reads");
        files.push((path.to_owned(), text));
    }
    let base = repo.commit(&files);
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

/// The checkout's index and its head pass through the tool, and its index passes through the
/// call the build script makes, so the port list is the checkout's starting lines.
#[test]
fn the_checkout_s_index_and_head_pass_at_each_entry() {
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
    let start: Start<'_> = &|args, piped| {
        let mut git = checkout("git");
        let input = if piped {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        };
        git.args(args)
            .stdin(input)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
    };
    assert_eq!(judged(start, Tree::Staged), Ok(Vec::new()));
}

fn no_verdict(repo: &Repo, args: &[&str], input: &str, sentence: &str) {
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
    no_verdict(&repo, &["--pushed"], &line("HEAD"), "the ref line");
    no_verdict(&repo, &["--pushed"], "refs/heads/x\n", "the ref line");
    no_verdict(&repo, &["--pushed"], &(line(&head) + "\n"), "the ref line");
    fs::write(repo.repo.join(".git/index"), "no index").expect("the index is overwritten");
    no_verdict(&repo, &["--staged"], "", "git ls-files");
}

#[test]
fn the_ref_lines_name_each_pushed_tip_once_and_no_deleted_ref() {
    let (a, b) = ("a".repeat(40), "b".repeat(64));
    let line = |local: &str| format!("refs/heads/x {local} refs/heads/y {ZERO}\n");
    assert_eq!(tips(b""), Ok(Vec::new()));
    assert_eq!(tips(line(ZERO).as_bytes()), Ok(Vec::new()));
    let input = line(&a) + &line(ZERO) + &line(&b) + &line(&a);
    assert_eq!(tips(input.as_bytes()), Ok(vec![a.clone(), b]));
    assert_eq!(tips(line(&a).trim_end().as_bytes()), Ok(vec![a.clone()]));
    for input in [
        "\n".to_owned(),
        line(&a) + "\n",
        format!("refs/heads/x {a} refs/heads/y\n"),
        format!("refs/heads/x {} refs/heads/y {ZERO}\n", &a[1..]),
        format!("refs/heads/x {} refs/heads/y {ZERO}\n", a.to_uppercase()),
        format!("refs/heads/x {a} refs/heads/y {ZERO} more\n"),
    ] {
        assert!(tips(input.as_bytes()).is_err(), "{input:?}");
    }
}
