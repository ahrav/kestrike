use std::cell::Cell;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

#[cfg(target_pointer_width = "64")]
use kestrike_tools::tools::no_python::LEFT_PATH;
use kestrike_tools::tools::no_python::{
    FOUND, NAME, Tree, WHOLE, chain, output_within, ranged, read_within, tips,
};

use super::entries::{
    added, answered, built, built_into, lines, no_verdict, passed, passing, read, restored, tool,
    workspaced,
};
use super::rule::LISTS_FULL;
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
        .args(["ls-tree", "-r", "-t", "-z", "--full-tree", "HEAD"])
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
fn a_commit_tree_that_holds_a_file_and_a_directory_of_one_name_has_no_verdict() {
    let repo = passing("no-python-file-and-directory");
    let note = repo.git(&["rev-parse", "HEAD:notes.txt"]);
    let below = repo.tree(&[("100644", b"inner.txt", note.as_str())]);
    let both: [(&str, &[u8], &str); 2] = [
        ("100644", b"notes", note.as_str()),
        ("40000", b"notes", below.as_str()),
    ];
    let root = repo.tree(&both);
    let commit = repo.git(&["commit-tree", "-m", "a tree", root.as_str()]);
    let checked = repo
        .command("git")
        .args(["fsck", "--no-dangling"])
        .output()
        .expect("git starts");
    let said = String::from_utf8_lossy(&checked.stderr);
    let refused = format!("error in tree {root}: duplicateEntries");
    assert!(!checked.status.success(), "{said}");
    assert!(said.contains(&refused), "{said}");
    let line = format!(
        "{NAME}: git ls-tree -r -t -z --full-tree {commit}: the record of the path notes repeats \
         a path or breaks Git's order\n"
    );
    let run = tool(&repo, &["--commit", &commit], "");
    assert_eq!(read(run), (Some(2), String::new(), line));
}

#[test]
fn a_commit_tree_with_an_entry_whose_name_holds_a_slash_has_no_verdict() {
    let repo = passing("no-python-slash");
    let note = repo.git(&["rev-parse", "HEAD:notes.txt"]);
    let root = repo.tree(&[("100644", b"notes/inner.txt", note.as_str())]);
    let commit = repo.git(&["commit-tree", "-m", "a tree", root.as_str()]);
    let checked = repo
        .command("git")
        .args(["fsck", "--no-dangling"])
        .output()
        .expect("git starts");
    let said = String::from_utf8_lossy(&checked.stderr);
    let warned = format!("warning in tree {root}: fullPathname");
    assert!(said.contains(&warned), "{said}");
    let line = format!(
        "{NAME}: git ls-tree -r -t -z --full-tree {commit}: the record of the path \
         notes/inner.txt repeats a path or breaks Git's order\n"
    );
    let run = tool(&repo, &["--commit", &commit], "");
    assert_eq!(read(run), (Some(2), String::new(), line));
}

#[test]
fn the_index_is_read_from_below_the_top_under_a_relative_git_dir_and_work_tree() {
    let repo = passing("no-python-relative");
    added(&repo, "top.py", "x = 1\n");
    // The directory above the work tree holds a second repository whose index passes, the one
    // that the relative variables name once Git's working directory is the work tree's top.
    let outer = |args: &[&str]| {
        let mut git = repo.command(crate::git_support::git_under(&repo.env));
        let done = crate::git_support::unmaintained(&mut git)
            .current_dir(&repo.temp)
            .args(args)
            .output();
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

/// The tool over `repo` under a soft limit of `kilobytes` KiB on its address space. Each case of
/// this file that runs the tool under such a limit starts it here and so takes the same settings.
///
/// The tool and its Git children start with `MALLOC_ARENA_MAX=1` and without these settings of
/// the host. `GLIBC_TUNABLES` and each name that opens with `MALLOC_`: an arena bound in
/// `GLIBC_TUNABLES` overrides `MALLOC_ARENA_MAX`. `RUST_MIN_STACK`: it sizes the stack of each
/// thread the tool starts. `LD_PRELOAD`, `LD_DEBUG` and `SHELLOPTS`: under them a preloaded
/// library, the loader or the shell can write lines of their own to standard error. Other
/// settings of the host still reach the tool.
fn limited(repo: &Repo, kilobytes: &str) -> Command {
    let named: [&[u8]; 5] = [
        b"GLIBC_TUNABLES",
        b"RUST_MIN_STACK",
        b"LD_PRELOAD",
        b"LD_DEBUG",
        b"SHELLOPTS",
    ];
    let mut command = repo.command("sh");
    for (name, _) in &repo.env {
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b"MALLOC_") || named.contains(&bytes) {
            command.env_remove(name);
        }
    }
    command
        .env("MALLOC_ARENA_MAX", "1")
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

/// A refusal that names a path of the tree shows it as a fault shows its path: within 4,096
/// bytes, with the count of the bytes it leaves out behind a cut. Three refusals name one: a
/// record that repeats a path, a file larger than the bound on one file and a Rust source whose
/// pieces pass their limit, here 4,000,014 of them at 32 bytes a slot. Each meets a path of
/// 4,096 bytes, which its line holds whole, and one of 5,000, of which its line holds the first
/// 4,096 and counts 904. Each line is written by hand and is the tool's one line at exit 2. A
/// refusal that writes its path whole holds all 5,000 bytes and no count.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_refusal_that_names_a_path_shows_it_within_the_bound_and_counts_the_bytes_it_leaves_out() {
    let repo = passing("no-python-named-path");
    repo.git(&["config", "core.bigFileThreshold", "1m"]);
    let note = repo.git(&["rev-parse", "HEAD:notes.txt"]);
    let large = filled_to(&repo, b"#!", FILL);
    let start = "fn run() {\n    Command::new(\"python3\");\n}\n";
    let wide = repo.blob(format!("{start}{}\n", ";".repeat(4_000_000)).as_bytes());
    let refused = |run, line: String| assert_eq!(read(run), (Some(2), String::new(), line));
    for (length, behind) in [(4_096, ""), (5_000, " [904 more bytes]")] {
        let shown = |path: &str| format!("{}{behind}", &path[..4_096]);
        let path = "o".repeat(length);
        let twice = format!("100644 {note} 0\t{path}\0").repeat(2);
        let listing = listed_with(&repo, twice.as_bytes());
        let line = format!(
            "no-python: git --no-literal-pathspecs ls-files --stage -z --full-name -- :/: the \
             record of the path {} repeats a path or breaks Git's order\n",
            shown(&path)
        );
        refused(
            answered(&repo, &["--staged"], "ls-files", &listing, 0),
            line,
        );
        let larger = format!(
            "the whole of the file of {} bytes is larger than the 134217728 bytes the rule holds \
             of one file",
            FILL + 2
        );
        let pieces = "the pieces of the Rust source and the lists read from them take more than \
                      the 134217728 bytes the rule holds for one file, or the memory for them is \
                      refused";
        for (blob, path, sentence) in [
            (
                &large,
                format!("scripts/{}", "l".repeat(length - 8)),
                &*larger,
            ),
            (&wide, format!("src/{}.rs", "w".repeat(length - 7)), pieces),
        ] {
            repo.stage("100644", blob, path.as_bytes());
            let line = format!("no-python: {}: {sentence}\n", shown(&path));
            refused(tool(&repo, &["--staged"], ""), line);
            repo.git(&["update-index", "--force-remove", "--", &path]);
        }
    }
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
    let source = repo.repo.to_str().expect("the scratch path is UTF-8");
    let git = |directory: &Path, args: &[&str]| {
        let mut git = repo.command("git");
        let done = git.current_dir(directory).args(args).output();
        done.expect("git starts").status.success()
    };
    let cloned = [
        "clone",
        "-q",
        "--no-local",
        "--filter=blob:none",
        "--no-checkout",
        source,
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

const STALL: u64 = 120;

/// A case that asserts an elapsed time below `PROMPT` fails when `output_within` or `read_within`
/// waits for a stand-in's `sleep` of [`STALL`] seconds to end.
const PROMPT: Duration = Duration::from_secs(30);

const _: () = assert!(PROMPT.as_secs() < STALL);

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
    let stall = format!("exec sleep {STALL}");
    let start = scripted(&repo, &stall, &started);
    let stalled = output_within(&start, &["rev-parse", "HEAD"], QUICK);
    let sentence = "git rev-parse HEAD: Git gave no sign for 0.3 seconds and is stopped";
    assert_eq!(stalled, Err(sentence.to_owned()));
    assert!(gone(started.get()), "the listing's child");
    let batch = format!(r#"case "$1" in cat-file) exec sleep {STALL};; *) exec git "$@";; esac"#);
    let start = scripted(&repo, &batch, &started);
    let stalled = read_within(&start, Tree::Staged, STEADY);
    let sentence = format!(
        "git cat-file --batch: Git gave no sign for {} seconds and is stopped",
        STEADY.as_secs_f64()
    );
    assert_eq!(stalled, Err(sentence));
    assert!(gone(started.get()), "the batch's child");
    let closed = format!("exec >&- 2>&-; exec sleep {STALL}");
    let start = scripted(&repo, &closed, &started);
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
        cat-file) HOLDER={token} sh -c 'echo $$ > holder; echo bogus; exec sleep {STALL}' & wait;;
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
        String::from_utf8_lossy(&run.stderr.as_bytes()[..200.min(run.stderr.len())])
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

/// A blob within the reader's bound that the tool's memory cannot hold gets exit status 2 and
/// one sentence, for the file read whole and for the file read by its first line where that
/// line does not fit. Under the same limit the tool passes the index that holds neither file.
///
/// The tool starts under a limit `L` of 122,880 KiB on its address space, [`TIGHT`] bytes, and
/// the staged blob holds `B` bytes: [`TIGHT`] behind one opening byte or two. `scripts/whole`
/// is read whole by its path. `data/line` opens with `#!` and holds no line feed, so its first
/// line is the whole blob. With `S` the address space the tool holds when it asks for the blob
/// and `A` what the C library reserves beside it, the case rests on three inequalities:
///
/// - `B <= WHOLE`: 125,829,122 <= 134,217,728 bytes for the longer blob, on any host, so the
///   blob passes the reader's bound.
/// - `S + B > L`: `B` alone exceeds `L`, 125,829,121 > 125,829,120 bytes for the shorter blob,
///   so the blob does not fit whatever the tool holds.
/// - `S + A + margin <= L`: the tool reaches its judgment. [`limited`] sets
///   `MALLOC_ARENA_MAX=1`, which makes `A` zero.
///   The least limit under which the tool then reached its judgment bounds `S` from above. On
///   aarch64 it was about 60 MiB for a dev-profile build and about 37 MiB for a build with the
///   workspace lane's profile values, when this doc was written. On x86-64 an earlier build of
///   the tool held at most about 69 MiB and about 42 MiB. `L` lies more than 40 MiB above each
///   figure. `S` grows with the tool's binary, and the margin shrinks by as much.
///
/// Where glibc may make more than one arena, it can give an allocating thread an arena of its
/// own. On a 64-bit host, as read with glibc 2.34, it asks for 128 MiB with no access, which
/// `L` refuses, and then for 64 MiB, which `L` grants while the tool holds 57,344 KiB or less.
/// glibc unmaps those 64 MiB again unless they start at a multiple of 64 MiB. A dev-profile
/// build for aarch64 held about 55 MiB when its first thread started, read at the same head as the
/// aarch64 figures above, so less than a thread's stack remained while they stood. A stack that the
/// tool asks for in that time is refused, and the tool then ends with another sentence before
/// it reads the blob. Where `L` refuses the 64 MiB as well, or glibc unmaps them before the
/// tool asks for a stack, the tool reaches the blob.
#[test]
fn a_file_within_the_bound_that_fits_no_memory_has_no_verdict_in_one_line() {
    assert!(u64::try_from(TIGHT).is_ok_and(|tight| tight < WHOLE));
    let repo = passing("no-python-tight");
    repo.git(&["config", "core.bigFileThreshold", "1m"]);
    let staged = || {
        finished(spawn_with_input(
            limited(&repo, "122880").arg("--staged"),
            "",
        ))
    };
    let unfit = |path: &str, opens: &[u8]| {
        let blob = filled_to(&repo, opens, TIGHT);
        repo.stage("100644", &blob, path.as_bytes());
        let run = staged();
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
    assert_eq!(read(staged()), passed("the index"));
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

/// The tool ends on a port list whose rows pass the room of a tree's lists with no verdict in
/// one line that names the bound. The list here holds 1,048,576 rows of a path of 17 bytes and
/// an empty line. On a 64-bit host a row takes a slot of 48 bytes and, for its two buffers, 64
/// bytes beside the path's 17. The slots are asked for 32 at first and as many more as the
/// list holds from there, so the rows ask for 1,048,576 slots, 50,331,648 bytes, and for
/// 84,934,656 bytes of buffers, 135,266,304 in all, which passes the room's 134,217,728. A
/// reader that charges the rows to nothing holds the view of the verdict, 1,048,576 slots of 32
/// bytes, and the count of the rows, as many slots of 40, within the room, 75,497,472 bytes in
/// all, and goes on to the faults of 1,048,576 rows that no line takes: it ends in another
/// line.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_port_list_whose_rows_pass_the_room_of_a_tree_s_lists_has_no_verdict_in_one_line() {
    let repo = passing("no-python-list-room");
    let rows = "(\"aaaaaaaaaaaaaaaaa\",r#\"\"#),".repeat(1_048_576);
    let list = format!("pub const LEFT: &[(&str, &str)] = &[{rows}];\n");
    added(&repo, LEFT_PATH, &list);
    let sentence = format!("no-python: {LISTS_FULL}\n");
    let run = tool(&repo, &["--staged"], "");
    assert_eq!(read(run), (Some(2), String::new(), sentence));
}

/// Under a range the room of a commit's lists holds the rows of its first parent's list beside
/// its own, whether an earlier turn of the range read them or this turn reads them for the
/// comparison. The tip here and its first parent hold the scratch tree's list: three rows with
/// 149 bytes of paths and lines. The rows ask once for 32 slots of two `String`s, three words
/// each, and for each row's two buffers, 32 bytes each beside the row's bytes; the view of the
/// verdict asks for 32 slots of four words, and each count for 32 slots of five. The tip needs
/// its rows, its view and its count, its parent's rows and the count of them: a room of those
/// five requests gives the range its verdict to the byte, from the commit below the parent,
/// which holds no list, and from the parent. With one byte less the range has no verdict, and
/// it has none in a room that holds the tip's own three lists and one byte less than the
/// parent's rows. The parent's two lines, of the shell files it adds, are written by hand. A
/// range that charges the rows of a parent it kept from an earlier turn to nothing gives the
/// first range its verdict in that last room.
#[test]
fn a_range_has_no_verdict_where_the_room_of_a_commit_s_lists_does_not_hold_its_first_parent_s() {
    let repo = passing("no-python-range-room");
    let parent = repo.git(&["rev-parse", "HEAD"]);
    let tip = repo.commit(&[("notes.txt", "m\n")]);
    let started = Cell::new(0);
    let start = scripted(&repo, r#"exec git "$@""#, &started);
    let since = |base: &str, most: usize| ranged(&start, &tip, base, most, &mut { FOUND });
    let word = size_of::<usize>();
    let rows = 32 * 6 * word + 3 * 2 * 32 + 149;
    let (view, count) = (32 * 4 * word, 32 * 5 * word);
    let (own, both) = (rows + view + count, 2 * rows + view + 2 * count);
    let shells = [
        "scripts/rust-lane.sh: the commit adds a shell file",
        "verification/reach/measure.sh: the commit adds a shell file",
    ];
    let passes = (tip.clone(), Vec::new());
    let kept = vec![
        (parent.clone(), shells.map(str::to_owned).to_vec()),
        passes.clone(),
    ];
    for (base, judged) in [(&repo.base, kept), (&parent, vec![passes])] {
        assert_eq!(since(base, both), Ok(judged), "{base}");
        for most in [both - 1, own + rows - 1] {
            assert_eq!(since(base, most), Err(LISTS_FULL.to_owned()), "{base}");
        }
    }
}

/// The rows of a first parent kept from the turn before are charged to a commit's room ahead
/// of the commit's own lists. The tip here holds the scratch tree's list and the file `a.py`,
/// and the range reads its first parent in the turn before. In a room of the tip's three
/// lists and one byte less than the parent's rows, the parent's rows are charged first and the
/// tip's count no longer fits, so the range ends while the tip's lists are made: the room of
/// the fault lines holds the charge of the parent's two lines and none for the tip's. A range
/// that charges the kept rows behind the tip's lists makes those lists whole, writes the
/// tip's line, 40 bytes beside the three words of its `String` and 32 bytes, and refuses
/// behind it. In the room of all five requests both commits have their lines.
#[test]
fn a_kept_parent_s_rows_are_charged_ahead_of_the_lists_of_the_commit_above_it() {
    let repo = passing("no-python-range-order");
    let parent = repo.git(&["rev-parse", "HEAD"]);
    let tip = repo.commit(&[("a.py", "x = 1\n")]);
    let started = Cell::new(0);
    let start = scripted(&repo, r#"exec git "$@""#, &started);
    let since = |most: usize| {
        let mut room = FOUND;
        let judged = ranged(&start, &tip, &repo.base, most, &mut room);
        (judged, FOUND - room)
    };
    let word = size_of::<usize>();
    let rows = 32 * 6 * word + 3 * 2 * 32 + 149;
    let (view, count) = (32 * 4 * word, 32 * 5 * word);
    let (own, both) = (rows + view + count, 2 * rows + view + 2 * count);
    let shells = [
        "scripts/rust-lane.sh: the commit adds a shell file",
        "verification/reach/measure.sh: the commit adds a shell file",
    ];
    let named = "a.py: the file's name is a Python file's";
    let charge = |line: &str| (line.len() + 3 * word + 32) as u64;
    let below: u64 = shells.iter().map(|line| charge(line)).sum();
    let judged = vec![
        (parent, shells.map(str::to_owned).to_vec()),
        (tip.clone(), vec![named.to_owned()]),
    ];
    assert_eq!(since(both), (Ok(judged), below + charge(named)));
    assert_eq!(since(own + rows - 1), (Err(LISTS_FULL.to_owned()), below));
}

/// Git answers the question of a shallow repository with `true` or `false`, and a range
/// reads the base's side by that answer. The stand-in Git here answers the question with
/// the word it is given, gives an empty list of the base's commits without a parent, and is
/// Git for everything else. With `false` the range of the tip has its verdict, the line of
/// the tip's file `a.py`, written by hand. A reply that is neither word, here the question
/// printed back, as a Git that does not know it prints it, gives the range no verdict in one
/// line, and so does `true` beside the empty list, in which no commit shows where the base's
/// history ends. A range that takes each reply but `true` for a whole history gives the
/// second its verdict, and one that reads the empty list as a history with no cut gives the
/// third its verdict. A reply of `false` with an empty line behind it is neither word as
/// well: a range that takes every white space off the reply reads it for a whole history
/// and gives the verdict.
#[test]
fn a_range_has_no_verdict_behind_a_reply_that_shows_neither_a_whole_history_nor_its_ends() {
    let repo = passing("no-python-range-reply");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let tip = repo.commit(&[("a.py", "x = 1\n")]);
    let started = Cell::new(0);
    let since = |reply: &str| {
        let script = format!(
            r#"case "$1 $2" in
        "rev-parse --is-shallow-repository") printf '%s\n' '{reply}';;
        "rev-list --max-parents=0") exit 0;;
        *) exec git "$@";;
    esac"#
        );
        let start = scripted(&repo, &script, &started);
        ranged(&start, &tip, &base, usize::MAX, &mut { FOUND })
    };
    let named = "a.py: the file's name is a Python file's".to_owned();
    assert_eq!(since("false"), Ok(vec![(tip.clone(), vec![named])]));
    let neither = "git rev-parse --is-shallow-repository: the reply is neither `true` nor \
                   `false`, so the range has no verdict";
    assert_eq!(since("--is-shallow-repository"), Err(neither.to_owned()));
    assert_eq!(since("false\n"), Err(neither.to_owned()));
    let endless = format!(
        "git rev-list --max-parents=0: the reply names no commit at which the history of the \
         base {base} ends, so the range has no verdict"
    );
    assert_eq!(since("true"), Err(endless));
}

/// A reply of Git that lost its lines gives a range no verdict. The range here holds two
/// commits that change a note and the tip, a merge whose second parent brings the file
/// `a.py`: with Git itself its verdict is the tip's line, written by hand, where a reader
/// that compares another parent of a merge than its first gives none. Each stand-in is Git
/// for every question but those its arms name. The first gives the listing of the range
/// without its last line, at status 0: the range has no verdict, in the line that names the
/// tip, where a reader that checks each line's form alone judges the two older commits,
/// which pass. The second gives it without its second line, where a reader that holds the
/// list's end to the tip and compares no first parent judges the range without that commit.
/// The third gives it without its first line, a shorter chain that ends at the tip: the
/// first parent of the commit it opens with stands in the range, by Git's own count, and
/// the range has no verdict, where a reader that asks nothing about that parent judges the
/// range without its oldest commit. With a reply of nothing to that count the range has
/// none either, where a reader that takes such a reply for a count of `0` gives the
/// verdict. The stand-in tells the counts apart by their third word, so each reply of
/// nothing reaches one count and Git answers the others, the count of the commits at which
/// the base's history ends among them.
/// The fourth gives an empty listing: Git does not confirm that the base reaches the tip,
/// where a reader that takes each empty list for such a base judges the tip's tree alone.
/// The fifth answers that the repository is shallow and names the base, whose header names
/// a parent, as the commit at which the base's history ends: the oldest commit descends from
/// it, by Git's own count, and the range has its verdict. With a reply of nothing to that
/// count the range has none, where a reader that takes such a reply for descent gives the
/// verdict.
#[test]
fn a_range_has_no_verdict_behind_a_listing_or_a_count_that_lost_its_lines() {
    let repo = passing("no-python-range-whole");
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.commit(&[("a.py", "x = 1\n")]);
    repo.git(&["checkout", "-q", "main"]);
    let first = repo.commit(&[("notes.txt", "m\n")]);
    let second = repo.commit(&[("notes.txt", "o\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join", "side"]);
    let tip = repo.git(&["rev-parse", "HEAD"]);
    let started = Cell::new(0);
    let since = |arms: &str| {
        let script = format!("case \"$1 $2\" in\n{arms}\n*) exec git \"$@\";;\nesac");
        let start = scripted(&repo, &script, &started);
        ranged(&start, &tip, &base, usize::MAX, &mut { FOUND })
    };
    let named = "a.py: the file's name is a Python file's".to_owned();
    let clean = |commit: String| (commit, Vec::new());
    let judged = Ok(vec![
        clean(first.clone()),
        clean(second),
        (tip.clone(), vec![named]),
    ]);
    assert_eq!(since(""), judged);
    let cut = format!(
        "git rev-list --first-parent --parents: the list is no first-parent chain that ends \
         at {tip}, so the range has no verdict"
    );
    let listing = r#""rev-list --first-parent")"#;
    for lost in ["$d", "2d"] {
        let arm = format!(r#"{listing} git "$@" | sed '{lost}';;"#);
        assert_eq!(since(&arm), Err(cut.clone()), "{lost}");
    }
    let short = format!(
        "git rev-list --first-parent --parents: the list lacks {first}, the first parent of \
         its oldest commit, which the base {base} does not reach, so the range has no verdict"
    );
    let arm = format!(r#"{listing} git "$@" | sed '1d';;"#);
    assert_eq!(since(&arm), Err(short));
    let uncounted = "git rev-list --count: the reply is no count, so the range has no verdict";
    let silent = |parent: &str, descent: &str| {
        format!(
            "\"rev-list --count\") case \"$3\" in --first-parent) {parent};; --max-parents=0) \
             exec git \"$@\";; *) {descent};; esac;;"
        )
    };
    let (git, nothing) = (r#"exec git "$@""#, "exit 0");
    assert_eq!(since(&silent(nothing, git)), Err(uncounted.to_owned()));
    let unconfirmed = format!(
        "Git lists no commit of the range and does not confirm that the base {base} reaches \
         {tip}, so the range has no verdict: git merge-base --is-ancestor {tip} {base}: exit \
         status: 1:"
    );
    assert_eq!(since(&format!("{listing} exit 0;;")), Err(unconfirmed));
    let ends = format!(
        r#""rev-parse --is-shallow-repository") echo true;;
"rev-list --max-parents=0") echo {base};;"#
    );
    assert_eq!(since(&ends), judged);
    assert_eq!(
        since(&format!("{ends}\n{}", silent(git, nothing))),
        Err(uncounted.to_owned())
    );
}

/// A file of the working directory takes no verdict from a range by its name. The tip and
/// the base here are two children of one commit, so the count about the first parent of the
/// oldest listed commit names that commit, which no other question of the range names, and
/// a file of its name stands in the working directory. The range has the tip's verdict,
/// which passes. Git refuses a revision that is a file's name as well where no `--` ends the
/// revisions, so a count without it gives the range no verdict.
#[test]
fn a_file_named_as_the_first_parent_of_the_oldest_commit_takes_no_verdict_from_a_range() {
    let repo = passing("no-python-range-named");
    let fork = repo.git(&["rev-parse", "HEAD"]);
    let base = repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["checkout", "-q", "--detach", &fork]);
    let tip = repo.commit(&[("notes.txt", "o\n")]);
    repo.write(fork.as_bytes(), b"a file\n");
    let started = Cell::new(0);
    let start = scripted(&repo, r#"exec git "$@""#, &started);
    assert_eq!(
        ranged(&start, &tip, &base, usize::MAX, &mut { FOUND }),
        Ok(vec![(tip.clone(), Vec::new())])
    );
}

/// A fetch may deepen the history while a range is read. The clone here holds the tip's
/// history whole and the base at depth one, the graph of a base that is cut from its
/// history: Git lists the first commit, which holds `old.py`, in the tip's range. The
/// stand-in answers the question of a shallow repository as the clone stands, with `true`,
/// and completes the history behind that answer, ahead of the read of the commits at which
/// the base's history ends. The second listing then holds the tip alone and differs from
/// the first, and the range has no verdict, in the line that says the list changed. A
/// `chain` that judges the first listing finds no cut behind it and reports `old.py`, a
/// file of a commit below the old cut, as a fault of this range, and one that judges the
/// second gives the range a verdict from a run that saw two histories. A second run, on the
/// history as it then stands, has the verdict of the whole history: the tip alone, which
/// passes.
#[test]
fn a_history_that_deepens_between_the_two_listings_of_a_range_gives_it_no_verdict() {
    let repo = passing("no-python-range-deepens");
    repo.git(&["checkout", "-q", "--orphan", "whole"]);
    repo.commit(&[("old.py", "x = 1\n")]);
    repo.git(&["checkout", "-q", "-b", "base"]);
    let base = repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["checkout", "-q", "whole"]);
    repo.git(&["rm", "-q", "old.py"]);
    repo.git(&["commit", "-q", "-m", "change"]);
    let tip = repo.git(&["rev-parse", "HEAD"]);
    let clone = repo.temp.join("deepens");
    let path = clone.to_str().expect("the scratch path is UTF-8");
    let source = repo.repo.to_str().expect("the scratch path is UTF-8");
    repo.git(&["clone", "-q", "--no-local", source, path]);
    let depth = ["fetch", "-q", "--depth", "1", "origin", "base:base"];
    repo.git(&[&["-C", path], &depth[..]].concat());
    let script = r#"cd ../deepens || exit 2
    case "$1 $2" in
        "rev-parse --is-shallow-repository")
            git "$@" && git -c maintenance.auto=false fetch -q --unshallow origin;;
        *) exec git "$@";;
    esac"#;
    let started = Cell::new(0);
    let start = scripted(&repo, script, &started);
    let changed = format!(
        "git rev-list --first-parent --parents: the list of the range {base}..{tip} changed \
         while the history of its base was read, so the range has no verdict: run again"
    );
    assert_eq!(
        ranged(&start, &tip, &base, usize::MAX, &mut { FOUND }),
        Err(changed)
    );
    let settled = r#"cd ../deepens && exec git "$@""#;
    let start = scripted(&repo, settled, &started);
    assert_eq!(
        ranged(&start, &tip, &base, usize::MAX, &mut { FOUND }),
        Ok(vec![(tip.clone(), Vec::new())])
    );
}

const ENDLESS_GIT: &str = r#"#!/bin/sh
PATH=$STAND_PATH
export PATH
for word in "$@"; do
  case "$word" in
    --is-shallow-repository) echo true; exit 0;;
    --max-parents=0)
      for last in "$@"; do [ "$last" = -- ] || base=$last; done
      printf '%s\n' "$base"
      head -c 33554432 /dev/zero | tr '\0' '\n'
      exit 0;;
  esac
done
exec git "$@"
"#;

/// A reply that names the commits at which a shallow base's history ends is held whole and
/// then checked line by line, so a long reply of another form keeps no id behind its first
/// such line.
/// The stand-in answers that the repository is shallow and names the base and, behind it,
/// 32 MiB of empty lines. Under a limit of 400,000 KiB of memory the tool ends at exit 2
/// with the line on the reply's form. A reader that gathers every line ahead of the check
/// asks for 16 bytes a line, more than the limit holds, and is ended with no such line.
#[test]
fn a_long_reply_of_another_form_on_a_shallow_base_s_ends_is_refused_within_the_tool_s_memory() {
    let repo = passing("no-python-range-endless");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let tip = repo.commit(&[("notes.txt", "m\n")]);
    let mut command = limited(&repo, "400000");
    command.args(["--commit", &tip, "--since", &base]);
    stood(&mut command, &repo, ENDLESS_GIT);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        String::from_utf8_lossy(&run.stderr.as_bytes()[..200.min(run.stderr.len())])
    );
    let form = "no-python: git rev-list --max-parents=0: a line has another form\n";
    assert_eq!(run.stderr, form);
}

/// The commits at which a shallow base's history ends are read as Git lists them and as the
/// repository stores them. The stand-in answers that the repository is shallow and names
/// the base, whose header names a parent, as the one such commit: the tip descends from it,
/// and the range is listed. With a line of another form behind the base's the range has no
/// verdict, where a reader that passes such a line by lists the range. With a commit of no
/// bytes for the batch's reply it has none either, in the line that names the base, where a
/// reader that takes a commit with no whole header for a root finds no cut.
#[test]
fn an_end_of_a_shallow_base_that_is_not_read_whole_gives_the_range_no_verdict() {
    let repo = passing("no-python-range-ends");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let tip = repo.commit(&[("notes.txt", "m\n")]);
    let started = Cell::new(0);
    let listed = |ends: &str, batch: &str| {
        let script = format!(
            r#"case "$1 $2" in
        "rev-parse --is-shallow-repository") echo true;;
        "rev-list --max-parents=0") printf '%s\n' {ends};;
        "cat-file --batch") {batch};;
        *) exec git "$@";;
    esac"#
        );
        chain(&scripted(&repo, &script, &started), &tip, &base)
    };
    let git = r#"exec git "$@""#;
    let range = vec![(tip.clone(), Some(base.clone()))];
    assert_eq!(listed(&base, git), Ok(range));
    let form = "git rev-list --max-parents=0: a line has another form";
    let cut = format!("{base} {}", &base[..39]);
    assert_eq!(listed(&cut, git), Err(form.to_owned()));
    let headless = format!(
        "the commit {base} is stored with no whole header, which shows no parent and no root, \
         so the range has no verdict"
    );
    let empty = r#"read -r id; printf '%s commit 0\n\n' "$id""#;
    assert_eq!(listed(&base, empty), Err(headless));
}

/// One child reads the commits of a shallow base's history that Git gives no parent. The
/// base here joins two branches of one commit each, and the clone holds the tip at depth
/// three, so it cuts both branches below their commits and Git names two commits without
/// a parent for the base. The tip stands above both cuts, so its range is listed, and
/// `chain` starts one `git cat-file` for the two. A reader that starts a child for each
/// such commit starts two.
#[test]
fn the_parentless_commits_of_a_shallow_base_are_read_by_one_child() {
    let repo = passing("no-python-range-base-ends");
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.commit(&[("side.txt", "s\n")]);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join", "side"]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let tip = repo.commit(&[("notes.txt", "o\n")]);
    let clone = repo.temp.join("ends");
    let path = clone.to_str().expect("the scratch path is UTF-8");
    let source = repo.repo.to_str().expect("the scratch path is UTF-8");
    repo.git(&["clone", "-q", "--no-local", "--depth", "3", source, path]);
    let ends = repo.git(&["-C", path, "rev-list", "--max-parents=0", &base]);
    assert_eq!(ends.lines().count(), 2, "{ends}");
    let batches = Cell::new(0);
    let start = |args: &[&str], piped: bool| {
        batches.set(batches.get() + u32::from(args[0] == "cat-file"));
        let mut git = repo.command("git");
        git.current_dir(&clone)
            .args(args)
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        git.spawn()
    };
    assert_eq!(
        chain(&start, &tip, &base),
        Ok(vec![(tip.clone(), Some(base.clone()))])
    );
    assert_eq!(batches.get(), 1);
}

/// The list of the commits at which a shallow base's history ends is held to Git's count of
/// them. The clone here is the one of the case above: the base joins two branches that the
/// clone cuts below their commits, so Git names two commits without a parent for the base,
/// and the tip stands above both. With Git itself the range is listed. The first stand-in
/// gives that list without its first line, at status 0: one of the two ends is withheld,
/// the count that Git gives is two, and the range has no verdict, in the line that names
/// one commit. A `chain` that takes each nonempty list of whole ids reads the one end that
/// is left, finds the tip above it and lists the range. The second answers the count with
/// nothing and the third with `3`, the count of a history that changed behind the list:
/// the range has no verdict either time, where a reader that takes a reply of nothing for
/// agreement, or holds the list to no count above its own, lists it.
#[test]
fn a_list_of_a_shallow_base_s_ends_that_lost_a_line_gives_the_range_no_verdict() {
    let repo = passing("no-python-range-ends-short");
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.commit(&[("side.txt", "s\n")]);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[("notes.txt", "m\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join", "side"]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let tip = repo.commit(&[("notes.txt", "o\n")]);
    let clone = repo.temp.join("short");
    let path = clone.to_str().expect("the scratch path is UTF-8");
    let source = repo.repo.to_str().expect("the scratch path is UTF-8");
    repo.git(&["clone", "-q", "--no-local", "--depth", "3", source, path]);
    let ends = repo.git(&["-C", path, "rev-list", "--max-parents=0", &base]);
    assert_eq!(ends.lines().count(), 2, "{ends}");
    let started = Cell::new(0);
    let listed = |arms: &str| {
        let script =
            format!("cd ../short || exit 2\ncase \"$1 $2\" in\n{arms}\n*) exec git \"$@\";;\nesac");
        chain(&scripted(&repo, &script, &started), &tip, &base)
    };
    assert_eq!(listed(""), Ok(vec![(tip.clone(), Some(base.clone()))]));
    let miscounted = |named: usize| {
        format!(
            "git rev-list --max-parents=0: Git counts another number than the {named} that the \
             list names of the commits at which the history of the base {base} ends, so the \
             range has no verdict"
        )
    };
    let withheld = r#""rev-list --max-parents=0") git "$@" | sed '1d';;"#;
    assert_eq!(listed(withheld), Err(miscounted(1)));
    let counted = |reply: &str| {
        format!(
            "\"rev-list --count\") case \"$3\" in --max-parents=0) {reply};; *) exec git \
             \"$@\";; esac;;"
        )
    };
    let uncounted = "git rev-list --count: the reply is no count, so the range has no verdict";
    assert_eq!(listed(&counted("exit 0")), Err(uncounted.to_owned()));
    assert_eq!(listed(&counted("echo 3")), Err(miscounted(2)));
}

/// The two listings of a range are compared as Git gave them, and a listing that holds a
/// line ends with a line feed. The range here is the one of the case on a listing that
/// lost its lines: two commits that change a note and the tip, a merge whose second parent
/// brings the file `a.py`, with the verdict of that case under Git itself. Each stand-in is
/// Git for every question but the listing of the range, which it tells from the count by
/// its second word. The first gives the second listing without the last field of its last
/// line, the merge's second parent: both listings are first-parent chains that end at the
/// tip, and the range has no verdict, in the line that says the list changed. A `chain`
/// that compares each commit with its first parent alone finds the two equal and gives the
/// verdict. The second gives the second listing without its last byte, the line feed, and
/// the third gives every listing so: the range has no verdict, in the line on a line's
/// form, where a reader that takes a last line with no line feed for a whole one gives the
/// verdict both times. The fourth gives the listing without the last digit of its last
/// line, which is the merge's second parent: the range has no verdict, in the same line,
/// where a reader that holds a line's commit and its first parent alone to the form of an
/// id lists the range. A file in the scratch directory tells a stand-in that it listed the
/// range once.
#[test]
fn a_second_listing_that_lost_a_parent_or_a_listing_with_no_line_feed_gives_no_verdict() {
    let repo = passing("no-python-range-records");
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.commit(&[("a.py", "x = 1\n")]);
    repo.git(&["checkout", "-q", "main"]);
    let first = repo.commit(&[("notes.txt", "m\n")]);
    let second = repo.commit(&[("notes.txt", "o\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join", "side"]);
    let tip = repo.git(&["rev-parse", "HEAD"]);
    let started = Cell::new(0);
    let once = repo.temp.join("listed-once");
    let since = |arm: &str| {
        fs::remove_file(&once).ok();
        let script = format!(
            "case \"$1 $2\" in\n\"rev-list --first-parent\") {arm};;\n*) exec git \
             \"$@\";;\nesac"
        );
        let start = scripted(&repo, &script, &started);
        ranged(&start, &tip, &base, usize::MAX, &mut { FOUND })
    };
    let named = "a.py: the file's name is a Python file's".to_owned();
    let clean = |commit: String| (commit, Vec::new());
    let judged = vec![clean(first), clean(second), (tip.clone(), vec![named])];
    assert_eq!(since(r#"exec git "$@""#), Ok(judged));
    let later = |second: &str| {
        format!(
            "if [ -e ../listed-once ]; then {second}; else : > ../listed-once; exec git \
             \"$@\"; fi"
        )
    };
    let changed = format!(
        "git rev-list --first-parent --parents: the list of the range {base}..{tip} changed \
         while the history of its base was read, so the range has no verdict: run again"
    );
    let parentless = r#"git "$@" | sed '$s/ [0-9a-f]*$//'"#;
    assert_eq!(since(&later(parentless)), Err(changed));
    let form = "git rev-list --first-parent --parents: a line has another form";
    let cut = r#"printf '%s' "$(git "$@")""#;
    assert_eq!(since(&later(cut)), Err(form.to_owned()));
    assert_eq!(since(cut), Err(form.to_owned()));
    let short = r#"git "$@" | sed '$s/.$//'"#;
    assert_eq!(since(short), Err(form.to_owned()));
}

const FIELDS_GIT: &str = r#"#!/bin/sh
PATH=$STAND_PATH
export PATH
for word in "$@"; do
  if [ "$word" = --first-parent ]; then
    head -c 33554432 /dev/zero | tr '\0' ' '
    echo
    exit 0
  fi
done
exec git "$@"
"#;

/// A line of the range's listing that opens with no commit id is refused ahead of a list
/// of its fields. The stand-in answers the listing with one line of 32 MiB of spaces,
/// which is more than 33 million empty fields. Under a limit of 400,000 KiB of memory the
/// tool ends at exit 2 with the line on the line's form. A reader that gathers the fields
/// of a line ahead of the check of its first asks for 16 bytes a field, more than the
/// limit holds, and is ended with no such line.
#[test]
fn a_line_of_empty_fields_in_a_range_s_listing_is_refused_within_the_tool_s_memory() {
    let repo = passing("no-python-range-fields");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let tip = repo.commit(&[("notes.txt", "m\n")]);
    let mut command = limited(&repo, "400000");
    command.args(["--commit", &tip, "--since", &base]);
    stood(&mut command, &repo, FIELDS_GIT);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        String::from_utf8_lossy(&run.stderr.as_bytes()[..200.min(run.stderr.len())])
    );
    let form = "no-python: git rev-list --first-parent --parents: a line has another form\n";
    assert_eq!(run.stderr, form);
}

/// A commit of a range to which Git gives no parent is a root only where its stored header
/// is whole. The commit here is a root, which the range lists with Git itself. The first
/// stand-in answers the batch that reads the commit with a commit of no bytes: the range has
/// no verdict, in the line that names the commit, where a `chain` that takes a commit with
/// no whole header for a root lists it. The second answers with the header of a root and
/// ends short of the bytes that its reply names: the range ends with the batch's own line
/// for such a reply, where a reader that takes what it has read of a reply that ends early
/// lists the commit.
#[test]
fn a_commit_that_the_batch_gives_with_no_whole_header_is_no_root_of_a_range() {
    let repo = passing("no-python-range-header");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let root = repo.git(&["commit-tree", "-m", "root", &tree]);
    let started = Cell::new(0);
    let listed = |batch: &str| {
        let script = format!(
            r#"case "$1 $2" in
        "cat-file --batch") {batch};;
        *) exec git "$@";;
    esac"#
        );
        chain(&scripted(&repo, &script, &started), &root, &head)
    };
    assert_eq!(listed(r#"exec git "$@""#), Ok(vec![(root.clone(), None)]));
    let headless = format!(
        "the commit {root} is stored with no whole header, which shows no parent and no root, \
         so the range has no verdict"
    );
    let empty = r#"read -r id; printf '%s commit 0\n\n' "$id""#;
    assert_eq!(listed(empty), Err(headless));
    let short = format!(
        "git cat-file --batch: the reply for the object {root} is {:?}, which is not that \
         commit's header and bytes",
        format!("{root} commit 100\n")
    );
    let cut = r#"read -r id; printf '%s commit 100\ntree %s\n\n' "$id" "$id""#;
    assert_eq!(listed(cut), Err(short));
}

/// A byte behind the last reply of a batch gives no verdict, for a batch of commits as for
/// a batch of files. The commit here is a root, so `chain` reads its stored header from a
/// `git cat-file --batch`, and the read of its tree takes each file from one. With Git
/// itself the range lists the commit and the tree is read. The stand-in is Git for every
/// question and writes one byte behind the replies of each batch: the range and the tree
/// end with the line on the bytes that follow the last reply, where a reader that stops
/// at its last reply lists the commit and reads the tree.
#[test]
fn a_byte_behind_the_last_reply_of_a_batch_of_commits_or_of_files_gives_no_verdict() {
    let repo = passing("no-python-batch-end");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let root = repo.git(&["commit-tree", "-m", "root", &tree]);
    let started = Cell::new(0);
    let git = r#"exec git "$@""#;
    let more = r#"case "$1 $2" in
        "cat-file --batch") git "$@"; printf x;;
        *) exec git "$@";;
    esac"#;
    let listed = |script: &str| chain(&scripted(&repo, script, &started), &root, &head);
    let held = |script: &str| {
        let start = scripted(&repo, script, &started);
        read_within(&start, Tree::Commit(&root), PROMPT)
    };
    assert_eq!(listed(git), Ok(vec![(root.clone(), None)]));
    assert!(held(git).is_ok());
    let follow = "git cat-file --batch: bytes follow the last reply";
    assert_eq!(listed(more), Err(follow.to_owned()));
    assert_eq!(held(more), Err(follow.to_owned()));
}

/// The fault lines of a range are charged to one room across its commits. Each of the two
/// commits here holds the file `a.py`, so each draws one line of 40 bytes, which takes its
/// bytes, the three words of its `String` and 32 bytes for the allocator's record. A room of
/// two such charges holds the range's lines to the byte. With one byte less the room holds
/// either commit's line and not both, and the range ends with the one refusal and the verdict
/// of neither commit. A range that starts a new room at each commit gives both verdicts there.
#[test]
fn the_fault_lines_of_a_range_are_charged_to_one_room_across_its_commits() {
    let repo = passing("no-python-range-lines");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let first = repo.commit(&[("a.py", "x = 1\n")]);
    let tip = repo.commit(&[("notes.txt", "m\n")]);
    let started = Cell::new(0);
    let start = scripted(&repo, r#"exec git "$@""#, &started);
    let since = |mut room: u64| {
        let judged = ranged(&start, &tip, &base, usize::MAX, &mut room);
        (judged, room)
    };
    let faults = vec!["a.py: the file's name is a Python file's".to_owned()];
    let judged = vec![(first, faults.clone()), (tip.clone(), faults)];
    let charge = (40 + 3 * size_of::<usize>() + 32) as u64;
    assert_eq!(since(2 * charge), (Ok(judged), 0));
    let full = "the faults of the trees read take more than the 134217728 bytes the rule holds";
    assert_eq!(since(2 * charge - 1).0, Err(full.to_owned()));
}

/// One room holds the fault lines of every tree that a run reads, each with the words that
/// name its tree. Each of the two commits here holds a file of 500,000 starting lines. On a
/// 64-bit host one such fault takes 44 bytes of text, 56 for its `String` and 14 for its
/// path, 114 in all, so the tip alone has its 500,000 lines at exit 1, and the 1,000,000
/// lines of the range take 114,000,000 of the room's 134,217,728 bytes. The tool writes each
/// line behind its own name and the commit's id, 54 bytes more, which the room holds for
/// 374,402 lines: the run has no verdict, in the one line that names the bound. A run that
/// charges the words that name a tree to nothing writes the million lines at exit 1.
#[cfg(target_pointer_width = "64")]
#[test]
fn the_fault_lines_of_a_run_are_charged_with_the_words_that_name_their_trees() {
    let repo = passing("no-python-run-room");
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[("scripts/many", "python\n".repeat(500_000))]);
    repo.commit(&[("notes.txt", "m\n")]);
    let alone = tool(&repo, &["--commit", "HEAD"], "");
    assert_eq!(
        (alone.code, alone.stderr.lines().count()),
        (Some(1), 500_000)
    );
    let sentence = format!(
        "no-python: the faults of the trees read take more than the {FOUND} bytes the rule holds\n"
    );
    let run = tool(&repo, &["--commit", "HEAD", "--since", &base], "");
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

/// The tool ends with no verdict in one line that names the source where the matching of the
/// source's brackets passes what its pieces leave of the limit on one Rust source. The source
/// here holds one start with a generic list behind `new` and 2,000,000 semicolons, 2,000,020
/// pieces in all: the reader's request for 3,997,698 slots of 32 bytes holds them and leaves
/// 6,291,392 bytes. The matching takes 16 bytes a piece and doubles from 32 slots, so 262,144
/// slots take 4,194,304 bytes and the request for as many more passes the 2,097,088 bytes
/// that are left. The line is written by hand. A reader that charges the matching to nothing
/// ends with the fault of the source's one start.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_rust_source_whose_matching_passes_the_limit_has_no_verdict_in_one_line() {
    let repo = passing("no-python-matching");
    let start = "fn run() {\n    Command::new::<&str>(\"python3\");\n}\n";
    let wide = format!("{start}{}\n", ";".repeat(2_000_000));
    added(&repo, "src/wide.rs", &wide);
    let sentence = "no-python: src/wide.rs: the pieces of the Rust source and the lists read from them \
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

const PACE: Duration = Duration::from_millis(300);

#[test]
fn each_reply_of_a_batch_restarts_the_limit() {
    let repo = passing("no-python-paced");
    let more: Vec<(String, String)> = (0..8)
        .map(|at| (format!("paced/{at}.txt"), format!("{at}\n")))
        .collect();
    repo.commit(&more);
    let started = Cell::new(0);
    let paced = format!(
        r#"case "$1" in
        cat-file) while read -r id; do printf '%s\n' "$id" | git cat-file --batch; sleep {}; done;;
        *) exec git "$@";;
    esac"#,
        PACE.as_secs_f64()
    );
    let limit = Duration::from_secs(2);
    let staged = repo.git(&["ls-files", "--stage"]);
    let files = staged.lines().filter(|entry| entry.starts_with("100"));
    let replies = u32::try_from(files.count()).expect("a count of files fits 32 bits");
    assert!(
        PACE * replies > limit + Duration::from_secs(1),
        "premise: {replies} paced replies outlast one limit by more than a second"
    );
    let began = Instant::now();
    let start = scripted(&repo, &paced, &started);
    let held = read_within(&start, Tree::Staged, limit).expect("the paced batch is read");
    assert!(began.elapsed() > limit, "{:?}", began.elapsed());
    let start = scripted(&repo, r#"exec git "$@""#, &started);
    assert_eq!(read_within(&start, Tree::Staged, limit), Ok(held));
}
