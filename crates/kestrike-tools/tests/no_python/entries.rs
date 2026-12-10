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

use kestrike_tools::tools::no_python::{LEFT, LEFT_PATH, NAME, Start, Tree, judged, tips};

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
            let held = fs::read_to_string(repo.repo.join(LANE)).expect("the lane script reads");
            added(repo, LANE, &format!("{held}{LANE_LINE}\n"));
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

/// The lane script's path. The scratch tree holds a file there whatever rows the port list has.
const LANE: &str = "scripts/rust-lane.sh";

/// `passing` makes a repository whose head holds the checkout's port list at its path, for each
/// path of the list a file of that path's rows in the list's order, the lane script, and the file
/// `notes.txt`.
fn passing(name: &str) -> Repo {
    let repo = Repo::new(name);
    let list = fs::read_to_string(top().join(LEFT_PATH)).expect("the port list reads");
    let mut files: Vec<(&str, String)> = vec![
        ("notes.txt", "n\n".to_owned()),
        (LEFT_PATH, list),
        (LANE, "set -eu\n".to_owned()),
    ];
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

/// `with_row` is the checkout's port list with one more row behind its last, for `path` and
/// `line`.
fn with_row(path: &str, line: &str) -> String {
    let list = fs::read_to_string(top().join(LEFT_PATH)).expect("the port list reads");
    let (rows, _) = list.rsplit_once("];").expect("the list ends");
    format!("{rows}    (\"{path}\", r#\"{line}\"#),\n];\n")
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
    // Without a list of its own the tree is read by the list the tool was built with.
    repo.git(&["rm", "-q", "--cached", "--", LEFT_PATH]);
    assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
    added(&repo, LANE, &format!("{lane}{LANE_LINE}\n"));
    let fault = format!("{LANE}: the line starts a Python interpreter: {LANE_LINE}");
    assert_eq!(
        read(tool(&repo, &["--staged"], "")),
        (Some(1), String::new(), lines("the index", &[&fault]))
    );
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
    assert_eq!(
        read(run),
        (Some(1), String::new(), lines("the index", &fault))
    );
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
