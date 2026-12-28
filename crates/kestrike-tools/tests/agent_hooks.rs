//! Cases for the checkout's comment-marker scan, the tool `tracker-references`, the commit hook, the
//! ignore rules and the pre-push hook.
//! A pre-push case runs a copy of `.githooks/pre-push` beside a stand-in `scripts/tool.sh` that writes its
//! arguments to `tool.args` and its standard input to `tool.input` in the repository, or beside the
//! stand-in the case names. A stand-in of the global hook stands in the directory `shared hooks` of the
//! repository. Each stand-in finds the programs it starts on the `PATH` of the test run, or takes a
//! program's whole path from a variable the case sets. The scratch cases' stand-ins start the built tool.

use std::fmt;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

#[cfg(target_os = "linux")]
use crate::locale_support::turkish;
use crate::pre_push_checks::chaos_checks::CONTRACT_CHECK;
use crate::pre_push_checks::push::{
    BINARY, Fixture, LAUNCHER_STUB, RUN_LIMIT, Run, STUB, State, VALIDATOR, cases, changed,
    entries, executable, finished, hunks, index_and_worktree, probed_root, records,
    spawn_with_input, split_hunks, top,
};

/// The override marker the cases plant. Splitting its literal keeps the scan from matching this
/// definition in the case file.
const MARKER: &str = concat!("commentlin", "t: allow(JUDGE)");

/// `reference` writes a tracker reference to item `number`. Building it here keeps the scan from
/// matching the case file.
fn reference(number: u32) -> String {
    format!("{}{number}", '#')
}

/// One tracker or review reference a line, each in another of the forms the scan reports.
fn references() -> Vec<String> {
    let hash = reference(1193);
    vec![
        format!("// fixed in {hash}"),
        format!("  \"owner\": \"{hash}\","),
        ["see iss", "ue 1193 for the cause"].concat(),
        ["as pull req", "uest 2117 lists"].concat(),
        ["merged with P", "R 12"].concat(),
        ["blotter iss", "ue of the earlier tracker"].concat(),
        format!("owner/repository{hash} build 12"),
        ["https://github.com/owner/repository/pu", "ll/31"].concat(),
        ["  \"pull_req", "uest\": 2327,"].concat(),
        format!("fixed in v6, {hash}"),
    ]
}

/// Lines that hold a `#` before a number and no tracker reference.
const PLAIN: [&str; 8] = [
    "    \"ext v8.16b, v8.16b, v8.16b, #8\\n\",",
    "    gather_a!(\"[{data}, #32]\", \"[{keys}, #64]\", \"\"),",
    "takes Report #1 and bumps; Reports #1 and #2 repeat the check",
    "    \"#0 std::sync::poison::mutex::Mutex::lock\"",
    "its Ed25519 key in PKCS #8",
    "<R>&amp;lt; &#38;amp; &amp;#65; &#x26;#x41;</R>",
    "    \"#10.0.1.5/24\",",
    "the 12 issues below own the work, and 3 tickets wait",
];

/// A Git repository in a fresh owner-only directory under `CARGO_TARGET_TMPDIR`, removed when the
/// value drops.
struct Repo {
    /// The repository's directory, or a symbolic link to it.
    path: PathBuf,
    /// The directory that drop removes: the repository, or the one that holds it and its link.
    made: PathBuf,
}

/// `reads_global` takes the line `git version` prints. Git reads `GIT_CONFIG_GLOBAL` from 2.32
/// on; under an older Git a case's `git config --global` could write the user's own
/// configuration. A line whose version is older, or cannot be read, is an error that names the
/// line.
fn reads_global(line: &str) -> Result<(), String> {
    let version = line
        .trim_end()
        .strip_prefix("git version ")
        .and_then(|rest| {
            let mut fields = rest.split('.');
            let major: u32 = fields.next()?.parse().ok()?;
            let minor = fields.next()?;
            let digits = minor
                .find(|character: char| !character.is_ascii_digit())
                .unwrap_or(minor.len());
            Some((major, minor[..digits].parse::<u32>().ok()?))
        });
    match version {
        Some(version) if version >= (2, 32) => Ok(()),
        _ => Err(format!(
            "{line:?} names no Git from 2.32 on, the first that reads GIT_CONFIG_GLOBAL, so a \
             case's `git config --global` could write the user's own configuration"
        )),
    }
}

/// `isolating_git` panics unless the `git` on `PATH` passes [`reads_global`]. The process runs
/// `git version` once.
fn isolating_git() {
    static READ: OnceLock<Result<(), String>> = OnceLock::new();
    let read = READ.get_or_init(|| {
        let done = Command::new("git")
            .arg("version")
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("git version: {error}"))?;
        reads_global(&String::from_utf8_lossy(&done.stdout))
    });
    if let Err(sentence) = read {
        panic!("{sentence}");
    }
}

#[test]
fn a_git_that_reads_no_global_file_variable_is_refused() {
    for taken in [
        "git version 2.32.0\n",
        "git version 2.50.1\n",
        "git version 2.39.3 (Apple Git-146)\n",
        "git version 3.0.0",
    ] {
        assert_eq!(reads_global(taken), Ok(()), "{taken:?}");
    }
    for refused in [
        "git version 2.31.9\n",
        "git version 1.9.5\n",
        "git version two\n",
        "git version 2\n",
        "version 2.50.1\n",
        "",
    ] {
        let sentence = reads_global(refused).expect_err(refused);
        assert!(
            sentence.starts_with(&format!("{refused:?} names no Git from 2.32 on")),
            "{sentence}"
        );
    }
}

impl Repo {
    /// `fresh` retries name collisions to preserve directories left by interrupted runs. It
    /// calls [`isolating_git`] ahead of the directory, so each `Repo` runs a Git that reads
    /// `GIT_CONFIG_GLOBAL`.
    fn fresh(case: &str) -> PathBuf {
        isolating_git();
        let scratch = crate::scratch_support::scratch_root();
        let mut at = 0_usize;
        loop {
            let path = scratch.join(format!("agent-hooks-{case}-{}-{at}", std::process::id()));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => at += 1,
                Err(error) => panic!("{}: {error}", path.display()),
            }
        }
    }

    fn new(case: &str) -> Self {
        let made = Self::fresh(case);
        let repo = Self {
            path: made.clone(),
            made,
        };
        repo.git(&["init", "-q"]);
        repo
    }

    /// `linked` creates `repository[ci]` inside a fresh directory and names it by the symbolic
    /// link `link` beside it. Where the link's creation fails with `EPERM`, the function prints
    /// the link and the error on standard output and returns `None`.
    fn linked(case: &str) -> Option<Self> {
        let made = Self::fresh(case);
        let mut repo = Self {
            path: made.join("repository[ci]"),
            made,
        };
        DirBuilder::new()
            .mode(0o700)
            .create(&repo.path)
            .expect("the repository's directory is made");
        let link = repo.made.join("link");
        match symlink("repository[ci]", &link) {
            Ok(()) => {}
            Err(error) if error.raw_os_error() == Some(libc::EPERM) => {
                println!("no symbolic link is made: {}: {error}", link.display());
                return None;
            }
            Err(error) => panic!("{}: {error}", link.display()),
        }
        repo.path = link;
        repo.git(&["init", "-q"]);
        Some(repo)
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        for (name, _) in std::env::vars_os() {
            if name.as_bytes().starts_with(b"GIT_") {
                command.env_remove(name);
            }
        }
        let above = self.path.parent().expect("the repository has a parent");
        // Upward discovery stops at the repository's parent, so a child that starts in or below the
        // repository finds this repository. Setting `XDG_CONFIG_HOME` to the repository redirects
        // Git's default user-wide ignore and attributes lookups there. Clearing `PWD` makes the
        // child's shell set it to the kernel's name of the working directory, and clearing
        // `BASH_ENV` gives it Bash's default noninteractive startup behavior.
        command
            .env_remove("PWD")
            .env_remove("BASH_ENV")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path.join("global-config"))
            .env("GIT_CEILING_DIRECTORIES", above)
            .env("XDG_CONFIG_HOME", &self.path)
            .current_dir(&self.path)
            .stdin(Stdio::null());
        command
    }

    /// `authored` is a `git` in the repository that carries the identity a commit needs.
    fn authored(&self) -> Command {
        let mut command = self.command("git");
        command.envs([
            ("GIT_AUTHOR_NAME", "t"),
            ("GIT_AUTHOR_EMAIL", "t@example.com"),
            ("GIT_COMMITTER_NAME", "t"),
            ("GIT_COMMITTER_EMAIL", "t@example.com"),
        ]);
        command
    }

    fn git(&self, args: &[&str]) {
        let done = run(self.command("git").args(args));
        assert_eq!(done.code, Some(0), "git {args:?}: {done}");
    }

    fn stage(&self, name: &str, content: &str) {
        fs::write(self.path.join(name), content).expect("the file is written");
        self.git(&["add", "--", name]);
    }

    fn scan(&self) -> Command {
        let mut command = self.command("bash");
        command.arg(top().join("scripts/forbid-comment-markers.sh"));
        command
    }

    /// `tracker_scan` is the built tool `tracker-references`, started in the repository.
    fn tracker_scan(&self) -> Command {
        let mut command = self.command(BINARY);
        command.arg(&self.path).arg("tracker-references");
        command
    }

    /// `commit` commits the index with no hook, also where it holds no change.
    fn commit(&self) {
        let done = run(
            crate::git_support::unmaintained(&mut self.authored()).args([
                "commit",
                "-q",
                "--allow-empty",
                "--no-verify",
                "-m",
                "x",
            ]),
        );
        assert_eq!(done.code, Some(0), "git commit: {done}");
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.made)
            && !std::thread::panicking()
        {
            panic!("{}: {error}", self.made.display());
        }
    }
}

impl fmt::Display for Run {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "exit {:?}\nstandard output:\n{}standard error:\n{}",
            self.code, self.stdout, self.stderr
        )
    }
}

/// Invalid UTF-8 in the child's standard output or standard error fails the case.
fn run(command: &mut Command) -> Run {
    ran(command.output().expect("the child starts"))
}

fn ran(done: Output) -> Run {
    Run {
        code: done.status.code(),
        stdout: String::from_utf8(done.stdout).expect("standard output is UTF-8"),
        stderr: String::from_utf8(done.stderr).expect("standard error is UTF-8"),
    }
}

#[test]
fn clean_staged_file_passes() {
    let repo = Repo::new("clean");
    repo.stage("a.rs", "let value = 1;\n");
    let done = run(repo.scan().arg("--staged"));
    assert_eq!(done.code, Some(0), "{done}");
}

#[test]
fn marker_reports_file_and_line() {
    let repo = Repo::new("report");
    repo.stage("clean.rs", "let a = 1;\nlet b = 2;\n");
    // The staged scan must flag the uppercase form of `MARKER`.
    let content = format!("let value = 1;\n// {}\n", MARKER.to_uppercase());
    repo.stage("file with spaces.rs", &content);
    let done = run(repo.scan().arg("--staged"));
    assert_eq!(done.code, Some(1), "{done}");
    assert!(done.stderr.contains("file with spaces.rs:2:"), "{done}");
    assert!(!done.stderr.contains("clean.rs:"), "{done}");
}

#[test]
fn leading_plus_does_not_hide_marker() {
    let repo = Repo::new("plus");
    repo.stage("a.rs", &format!("let value = 1;\n+value; // {MARKER}\n"));
    let done = run(repo.scan().arg("--staged"));
    assert_eq!(done.code, Some(1), "{done}");
}

#[test]
fn unstaged_cleanup_does_not_hide_staged_marker() {
    let repo = Repo::new("unstaged");
    repo.stage("a.rs", &format!("// {MARKER}\n"));
    fs::write(repo.path.join("a.rs"), "// A plain comment.\n").expect("the file is written");
    let done = run(repo.scan().arg("--staged"));
    assert_eq!(done.code, Some(1), "{done}");
    let done = run(&mut repo.scan());
    assert_eq!(done.code, Some(0), "{done}");
}

#[test]
fn full_scan_rejects_marker() {
    let repo = Repo::new("full");
    repo.stage("a.rs", &format!("// {MARKER}\n"));
    let done = run(&mut repo.scan());
    assert_eq!(done.code, Some(1), "{done}");
}

#[cfg(target_os = "linux")]
fn turkish_scan(case: &str, mode: &[&str]) -> Option<Run> {
    let repo = Repo::new(case);
    let locale = turkish(&repo.path)?;
    repo.stage("a.rs", &format!("// {}\n", MARKER.to_uppercase()));
    let mut scan = repo.scan();
    scan.args(mode)
        .envs(locale.iter().map(|(name, value)| (name, value)));
    Some(run(&mut scan))
}

#[cfg(target_os = "linux")]
#[test]
fn the_staged_scan_rejects_the_marker_in_capitals_under_a_turkish_locale() {
    let Some(done) = turkish_scan("turkish-staged", &["--staged"]) else {
        return;
    };
    assert_eq!(done.code, Some(1), "{done}");
    assert!(done.stderr.contains("a.rs:1:"), "{done}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_full_scan_rejects_the_marker_in_capitals_under_a_turkish_locale() {
    let Some(done) = turkish_scan("turkish-full", &[]) else {
        return;
    };
    assert_eq!(done.code, Some(1), "{done}");
    assert!(done.stdout.contains("a.rs:1:"), "{done}");
}

#[test]
fn binary_attributes_do_not_hide_markers() {
    let repo = Repo::new("binary");
    let mut unblocked = Vec::new();
    for attribute in ["binary", "-diff"] {
        repo.stage(".gitattributes", &format!("*.rs {attribute}\n"));
        repo.stage("a.rs", &format!("// {MARKER}\n"));
        for args in [&[][..], &["--staged"][..]] {
            let done = run(repo.scan().args(args));
            if done.code != Some(1) {
                unblocked.push(format!("{attribute} {args:?}: {done}"));
            }
        }
    }
    assert!(
        unblocked.is_empty(),
        "rows that exit other than 1:\n{}",
        unblocked.join("\n")
    );
}

#[test]
fn retired_local_artifacts_remain_ignored() {
    let repo = Repo::new("ignored");
    fs::copy(top().join(".gitignore"), repo.path.join(".gitignore")).expect("the rules are copied");
    let mut unignored = Vec::new();
    for name in [".bv/cache.json", ".perles/config.yaml"] {
        let done = run(repo
            .command("git")
            .args(["check-ignore", "--quiet", "--", name]));
        if done.code != Some(0) {
            unignored.push(format!("{name}: {done}"));
        }
    }
    assert!(
        unignored.is_empty(),
        "paths that check-ignore does not report:\n{}",
        unignored.join("\n")
    );
}

#[test]
fn a_directory_named_target_is_ignored_at_every_depth_by_the_one_line() {
    let repo = Repo::new("target");
    fs::copy(top().join(".gitignore"), repo.path.join(".gitignore")).expect("the rules are copied");
    match fs::remove_file(repo.path.join(".git/info/exclude")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => panic!("{error}"),
        _ => {}
    }
    let reported = |name: &str| run(repo.command("git").args(["check-ignore", "-v", "--", name]));
    let nested = [
        "verification/genmc/packages/kernels/target",
        "verification/genmc/packages/kernels/ops/target",
        "verification/reach/tool/target",
    ];
    for directory in nested {
        fs::create_dir_all(repo.path.join(directory)).expect("the directory is made");
    }
    let below = nested.map(|directory| format!("{directory}/CACHEDIR.TAG"));
    let names = [
        "crates/kestrike/target/reproduce",
        "crates/kestrike/fuzz/target/debug/deps",
        "target/reproduce",
    ];
    let names = names.into_iter().chain(nested);
    for name in names.chain(below.iter().map(String::as_str)) {
        let done = reported(name);
        let (source, rest) = done.stdout.split_once(':').unwrap_or_default();
        let pattern = rest.split_once(':').map_or("", |(_, pattern)| pattern);
        assert_eq!(
            (done.code, source, pattern),
            (Some(0), ".gitignore", format!("target/\t{name}\n").as_str()),
            "{name}: {done}"
        );
    }
    let done = reported("crates/kestrike/src/target.rs");
    assert_eq!(done.code, Some(1), "{done}");
    fs::create_dir(repo.path.join("docs")).expect("the directory is made");
    fs::write(repo.path.join("docs/target"), "").expect("the file is written");
    let done = reported("docs/target");
    assert_eq!(done.code, Some(1), "{done}");
}

#[test]
fn full_scan_includes_parent_directories() {
    let repo = Repo::new("nested");
    repo.stage("a.rs", &format!("// {MARKER}\n"));
    let nested = repo.path.join("nested");
    fs::create_dir(&nested).expect("the directory is made");
    let done = run(repo.scan().current_dir(&nested));
    assert_eq!(done.code, Some(1), "{done}");
}

#[test]
fn staged_scan_ignores_textconv() {
    let repo = Repo::new("textconv");
    repo.stage(".gitattributes", "*.rs diff=hidden\n");
    repo.stage("a.rs", &format!("// {MARKER}\n"));
    repo.git(&["config", "diff.hidden.textconv", "true"]);
    let done = run(repo.scan().arg("--staged"));
    assert_eq!(done.code, Some(1), "{done}");
}

#[test]
fn staged_scan_ignores_external_diff() {
    let repo = Repo::new("external");
    repo.stage("a.rs", &format!("// {MARKER}\n"));
    let done = run(repo.scan().arg("--staged").env("GIT_EXTERNAL_DIFF", "true"));
    assert_eq!(done.code, Some(1), "{done}");
}

#[test]
fn git_failure_does_not_pass() {
    let repo = Repo::new("missing");
    let missing = repo.path.join("missing");
    let done = run(repo.scan().arg("--staged").env("GIT_DIR", &missing));
    assert_ne!(done.code, Some(0), "{done}");
    let done = run(repo.scan().env("GIT_DIR", &missing));
    assert_eq!(done.code, Some(2), "{done}");
}

#[test]
fn pre_commit_runs_repository_check() {
    let repo = Repo::new("pre-commit");
    let scripts = repo.path.join("scripts");
    fs::create_dir(&scripts).expect("the directory is made");
    let script = top().join("scripts/forbid-comment-markers.sh");
    symlink(script, scripts.join("forbid-comment-markers.sh")).expect("the link is made");
    repo.stage("a.rs", &format!("// {MARKER}\n"));
    let done = run(repo.command("bash").arg(top().join(".githooks/pre-commit")));
    assert_eq!(done.code, Some(1), "{done}");
}

/// The hook starts the tool `tracker-references` on the index behind a clean marker scan: a staged
/// reference fails the hook, and the same reference in the work tree alone passes it.
#[test]
fn pre_commit_runs_the_tracker_reference_check_behind_a_clean_marker_scan() {
    let repo = Repo::new("pre-commit-tracker");
    let scripts = repo.path.join("scripts");
    fs::create_dir(&scripts).expect("the directory is made");
    let script = top().join("scripts/forbid-comment-markers.sh");
    symlink(script, scripts.join("forbid-comment-markers.sh")).expect("the link is made");
    executable(&scripts.join("tool.sh"), CHECKS_LAUNCHER);
    let hook = || {
        let mut command = repo.command("bash");
        command
            .arg(top().join(".githooks/pre-commit"))
            .env("TOOLS_BINARY", BINARY)
            .env("TOOLS_TOP", &repo.path);
        run(&mut command)
    };
    repo.stage("a.rs", "// states the rule\n");
    let done = hook();
    assert_eq!(done.code, Some(0), "{done}");
    let reference = format!("// see {}\n", reference(12));
    fs::write(repo.path.join("a.rs"), &reference).expect("the file is written");
    let done = hook();
    assert_eq!(done.code, Some(0), "an unstaged reference: {done}");
    repo.stage("b.rs", &reference);
    let done = hook();
    assert_eq!(done.code, Some(1), "{done}");
    let found = format!("b.rs:1: {}\n", self::reference(12));
    assert_eq!(done.stdout, found, "{done}");
}

/// Each line of `references` holds one tracker or review reference, and each line of `PLAIN` holds
/// a `#` before a number that names something else. The scan of the index and the scan of a commit
/// report each line of the first by its file and line number and report no line of the second.
#[test]
fn the_tracker_scan_reports_each_reference_and_passes_each_other_number() {
    let references = references();
    for (staged, name) in [(false, "tracker-commit"), (true, "tracker-staged")] {
        let repo = Repo::new(name);
        let scan = |repo: &Repo| {
            let mut command = repo.tracker_scan();
            if staged {
                command.arg("--staged");
            } else {
                repo.commit();
                command.args(["--commit", "HEAD"]);
            }
            run(&mut command)
        };
        repo.stage("plain.txt", &PLAIN.join("\n"));
        let done = scan(&repo);
        assert_eq!((done.code, done.stdout.as_str()), (Some(0), ""), "{done}");
        repo.stage("refs.txt", &references.join("\n"));
        let done = scan(&repo);
        assert_eq!(done.code, Some(1), "{staged}: {done}");
        let lines: Vec<&str> = done.stdout.lines().collect();
        assert_eq!(lines.len(), references.len(), "{staged}: {done}");
        for (at, line) in lines.iter().enumerate() {
            let start = format!("refs.txt:{}: ", at + 1);
            assert!(line.starts_with(&start), "{staged}: {line:?} in {done}");
        }
    }
}

/// The staged scan reads each file the index changes, whole and from the index: a committed
/// reference in a file the index leaves alone passes, a reference staged in a later line of a
/// committed file is reported at that line, a reference split over an unchanged line and a staged
/// one is reported, and a cleanup in the work tree alone hides nothing.
#[test]
fn the_staged_scan_reads_the_changed_files_of_the_index() {
    let repo = Repo::new("tracker-index");
    let staged = |repo: &Repo| run(repo.tracker_scan().arg("--staged"));
    let reference = reference(12);
    let old = format!("see {reference}\none\ntwo\nthree\nfour\n");
    repo.stage("old.txt", &old);
    repo.stage("text.txt", "one\ntwo\nthe body of pull\n");
    repo.stage("joined.txt", "the body of pull\n\nrequest 31, which\n");
    repo.commit();
    repo.stage("other.txt", "clean\n");
    let done = staged(&repo);
    assert_eq!((done.code, done.stdout.as_str()), (Some(0), ""), "{done}");
    let done = run(repo.tracker_scan().args(["--commit", "HEAD"]));
    assert_eq!(done.stdout, format!("old.txt:1: {reference}\n"), "{done}");
    // A clean line appended four lines behind the committed reference: the file is read whole.
    repo.stage("old.txt", &format!("{old}five\n"));
    let done = staged(&repo);
    assert_eq!(done.code, Some(1), "{done}");
    assert_eq!(done.stdout, format!("old.txt:1: {reference}\n"), "{done}");
    repo.stage("old.txt", &old);
    // The staged deletion of the line between two committed halves joins them.
    let split = ["joined.txt:2: pull req", "uest 31\n"].concat();
    repo.stage("joined.txt", "the body of pull\nrequest 31, which\n");
    let done = staged(&repo);
    assert_eq!(
        (done.code, done.stdout.as_str()),
        (Some(1), split.as_str()),
        "{done}"
    );
    repo.stage("joined.txt", "the body of pull\n\nrequest 31, which\n");

    let split = ["text.txt:4: pull req", "uest 31\n"].concat();
    repo.stage(
        "text.txt",
        "one\ntwo\nthe body of pull\nrequest 31, which\n",
    );
    let done = staged(&repo);
    assert_eq!(done.code, Some(1), "{done}");
    assert_eq!(done.stdout, split, "{done}");
    fs::write(repo.path.join("text.txt"), "one\n").expect("the file is written");
    let done = staged(&repo);
    assert_eq!(done.stdout, split, "{done}");

    repo.stage("text.txt", &format!("one\ntwo\nthree, {reference}\n"));
    let done = staged(&repo);
    assert_eq!(done.stdout, format!("text.txt:3: {reference}\n"), "{done}");
}

/// A file moved out of the run evidence is read at its new path among the campaign's other
/// records, and a file moved from there into the run evidence is left unread. The repository's
/// configuration asks Git for rename detection, and the scan judges each destination path.
#[test]
fn the_staged_scan_reads_a_file_moved_out_of_an_unread_path() {
    let repo = Repo::new("tracker-moved");
    let reference = reference(297);
    fs::create_dir_all(repo.path.join("chaos/runs")).expect("the directory is made");
    repo.stage(
        "chaos/runs/log.md",
        &format!("a long first line of the log\nset at {reference}\n"),
    );
    repo.commit();
    repo.git(&["config", "diff.renames", "true"]);
    repo.git(&["mv", "chaos/runs/log.md", "chaos/interview.md"]);
    let done = run(repo.tracker_scan().arg("--staged"));
    assert_eq!(done.code, Some(1), "{done}");
    assert_eq!(
        done.stdout,
        format!("chaos/interview.md:2: {reference}\n"),
        "{done}"
    );
    repo.commit();
    repo.git(&["mv", "chaos/interview.md", "chaos/runs/renamed.md"]);
    let done = run(repo.tracker_scan().arg("--staged"));
    assert_eq!((done.code, done.stdout.as_str()), (Some(0), ""), "{done}");
}

/// The scan leaves the held chaos paths and each path the scanned tree's project file freezes
/// unread, and reports the same line in another file of the chaos tree. The frozen list is the
/// index's in the staged scan and the commit's in the scan of a commit, whatever the work tree
/// holds, and a blank line and a comment keep the list open.
#[test]
fn the_tracker_scan_skips_the_held_chaos_paths_and_the_frozen_paths() {
    for staged in [false, true] {
        let repo = Repo::new(if staged {
            "frozen-staged"
        } else {
            "frozen-commit"
        });
        let scan = |repo: &Repo| {
            let mut command = repo.tracker_scan();
            if staged {
                command.arg("--staged");
            } else {
                repo.commit();
                command.args(["--commit", "HEAD"]);
            }
            run(&mut command)
        };
        let line = format!("set at {}\n", reference(297));
        for name in ["chaos/runs", "tools/frozen"] {
            fs::create_dir_all(repo.path.join(name)).expect("the directory is made");
        }
        let project = format!(
            "frozen_paths:\n  - chaos/project.yaml\n  - tools/frozen/\n\n  # a later entry\n  - tools/pinned.rs\nnote: {line}"
        );
        repo.stage("chaos/project.yaml", &project);
        for name in [
            "chaos/runs/log.md",
            "chaos/READINESS.md",
            "tools/frozen/run.rs",
            "tools/pinned.rs",
        ] {
            repo.stage(name, &line);
        }
        let done = scan(&repo);
        assert_eq!((done.code, done.stdout.as_str()), (Some(0), ""), "{done}");
        if staged {
            // With the project file committed and unchanged, the frozen files alone differ from
            // `HEAD`, and the list still comes from the index.
            repo.commit();
            for name in ["tools/frozen/run.rs", "tools/pinned.rs"] {
                repo.stage(name, &format!("{line}{line}"));
            }
            let done = scan(&repo);
            assert_eq!((done.code, done.stdout.as_str()), (Some(0), ""), "{done}");
            // `HEAD` freezes tools/pinned.rs, the index tools/held.rs and the work tree neither:
            // the index's list decides, so the first is read and the second is not.
            // The index's project file freezes neither itself nor its note, so its note is read.
            let index =
                format!("frozen_paths:\n  - tools/frozen/\n  - tools/held.rs\nnote: {line}");
            repo.stage("chaos/project.yaml", &index);
            repo.stage("tools/held.rs", &line);
            fs::write(repo.path.join("chaos/project.yaml"), "frozen_paths:\n")
                .expect("the file is written");
            let done = scan(&repo);
            let found = format!(
                "chaos/project.yaml:4: {0}\ntools/pinned.rs:1: {0}\ntools/pinned.rs:2: {0}\n",
                reference(297)
            );
            assert_eq!(
                (done.code, done.stdout.as_str()),
                (Some(1), found.as_str()),
                "{done}"
            );
            // With that project file committed and the index's copy unchanged, its note is not
            // judged again and its list still decides: of the two files the index changes, it
            // freezes the one under tools/frozen/.
            repo.commit();
            for name in ["tools/frozen/run.rs", "tools/pinned.rs"] {
                repo.stage(name, &line);
            }
            let done = scan(&repo);
            let found = format!("tools/pinned.rs:1: {}\n", reference(297));
            assert_eq!(
                (done.code, done.stdout.as_str()),
                (Some(1), found.as_str()),
                "{done}"
            );
            repo.stage("chaos/project.yaml", &project);
            repo.git(&["rm", "-q", "--cached", "tools/held.rs"]);
        }
        // The work tree's project file freezes the interview alone, and the index's list holds no
        // entry for it.
        let worktree = "frozen_paths:\n  - chaos/interview.md\n";
        fs::write(repo.path.join("chaos/project.yaml"), worktree).expect("the file is written");
        let done = scan(&repo);
        assert_eq!((done.code, done.stdout.as_str()), (Some(0), ""), "{done}");
        repo.stage("chaos/interview.md", &line);
        let done = scan(&repo);
        assert_eq!(done.code, Some(1), "{done}");
        let found = format!("chaos/interview.md:1: {}\n", reference(297));
        assert_eq!(done.stdout, found, "{done}");
        if !staged {
            // `HEAD` and the index now freeze the interview and no longer the project file, so
            // the scan of `HEAD` reports the project file's note alone. The parent commit does
            // not freeze the interview: the scan of the parent takes the parent's list and
            // reports the interview alone.
            let later = format!(
                "frozen_paths:\n  - chaos/interview.md\n  - tools/frozen/\n  - tools/pinned.rs\n\
                 note: {line}"
            );
            repo.stage("chaos/project.yaml", &later);
            let done = scan(&repo);
            let noted = format!("chaos/project.yaml:5: {}\n", reference(297));
            assert_eq!(
                (done.code, done.stdout.as_str()),
                (Some(1), noted.as_str()),
                "{done}"
            );
            let done = run(repo.tracker_scan().args(["--commit", "HEAD^"]));
            assert_eq!(
                (done.code, done.stdout.as_str()),
                (Some(1), found.as_str()),
                "{done}"
            );
        }
    }
}

/// The scan reads a file by its bytes, whatever attributes its path carries: text under `binary`
/// or `-diff` is read, and a file with a NUL byte in front of the reference is not.
#[test]
fn the_tracker_scan_reads_text_whatever_its_attributes() {
    let line = format!("// see {}\n", reference(7));
    // A binary file of several times the sniffed prefix stands ahead of the text file, whose
    // second reference stands behind that prefix and behind a NUL byte.
    let binary = [b"\0 ".as_slice(), line.as_bytes(), &vec![b'b'; 30_000]].concat();
    let text = [
        line.as_bytes(),
        &vec![b'a'; 8_100],
        b"\n\0\n",
        line.as_bytes(),
    ]
    .concat();
    for attributes in ["*.rs binary\n", "*.rs -diff\n"] {
        let repo = Repo::new("tracker-attributes");
        repo.stage(".gitattributes", attributes);
        for (name, bytes) in [("a.bin", &binary), ("b.rs", &text)] {
            fs::write(repo.path.join(name), bytes).expect("the file is written");
            repo.git(&["add", "--", name]);
        }
        let found = format!("b.rs:1: {0}\nb.rs:4: {0}\n", reference(7));
        let done = run(repo.tracker_scan().arg("--staged"));
        assert_eq!(
            (done.code, done.stdout.as_str()),
            (Some(1), found.as_str()),
            "{done}"
        );
        repo.commit();
        let done = run(repo.tracker_scan().args(["--commit", "HEAD"]));
        assert_eq!(
            (done.code, done.stdout.as_str()),
            (Some(1), found.as_str()),
            "{done}"
        );
    }
}

/// A path with a line feed in it is read under its whole name, so a name that ends as an unread
/// path does is still read, and it prints otherwise than the path that holds a backslash and `n`
/// in the line feed's place. The staged scan reads both names from a diff against a commit.
#[test]
fn the_tracker_scan_judges_a_path_by_its_whole_name() {
    let repo = Repo::new("tracker-path");
    let line = format!("set at {}\n", reference(297));
    repo.stage("base.txt", "clean\n");
    repo.commit();
    for name in ["notes\nchaos/runs", "notes\\nchaos/runs"] {
        fs::create_dir_all(repo.path.join(name)).expect("the directory is made");
        repo.stage(&format!("{name}/log.md"), &line);
    }
    let found = format!(
        "notes\\nchaos/runs/log.md:1: {0}\nnotes\\\\nchaos/runs/log.md:1: {0}\n",
        reference(297)
    );
    let done = run(repo.tracker_scan().arg("--staged"));
    assert_eq!(
        (done.code, done.stdout.as_str()),
        (Some(1), found.as_str()),
        "{done}"
    );
    repo.commit();
    let done = run(repo.tracker_scan().args(["--commit", "HEAD"]));
    assert_eq!(
        (done.code, done.stdout.as_str()),
        (Some(1), found.as_str()),
        "{done}"
    );
}

/// The staged scan reads the whole index from a directory below the top, also where
/// `diff.relative` is set: both findings carry their paths from the top.
#[test]
fn the_staged_scan_reads_the_whole_index_from_a_directory_below_the_top() {
    let repo = Repo::new("tracker-relative");
    let line = format!("set at {}\n", reference(297));
    let nested = repo.path.join("nested");
    fs::create_dir(&nested).expect("the directory is made");
    repo.stage("base.txt", "clean\n");
    repo.commit();
    repo.git(&["config", "diff.relative", "true"]);
    repo.stage("nested/in.txt", &line);
    repo.stage("out.txt", &line);
    let found = format!("nested/in.txt:1: {0}\nout.txt:1: {0}\n", reference(297));
    for directory in [&nested, &repo.path] {
        let done = run(repo.tracker_scan().arg("--staged").current_dir(directory));
        assert_eq!(
            (done.code, done.stdout.as_str()),
            (Some(1), found.as_str()),
            "{done}"
        );
    }
}

/// `stable_pins` lists each stable toolchain that the workflow text `text` pins, in the text's order. A
/// pin is the text between `STABLE: "` and the next quote on a line that only blanks open, as the
/// launcher reads it; a comment may follow the closing quote.
pub(crate) fn stable_pins(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            line.trim_start_matches([' ', '\t'])
                .strip_prefix("STABLE: \"")
        })
        .filter_map(|rest| rest.split_once('"'))
        .map(|(pin, _)| pin.to_owned())
        .collect()
}

/// The workflow `tracker-references` installs the stable toolchain that `agent-checks.yml` pins
/// and then starts the tool on the head's tree.
#[test]
fn the_tracker_workflow_installs_the_pinned_stable_and_scans_the_head() {
    let read = |name: &str| {
        fs::read_to_string(top().join(".github/workflows").join(name)).expect("the workflow reads")
    };
    assert_eq!(
        stable_pins("  STABLE: \"1.2.3\" # the pin\n# STABLE: \"0\"\n"),
        ["1.2.3"]
    );
    let pinned = stable_pins(&read("agent-checks.yml"));
    assert_eq!(
        pinned.len(),
        1,
        "agent-checks.yml pins one stable toolchain"
    );
    let workflow = read("tracker-references.yml");
    assert_eq!(stable_pins(&workflow), pinned);
    // The steps of the one job, each from its `- ` to the next, with comment lines left out.
    let live: Vec<&str> = workflow
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    let jobs = live.iter().position(|line| *line == "jobs:").expect("jobs");
    assert_eq!(live[jobs + 1], "  tracker-references:");
    let steps = live[jobs..].join("\n");
    let steps: Vec<&str> = steps.split("\n      - ").skip(1).collect();
    let install = steps
        .iter()
        .position(|step| {
            step.starts_with("name: Pinned toolchain\n        run: >-\n")
                && step.ends_with("rustup toolchain install \"$STABLE\" --profile minimal")
        })
        .expect("a step installs the pin");
    let scan = steps
        .iter()
        .position(|step| {
            step.contains("        env:\n          RUSTUP_TOOLCHAIN: ${{ env.STABLE }}\n")
                && step
                    .ends_with("        run: bash scripts/tool.sh tracker-references --commit HEAD")
        })
        .expect("a step starts the tool on the head under the pin");
    assert!(install < scan, "the install precedes the scan");
}

/// A failure of Git is no verdict: a missing repository, an index Git cannot read and a commit
/// that names none each end the tool 2 with one line that names the tool.
#[test]
fn a_git_failure_of_the_tracker_scan_does_not_pass() {
    let repo = Repo::new("tracker-missing");
    repo.stage("a.txt", &format!("see {}\n", reference(12)));
    let refused = |done: Run, case: &str| {
        assert_eq!(
            (done.code, done.stdout.as_str()),
            (Some(2), ""),
            "{case}: {done}"
        );
        assert!(
            done.stderr.starts_with("tracker-references: "),
            "{case}: {done}"
        );
        assert_eq!(done.stderr.lines().count(), 1, "{case}: {done}");
    };
    let missing = repo.path.join("missing");
    let done = run(repo.tracker_scan().arg("--staged").env("GIT_DIR", &missing));
    refused(done, "a missing repository, staged");
    let done = run(repo
        .tracker_scan()
        .args(["--commit", "HEAD"])
        .env("GIT_DIR", &missing));
    refused(done, "a missing repository, a commit");
    let done = run(repo.tracker_scan().args(["--commit", "HEAD"]));
    refused(done, "no commit");
    let index = repo.path.join("broken-index");
    fs::write(&index, "no index").expect("the file is written");
    let done = run(repo
        .tracker_scan()
        .arg("--staged")
        .env("GIT_INDEX_FILE", &index));
    refused(done, "an index Git cannot read");
    let done = run(&mut repo.tracker_scan());
    assert_eq!(done.code, Some(2), "no mode: {done}");

    // A branch whose commit object is gone is no unborn branch: the index reads, and the scan
    // has no verdict.
    let broken = Repo::new("tracker-headless");
    broken.stage("a.txt", "clean\n");
    broken.commit();
    broken.stage("b.txt", &format!("see {}\n", reference(12)));
    let head = run(broken.command("git").args(["rev-parse", "HEAD"]));
    let head = head.stdout.trim_end();
    let object = broken
        .path
        .join(".git/objects")
        .join(&head[..2])
        .join(&head[2..]);
    fs::remove_file(&object).expect("the commit's object is removed");
    let done = run(broken.tracker_scan().arg("--staged"));
    assert!(done.stderr.contains("git rev-parse"), "{done}");
    refused(done, "a branch whose commit is missing");

    // Behind a commit, the staged scan gets past the read of `HEAD` and fails in its diff.
    repo.commit();
    repo.stage("b.txt", "clean\n");
    let done = run(repo
        .tracker_scan()
        .arg("--staged")
        .env("GIT_INDEX_FILE", &index));
    assert!(done.stderr.contains("git diff"), "{done}");
    refused(done, "an index the diff cannot read");
    // An object the scan selects is gone: the listing passes and the batch answers `missing`.
    let removed = |name: &str| {
        let id = run(repo.command("git").args(["rev-parse", &format!(":{name}")]));
        let id = id.stdout.trim_end();
        let object = repo.path.join(".git/objects").join(&id[..2]).join(&id[2..]);
        fs::remove_file(&object).expect("the object is removed");
    };
    repo.commit();
    repo.stage("c.txt", "clean too\n");
    removed("c.txt");
    let done = run(repo.tracker_scan().arg("--staged"));
    assert!(done.stderr.contains("git cat-file --batch"), "{done}");
    refused(done, "a missing object, staged");
    removed("b.txt");
    let done = run(repo.tracker_scan().args(["--commit", "HEAD"]));
    assert!(done.stderr.contains("git cat-file --batch"), "{done}");
    refused(done, "a missing object, a commit");
}

/// The branch `other` stands on the commit before the first snapshot, so the switch to it adds no ref.
/// A detached `HEAD` and the switch to `other` then each change the snapshot's part `status` alone,
/// whose branch header names `first`, a detached `HEAD` and `other` in turn. The control is a snapshot
/// taken twice with no step between, which changes no part.
#[test]
fn a_detached_head_and_a_switch_of_branch_on_one_commit_change_the_status_alone() {
    let repo = Repo::new("branch-snapshot");
    let git = || repo.authored();
    let passes = |args: &[&str]| {
        let done = run(git().args(args));
        assert_eq!(done.code, Some(0), "git {args:?}: {done}");
    };
    passes(&["symbolic-ref", "HEAD", "refs/heads/first"]);
    fs::write(repo.path.join("tracked.txt"), "tracked\n").expect("the file is written");
    passes(&["add", "--", "tracked.txt"]);
    passes(
        &[
            &crate::git_support::UNMAINTAINED[..],
            &["commit", "-q", "-m", "base"],
        ]
        .concat(),
    );
    passes(&["branch", "other"]);
    let snapshot = || index_and_worktree(&repo.path, &git);
    let head_of = |state: &State| {
        let heads: Vec<String> = state["status"]
            .split(|byte| *byte == 0 || *byte == b'\n')
            .filter_map(|entry| entry.strip_prefix(b"# branch.head "))
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect();
        heads
    };
    let on_first = snapshot();
    assert_eq!(head_of(&on_first), ["first"]);
    assert_eq!(
        changed(&on_first, &snapshot()),
        Vec::<String>::new(),
        "a second snapshot with no step between"
    );
    passes(&["checkout", "-q", "--detach"]);
    let detached = snapshot();
    assert_eq!(head_of(&detached), ["(detached)"]);
    assert_eq!(
        changed(&on_first, &detached),
        ["status"],
        "{}",
        shown(&on_first, &detached)
    );
    passes(&["checkout", "-q", "-B", "other"]);
    let on_other = snapshot();
    assert_eq!(head_of(&on_other), ["other"]);
    assert_eq!(
        changed(&detached, &on_other),
        ["status"],
        "{}",
        shown(&detached, &on_other)
    );
    assert_eq!(
        changed(&on_first, &on_other),
        ["status"],
        "{}",
        shown(&on_first, &on_other)
    );
    assert_eq!(on_first["HEAD"], on_other["HEAD"], "the commit stays");
}

fn planted(before: &State, row: &str) {
    assert!(!before["staged"].is_empty(), "{row}");
    assert!(!before["unstaged"].is_empty(), "{row}");
    assert!(!before["stashes"].is_empty(), "{row}");
    let flags = &before["flags"];
    assert!(
        flags
            .split(|byte| *byte == 0)
            .any(|entry| entry == b"s flagged.txt"),
        "{row}: {}",
        String::from_utf8_lossy(flags)
    );
}

fn shown(before: &State, after: &State) -> String {
    let read = |state: &State, part: &str| {
        state
            .get(part)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    };
    let parts: Vec<String> = changed(before, after)
        .iter()
        .map(|part| {
            format!(
                "{part}: {:?} then {:?}",
                read(before, part),
                read(after, part)
            )
        })
        .collect();
    parts.join("\n")
}

fn unchanged(before: &State, after: &State, row: &str) {
    let shown = shown(before, after);
    assert!(shown.is_empty(), "{row}:\n{shown}");
}

#[test]
fn a_refused_commit_leaves_the_index_and_the_worktree_as_they_were() {
    let repo = Repo::new("refused-commit");
    let git = || repo.authored();
    let passes = |args: &[&str]| {
        let done = run(git().args(args));
        assert_eq!(done.code, Some(0), "git {args:?}: {done}");
    };
    let scripts = repo.path.join("scripts");
    fs::create_dir(&scripts).expect("the directory is made");
    let script = top().join("scripts/forbid-comment-markers.sh");
    symlink(script, scripts.join("forbid-comment-markers.sh")).expect("the link is made");
    // The repository's files are the push fixtures', and its tree holds no port list, which leaves
    // the rule of `no-python` without a verdict, so the launcher's stand-in passes the index; the
    // cases of `no_python` hold the hook to the rule.
    executable(&scripts.join("tool.sh"), "#!/bin/sh\nexit 0\n");
    for (name, text) in [
        ("obligations.json", records()),
        ("test_cases.txt", cases()),
        ("flagged.txt", "flagged\n".to_owned()),
    ] {
        fs::write(repo.path.join(name), text).expect("the file is written");
        passes(&["add", "--", name]);
    }
    passes(
        &[
            &crate::git_support::UNMAINTAINED[..],
            &["commit", "-q", "-m", "base"],
        ]
        .concat(),
    );
    for text in ["flagged\nfirst stash\n", "flagged\nsecond stash\n"] {
        fs::write(repo.path.join("flagged.txt"), text).expect("the file is written");
        passes(&["stash", "-q"]);
    }
    let hooks = top().join(".githooks");
    let staging = repo.path.join("staging-hooks");
    fs::create_dir(&staging).expect("the directory is made");
    executable(
        &staging.join("pre-commit"),
        "#!/bin/sh\ngit add -- untracked.txt\nprintf 'more\\n' >> obligations.json\ngit stash drop -q 'stash@{1}'\nexec \"$(git rev-parse --show-toplevel)/scripts/forbid-comment-markers.sh\" --staged\n",
    );
    let failing = repo.path.join("failing-tools");
    fs::create_dir(&failing).expect("the directory is made");
    executable(&failing.join("awk"), "#!/bin/sh\nexit 3\n");
    let mut searched = vec![failing];
    searched.extend(std::env::split_paths(
        &std::env::var_os("PATH").expect("PATH is set"),
    ));
    let failing_first = std::env::join_paths(searched).expect("the PATH joins");
    let attempt = |row: &str, hooks: &Path, staged_line: &str, args: &[&str], path: Option<_>| {
        passes(&[
            "config",
            "core.hooksPath",
            hooks.to_str().expect("the path is UTF-8"),
        ]);
        passes(&["reset", "-q", "--hard"]);
        split_hunks(&repo.path, &git, &hunks(staged_line));
        let before = index_and_worktree(&repo.path, &git);
        planted(&before, row);
        let mut command = git();
        command.args(args);
        if let Some(path) = path {
            command.env("PATH", path);
        }
        let done = run(&mut command);
        let after = index_and_worktree(&repo.path, &git);
        (done, before, after)
    };
    let marked = format!("# {MARKER}");
    let refusals = [
        (
            "a marker",
            marked.as_str(),
            None,
            "forbidden comment marker in staged changes",
        ),
        (
            "a failed tool",
            "# A staged case.",
            Some(&failing_first),
            "forbid-comment-markers: awk failed with exit 3",
        ),
    ];
    let commits: [&[&str]; 5] = [
        &["commit", "-q", "-m", "m"],
        &["commit", "-q", "-a", "-m", "m"],
        &["commit", "-q", "-m", "m", "--only", "--", "test_cases.txt"],
        &[
            "commit",
            "-q",
            "-m",
            "m",
            "--include",
            "--",
            "obligations.json",
        ],
        &["commit", "-q", "--amend", "-m", "m"],
    ];
    for (refusal, staged_line, path, text) in refusals {
        for args in commits {
            let row = format!("{refusal}, git {}", args.join(" "));
            let (done, before, after) = attempt(&row, &hooks, staged_line, args, path);
            assert_eq!(done.code, Some(1), "{row}: {done}");
            assert!(done.stderr.contains(text), "{row}: {done}");
            unchanged(&before, &after, &row);
        }
    }
    let commit: &[&str] = &["commit", "-q", "-m", "m"];
    let (done, before, after) = attempt("the staging hook", &staging, &marked, commit, None);
    assert_eq!(done.code, Some(1), "{done}");
    assert!(
        done.stderr
            .contains("forbidden comment marker in staged changes"),
        "{done}"
    );
    assert_eq!(
        changed(&before, &after),
        [
            "./obligations.json",
            "flags",
            "index",
            "staged",
            "stashes",
            "status",
            "unstaged"
        ],
        "{}",
        shown(&before, &after)
    );
    let (done, before, after) = attempt("the control", &hooks, "# A staged case.", commit, None);
    assert_eq!(done.code, Some(0), "{done}");
    assert_eq!(
        changed(&before, &after),
        ["HEAD", "refs", "staged", "status"],
        "{}",
        shown(&before, &after)
    );
}

const DELETION: &str = "(delete) 0000000000000000000000000000000000000000 refs/heads/gone 1111111111111111111111111111111111111111\n";

const TOOL: &str = "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname -- \"$0\")/../tool.args\"\ncat > \"$(dirname -- \"$0\")/../tool.input\"\nexit \"${TOOL_EXIT:-0}\"\n";

impl Repo {
    fn pre_push(&self) -> PathBuf {
        self.install(&hook_text(), TOOL)
    }

    fn push(&self, args: &[&str], input: &str) -> Run {
        self.push_with(args, input, "0")
    }

    fn push_with(&self, args: &[&str], input: &str, tool_exit: &str) -> Run {
        let hook = self.pre_push();
        let mut command = self.command("bash");
        command.arg(&hook).args(args).env("TOOL_EXIT", tool_exit);
        finished(spawn_with_input(&mut command, input))
    }

    fn launched(&self) -> (String, String) {
        let read = |name: &str| {
            fs::read_to_string(self.path.join(name))
                .unwrap_or_else(|error| panic!("{name}: {error}"))
        };
        (read("tool.args"), read("tool.input"))
    }

    /// `push_under` removes the tool's records, empties the global configuration and names `hooks`
    /// as `core.hooksPath` where `placement` gives. `push_under` then runs the hook with arguments
    /// `origin` and `remote-url` and input `DELETION`.
    fn push_under(&self, hooks: &Path, placement: &Placement<'_>) -> Run {
        Self::forget(&[self.path.join("tool.args"), self.path.join("tool.input")]);
        fs::write(self.path.join("global-config"), "").expect("the configuration is emptied");
        let hooks = hooks.to_str().expect("the path is UTF-8");
        let included = self.path.join("included-config");
        let included = included.to_str().expect("the path is UTF-8");
        let key = match placement {
            Placement::Direct => {
                self.git(&["config", "--global", "core.hooksPath", hooks]);
                return self.push(&["origin", "remote-url"], DELETION);
            }
            Placement::Include => "include.path".to_owned(),
            Placement::IncludeIf(gitdir) => {
                format!("includeIf.gitdir:{}/.path", literal(gitdir))
            }
        };
        self.git(&["config", "--file", included, "core.hooksPath", hooks]);
        self.git(&["config", "--global", &key, included]);
        self.push(&["origin", "remote-url"], DELETION)
    }

    /// The repository's path with each symbolic link resolved, the name Git gives `.git`'s
    /// directory when it tests a `gitdir:` condition.
    fn resolved(&self) -> PathBuf {
        self.path.canonicalize().expect("the repository resolves")
    }

    /// `guarded` checks the tool's recorded arguments and input, the arguments and input echoed
    /// by [`GUARD`], and exit status 37.
    fn guarded(&self, done: &Run, row: &str) {
        assert_eq!(done.code, Some(37), "{row}: {done}");
        assert_eq!(
            done.stdout,
            format!("origin\nremote-url\n{DELETION}"),
            "{row}: {done}"
        );
        assert_eq!(
            self.launched(),
            ("pre-push-checks\norigin\n".to_owned(), DELETION.to_owned()),
            "{row}"
        );
    }
}

const GUARD: &str = "#!/bin/sh\nprintf \"%s\\n\" \"$@\"\ncat\nexit 37\n";

/// Where a row of the guard's case names the hooks directory as `core.hooksPath`.
enum Placement<'a> {
    /// In the global file.
    Direct,
    /// In a file the global file includes.
    Include,
    /// In a file the global file includes under the condition `gitdir:` with this directory and
    /// a final `/`, which matches a repository whose `.git` stands below the directory.
    IncludeIf(&'a Path),
}

/// `literal` writes `path` as a `gitdir:` pattern that matches `path` alone: a backslash stands
/// ahead of each `\`, `[`, `*` and `?`, the characters Git's pattern match reads as its own.
fn literal(path: &Path) -> String {
    let mut pattern = String::new();
    for character in path.to_str().expect("the path is UTF-8").chars() {
        if matches!(character, '\\' | '[' | '*' | '?') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern
}

/// The guard runs with the hook's arguments and input, and the hook ends with its status, where
/// the global `core.hooksPath` stands in the global file, in a file it includes, or in a file it
/// includes for a `gitdir:` condition that names the repository's resolved path. Git tests the
/// condition against the resolved path of `.git` and against the absolute path it builds from
/// `PWD` where `PWD` names the working directory. The hook's shell starts without `PWD`, so for
/// a repository named through a symbolic link both are the resolved path: that condition selects
/// the guard. With the link-name condition, the hook runs the tool and exits 0. The linked
/// repository's directory holds `[`, which [`literal`] escapes in the condition.
#[test]
fn pre_push_preserves_global_guard_arguments_input_and_failure() {
    let repo = Repo::new("pre-push-guard");
    let hooks = repo.install_guard(GUARD);
    let resolved = repo.resolved();
    for (row, placement) in [
        ("direct", Placement::Direct),
        ("include", Placement::Include),
        ("includeIf", Placement::IncludeIf(&resolved)),
    ] {
        let done = repo.push_under(&hooks, &placement);
        repo.guarded(&done, row);
    }

    let Some(repo) = Repo::linked("pre-push-guard-linked") else {
        return;
    };
    let hooks = repo.install_guard(GUARD);
    let resolved = repo.resolved();
    assert_ne!(
        resolved, repo.path,
        "the repository is named through a link"
    );
    let done = repo.push_under(&hooks, &Placement::IncludeIf(&resolved));
    repo.guarded(&done, "the resolved path of a linked repository");
    let done = repo.push_under(&hooks, &Placement::IncludeIf(&repo.path));
    assert_eq!(
        (done.code, done.stdout.as_str()),
        (Some(0), ""),
        "the link's name: {done}"
    );
    assert_eq!(
        repo.launched(),
        ("pre-push-checks\norigin\n".to_owned(), DELETION.to_owned()),
        "the link's name"
    );
}

#[test]
fn pre_push_without_global_hook_path_passes() {
    let repo = Repo::new("pre-push-none");
    let done = repo.push(&[], "");
    assert_eq!(done.code, Some(0), "{done}");
    assert_eq!(
        repo.launched(),
        ("pre-push-checks\n\n".to_owned(), String::new())
    );
}

#[test]
fn pre_push_honors_explicitly_disabled_global_hooks() {
    let repo = Repo::new("pre-push-disabled");
    for value in ["/dev/null", ""] {
        repo.git(&["config", "--global", "core.hooksPath", value]);
        let done = repo.push(&[], "");
        assert_eq!(done.code, Some(0), "{value:?}: {done}");
    }
}

#[test]
fn pre_push_missing_configured_guard_fails() {
    let repo = Repo::new("pre-push-missing");
    let missing = repo.path.join("missing");
    repo.git(&[
        "config",
        "--global",
        "core.hooksPath",
        missing.to_str().expect("the path is UTF-8"),
    ]);
    let done = repo.push(&[], "");
    assert_ne!(done.code, Some(0), "{done}");
}

#[test]
fn pre_push_self_delegation_fails() {
    let repo = Repo::new("pre-push-self");
    let hooks = repo.path.join(".githooks");
    repo.git(&[
        "config",
        "--global",
        "core.hooksPath",
        hooks.to_str().expect("the path is UTF-8"),
    ]);
    let done = repo.push(&[], "");
    assert_eq!(done.code, Some(2), "{done}");
    assert_eq!(
        done.stderr,
        "pre-push: global hook path points back to this hook\n"
    );
}

#[test]
fn pre_push_ends_with_the_tool_s_failing_code_before_the_global_guard() {
    let repo = Repo::new("pre-push-tool-fails");
    let hooks = repo.path.join("shared hooks");
    fs::create_dir(&hooks).expect("the directory is made");
    let guard = hooks.join("pre-push");
    executable(
        &guard,
        "#!/bin/sh\ntouch \"$(dirname -- \"$0\")/guard.ran\"\n",
    );
    repo.git(&[
        "config",
        "--global",
        "core.hooksPath",
        hooks.to_str().expect("the path is UTF-8"),
    ]);
    for code in [1, 2, 120, 127, 143] {
        let done = repo.push_with(&["origin", "remote-url"], DELETION, &code.to_string());
        assert_eq!(done.code, Some(code), "{done}");
        assert!(!hooks.join("guard.ran").exists(), "{code}: the guard ran");
    }
    let done = repo.push(&["origin", "remote-url"], DELETION);
    assert_eq!(done.code, Some(0), "{done}");
    assert!(
        hooks.join("guard.ran").exists(),
        "the guard runs after a passing tool"
    );
}

#[test]
fn a_refused_push_leaves_the_index_and_the_worktree_as_they_were() {
    isolating_git();
    let mut fx = Fixture::new();
    let base = fx.commit(&[
        ("obligations.json", &records()),
        ("test_cases.txt", &cases()),
        ("flagged.txt", "flagged\n"),
        ("scripts/tool.sh", LAUNCHER_STUB),
        (VALIDATOR, &format!("{STUB}# env\n")),
    ]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &base]);
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    for text in ["flagged\nfirst stash\n", "flagged\nsecond stash\n"] {
        fs::write(fx.repo.join("flagged.txt"), text).expect("the file is written");
        fx.git(&["stash", "-q"]);
    }
    let origin = fx.temp.join("origin.git");
    let origin = origin.to_str().expect("the path is UTF-8").to_owned();
    fx.git(&["init", "-q", "--bare", &origin]);
    fx.git(&["remote", "add", "origin", &origin]);
    let hooks = fx.top.join(".githooks");
    let scripts = fx.top.join("scripts");
    for dir in [&hooks, &scripts] {
        fs::create_dir(dir).expect("the directory is made");
    }
    executable(&hooks.join("pre-push"), &hook_text());
    fs::write(scripts.join("tool.sh"), CHECKS_LAUNCHER)
        .expect("the launcher's stand-in is written");
    // The contract check builds the tools, so its first push makes these entries in the checkout; each
    // arm compares the checkout's entries before and after its push.
    for (dir, mode) in [
        ("target", 0o755),
        ("target/tools", 0o755),
        ("target/pre-push.d", 0o700),
    ] {
        DirBuilder::new()
            .mode(mode)
            .create(fx.top.join(dir))
            .expect("the directory is made");
    }
    fx.set("TOOLS_BINARY", BINARY);
    fx.set("TOOLS_TOP", fx.top.clone());
    fx.git(&[
        "config",
        "core.hooksPath",
        hooks.to_str().expect("the path is UTF-8"),
    ]);
    let shared = fx.repo.join("shared hooks");
    fs::create_dir(&shared).expect("the directory is made");
    executable(
        &shared.join("pre-push"),
        "#!/bin/sh\ncat > /dev/null\necho user guard refused >&2\nexit 37\n",
    );
    let staging = fx.repo.join("staging hooks");
    fs::create_dir(&staging).expect("the directory is made");
    executable(
        &staging.join("pre-push"),
        "#!/bin/sh\ncat > /dev/null\ngit add -- untracked.txt\nprintf 'more\\n' >> obligations.json\ngit stash drop -q 'stash@{1}'\n: > planted\n: > \"$STUB_TOP/planted\"\necho user guard refused >&2\nexit 37\n",
    );
    let missing = fx.repo.join("missing");
    let global = fx
        .env
        .iter()
        .find(|(name, _)| name == "GIT_CONFIG_GLOBAL")
        .map(|(_, value)| PathBuf::from(value))
        .expect("the fixture names its user-wide configuration");
    let git = || fx.command("git");
    let plant = || {
        fs::write(&global, "").expect("the user-wide configuration is emptied");
        for file in [fx.repo.join("planted"), fx.top.join("planted")] {
            match fs::remove_file(&file) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                removed => removed.expect("the planted file is removed"),
            }
        }
        fx.clear();
        fx.git(&["reset", "-q", "--hard", &head]);
        split_hunks(&fx.repo, &git, &hunks("# A staged case."));
    };
    let read = || {
        let mut state = index_and_worktree(&fx.repo, &git);
        for (dir, label) in [(&fx.top, "top"), (&fx.bin, "bin")] {
            entries(dir, label, &mut state);
        }
        let user_wide = fs::read(&global).expect("the user-wide configuration reads");
        state.insert("global".to_owned(), user_wide);
        state
    };
    let push = |env: &[(&str, &str)]| {
        let mut command = git();
        command
            .args(["push", "-q", "origin", "HEAD:refs/heads/x"])
            .env("LC_ALL", "C")
            .envs(env.iter().copied());
        finished(spawn_with_input(&mut command, ""))
    };
    type Arm<'a> = (&'a str, Option<&'a Path>, &'a [(&'a str, &'a str)], &'a str);
    let arms: [Arm<'_>; 4] = [
        (
            "the user-wide hook refuses",
            Some(&shared),
            &[],
            "user guard refused",
        ),
        (
            "the path names this hook",
            Some(&hooks),
            &[],
            "pre-push: global hook path points back to this hook",
        ),
        (
            "the hook is missing",
            Some(&missing),
            &[],
            "missing/pre-push: No such file or directory",
        ),
        (
            "a check fails",
            None,
            &[("STUB_CHAOS_VALIDATE_CONTRACT", "3")],
            "pre-push: failed: bash scripts/tool.sh chaos-validate-contract",
        ),
    ];
    let refuse = |arm: &str, user_wide: Option<&Path>, env: &[(&str, &str)], text: &str| {
        plant();
        if let Some(dir) = user_wide {
            let dir = dir.to_str().expect("the path is UTF-8");
            fx.git(&["config", "--global", "core.hooksPath", dir]);
        }
        let before = read();
        planted(&before, arm);
        let done = push(env);
        let after = read();
        assert_eq!(done.code, Some(1), "{arm}: {done}");
        assert!(done.stderr.contains(text), "{arm}: {done}");
        assert_eq!(fx.git(&["--git-dir", &origin, "for-each-ref"]), "", "{arm}");
        assert_eq!(fx.worktrees(), 1, "{arm}");
        assert_eq!(fx.left(), Vec::<PathBuf>::new(), "{arm}");
        let runs = if env.is_empty() { 2 } else { 1 };
        assert_eq!(fx.ran(), vec![CONTRACT_CHECK; runs], "{arm}: {done}");
        assert!(!fx.top.join("target/tools/pre-push.lock").exists(), "{arm}");
        let place = fs::read_to_string(fx.logged(".where")).expect("the check's place reads");
        let place = Path::new(place.lines().next().unwrap_or_default());
        let rows = fx.top.join("target/pre-push.d");
        let physical = fs::canonicalize(&fx.top)
            .expect("the checkout's top resolves")
            .join("target/pre-push.d");
        assert!(
            [&rows, &physical]
                .iter()
                .any(|tmp| place.starts_with(tmp) && place != *tmp),
            "{arm}: {place:?}"
        );
        (before, after)
    };
    for (arm, user_wide, env, text) in arms {
        let (before, after) = refuse(arm, user_wide, env, text);
        unchanged(&before, &after, arm);
    }
    let arm = "the user-wide hook stages a file";
    let (before, after) = refuse(arm, Some(&staging), &[], "user guard refused");
    assert_eq!(
        changed(&before, &after),
        [
            "./obligations.json",
            "./planted",
            "flags",
            "index",
            "staged",
            "stashes",
            "status",
            "top/planted",
            "unstaged"
        ],
        "{arm}: {}",
        shown(&before, &after)
    );
    plant();
    let done = push(&[]);
    assert_eq!(done.code, Some(0), "{done}");
    assert_eq!(
        fx.git(&["--git-dir", &origin, "for-each-ref"]),
        format!("{head} commit\trefs/heads/x")
    );
}

/// A hook that keeps its input in a file it makes under `TMPDIR`, or under `/tmp`, and gives each reader
/// that file. It is the arm of a case in which an entry is made.
const SPOOLING: &str = r#"#!/usr/bin/env bash
set -euo pipefail
refs=$(mktemp "${TMPDIR:-/tmp}/kestrike-pre-push.XXXXXX")
trap 'rm -f "$refs"' EXIT
cat > "$refs"
bash "$(dirname -- "${BASH_SOURCE[0]}")/../scripts/tool.sh" pre-push-checks "${1-}" < "$refs"
status=0
hook_dir=$(git config --global --includes --path --get core.hooksPath) || status=$?
if [ "$status" -eq 1 ]; then
  exit 0
fi
if [ "$status" -ne 0 ]; then
  exit "$status"
fi
case "$hook_dir" in
  ""|/dev/null) exit 0 ;;
esac
if [ "$hook_dir/pre-push" -ef "$0" ]; then
  echo "pre-push: global hook path points back to this hook" >&2
  exit 2
fi
status=0
"$hook_dir/pre-push" "$@" < "$refs" || status=$?
exit "$status"
"#;

/// The launcher's stand-in that lists the directory `TMPDIR` names and its working directory as it starts,
/// before it writes a file. It then writes the two listings to `tool.scratch` and `tool.work` and its
/// standard input to `tool.input` in the repository.
const WATCHER: &str = r#"#!/bin/sh
scratch=$(ls -A "$TMPDIR") || exit 99
work=$(ls -A .) || exit 99
top=$(dirname -- "$0")/..
printf '%s\n' "$scratch" > "$top/tool.scratch" || exit 99
printf '%s\n' "$work" > "$top/tool.work" || exit 99
cat > "$top/tool.input"
"#;

/// The launcher's stand-in that reads no byte of its standard input: it makes `tool.ran` in the
/// repository and exits with the value of `TOOL_EXIT`, or 0.
const DEAF_TOOL: &str =
    "#!/bin/sh\n: > \"$(dirname -- \"$0\")/../tool.ran\"\nexit \"${TOOL_EXIT:-0}\"\n";

/// The launcher's stand-in that starts the program `TOOLS_BINARY` names with `TOOLS_TOP` and its own
/// arguments, on its own standard input.
const LAUNCHER: &str = "#!/bin/sh\nexec \"$TOOLS_BINARY\" \"$TOOLS_TOP\" \"$@\"\n";

/// [`LAUNCHER`] for a repository whose tree holds no port list, which leaves the rule of `no-python`
/// without a verdict: it reads the input of `no-python` to its end and passes, and starts every other
/// tool. The cases of `no_python` hold the hook to the rule.
const CHECKS_LAUNCHER: &str = "#!/bin/sh\nif [ \"$1\" = no-python ]; then cat > /dev/null; exit 0; fi\nexec \"$TOOLS_BINARY\" \"$TOOLS_TOP\" \"$@\"\n";

/// The launcher's stand-in that writes its standard input to `tool.input.<tool>` in the repository, by
/// the tool's name, and then, started as the tool `FAULT_BEHIND` names, makes the file `FAULT_AFTER`
/// names.
const DRAINER: &str = r#"#!/bin/sh
cat > "$(dirname -- "$0")/../tool.input.$1" || exit 99
if [ "$1" = "${FAULT_BEHIND-}" ]; then : > "$FAULT_AFTER"; fi
"#;

/// The shell text by which a stand-in writes a record of its start to the file `$record`: the values of
/// its environment's `refs`, `LC_ALL` and `TMOUT`, each `absent` where the environment lacks it, and
/// `default` or `ignored` for its disposition of SIGPIPE. It reads the disposition from the exit status
/// of `yes` writing into a pipe whose reader has exited: 141 where the signal ends it. The text holds
/// under the shell options `errexit` and `pipefail`, which a reader inherits from the hook where the
/// hook's environment holds `SHELLOPTS`.
const RECORD: &str = r#"pipe=$( { { yes 2>/dev/null || echo "$?" >&3; } | :; } 3>&1 )
if [ "$pipe" = 141 ]; then pipe=default; else pipe=ignored; fi
printf '%s|%s|%s|%s' "${refs-absent}" "${LC_ALL-absent}" "${TMOUT-absent}" "$pipe" > "$record"
"#;

/// `MOVER` stands in for the launcher: `ACT` is the change a case makes while the checks run.
const MOVER: &str =
    "#!/bin/sh\ncat > /dev/null\nif [ \"$1\" = pre-push-checks ]; then eval \"$ACT\"; fi\n";

/// The global hook's stand-in that writes its standard input to `guard.input` beside itself and exits
/// with the value of `GUARD_EXIT`, or 37.
const KEEPER: &str =
    "#!/bin/sh\ncat > \"$(dirname -- \"$0\")/guard.input\"\nexit \"${GUARD_EXIT:-37}\"\n";

/// A startup file that bash reads through `BASH_ENV`. Its trap runs before each command of the hook, in
/// its subshells and command substitutions too. Before the write of the ref lines, where `FAULT` is set
/// and the file `FAULT_AFTER` names stands or the variable is unset, the trap ends the writing process
/// itself with SIGKILL for `kill`, or turns the builtin `printf` off in it for `disable`.
const FAULTS: &str = r#"set -T
trap 'if [[ $BASH_COMMAND == "builtin printf"* && -n ${FAULT-} && ( -z ${FAULT_AFTER-} || -e $FAULT_AFTER ) ]]; then
  case $FAULT in kill) kill -KILL "$BASHPID" ;; disable) enable -n printf ;; esac
fi' DEBUG
"#;

/// An instant in 2001 that a case gives a directory as its modification time: making or removing an
/// entry in the directory moves the time off it.
fn past() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

/// `hook_text` is the text of the checkout's `.githooks/pre-push`.
fn hook_text() -> String {
    fs::read_to_string(top().join(".githooks/pre-push")).expect("the hook reads")
}

/// `names` lists the entries of `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| {
            let name = entry.expect("the directory lists").file_name();
            name.into_string().expect("each entry is named in UTF-8")
        })
        .collect();
    names.sort_unstable();
    names
}

/// `ref_lines` is `count` ref lines of 118 bytes each: two branch names and two object ids.
fn ref_lines(count: usize) -> String {
    (0..count)
        .map(|at| {
            format!(
                "refs/heads/b{at:05} {} refs/heads/b{at:05} {}\n",
                "a".repeat(40),
                "b".repeat(40)
            )
        })
        .collect()
}

/// `past_a_pipe` is ref lines of more bytes than sixteen pages of this host, the capacity a pipe has on
/// Linux unless a process changes it, so a writer of them blocks until its reader reads or exits.
fn past_a_pipe() -> String {
    let answer = Command::new("getconf")
        .arg("PAGESIZE")
        .output()
        .expect("getconf starts");
    let page: usize = String::from_utf8(answer.stdout)
        .expect("getconf writes UTF-8")
        .trim()
        .parse()
        .expect("getconf prints the page size");
    let input = ref_lines(16 * page / 118 + 2);
    assert!(input.len() > 16 * page, "{} bytes", input.len());
    input
}

/// What a case writes to a hook's standard input.
enum Feed<'a> {
    /// The bytes, then the end of the input.
    Whole(&'a [u8]),
    /// The first bytes, a pause, the second bytes, then the end of the input.
    Paused(&'a [u8], Duration, &'a [u8]),
    /// The bytes, with the input held open until the hook has exited.
    Held(&'a [u8]),
}

/// `collect` starts `command` with its three streams piped, feeds its standard input from a thread of
/// its own and reads both output streams on two more, so a hook that reads nothing, or writes more than
/// a pipe holds, leaves the wait for its exit running. It returns the run and the result of the feed's
/// writes. A hook still running at `limit` gets SIGKILL and is reaped, and the call returns an error;
/// so does a call whose three threads still run five seconds after the hook's exit, as they do while a
/// process the hook started holds one of its streams.
fn collect(
    command: &mut Command,
    feed: Feed<'_>,
    limit: Duration,
) -> Result<(Run, io::Result<()>), String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the hook starts");
    let mut input = child.stdin.take().expect("standard input is piped");
    let (first, pause, second, held) = match feed {
        Feed::Whole(bytes) => (bytes.to_vec(), None, Vec::new(), false),
        Feed::Paused(first, pause, second) => (first.to_vec(), Some(pause), second.to_vec(), false),
        Feed::Held(bytes) => (bytes.to_vec(), None, Vec::new(), true),
    };
    let (exited, exit) = mpsc::channel::<()>();
    let feeder = std::thread::spawn(move || {
        let fed = input.write_all(&first).and_then(|()| {
            if let Some(pause) = pause {
                std::thread::sleep(pause);
            }
            input.write_all(&second)
        });
        if held {
            // The receive returns once the sender is dropped, after the hook's exit.
            let _ = exit.recv();
        }
        drop(input);
        fed
    });
    let drain = |mut stream: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).map(|_| bytes)
        })
    };
    let stdout = drain(Box::new(
        child.stdout.take().expect("standard output is piped"),
    ));
    let stderr = drain(Box::new(
        child.stderr.take().expect("standard error is piped"),
    ));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the hook is polled") {
            break Some(status);
        }
        if start.elapsed() >= limit {
            child.kill().expect("the hook is killed");
            child.wait().expect("the hook is reaped");
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    drop(exited);
    let ended = Instant::now();
    while !(feeder.is_finished() && stdout.is_finished() && stderr.is_finished()) {
        if ended.elapsed() >= Duration::from_secs(5) {
            return Err("a process the hook started holds one of its streams".to_owned());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let Some(status) = status else {
        return Err(format!("the hook ran past {limit:?}"));
    };
    let text = |stream: std::thread::JoinHandle<io::Result<Vec<u8>>>| {
        let bytes = stream
            .join()
            .expect("the stream's thread ends")
            .expect("the stream reads");
        String::from_utf8(bytes).expect("the stream is UTF-8")
    };
    let run = Run {
        code: status.code(),
        stdout: text(stdout),
        stderr: text(stderr),
    };
    Ok((run, feeder.join().expect("the feed's thread ends")))
}

/// `fed` is [`collect`] with `input` whole against [`RUN_LIMIT`]. It returns the run alone: a hook that
/// exits before it has read its input fails the feed's write, and the case judges that run by its exit
/// code.
fn fed(command: &mut Command, input: impl AsRef<[u8]>) -> Run {
    match collect(command, Feed::Whole(input.as_ref()), RUN_LIMIT) {
        Ok((run, _)) => run,
        Err(error) => panic!("{error}"),
    }
}

impl Repo {
    /// `install` writes `hook` as `.githooks/pre-push` and `tool` as the stand-in `scripts/tool.sh`, and
    /// returns the hook's path.
    fn install(&self, hook: &str, tool: &str) -> PathBuf {
        let hooks = self.path.join(".githooks");
        let scripts = self.path.join("scripts");
        for dir in [&hooks, &scripts] {
            fs::create_dir_all(dir).expect("the directory is made");
        }
        let path = hooks.join("pre-push");
        fs::write(&path, hook).expect("the hook is written");
        fs::write(scripts.join("tool.sh"), tool).expect("the launcher's stand-in is written");
        path
    }

    /// `hook_with` installs `hook` beside `tool` and prepares `bash .githooks/pre-push origin remote-url`
    /// in the repository.
    fn hook_with(&self, hook: &str, tool: &str) -> Command {
        let path = self.install(hook, tool);
        let mut command = self.command("bash");
        command.arg(path).args(["origin", "remote-url"]);
        command
    }

    fn install_guard(&self, text: &str) -> PathBuf {
        let hooks = self.path.join("shared hooks");
        fs::create_dir(&hooks).expect("the directory is made");
        executable(&hooks.join("pre-push"), text);
        hooks
    }

    /// `guard` writes `text` as the global hook in the directory `shared hooks`, names that directory as
    /// the global `core.hooksPath`, and returns it.
    fn guard(&self, text: &str) -> PathBuf {
        let hooks = self.install_guard(text);
        self.git(&[
            "config",
            "--global",
            "core.hooksPath",
            hooks.to_str().expect("the path is UTF-8"),
        ]);
        hooks
    }

    /// `scratch` makes the empty directory `scratch` of mode 0700 in the repository, with [`past`] as its
    /// modification time, and returns it.
    fn scratch(&self) -> PathBuf {
        let scratch = self.path.join("scratch");
        DirBuilder::new()
            .mode(0o700)
            .create(&scratch)
            .expect("the directory is made");
        age(&scratch);
        scratch
    }

    /// `listed` reads the listing a stand-in wrote to `name` in the repository and returns its entries
    /// that `before` lacks.
    fn listed(&self, name: &str, before: &[String]) -> Vec<String> {
        let text = fs::read_to_string(self.path.join(name))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        text.lines()
            .filter(|entry| !entry.is_empty() && !before.iter().any(|stood| stood == entry))
            .map(str::to_owned)
            .collect()
    }

    /// `forget` removes each of `records` that stands, so a later run's record is that run's own.
    fn forget(records: &[PathBuf]) {
        for record in records {
            match fs::remove_file(record) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => panic!("{}: {error}", record.display()),
            }
        }
    }
}

/// `age` gives the directory `dir` the modification time [`past`].
fn age(dir: &Path) {
    File::open(dir)
        .and_then(|opened| opened.set_modified(past()))
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
}

/// `aged` tells whether the directory `dir` still has the modification time [`past`], which it loses when
/// an entry is made or removed in it.
fn aged(dir: &Path) -> bool {
    let modified = fs::metadata(dir)
        .and_then(|status| status.modified())
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
    modified == past()
}

/// `bytes` reads the file at `path` whole.
fn bytes(path: PathBuf) -> Vec<u8> {
    fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Over a whole push with both readers and ten thousand ref lines, the directory `TMPDIR` names keeps
/// its modification time, so the hook made and removed no entry in it, and it is empty when the launcher
/// starts. The working directory holds the entries it held when the launcher starts, also with `TMPDIR`
/// naming that directory. Under the spooling hook, which differs in its text alone, the listing of
/// `TMPDIR` holds the spool and the directory's time moves.
#[test]
fn pre_push_makes_no_entry_under_tmpdir_or_its_working_directory() {
    let repo = Repo::new("pre-push-no-entry");
    let hooks = repo.guard(KEEPER);
    let scratch = repo.scratch();
    let checked = hook_text();
    let lines = ref_lines(10_000);
    for (hook, spools) in [(SPOOLING, true), (checked.as_str(), false)] {
        age(&scratch);
        let mut command = repo.hook_with(hook, WATCHER);
        command.env("TMPDIR", &scratch);
        let stood = names(&repo.path);
        let done = fed(&mut command, &lines);
        let arm = format!("spools {spools}, TMPDIR the scratch directory: {done}");
        assert_eq!(done.code, Some(37), "{arm}");
        let under_tmpdir = repo.listed("tool.scratch", &[]);
        if spools {
            assert_eq!(under_tmpdir.len(), 1, "{arm}: {under_tmpdir:?}");
            assert!(
                under_tmpdir[0].starts_with("kestrike-pre-push."),
                "{arm}: {under_tmpdir:?}"
            );
        } else {
            assert_eq!(under_tmpdir, Vec::<String>::new(), "{arm}");
        }
        assert_eq!(aged(&scratch), !spools, "{arm}");
        assert_eq!(names(&scratch), Vec::<String>::new(), "{arm}");
        assert_eq!(
            repo.listed("tool.work", &stood),
            Vec::<String>::new(),
            "{arm}"
        );
        assert!(
            bytes(repo.path.join("tool.input")) == lines.as_bytes(),
            "{arm}"
        );
        assert!(
            bytes(hooks.join("guard.input")) == lines.as_bytes(),
            "{arm}"
        );

        let mut command = repo.hook_with(hook, WATCHER);
        command.env("TMPDIR", &repo.path);
        let stood = names(&repo.path);
        let done = fed(&mut command, DELETION);
        let arm = format!("spools {spools}, TMPDIR the working directory: {done}");
        assert_eq!(done.code, Some(37), "{arm}");
        let in_work = repo.listed("tool.work", &stood);
        if spools {
            assert_eq!(in_work.len(), 1, "{arm}: {in_work:?}");
            assert!(
                in_work[0].starts_with("kestrike-pre-push."),
                "{arm}: {in_work:?}"
            );
        } else {
            assert_eq!(in_work, Vec::<String>::new(), "{arm}");
        }
        assert_eq!(
            bytes(repo.path.join("tool.input")),
            DELETION.as_bytes(),
            "{arm}"
        );
    }
}

/// The launcher and the global hook each receive the bytes of the hook's standard input: a final line
/// feed or its absence, an empty input, line feeds alone, and each byte value from 1 to 255, with the
/// characters a shell's word splitting, backslash reading and expansion act on.
#[test]
fn pre_push_gives_the_tool_and_the_global_hook_the_bytes_of_its_input() {
    let repo = Repo::new("pre-push-bytes");
    let hooks = repo.guard(KEEPER);
    let checked = hook_text();
    let every_byte: Vec<u8> = (1..=255).chain(1..=255).collect();
    let rows: [(&str, &[u8]); 8] = [
        ("a final line feed", DELETION.as_bytes()),
        ("no final line feed", DELETION.trim_end().as_bytes()),
        ("an empty input", b""),
        ("one line feed", b"\n"),
        ("line feeds alone", b"\n\n\n"),
        (
            "two lines, the last without its line feed",
            b"a b c d\ne f g h",
        ),
        (
            "blanks, backslashes, a pattern and an expansion",
            b"  \t a\\\nb\\n \\\\ * $HOME `id` %s %% -n -e \r\n \t ",
        ),
        ("each byte from 1 to 255, twice", &every_byte),
    ];
    for (row, input) in rows {
        let mut command = repo.hook_with(&checked, TOOL);
        let done = fed(&mut command, input);
        assert_eq!(done.code, Some(37), "{row}: {done}");
        assert_eq!(
            bytes(repo.path.join("tool.args")),
            b"pre-push-checks\norigin\n",
            "{row}: {done}"
        );
        assert_eq!(
            bytes(repo.path.join("tool.input")),
            input,
            "{row}: the launcher's input"
        );
        assert_eq!(
            bytes(hooks.join("guard.input")),
            input,
            "{row}: the global hook's input"
        );
    }
}

/// Ten thousand ref lines, 1,180,000 bytes, reach the launcher and the global hook unchanged.
#[test]
fn pre_push_gives_both_readers_ten_thousand_ref_lines_unchanged() {
    let repo = Repo::new("pre-push-ten-thousand");
    let hooks = repo.guard(KEEPER);
    let input = ref_lines(10_000);
    assert_eq!(input.len(), 1_180_000);
    let mut command = repo.hook_with(&hook_text(), TOOL);
    let done = fed(&mut command, &input);
    assert_eq!(done.code, Some(37), "{done}");
    assert!(
        bytes(repo.path.join("tool.input")) == input.as_bytes(),
        "the launcher's input differs"
    );
    assert!(
        bytes(hooks.join("guard.input")) == input.as_bytes(),
        "the global hook's input differs"
    );
}

/// An input that holds a NUL byte ends the hook with exit 2 and one sentence, and neither the launcher
/// nor the global hook starts. On the same lines without the byte both start.
#[test]
fn pre_push_refuses_an_input_that_holds_a_nul_byte_before_the_tool_starts() {
    let repo = Repo::new("pre-push-nul");
    let hooks = repo.guard(KEEPER);
    let checked = hook_text();
    let rows: [&[u8]; 4] = [
        b"\0",
        b"\0a b c d\n",
        b"a b c d\n\0",
        b"a b c d\ne f\0g h\ni j k l\n",
    ];
    for input in rows {
        let mut command = repo.hook_with(&checked, TOOL);
        let done = fed(&mut command, input);
        assert_eq!(done.code, Some(2), "{input:?}: {done}");
        assert_eq!(
            done.stderr, "pre-push: standard input holds a NUL byte\n",
            "{input:?}: {done}"
        );
        assert_eq!(done.stdout, "", "{input:?}: {done}");
        assert!(
            !repo.path.join("tool.args").exists(),
            "{input:?}: the launcher started"
        );
        assert!(
            !hooks.join("guard.input").exists(),
            "{input:?}: the global hook started"
        );
    }
    let mut command = repo.hook_with(&checked, TOOL);
    let done = fed(&mut command, "a b c d\ne fg h\ni j k l\n");
    assert_eq!(done.code, Some(37), "{done}");
    assert!(
        repo.path.join("tool.args").exists(),
        "the launcher starts on the lines without the NUL byte"
    );
    assert!(
        hooks.join("guard.input").exists(),
        "the global hook starts on the lines without the NUL byte"
    );
}

/// The global hook's stand-in that reads no byte of its standard input: it makes `guard.ran` beside
/// itself, writes the record of its start to `guard.environment` there, and exits with the value of
/// `GUARD_EXIT`, or 0.
fn deaf_guard() -> String {
    format!(
        "#!/bin/sh\nhere=$(dirname -- \"$0\")\n: > \"$here/guard.ran\"\nrecord=$here/guard.environment\n{RECORD}exit \"${{GUARD_EXIT:-0}}\"\n"
    )
}

/// The launcher's stand-in that writes the record of its start to `tool.environment` in the repository
/// and reads no byte of its standard input.
fn namer() -> String {
    format!("#!/bin/sh\nrecord=$(dirname -- \"$0\")/../tool.environment\n{RECORD}")
}

impl Repo {
    /// `entered` prepares the hook at `hook` as `bash HOOK origin remote-url`, started through a shell
    /// that first ignores SIGPIPE where `ignored` is set.
    fn entered(&self, hook: &Path, ignored: bool) -> Command {
        let mut command = if ignored {
            let mut command = self.command("sh");
            command.args(["-c", r#"trap '' PIPE; exec bash "$@""#, "sh"]);
            command
        } else {
            self.command("bash")
        };
        command.arg(hook).args(["origin", "remote-url"]);
        command
    }
}

/// A reader that exits before it reads its standard input decides the hook's exit code with its own:
/// the launcher's 2 ends the hook with 2 and the global hook does not start, a launcher and a global
/// hook that exit 0 end it with 0, and the global hook's 37 ends it with 37. The hook writes no line of
/// its own to standard error. Each row runs on one ref line and on more lines than a pipe holds, which
/// a writer cannot finish before the reader exits; with SIGPIPE at its default and ignored when the
/// hook starts; and in the hook's own locale and in a French one where this host's bash takes it, in
/// which a bash that reports a broken pipe words the report in French.
#[test]
fn pre_push_ends_with_the_exit_code_of_a_reader_that_reads_no_input() {
    let repo = Repo::new("pre-push-deaf");
    let hooks = repo.guard(&deaf_guard());
    let checked = hook_text();
    let lines = past_a_pipe();
    let french = Some("fr_FR.UTF-8").filter(|name| multibyte(&repo, name));
    let mut locales = vec![None];
    locales.extend(french.map(Some));
    for (locale, ignored) in locales
        .into_iter()
        .flat_map(|locale| [(locale, false), (locale, true)])
    {
        for input in [DELETION, lines.as_str()] {
            for (tool_exit, guard_exit, code, guarded) in [
                ("2", "0", 2, false),
                ("0", "0", 0, true),
                ("0", "37", 37, true),
            ] {
                Repo::forget(&[repo.path.join("tool.ran"), hooks.join("guard.ran")]);
                let hook = repo.install(&checked, DEAF_TOOL);
                let mut command = repo.entered(&hook, ignored);
                command
                    .env("TOOL_EXIT", tool_exit)
                    .env("GUARD_EXIT", guard_exit);
                if let Some(locale) = locale {
                    command.env("LC_ALL", locale);
                }
                let done = fed(&mut command, input);
                let row = format!(
                    "locale {locale:?}, SIGPIPE ignored {ignored}, {} bytes, launcher {tool_exit}, global hook {guard_exit}: {done}",
                    input.len()
                );
                assert_eq!(done.code, Some(code), "{row}");
                assert_eq!(done.stderr, "", "{row}");
                assert!(repo.path.join("tool.ran").exists(), "{row}");
                assert_eq!(hooks.join("guard.ran").exists(), guarded, "{row}");
            }
        }
    }
}

/// A standard input that cannot be read, a directory here, ends the hook with exit 1, and neither the
/// launcher nor the global hook starts, also where the hook's environment holds a variable `refs`. With
/// `/dev/null` in its place both start.
#[test]
fn pre_push_ends_with_exit_1_before_the_tool_starts_when_its_input_cannot_be_read() {
    let repo = Repo::new("pre-push-unreadable");
    let hooks = repo.guard(&deaf_guard());
    let checked = hook_text();
    let mut command = repo.hook_with(&checked, TOOL);
    let directory = File::open(&repo.path).expect("the directory opens");
    let done = run(command
        .env("refs", "inherited")
        .stdin(Stdio::from(directory)));
    assert_eq!(done.code, Some(1), "{done}");
    assert!(
        done.stderr
            .ends_with("pre-push: standard input could not be read to its end\n"),
        "{done}"
    );
    assert!(
        !repo.path.join("tool.args").exists(),
        "the launcher started"
    );
    assert!(!hooks.join("guard.ran").exists(), "the global hook started");
    let mut command = repo.hook_with(&checked, TOOL);
    let done = run(command.stdin(Stdio::null()));
    assert_eq!(done.code, Some(0), "{done}");
    assert!(
        repo.path.join("tool.args").exists(),
        "the launcher starts on an empty input"
    );
    assert!(
        hooks.join("guard.ran").exists(),
        "the global hook starts on an empty input"
    );
}

/// Each reader starts in the hook's environment less a variable `refs`, and with the hook's own
/// disposition of SIGPIPE: the ref lines stay in the hook's shell, and the locale and the time limit of
/// the hook's read and the writer's ignored SIGPIPE reach neither reader. The rows give the hook an
/// `LC_ALL` and a `TMOUT` of its own and none, the shell option `allexport`, and SIGPIPE ignored. A
/// reader that reports the default disposition shows that the hook started with it, since a shell
/// cannot restore a signal that it started with ignored.
#[test]
fn pre_push_starts_its_readers_in_its_own_environment_less_the_ref_lines() {
    let repo = Repo::new("pre-push-environment");
    let hooks = repo.guard(&deaf_guard());
    let checked = hook_text();
    let read = |path: PathBuf| String::from_utf8(bytes(path)).expect("the record is UTF-8");
    for (given, allexport, ignored, expected) in [
        (true, false, false, "absent|POSIX|7|default"),
        (false, false, false, "absent|absent|absent|default"),
        (false, true, false, "absent|absent|absent|default"),
        (false, false, true, "absent|absent|absent|ignored"),
    ] {
        let hook = repo.install(&checked, &namer());
        let mut command = repo.entered(&hook, ignored);
        command.env("refs", "inherited");
        if given {
            command.env("LC_ALL", "POSIX").env("TMOUT", "7");
        } else {
            command.env_remove("LC_ALL").env_remove("TMOUT");
        }
        if allexport {
            command.env("SHELLOPTS", "allexport");
        }
        let done = fed(&mut command, DELETION);
        let row = format!("allexport {allexport}, SIGPIPE ignored {ignored}: {done}");
        assert_eq!(done.code, Some(0), "{row}");
        assert_eq!(read(repo.path.join("tool.environment")), expected, "{row}");
        assert_eq!(read(hooks.join("guard.environment")), expected, "{row}");
    }
}

/// Under the shell option `allexport` the hook starts both readers on ref lines of 141,600 bytes, more
/// than Linux takes in one string of an environment, and each reader gets every byte.
#[test]
fn pre_push_starts_its_readers_on_long_ref_lines_under_allexport() {
    let repo = Repo::new("pre-push-allexport");
    let hooks = repo.guard(KEEPER);
    let input = ref_lines(1_200);
    assert!(input.len() > 131_072);
    let mut command = repo.hook_with(&hook_text(), TOOL);
    command.env("SHELLOPTS", "allexport");
    let done = fed(&mut command, &input);
    assert_eq!(done.code, Some(37), "{done}");
    assert!(
        bytes(repo.path.join("tool.input")) == input.as_bytes(),
        "the launcher's input differs"
    );
    assert!(
        bytes(hooks.join("guard.input")) == input.as_bytes(),
        "the global hook's input differs"
    );
}

/// The built tool's refusal of a malformed ref line passes through the hook: exit 2 with the tool's
/// sentence, the global hook does not start, and the directory `TMPDIR` names keeps its modification
/// time, so no entry was made or removed in it during the run. On an empty input the same arrangement
/// exits 0 and the global hook starts.
#[test]
fn pre_push_ends_with_the_built_tool_s_refusal_before_the_global_hook() {
    probed_root();
    let repo = Repo::new("pre-push-refusal");
    let hooks = repo.guard(&deaf_guard());
    let scratch = repo.scratch();
    let checked = hook_text();
    for (input, code, stderr, guarded) in [
        (
            "ref-update\n",
            2,
            "no-python: malformed ref line: 'ref-update'\n",
            false,
        ),
        ("", 0, "", true),
    ] {
        let mut command = repo.hook_with(&checked, LAUNCHER);
        command
            .env("TOOLS_BINARY", BINARY)
            .env("TOOLS_TOP", top())
            .env("TMPDIR", &scratch);
        let done = fed(&mut command, input);
        assert_eq!(done.code, Some(code), "{input:?}: {done}");
        assert_eq!(done.stderr, stderr, "{input:?}: {done}");
        assert_eq!(
            hooks.join("guard.ran").exists(),
            guarded,
            "{input:?}: {done}"
        );
        assert!(aged(&scratch), "{input:?}: an entry was made under TMPDIR");
        assert_eq!(names(&scratch), Vec::<String>::new(), "{input:?}");
    }
}

/// `multibyte` tells whether the `bash` the cases start counts a character of two bytes as one under the
/// locale `name`, which it does where the host has that locale and it is a multibyte one.
fn multibyte(repo: &Repo, name: &str) -> bool {
    let done = run(repo
        .command("bash")
        .args(["-c", r#"letter=$'\xc3\xa9'; printf '%s' "${#letter}""#])
        .env("LC_ALL", name));
    assert_eq!(done.code, Some(0), "{name}: {done}");
    done.stdout == "1"
}

/// The hook reads its input byte by byte under a UTF-8 locale. A byte that starts a character of several
/// bytes, followed by U+0001, reaches both readers with the bytes around it, and the same byte followed
/// by a NUL byte is refused as every NUL byte is. The case runs under each of `C.UTF-8` and `en_US.UTF-8`
/// that this host's bash takes as a multibyte locale, and fails on a host that has neither.
#[test]
fn pre_push_reads_each_byte_of_its_input_under_a_multibyte_locale() {
    let repo = Repo::new("pre-push-locale");
    let hooks = repo.guard(KEEPER);
    let checked = hook_text();
    let locales: Vec<&str> = ["C.UTF-8", "en_US.UTF-8"]
        .into_iter()
        .filter(|name| multibyte(&repo, name))
        .collect();
    assert!(
        !locales.is_empty(),
        "bash takes neither C.UTF-8 nor en_US.UTF-8 as a multibyte locale on this host"
    );
    for locale in locales {
        let input: &[u8] = b"a\x01b \xc3\x01 \xe2\x82\x01c d\n\xf0\x9f\x01\x7f\n";
        let mut command = repo.hook_with(&checked, TOOL);
        command.env("LC_ALL", locale);
        let done = fed(&mut command, input);
        assert_eq!(done.code, Some(37), "{locale}: {done}");
        assert_eq!(
            bytes(repo.path.join("tool.input")),
            input,
            "{locale}: the launcher's input"
        );
        assert_eq!(
            bytes(hooks.join("guard.input")),
            input,
            "{locale}: the global hook's input"
        );
        Repo::forget(&[repo.path.join("tool.args"), repo.path.join("tool.input")]);
        let mut command = repo.hook_with(&checked, TOOL);
        command.env("LC_ALL", locale);
        let done = fed(&mut command, b"a b \xc3\0c d\ne f g h\n");
        assert_eq!(done.code, Some(2), "{locale}: {done}");
        assert_eq!(
            done.stderr, "pre-push: standard input holds a NUL byte\n",
            "{locale}: {done}"
        );
        assert!(
            !repo.path.join("tool.args").exists(),
            "{locale}: the launcher started"
        );
    }
}

/// A `TMOUT` of one second sets no time limit on the hook's read, whether the hook's environment holds
/// it or a startup file makes it readonly: an input whose last line arrives two and a half seconds after
/// the rest reaches both readers whole. The first part is more than a pipe holds, so its write returns
/// once the hook's read has started. The hook's text without its own limit is the arm where the
/// environment's limit ends the read: that hook exits 1 with the sentence of an input not read to its
/// end and starts no launcher, so a part of the input passes to no reader.
#[test]
fn pre_push_reads_past_a_time_limit_of_its_environment_and_passes_on_no_partial_input() {
    let repo = Repo::new("pre-push-time-limit");
    let hooks = repo.guard(KEEPER);
    let checked = hook_text();
    let first = past_a_pipe();
    let second = b"e f g h\n";
    let whole = [first.as_bytes(), &second[..]].concat();
    let startup = repo.path.join("limit.env");
    fs::write(&startup, "readonly TMOUT=1\n").expect("the startup file is written");
    for readonly in [false, true] {
        Repo::forget(&[repo.path.join("tool.input"), hooks.join("guard.input")]);
        let mut command = repo.hook_with(&checked, TOOL);
        if readonly {
            command.env_remove("TMOUT").env("BASH_ENV", &startup);
        } else {
            command.env("TMOUT", "1");
        }
        let feed = Feed::Paused(first.as_bytes(), Duration::from_millis(2500), second);
        let (done, written) =
            collect(&mut command, feed, RUN_LIMIT).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(done.code, Some(37), "readonly {readonly}: {done}");
        assert!(written.is_ok(), "readonly {readonly}: {written:?}: {done}");
        assert!(
            bytes(repo.path.join("tool.input")) == whole,
            "readonly {readonly}: the launcher's input differs"
        );
        assert!(
            bytes(hooks.join("guard.input")) == whole,
            "readonly {readonly}: the global hook's input differs"
        );
    }
    Repo::forget(&[repo.path.join("tool.args"), repo.path.join("tool.input")]);

    let limited = checked.replace("limit=(-t 1000000000)", "limit=()");
    assert_ne!(
        limited, checked,
        "the hook's text holds `limit=(-t 1000000000)`"
    );
    let mut command = repo.hook_with(&limited, TOOL);
    command.env("TMOUT", "1");
    let (done, _) = collect(&mut command, Feed::Held(b"a b c d\n"), RUN_LIMIT)
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(done.code, Some(1), "{done}");
    assert_eq!(
        done.stderr, "pre-push: standard input could not be read to its end\n",
        "{done}"
    );
    assert!(
        !repo.path.join("tool.args").exists(),
        "the launcher started on a part of the input"
    );
}

/// A writer of the ref lines that fails otherwise than on a broken pipe fails the push, though its
/// reader reads to the end of its input and exits 0. The startup file's trap ends the writer with
/// SIGKILL, for exit 137, or turns its `printf` off, for exit 1 with the hook's sentence. It acts on
/// the writer of the first tool, `no-python`, or, once the tool the row names has read its input
/// whole, on the writer of the next reader: `pre-push-checks` behind `no-python`, and the global hook
/// behind `pre-push-checks`. The reader of a failed writer gets no byte, and no later reader starts.
/// With no fault named the same arrangement exits 0 with every byte at the three readers.
#[test]
fn pre_push_fails_when_the_writer_of_the_ref_lines_fails_and_its_reader_exits_0() {
    let repo = Repo::new("pre-push-writer");
    let hooks = repo.guard(KEEPER);
    let checked = hook_text();
    let input = ref_lines(3);
    let startup = repo.path.join("faults.env");
    fs::write(&startup, FAULTS).expect("the startup file is written");
    let marker = repo.path.join("launcher.read");
    let readers = [
        repo.path.join("tool.input.no-python"),
        repo.path.join("tool.input.pre-push-checks"),
        hooks.join("guard.input"),
    ];
    let whole = Some(input.clone().into_bytes());
    let (none, unstarted) = (Some(Vec::new()), None);
    for (fault, behind, code, read) in [
        (Some("kill"), None, 137, [&none, &unstarted, &unstarted]),
        (
            Some("kill"),
            Some("no-python"),
            137,
            [&whole, &none, &unstarted],
        ),
        (
            Some("kill"),
            Some("pre-push-checks"),
            137,
            [&whole, &whole, &none],
        ),
        (Some("disable"), None, 1, [&none, &unstarted, &unstarted]),
        (
            Some("disable"),
            Some("no-python"),
            1,
            [&whole, &none, &unstarted],
        ),
        (
            Some("disable"),
            Some("pre-push-checks"),
            1,
            [&whole, &whole, &none],
        ),
        (None, None, 0, [&whole, &whole, &whole]),
    ] {
        let mut forgotten = readers.to_vec();
        forgotten.push(marker.clone());
        Repo::forget(&forgotten);
        let mut command = repo.hook_with(&checked, DRAINER);
        command.env("BASH_ENV", &startup).env("GUARD_EXIT", "0");
        if let Some(fault) = fault {
            command.env("FAULT", fault);
        }
        if let Some(behind) = behind {
            command
                .env("FAULT_AFTER", &marker)
                .env("FAULT_BEHIND", behind);
        }
        let done = fed(&mut command, &input);
        let row = format!("fault {fault:?}, behind the reader {behind:?}: {done}");
        assert_eq!(done.code, Some(code), "{row}");
        if fault == Some("disable") {
            assert!(
                done.stderr
                    .contains("pre-push: the ref lines could not be written: "),
                "{row}"
            );
        }
        for (reader, read) in readers.iter().zip(read) {
            assert_eq!(&fs::read(reader).ok(), read, "{row}: {reader:?}");
        }
    }
}

/// With the shell option `xtrace` in the hook's environment, a ref name of the input stands in neither
/// output stream of the hook, and both readers get the lines. The hook's text without its `set +x` is
/// the arm where the trace holds the name. The trace also shows the read's own words: with no `TMOUT`
/// in the environment the read has no time limit, and with one it has the hook's.
#[test]
fn pre_push_keeps_the_ref_lines_out_of_a_trace_of_the_hook() {
    let repo = Repo::new("pre-push-trace");
    let hooks = repo.guard(KEEPER);
    let checked = hook_text();
    let traced = checked.replace("  set +x\n", "");
    assert_ne!(traced, checked, "the hook's text holds `set +x`");
    let name = "refs/heads/a-name-of-this-case";
    let input = format!("{name} {} {name} {}\n", "a".repeat(40), "b".repeat(40));
    for (hook, shown, limit) in [
        (traced.as_str(), true, None),
        (checked.as_str(), false, None),
        (checked.as_str(), false, Some("7")),
    ] {
        let mut command = repo.hook_with(hook, TOOL);
        command.env("SHELLOPTS", "xtrace").env_remove("TMOUT");
        let read = match limit {
            Some(limit) => {
                command.env("TMOUT", limit);
                "+ read -r -d '' -t 1000000000 refs\n"
            }
            None => "+ read -r -d '' refs\n",
        };
        let done = fed(&mut command, &input);
        assert_eq!(done.code, Some(37), "{done}");
        assert!(done.stderr.contains("+ send"), "the hook is traced: {done}");
        assert!(done.stderr.contains(read), "TMOUT {limit:?}: {done}");
        assert_eq!(done.stderr.contains(name), shown, "{done}");
        assert!(!done.stdout.contains(name), "{done}");
        assert_eq!(bytes(repo.path.join("tool.input")), input.as_bytes());
        assert_eq!(bytes(hooks.join("guard.input")), input.as_bytes());
    }
}

/// A hook that reads no byte of an input larger than a pipe holds ends the case at the time limit:
/// [`collect`] returns its error within seconds of a one-second limit, with the hook ended.
#[test]
fn a_hook_that_reads_nothing_ends_its_case_at_the_time_limit() {
    let repo = Repo::new("pre-push-stuck");
    let mut command = repo.hook_with("exec sleep 600\n", TOOL);
    let input = past_a_pipe();
    let start = Instant::now();
    let outcome = collect(
        &mut command,
        Feed::Whole(input.as_bytes()),
        Duration::from_secs(1),
    );
    let took = start.elapsed();
    match outcome {
        Err(error) => assert_eq!(error, "the hook ran past 1s"),
        Ok((done, _)) => panic!("the hook ended: {done}"),
    }
    assert!(took < Duration::from_secs(30), "the case took {took:?}");
}

/// The launcher's stand-in of the scratch case: it writes the listing of the directory `TMPDIR` names to
/// `tool.scratch` in the repository as it starts, then starts the program `TOOLS_BINARY` names with
/// `TOOLS_TOP` and its own arguments, on its own standard input.
const SCRATCH_TOOL: &str = r#"#!/bin/sh
top=$(dirname -- "$0")/..
ls -A "$TMPDIR" > "$top/tool.scratch" || exit 99
exec "$TOOLS_BINARY" "$TOOLS_TOP" "$@"
"#;

/// With `TMPDIR` a directory that every user can write and that has no sticky bit, the built tool's
/// refusal of that directory ends the push through the hook: exit 2 with the tool's sentence, and the
/// global hook does not start. The same directory with the sticky bit passes and the global hook starts.
/// In both arms the directory is empty when the tool starts and keeps its modification time over the
/// push, so the hook made no entry in it.
#[test]
fn pre_push_ends_with_the_tool_s_refusal_of_a_scratch_directory_others_can_write() {
    probed_root();
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new("pre-push-scratch");
    let hooks = repo.guard(&deaf_guard());
    let scratch = repo.scratch();
    let checked = hook_text();
    let refusal = format!(
        "pre-push: the scratch directory {} is writable by its group or by other users and has no sticky \
         bit; set TMPDIR to a directory that you own and only you can write\n",
        scratch.display()
    );
    for (mode, code, stderr, guarded) in
        [(0o777, 2, refusal.as_str(), false), (0o1777, 0, "", true)]
    {
        fs::set_permissions(&scratch, fs::Permissions::from_mode(mode)).expect("the mode is set");
        age(&scratch);
        Repo::forget(&[hooks.join("guard.ran")]);
        let mut command = repo.hook_with(&checked, SCRATCH_TOOL);
        command
            .env("TOOLS_BINARY", BINARY)
            .env("TOOLS_TOP", &repo.path)
            .env("TMPDIR", &scratch);
        let done = fed(&mut command, DELETION);
        assert_eq!(done.code, Some(code), "{mode:o}: {done}");
        assert_eq!(done.stderr, stderr, "{mode:o}: {done}");
        assert_eq!(
            hooks.join("guard.ran").exists(),
            guarded,
            "{mode:o}: {done}"
        );
        assert_eq!(
            repo.listed("tool.scratch", &[]),
            Vec::<String>::new(),
            "{mode:o}: an entry stands under TMPDIR when the tool starts"
        );
        assert!(aged(&scratch), "{mode:o}: an entry was made under TMPDIR");
        assert_eq!(names(&scratch), Vec::<String>::new(), "{mode:o}");
    }
}

#[test]
fn a_source_that_names_another_object_at_the_hook_s_end_fails_the_push() {
    let repo = Repo::new("pre-push-moved");
    let id = |name: &str| {
        let done = run(repo.command("git").args(["rev-parse", name]));
        assert_eq!(done.code, Some(0), "{name}: {done}");
        done.stdout.trim_end().to_owned()
    };
    for name in ["first commit", "second commit"] {
        let mut git = repo.authored();
        let commit = crate::git_support::unmaintained(&mut git);
        let done = run(commit.args(["commit", "-q", "--allow-empty", "--no-verify", "-m", name]));
        assert_eq!(done.code, Some(0), "{name}: {done}");
    }
    let (first, second) = (id("HEAD~1"), id("HEAD"));
    let zero = "0".repeat(40);
    let line = |source: &str, object: &str| format!("{source} {object} refs/heads/x {zero}\n");
    let tag = run(repo.authored().args(["tag", "-a", "-m", "t", "v1", &first]));
    assert_eq!(tag.code, Some(0), "{tag}");
    let named = line("refs/heads/x", &first);
    let tagged = line("refs/tags/v1", &id("v1"));
    let moves = format!("git update-ref refs/heads/x {second}");
    let moved = format!(
        "pre-push: refs/heads/x named {first} as the hook began and names {second} at its end; push again\n"
    );
    let rows = [
        ("nothing moves", named.clone(), "", "", String::new()),
        (
            "a branch moves",
            named.clone(),
            moves.as_str(),
            "",
            moved.clone(),
        ),
        (
            "the second line's branch moves",
            format!("{tagged}{named}"),
            &moves,
            "",
            moved.clone(),
        ),
        (
            "the user-wide hook moves the branch",
            named.clone(),
            "",
            &moves,
            moved,
        ),
        (
            "the push names a commit's id",
            line(&first, &first),
            &moves,
            "",
            String::new(),
        ),
        (
            "the line deletes",
            DELETION.to_owned(),
            &moves,
            "",
            String::new(),
        ),
        (
            "a search with a space finds its commit",
            line(":/first commit", &first),
            "",
            "",
            String::new(),
        ),
    ];
    let hooks = repo.install_guard("#!/bin/sh\ncat > /dev/null\neval \"$GUARD_ACT\"\n");
    for (row, input, act, guard_act, stderr) in rows {
        for global in ["", hooks.to_str().expect("the path is UTF-8")] {
            if global.is_empty() && !guard_act.is_empty() {
                continue;
            }
            repo.git(&["config", "--global", "core.hooksPath", global]);
            repo.git(&["update-ref", "refs/heads/x", &first]);
            let mut command = repo.hook_with(&hook_text(), MOVER);
            command.env("ACT", act).env("GUARD_ACT", guard_act);
            let done = fed(&mut command, &input);
            assert_eq!(done.stderr, stderr, "{row}: {done}");
            assert_eq!(
                done.code,
                Some(i32::from(!stderr.is_empty())),
                "{row}: {done}"
            );
        }
    }
}
