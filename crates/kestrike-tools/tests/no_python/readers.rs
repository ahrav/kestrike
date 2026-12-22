use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use kestrike_tools::tools::no_python::{
    FOUND, Finding, Held, LEFT_PATH, NAME, Tree, WHOLE, output_within, read_among, read_within,
    tips,
};

use super::entries::{
    added, answered, built, built_into, lines, no_verdict, passed, passing, read, restored, tool,
    workspaced,
};
#[cfg(target_pointer_width = "64")]
use super::rule::dense;
use crate::pre_push_checks::push::{BINARY, ZERO, finished, fresh, spawn_with_input};
use crate::process_support::Pinned;
use crate::restart::executable;
use crate::scan_research_artifacts::Repo;

const NEW_FILE: &str = "tools/new.py: the file's name is a Python file's";

fn refused_build(run: &(Option<i32>, String)) {
    let line = format!("  {NAME}: the index: {NEW_FILE}\n");
    assert_eq!(run.0, Some(101), "{}", run.1);
    assert!(run.1.contains(&line), "{}", run.1);
}

#[test]
fn each_checkout_of_a_shared_target_directory_gets_the_verdict_of_its_own_index() {
    let repo = passing("no-python-shared");
    let (files, _) = workspaced(&repo);
    // The second checkout stages its Python file before the first build, so its index and
    // sources are older than every file that build writes.
    let other = passing("no-python-shared-other");
    other.commit(&files);
    added(&other, "tools/new.py", "x = 1\n");
    let target = repo.temp.join("target");
    assert_eq!(built(&repo), (Some(0), String::new()));
    refused_build(&built_into(&other, &other.repo, &target));
    assert_eq!(built(&repo), (Some(0), String::new()));
    refused_build(&built_into(&other, &other.repo, &target));
}

#[test]
fn an_index_older_than_the_last_passing_build_fails_the_next_build() {
    let repo = passing("no-python-older");
    let (_, base) = workspaced(&repo);
    assert_eq!(built(&repo), (Some(0), String::new()));
    added(&repo, "tools/new.py", "x = 1\n");
    let index = fs::File::options()
        .write(true)
        .open(repo.repo.join(".git/index"))
        .expect("the index opens");
    let earlier = SystemTime::now() - Duration::from_secs(86_400);
    index.set_modified(earlier).expect("the time is set");
    drop(index);
    refused_build(&built(&repo));
    restored(&repo, &base);
    assert_eq!(built(&repo), (Some(0), String::new()));
}

fn index_listing(repo: &Repo) -> Vec<u8> {
    let listed = repo
        .command("git")
        .args(["ls-files", "--stage", "-z"])
        .output()
        .expect("git starts");
    listed.stdout
}

fn listed_with(repo: &Repo, more: &[u8]) -> Vec<u8> {
    let listed = index_listing(repo);
    let record = b"\tnotes.txt\0";
    let at = listed
        .windows(record.len())
        .position(|window| window == record)
        .expect("the index holds notes.txt");
    let mut listing = listed[..at + record.len()].to_vec();
    listing.extend_from_slice(more);
    listing.extend_from_slice(&listed[at + record.len()..]);
    listing
}

#[test]
fn a_listing_that_repeats_a_path_or_breaks_git_s_order_has_no_verdict() {
    let repo = passing("no-python-order");
    let note = repo.git(&["rev-parse", "HEAD:notes.txt"]);
    let order = "repeats a path or breaks Git's order";
    let staged = |more: &str| {
        let listing = listed_with(&repo, more.as_bytes());
        answered(&repo, &["--staged"], "ls-files", &listing, 0)
    };
    assert_eq!(read(staged("")), passed("the index"));
    for more in [
        format!("100644 {note} 0\tnotes.txt\0"),
        format!("100644 {note} 2\tnotes.txt\0"),
        format!("100644 {note} 0\tnotes.a\0"),
    ] {
        let run = staged(&more);
        assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""), "{more:?}");
        assert!(run.stderr.contains(order), "{more:?}: {}", run.stderr);
    }
    let head = repo.git(&["rev-parse", "HEAD"]);
    let listed = repo
        .command("git")
        .args(["ls-tree", "-r", "-z", "--full-tree", "HEAD"])
        .output()
        .expect("git starts");
    let ends = listed.stdout.len() - 1;
    let last = listed.stdout[..ends].rsplit(|&byte| byte == 0).next();
    let twice = [
        &listed.stdout,
        last.expect("the tree holds an entry"),
        b"\0",
    ]
    .concat();
    let run = answered(&repo, &["--commit", &head], "ls-tree", &twice, 0);
    assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""));
    assert!(run.stderr.contains(order), "{}", run.stderr);
}

#[test]
fn the_index_is_read_from_below_the_top_under_a_relative_git_dir_and_work_tree() {
    let repo = passing("no-python-relative");
    added(&repo, "top.py", "x = 1\n");
    // The directory above the work tree holds a second repository whose index passes, the one
    // that the relative variables name once Git's working directory is the work tree's top.
    let outer = |args: &[&str]| {
        let mut git = repo.command("git");
        let done = git.current_dir(&repo.temp).args(args).output();
        let done = done.expect("git starts");
        assert!(done.status.success(), "{args:?}: {done:?}");
    };
    outer(&["init", "-q", "--template="]);
    outer(&["fetch", "-q", "./repo", "HEAD"]);
    outer(&["read-tree", "FETCH_HEAD"]);
    let below = |modes: &[&str]| {
        let mut command = repo.command(BINARY);
        command
            .arg(&repo.temp)
            .arg(NAME)
            .arg("--staged")
            .current_dir(repo.repo.join("crates"))
            .env("GIT_DIR", "../.git")
            .env("GIT_WORK_TREE", "..");
        for mode in modes {
            command.env(mode, "1");
        }
        finished(spawn_with_input(&mut command, ""))
    };
    let modes: [&[&str]; 3] = [
        &[],
        &["GIT_LITERAL_PATHSPECS"],
        &["GIT_GLOB_PATHSPECS", "GIT_NOGLOB_PATHSPECS"],
    ];
    let fault = ["top.py: the file's name is a Python file's"];
    let refused = (Some(1), String::new(), lines("the index", &fault));
    for modes in modes {
        assert_eq!(read(below(modes)), refused, "{modes:?}");
    }
    repo.git(&["rm", "-q", "--cached", "--", "top.py"]);
    for modes in modes {
        assert_eq!(read(below(modes)), passed("the index"), "{modes:?}");
    }
}

#[test]
fn a_sparse_index_is_read_with_the_files_outside_its_cone() {
    let repo = passing("no-python-sparse");
    added(&repo, "tools/new.py", "x = 1\n");
    repo.git(&["commit", "-q", "-m", "change"]);
    repo.git(&["sparse-checkout", "init", "--cone", "--sparse-index"]);
    repo.git(&["sparse-checkout", "set", "scripts"]);
    let folded = repo.git(&["ls-files", "--stage", "--sparse", "--", "tools/"]);
    assert!(folded.starts_with("040000 "), "{folded}");
    assert_eq!(
        read(tool(&repo, &["--staged"], "")),
        (Some(1), String::new(), lines("the index", &[NEW_FILE]))
    );
}

/// [`FILL`] exceeds [`WHOLE`], so a newline-free run of `FILL` bytes also exceeds the
/// first-line bound.
const FILL: usize = 192 << 20;

const SPACE: &str = "184320";

fn filled_to(repo: &Repo, opens: &[u8], more: usize) -> String {
    let path = repo.temp.join("filled");
    fs::write(&path, opens).expect("the file's first bytes are written");
    let file = fs::File::options().write(true).open(&path);
    let length = u64::try_from(opens.len() + more).expect("the length fits");
    file.and_then(|file| file.set_len(length))
        .expect("the file is extended");
    repo.git(&[
        std::ffi::OsStr::new("hash-object"),
        std::ffi::OsStr::new("-w"),
        path.as_os_str(),
    ])
}

fn limited(repo: &Repo, kilobytes: &str) -> Command {
    let mut command = repo.command("sh");
    command
        .args([
            "-c",
            "ulimit -S -v \"$0\" && exec \"$@\"",
            kilobytes,
            BINARY,
        ])
        .arg(&repo.temp)
        .arg(NAME);
    command
}

fn stood(command: &mut Command, repo: &Repo, script: &str) {
    let stand = fresh(&repo.temp, "stand-in-");
    executable(&stand.join("git"), script);
    let path = std::env::var_os("PATH").expect("PATH is set");
    let mut searched = vec![stand];
    searched.extend(std::env::split_paths(&path));
    let searched = std::env::join_paths(searched).expect("the PATH joins");
    command.env("STAND_PATH", &path).env("PATH", searched);
}

#[test]
fn a_file_that_opens_with_an_attribute_is_read_by_its_first_line() {
    let repo = passing("no-python-first-line");
    repo.git(&["config", "core.bigFileThreshold", "1m"]);
    let attribute = filled_to(&repo, b"#![allow(dead_code)]\n", FILL);
    // A Rust source is read whole, so the file stands under a name that is none.
    repo.stage("100644", &attribute, b"data/attribute");
    assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
    // The tool needs only the attribute line, so it passes even when the blob exceeds its
    // address-space limit.
    let run = finished(spawn_with_input(limited(&repo, SPACE).arg("--staged"), ""));
    assert_eq!(read(run), passed("the index"));
}

#[test]
fn a_whole_file_and_a_first_line_larger_than_the_bound_have_no_verdict() {
    assert!(u64::try_from(FILL).is_ok_and(|fill| fill > WHOLE));
    let repo = passing("no-python-bound");
    repo.git(&["config", "core.bigFileThreshold", "1m"]);
    let line = filled_to(&repo, b"#!", FILL);
    let size = FILL + 2;
    let bound = format!("of the file of {size} bytes is larger than the {WHOLE} bytes");
    repo.stage("100644", &line, b"data/line");
    let first = format!("data/line: the first line {bound}");
    no_verdict(&repo, &["--staged"], "", &first);
    repo.git(&["rm", "-q", "--cached", "--", "data/line"]);
    repo.stage("100644", &line, b"scripts/line");
    let whole = format!("scripts/line: the whole {bound}");
    no_verdict(&repo, &["--staged"], "", &whole);
}

/// The range check asks of a first parent that the range does not hold only what it compares:
/// the port list, and whether each shell file of the commit is one in the parent. The parent
/// here holds two files whose first line passes the bound on one file, so the tool has no
/// verdict on it. The commit deletes the one and puts a short script in the place of the other,
/// whose path ends in `.sh` and so tells a shell file with no byte of it read; a script at a
/// path of another ending stands in both. The range passes the commit, as the tool on that
/// commit alone does. A range check that reads each file of the parent ends with the refusal
/// of a first line, and one that asks the parent for its list alone reports the script as a
/// shell file the commit adds.
#[test]
fn a_file_of_a_first_parent_that_the_comparison_does_not_read_keeps_no_commit_from_its_verdict() {
    let repo = passing("no-python-range-line");
    repo.git(&["config", "core.bigFileThreshold", "1m"]);
    let line = filled_to(&repo, b"#!", FILL);
    repo.stage("100644", &line, b"data/line");
    repo.stage("100644", &line, b"tools/old.sh");
    let parent = repo.commit(&[("bin/run", "#!/bin/sh\necho done\n")]);
    let size = FILL + 2;
    let first = format!(
        "data/line: the first line of the file of {size} bytes is larger than the {WHOLE} bytes"
    );
    no_verdict(&repo, &["--commit", &parent], "", &first);
    repo.git(&["rm", "-q", "--cached", "--", "data/line"]);
    let tip = repo.commit(&[("tools/old.sh", "echo done\n")]);
    assert_eq!(read(tool(&repo, &["--commit", &tip], "")), passed(&tip));
    let range = tool(&repo, &["--commit", &tip, "--since", &parent], "");
    assert_eq!(read(range), passed(&tip));
}

const FLOODING_GIT: &str = r#"#!/bin/sh
PATH=$STAND_PATH
export PATH
for word in "$@"; do
  if [ "$word" = ls-files ]; then
    head -c 1073741824 /dev/zero
    exit 0
  fi
done
exec git "$@"
"#;

#[test]
fn a_listing_larger_than_the_tool_s_memory_has_no_verdict_in_one_line() {
    let repo = passing("no-python-flood");
    let mut command = limited(&repo, "400000");
    command.arg("--staged");
    stood(&mut command, &repo, FLOODING_GIT);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    assert!(run.stderr.starts_with("no-python: git "), "{}", run.stderr);
    assert!(run.stderr.contains(" ls-files "), "{}", run.stderr);
    assert!(!run.stderr.contains("another form"), "{}", run.stderr);
    assert_eq!(run.stderr.matches('\n').count(), 1, "{}", run.stderr);
}

#[test]
fn a_ref_name_that_holds_white_space_other_than_a_space_is_one_field() {
    let repo = passing("no-python-ref-name");
    let head = repo.git(&["rev-parse", "HEAD"]);
    for name in [
        "refs/heads/a\u{a0}b",
        "refs/heads/a\u{85}b",
        "refs/heads/a\u{2028}b",
        "refs/heads/a\u{3000}b",
    ] {
        let line = format!("{name} {head} {name} {ZERO}\n");
        assert_eq!(tips(line.as_bytes()), Ok(vec![head.clone()]), "{name:?}");
        assert_eq!(
            read(tool(&repo, &["--pushed"], &line)),
            passed(&head),
            "{name:?}"
        );
    }
}

#[test]
fn a_pushed_id_of_another_length_than_the_repository_s_ids_has_no_verdict() {
    let repo = passing("no-python-width");
    // Git reads 64 hexadecimal digits in a SHA-1 repository as the name of this branch.
    let wide = "a".repeat(64);
    repo.git(&["update-ref", &format!("refs/heads/{wide}"), "HEAD"]);
    let line = format!("refs/heads/x {wide} refs/heads/x {}\n", "0".repeat(64));
    let sentence = format!(
        "the listing's ids have 40 digits and the id {wide} has 64, so Git read it as another name"
    );
    no_verdict(&repo, &["--pushed"], &line, &sentence);
    let started = Cell::new(0);
    let start = scripted(&repo, r#"exec git "$@""#, &started);
    let refused = read_within(&start, Tree::Commit(&wide), PROMPT);
    let refused = refused.expect_err("the reader refuses the name");
    assert!(refused.ends_with(&sentence), "{refused}");
}

/// The stand-in models lazy-fetch behavior in Git versions before 2.45.0.
const OLDER_GIT: &str = r#"#!/bin/sh
unset GIT_NO_LAZY_FETCH
PATH=$STAND_PATH
export PATH
exec git "$@"
"#;

#[test]
fn a_git_that_ignores_the_lazy_fetch_variable_fetches_no_object_of_a_partial_clone() {
    let repo = passing("no-python-partial");
    repo.git(&["config", "uploadpack.allowFilter", "true"]);
    let clone = repo.temp.join("clone");
    let url = format!("file://{}", repo.repo.display());
    let git = |directory: &Path, args: &[&str]| {
        let mut git = repo.command("git");
        let done = git.current_dir(directory).args(args).output();
        done.expect("git starts").status.success()
    };
    let cloned = [
        "clone",
        "-q",
        "--filter=blob:none",
        "--no-checkout",
        &url,
        "clone",
    ];
    assert!(git(&repo.temp, &cloned));
    assert!(git(&clone, &["read-tree", "HEAD"]));
    let note = repo.git(&["rev-parse", "HEAD:notes.txt"]);
    // An empty `GIT_ALLOW_PROTOCOL` blocks lazy fetches so `held` tests local blob availability.
    let held = |directory: &Path| {
        let mut git = repo.command("git");
        git.current_dir(directory).env("GIT_ALLOW_PROTOCOL", "");
        let done = git.args(["cat-file", "-e", &note]).output();
        done.expect("git starts").status.success()
    };
    assert!(held(&repo.repo), "the origin holds the blob");
    assert!(!held(&clone), "the clone lacks the blob");
    let mut command = repo.command(BINARY);
    command
        .arg(&repo.temp)
        .arg(NAME)
        .arg("--staged")
        .current_dir(&clone);
    stood(&mut command, &repo, OLDER_GIT);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    assert_eq!(run.stderr.matches('\n').count(), 1, "{}", run.stderr);
    assert!(
        run.stderr.contains("git cat-file --batch"),
        "{}",
        run.stderr
    );
    assert!(!held(&clone), "the read fetched the blob");
}

const QUICK: Duration = Duration::from_millis(300);

const STEADY: Duration = Duration::from_secs(2);

const PROMPT: Duration = Duration::from_secs(30);

fn scripted<'a>(
    repo: &'a Repo,
    script: &'a str,
    started: &'a Cell<u32>,
) -> impl Fn(&[&str], bool) -> io::Result<Child> + 'a {
    move |args, piped| {
        let mut shell = repo.command("sh");
        shell
            .args(["-c", script, "sh"])
            .args(args)
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = shell.spawn()?;
        started.set(child.id());
        Ok(child)
    }
}

/// Linux retains `/proc/<pid>` for an exited child until its parent reaps it.
fn gone(process: u32) -> bool {
    !PathBuf::from(format!("/proc/{process}")).exists()
}

#[test]
fn a_git_that_gives_no_sign_within_the_limit_is_killed_and_reaped() {
    let repo = passing("no-python-stalled");
    let started = Cell::new(0);
    let began = Instant::now();
    let start = scripted(&repo, "exec sleep 120", &started);
    let stalled = output_within(&start, &["rev-parse", "HEAD"], QUICK);
    let sentence = "git rev-parse HEAD: Git gave no sign for 0.3 seconds and is stopped";
    assert_eq!(stalled, Err(sentence.to_owned()));
    assert!(gone(started.get()), "the listing's child");
    let batch = r#"case "$1" in cat-file) exec sleep 120;; *) exec git "$@";; esac"#;
    let start = scripted(&repo, batch, &started);
    let stalled = read_within(&start, Tree::Staged, STEADY);
    let sentence = format!(
        "git cat-file --batch: Git gave no sign for {} seconds and is stopped",
        STEADY.as_secs_f64()
    );
    assert_eq!(stalled, Err(sentence));
    assert!(gone(started.get()), "the batch's child");
    let closed = "exec >&- 2>&-; exec sleep 120";
    let start = scripted(&repo, closed, &started);
    let stalled = output_within(&start, &["rev-parse", "HEAD"], QUICK);
    let sentence = "git rev-parse HEAD: Git closed its streams, did not exit within 0.3 seconds \
                    and is stopped";
    assert_eq!(stalled, Err(sentence.to_owned()));
    assert!(gone(started.get()), "the child that closed its streams");
    assert!(began.elapsed() < PROMPT, "{:?}", began.elapsed());
}

#[test]
fn a_refused_reply_is_reported_while_another_process_holds_the_batch_s_streams() {
    let repo = passing("no-python-held");
    let started = Cell::new(0);
    let began = Instant::now();
    // The background shell inherits the batch's stdout and stderr pipes and keeps them open as
    // `sleep` after the reader kills the batch shell. The background shell writes its process
    // id to `holder` before it writes the malformed reply, so `holder` is complete when the
    // refusal of that reply kills the batch shell.
    // The `HOLDER` token distinguishes the intended `sleep` from a process that reuses its PID.
    let token = format!("no-python-held-{}", std::process::id());
    let batch = format!(
        r#"case "$1" in
        cat-file) HOLDER={token} sh -c 'echo $$ > holder; echo bogus; exec sleep 120' & wait;;
        *) exec git "$@";;
    esac"#
    );
    let start = scripted(&repo, &batch, &started);
    let refused = read_within(&start, Tree::Staged, PROMPT);
    let elapsed = began.elapsed();
    let holder = fs::read_to_string(repo.repo.join("holder")).unwrap_or_else(|error| {
        panic!("the holder is recorded: {error}; the read gave {refused:?}")
    });
    let holder = holder.trim().parse().unwrap_or_else(|error| {
        panic!("the holder's process id: {error}; the read gave {refused:?}")
    });
    // Dropping `holder` attempts to send SIGKILL through its pidfd, including during panic
    // unwinding.
    let holder = Pinned::carrying(holder, "HOLDER", OsStr::new(&token))
        .unwrap_or_else(|error| panic!("the holder is pinned: {error}; the read gave {refused:?}"));
    let sentence = refused.expect_err("the reply is refused");
    assert!(
        sentence.contains("which is not that blob's header and bytes"),
        "{sentence}"
    );
    assert!(gone(started.get()), "the batch's child");
    assert!(!holder.ended(), "the holder outlives the refusal");
    assert!(elapsed < PROMPT, "{elapsed:?}");
}

const SPACED_GIT: &str = r#"#!/bin/sh
PATH=$STAND_PATH
export PATH
for word in "$@"; do
  if [ "$word" = ls-files ]; then
    printf '100644 '
    head -c 33554432 /dev/zero | tr '\0' ' '
    printf '\tfile\0'
    exit 0
  fi
done
exec git "$@"
"#;

#[test]
fn a_record_with_a_long_run_of_spaces_is_refused_within_the_tool_s_memory() {
    let repo = passing("no-python-spaces");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let spaces = " ".repeat(48 << 20);
    let line = format!("refs/heads/x {head}{spaces}refs/heads/x {ZERO}\n");
    let mut command = limited(&repo, "400000");
    command.args(["--pushed"]);
    let run = finished(spawn_with_input(&mut command, &line));
    let shown = format!("no-python: malformed ref line: 'refs/heads/x {head} ");
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr.len()
    );
    assert!(
        run.stderr.starts_with(&shown),
        "{}",
        &run.stderr[..200.min(run.stderr.len())]
    );
    let more = line.len() - 1 - 1024;
    assert!(run.stderr.ends_with(&format!("' and {more} more bytes\n")));
    let mut command = limited(&repo, "400000");
    command.args(["--staged"]);
    stood(&mut command, &repo, SPACED_GIT);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.ends_with(": a record has another form\n"),
        "{}",
        run.stderr
    );
}

#[test]
fn a_start_with_sigchld_ignored_is_refused_in_one_line() {
    let repo = passing("no-python-sigchld");
    let mut command = repo.command("sh");
    command
        .args(["-c", "trap '' CHLD; exec \"$@\"", "sh", BINARY])
        .arg(&repo.temp)
        .args([NAME, "--staged"]);
    let run = finished(spawn_with_input(&mut command, ""));
    let sentence = "no-python: SIGCHLD is ignored, so the child's exit cannot be read\n";
    assert_eq!(read(run), (Some(2), String::new(), sentence.to_owned()));
}

const REPLACING_GIT: &str = r#"#!/bin/sh
unset GIT_NO_REPLACE_OBJECTS
PATH=$STAND_PATH
export PATH
exec git "$@"
"#;

#[test]
fn a_git_that_follows_a_replace_ref_under_the_repository_s_setting_gives_the_stored_blob() {
    let repo = passing("no-python-replaced");
    added(&repo, "scripts/x", "python3 -c 1\n");
    let head = repo.commit(&[] as &[(&str, &str)]);
    let stored = repo.git(&["rev-parse", ":scripts/x"]);
    fs::write(repo.temp.join("clean"), "true\n").expect("the file is written");
    let clean = repo.git(&[
        std::ffi::OsStr::new("hash-object"),
        std::ffi::OsStr::new("-w"),
        repo.temp.join("clean").as_os_str(),
    ]);
    repo.git(&["update-ref", &format!("refs/replace/{stored}"), &clean]);
    repo.git(&["config", "core.useReplaceRefs", "true"]);
    assert_eq!(repo.git(&["cat-file", "blob", &stored]), "true");
    let fault = ["scripts/x: the line starts a Python interpreter: python3 -c 1"];
    for (args, words) in [
        (&["--staged"][..], "the index"),
        (&["--commit", &head], &head),
    ] {
        let mut command = repo.command(BINARY);
        command.arg(&repo.temp).arg(NAME).args(args);
        stood(&mut command, &repo, REPLACING_GIT);
        let run = finished(spawn_with_input(&mut command, ""));
        let caught = (Some(1), String::new(), lines(words, &fault));
        assert_eq!(read(run), caught, "{args:?}");
    }
}

#[test]
fn a_listed_path_with_a_dot_component_has_no_verdict() {
    let repo = passing("no-python-dotted");
    added(&repo, "scripts/x", "python3 -c 1\n");
    let head = repo.commit(&[] as &[(&str, &str)]);
    let fault = ["scripts/x: the line starts a Python interpreter: python3 -c 1"];
    let caught = |words: &str| (Some(1), String::new(), lines(words, &fault));
    assert_eq!(read(tool(&repo, &["--staged"], "")), caught("the index"));
    assert_eq!(read(tool(&repo, &["--commit", &head], "")), caught(&head));
    let dotted = |listing: &[u8]| {
        let (found, others): (Vec<&[u8]>, Vec<&[u8]>) = listing
            .split_inclusive(|&byte| byte == 0)
            .partition(|record| record.ends_with(b"\tscripts/x\0"));
        let record = found.first().expect("the listing holds the file");
        let mut moved = record[..record.len() - 10].to_vec();
        moved.extend_from_slice(b"./scripts/x\0");
        [moved, others.concat()].concat()
    };
    let listed = repo
        .command("git")
        .args(["ls-tree", "-r", "-z", "--full-tree", "HEAD"])
        .output()
        .expect("git starts");
    for (args, word, listing) in [
        (vec!["--staged"], "ls-files", dotted(&index_listing(&repo))),
        (vec!["--commit", &head], "ls-tree", dotted(&listed.stdout)),
    ] {
        let run = answered(&repo, &args, word, &listing, 0);
        assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""), "{args:?}");
        let form = ": a record has another form\n";
        assert!(run.stderr.ends_with(form), "{args:?}: {}", run.stderr);
    }
}

const TIGHT: usize = 120 << 20;

#[test]
fn a_file_within_the_bound_that_fits_no_memory_has_no_verdict_in_one_line() {
    assert!(u64::try_from(TIGHT).is_ok_and(|tight| tight < WHOLE));
    let repo = passing("no-python-tight");
    repo.git(&["config", "core.bigFileThreshold", "1m"]);
    let unfit = |path: &str, opens: &[u8]| {
        let blob = filled_to(&repo, opens, TIGHT);
        repo.stage("100644", &blob, path.as_bytes());
        let run = finished(spawn_with_input(
            limited(&repo, "122880").arg("--staged"),
            "",
        ));
        let size = opens.len() + TIGHT;
        let sentence = format!("the blob {blob} of {size} bytes does not fit in memory\n");
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (Some(2), ""),
            "{}",
            run.stderr
        );
        assert!(run.stderr.ends_with(&sentence), "{}", run.stderr);
        assert_eq!(run.stderr.matches('\n').count(), 1, "{}", run.stderr);
        repo.git(&["rm", "-q", "--cached", "--", path]);
    };
    unfit("scripts/whole", b"a");
    unfit("data/line", b"#!");
    assert_eq!(read(tool(&repo, &["--staged"], "")), passed("the index"));
}
#[test]
fn a_sparse_index_whose_folded_tree_is_absent_has_no_verdict() {
    let repo = passing("no-python-sparse-absent");
    added(&repo, "tools/new.py", "x = 1\n");
    repo.git(&["commit", "-q", "-m", "change"]);
    repo.git(&["sparse-checkout", "init", "--cone", "--sparse-index"]);
    repo.git(&["sparse-checkout", "set", "scripts"]);
    let folded = repo.git(&["ls-files", "--stage", "--sparse", "--", "tools/"]);
    let tree = folded
        .split(' ')
        .nth(1)
        .expect("the folded record names a tree");
    assert!(folded.starts_with("040000 "), "{folded}");
    let object = repo
        .repo
        .join(".git/objects")
        .join(&tree[..2])
        .join(&tree[2..]);
    fs::remove_file(object).expect("the tree is a loose object");
    let sentence = "Git exited with success and reported: error: ";
    no_verdict(&repo, &["--staged"], "", sentence);
}

#[test]
fn the_findings_of_a_tree_are_held_within_their_bound() {
    let repo = passing("no-python-findings");
    added(&repo, "scripts/many", &"python\n".repeat(6_000_000));
    let mut command = limited(&repo, "600000");
    command.args(["--staged"]);
    let run = finished(spawn_with_input(&mut command, ""));
    let sentence = format!(
        "no-python: the findings of the tree take more than the {FOUND} bytes the rule holds\n"
    );
    assert_eq!(read(run), (Some(2), String::new(), sentence));
}

/// The tool ends on the dense source of the rule's cases with no verdict in one line that
/// names the source: its pieces fit the limit on one Rust source and its renamed names pass
/// what the pieces leave. The line is written by hand. A reader that charges its lists to
/// nothing ends with the fault of the source's one start.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_dense_rust_source_whose_lists_pass_the_limit_has_no_verdict_in_one_line() {
    let repo = passing("no-python-dense");
    added(&repo, "src/dense.rs", &dense());
    let sentence = "no-python: src/dense.rs: the pieces of the Rust source and the lists read from them \
                    take more than the 134217728 bytes the rule holds for one file, or the memory for \
                    them is refused\n";
    let run = tool(&repo, &["--staged"], "");
    assert_eq!(read(run), (Some(2), String::new(), sentence.to_owned()));
}

fn built_at_home(repo: &Repo, directory: &Path, home: &Path) -> (Option<i32>, String) {
    let mut cargo = repo.command(env!("CARGO"));
    cargo
        .current_dir(directory)
        .args(["check", "--workspace", "--offline", "--quiet"])
        .env("CARGO_HOME", home)
        .env("CARGO_TARGET_DIR", repo.temp.join("home-target"))
        .env_remove("CARGO_BUILD_BUILD_DIR");
    let run = finished(spawn_with_input(&mut cargo, ""));
    (run.code, run.stderr)
}

#[test]
fn a_checkout_below_cargo_s_home_and_a_directory_named_with_white_space_is_judged_in_every_build() {
    let repo = passing("no-python-cargo-home");
    workspaced(&repo);
    let home = repo.temp.join("cargo-home");
    let clone = home.join("git/checkouts/two\nlines /clone");
    fs::create_dir_all(home.join("git/checkouts/two\nlines ")).expect("the directories are made");
    let cloned = repo
        .command("git")
        .args(["clone", "-q", "--no-hardlinks"])
        .arg(&repo.repo)
        .arg(&clone)
        .output()
        .expect("git starts");
    assert!(cloned.status.success(), "{cloned:?}");
    assert_eq!(
        built_at_home(&repo, &clone, &home),
        (Some(0), String::new())
    );
    fs::create_dir(clone.join("tools")).expect("the directory is made");
    fs::write(clone.join("tools/new.py"), "x = 1\n").expect("the file is written");
    let staged = repo
        .command("git")
        .current_dir(&clone)
        .args(["add", "--", "tools/new.py"])
        .output()
        .expect("git starts");
    assert!(staged.status.success(), "{staged:?}");
    refused_build(&built_at_home(&repo, &clone, &home));
}

const WATCHING_SCRIPT: &str = r#"fn main() {
    let package = std::env::var("CARGO_MANIFEST_DIR").expect("Cargo names the package");
    println!("cargo::rerun-if-changed={package}/../../.git/index");
}
"#;

#[test]
fn a_pass_of_a_script_that_watched_another_index_gives_this_script_no_pass() {
    let other = passing("no-python-upgrade-other");
    workspaced(&other);
    added(&other, "tools/new.py", "x = 1\n");
    let repo = passing("no-python-upgrade");
    let manifest = "[package]\nname = \"no-python\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                    publish = false\n\n[lib]\ndoctest = false\n";
    repo.commit(&[
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/no-python\"]\n",
        ),
        ("crates/no-python/Cargo.toml", manifest),
        ("crates/no-python/build.rs", WATCHING_SCRIPT),
        ("crates/no-python/src/lib.rs", "\n"),
    ]);
    assert_eq!(built(&repo), (Some(0), String::new()));
    refused_build(&built_into(&other, &other.repo, &repo.temp.join("target")));
}

#[test]
fn a_push_source_may_hold_spaces_and_a_remote_ref_name_holds_no_control_byte() {
    let repo = passing("no-python-source");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let line = format!("HEAD@{{1 day ago}} {head} refs/heads/x {ZERO}\n");
    assert_eq!(tips(line.as_bytes()), Ok(vec![head.clone()]));
    assert_eq!(read(tool(&repo, &["--pushed"], &line)), passed(&head));
    for name in ["refs/heads/a\tb", "refs/heads/a\u{7f}b", "refs/heads/a\rb"] {
        let line = format!("refs/heads/x {head} {name} {ZERO}\n");
        let refused = tips(line.as_bytes()).expect_err("the name is refused");
        assert!(
            refused.starts_with("malformed ref line: "),
            "{name:?}: {refused}"
        );
        no_verdict(&repo, &["--pushed"], &line, "malformed ref line: ");
    }
}

#[test]
fn each_reply_of_a_batch_restarts_the_limit() {
    let repo = passing("no-python-paced");
    let started = Cell::new(0);
    let paced = r#"case "$1" in
        cat-file) while read -r id; do printf '%s\n' "$id" | git cat-file --batch; sleep 0.3; done;;
        *) exec git "$@";;
    esac"#;
    let (limit, began) = (Duration::from_millis(1500), Instant::now());
    let start = scripted(&repo, paced, &started);
    let held = read_within(&start, Tree::Staged, limit).expect("the paced batch is read");
    assert!(began.elapsed() > limit, "{:?}", began.elapsed());
    let start = scripted(&repo, r#"exec git "$@""#, &started);
    assert_eq!(read_within(&start, Tree::Staged, limit), Ok(held));
}

/// A start that runs Git as it is asked and counts the batch children it started.
fn counted<'a>(
    repo: &'a Repo,
    batches: &'a Cell<usize>,
) -> impl Fn(&[&str], bool) -> io::Result<Child> + 'a {
    move |args, piped| {
        if args.first() == Some(&"cat-file") {
            batches.set(batches.get() + 1);
        }
        repo.command("git")
            .args(args)
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    }
}

/// The port list of the shared tree, a list of no rows.
const NO_ROWS: &str = "pub const LEFT: &[(&str, &str)] = &[\n];\n";

/// `shared_tree` stages eight files beside the three of the scratch repository's base. In the
/// order of the paths' bytes the index then lists `Cargo.toml`, `a.py`, `b/run.sh`, `c.py`, the
/// base's two files under `crates/demo/`, the port list, `d.py`, `scripts/e`, `t.py` and `z.py`.
fn shared_tree(name: &str) -> Repo {
    let repo = Repo::new(name);
    for path in ["z.py", "a.py", "t.py", "c.py", "d.py"] {
        added(&repo, path, "x = 1\n");
    }
    added(&repo, "b/run.sh", "echo\n");
    added(&repo, "scripts/e", "python3 two\npython3 one\n");
    added(&repo, LEFT_PATH, NO_ROWS);
    repo
}

/// The findings of the shared tree, written by hand in the order of the index: each path's
/// findings stand together, and the two starting lines of `scripts/e` in the file's order,
/// which is not the order of their bytes.
fn shared_findings() -> Vec<Finding> {
    let path = |path: &str| path.as_bytes().to_vec();
    vec![
        Finding::Named(path("a.py")),
        Finding::Shell(path("b/run.sh")),
        Finding::Named(path("c.py")),
        Finding::Named(path("d.py")),
        Finding::Starts(path("scripts/e"), b"python3 two".to_vec()),
        Finding::Starts(path("scripts/e"), b"python3 one".to_vec()),
        Finding::Named(path("t.py")),
        Finding::Named(path("z.py")),
    ]
}

/// A read through any count of batch children gives what one child gives: the findings in the
/// index's order and the port list, whichever child read it. With four children the port list,
/// the seventh entry, is the third child's, and with sixteen five children are asked nothing.
/// A reader that joins the children's findings child by child gives `b/run.sh` first at two
/// children, one that orders the joined findings by their own bytes gives `python3 one` ahead
/// of `python3 two`, and one that takes the port list from its first child gives none at four.
#[test]
fn a_tree_read_through_several_children_gives_the_findings_and_the_port_list_of_one() {
    let repo = shared_tree("no-python-shares");
    let whole = Held {
        found: shared_findings(),
        list: Some(NO_ROWS.as_bytes().to_vec()),
    };
    for children in [1, 2, 3, 4, 5, 16] {
        let batches = Cell::new(0);
        let start = counted(&repo, &batches);
        let held = read_among(&start, Tree::Staged, PROMPT, children);
        assert_eq!(held.as_ref(), Ok(&whole), "{children} children");
        assert_eq!(batches.get(), children, "the batch children started");
    }
    let batches = Cell::new(0);
    let start = counted(&repo, &batches);
    assert_eq!(read_within(&start, Tree::Staged, PROMPT), Ok(whole));
    assert_eq!(batches.get(), 1, "a tree of eleven entries is read by one");
}

/// A reply that one child of four refuses leaves the tree without a verdict, and no child
/// outlives the read: the third child answers its first id with a line that is no header and
/// sleeps, and the three others answer as Git does. A reader that takes the first child's
/// result returns the findings, and one that returns at the refusal ahead of the join of the
/// other shares can leave their children unreaped.
#[test]
fn a_reply_that_one_child_of_several_refuses_leaves_no_verdict_and_no_child() {
    let repo = shared_tree("no-python-share-refused");
    let started = RefCell::new(Vec::new());
    let began = Instant::now();
    let start = |args: &[&str], piped: bool| -> io::Result<Child> {
        let batch = args.first() == Some(&"cat-file");
        let mut command = if batch && started.borrow().len() == 2 {
            let mut shell = repo.command("sh");
            shell.args(["-c", "echo bogus; exec sleep 120"]);
            shell
        } else {
            let mut git = repo.command("git");
            git.args(args);
            git
        };
        let child = command
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if batch {
            started.borrow_mut().push(child.id());
        }
        Ok(child)
    };
    let refused = read_among(&start, Tree::Staged, PROMPT, 4);
    let sentence = refused.expect_err("the reply is refused");
    assert!(
        sentence.contains("which is not that blob's header and bytes"),
        "{sentence}"
    );
    assert_eq!(started.borrow().len(), 4, "the batch children started");
    for child in started.borrow().iter() {
        assert!(gone(*child), "the batch child {child}");
    }
    assert!(began.elapsed() < PROMPT, "{:?}", began.elapsed());
}

/// The findings of a tree are held to their bound over the children together. Each of two
/// files under `scripts/` holds 700,000 starting lines, and a finding of one line is charged
/// its path of nine bytes, its line of six, the two allocations' 64 bytes and the size of a
/// finding, which is at least its two vectors' 48 bytes: 127 bytes or more, so one file's
/// findings take at least 88,900,000 bytes and, a finding being no larger than 64 bytes, at
/// most 100,100,000, under the bound of 134,217,728, and the two files' take at least
/// 177,800,000, above it. Read through two children, each child reads one file. A reader that
/// holds each child to the bound and never the tree returns 1,400,000 findings.
#[test]
fn the_findings_of_a_tree_are_held_within_their_bound_over_its_children() {
    let repo = Repo::new("no-python-share-findings");
    let lines = "python\n".repeat(700_000);
    added(&repo, "scripts/a", &lines);
    let batches = Cell::new(0);
    let start = counted(&repo, &batches);
    let held = read_among(&start, Tree::Staged, PROMPT, 2).expect("one file is within the bound");
    assert_eq!(held.found.len(), 700_000);
    drop(held);
    added(&repo, "scripts/b", &lines);
    // The index lists the base's three files ahead of `scripts/a` and `scripts/b`, its fourth
    // and fifth entries, so the two files are asked of different children.
    let sentence =
        format!("the findings of the tree take more than the {FOUND} bytes the rule holds");
    assert_eq!(read_among(&start, Tree::Staged, PROMPT, 2), Err(sentence));
}
