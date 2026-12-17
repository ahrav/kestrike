//! The cases exercise [`sources`] against a scratch Git repository.

#[cfg(target_os = "linux")]
use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use super::sources::{head, sources_within};
use super::{BUILT, MODELS, WRITER, sources};
use crate::environ::{self, Environ};
use crate::genmc::refusal::{Code, Error};
use crate::git::{REPOSITORY_VARIABLES, git_spawned};
use crate::kani::{COMPILED, MANIFESTS};
use crate::measurement_frame::test_support::shell_word;
use crate::paths::tests::Scratch;
use crate::process::{self, Interrupt};
use crate::red_green::evidence::tests::mkfifo;
#[cfg(target_os = "linux")]
use crate::red_green::evidence::tests::{Lease, write_leased};

const GIT_LIMIT: Duration = Duration::from_secs(30);

/// Rust sources under `COMPILED` embed these files with `include_str!` or `include_bytes!`.
const EMBEDDED: [&str; 6] = [
    "scripts/hardware-profiles.json",
    "scripts/recovery-package-lines.json",
    "scripts/test-inventory.json",
    "verification/obligations.json",
    "verification/pairs/model.pict",
    "verification/pairs/rows.tsv",
];

const COMMITTER: [&str; 8] = [
    "-c",
    "user.name=case",
    "-c",
    "user.email=case@example.invalid",
    "-c",
    "commit.gpgsign=false",
    "-c",
    "core.hooksPath=",
];

const FILES: [&str; 17] = [
    "Cargo.toml",
    "crates/kestrike/src/lib.rs",
    "crates/spdk-sys/src/lib.rs",
    "crates/kestrike-tools/src/lib.rs",
    "crates/kept-threads/src/lib.rs",
    "crates/unit-test-attribute/src/lib.rs",
    "scripts/tool.sh",
    "Cargo.lock",
    ".cargo/config.toml",
    ".github/workflows/agent-checks.yml",
    "scripts/hardware-profiles.json",
    "scripts/recovery-package-lines.json",
    "scripts/test-inventory.json",
    "verification/obligations.json",
    "verification/pairs/model.pict",
    "verification/pairs/rows.tsv",
    "quint/session.qnt",
];

pub(super) struct Checkout {
    pub(super) top: PathBuf,
    pub(super) environ: Environ,
    scratch: Scratch,
}

fn ran(top: &Path, environ: &Environ, lead: &[&str], words: &[&str]) -> std::process::Output {
    let child = git_spawned(environ, |git| {
        git.args(lead)
            .arg("-C")
            .arg(top)
            .args(words)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("git starts");
    process::captured_within(child, GIT_LIMIT, &Interrupt::new())
        .expect("no signal is recorded")
        .expect("the capture ends")
        .expect("git ends within the bound")
}

impl Checkout {
    pub(super) fn git(&self, words: &[&str]) -> String {
        let output = ran(&self.top, &self.environ, &COMMITTER, words);
        assert!(
            output.status.success(),
            "git {words:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git prints UTF-8")
            .trim()
            .to_owned()
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.top.join(path);
        let parent = path.parent().expect("a file has a parent");
        fs::create_dir_all(parent).expect("the parent is made");
        fs::write(&path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }

    pub(super) fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    fn checked(&self, revision: &str) -> Result<(), Error> {
        sources(&self.top, OsStr::new(revision), &self.environ)
    }
}

fn host_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    std::env::split_paths(&path)
        .map(|entry| entry.join("git"))
        .find(|git| {
            fs::metadata(git)
                .is_ok_and(|status| status.is_file() && status.permissions().mode() & 0o111 != 0)
        })
        .expect("the host's PATH holds git")
}

pub(super) fn unborn() -> Checkout {
    initialized(&[])
}

fn initialized(options: &[&str]) -> Checkout {
    let scratch = Scratch::new("sources");
    let top = scratch.0.join("top");
    DirBuilder::new()
        .mode(0o700)
        .create(&top)
        .expect("the top is made");
    let mut path = OsString::from(host_git().parent().expect("git has a directory"));
    path.push(":/usr/bin:/bin");
    let environ: Environ = vec![
        ("PATH".into(), path),
        ("HOME".into(), scratch.0.clone().into()),
        ("GIT_CEILING_DIRECTORIES".into(), scratch.0.clone().into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
    ];
    let checkout = Checkout {
        top,
        environ,
        scratch,
    };
    checkout.git(&[&["init", "--quiet", "--template="][..], options].concat());
    checkout
}

pub(super) fn committed() -> Checkout {
    committed_in(unborn())
}

fn committed_in(checkout: Checkout) -> Checkout {
    for file in FILES {
        checkout.write(file, "one\n");
    }
    checkout.git(&[&["add", "--"][..], &FILES[..]].concat());
    checkout.git(&["commit", "--quiet", "-m", "one"]);
    checkout
}

impl Checkout {
    pub(super) fn stand_in(&mut self, word: &str, body: &str) {
        let bin = self.scratch.0.join("bin");
        DirBuilder::new()
            .mode(0o700)
            .create(&bin)
            .expect("the stand-in's directory is made");
        let script = format!(
            "#!/bin/sh\ncase \" $* \" in *\" {word} \"*) {body} ;; esac\nexec {} \"$@\"\n",
            shell_word(host_git())
        );
        crate::stand_in::executable_private(&bin.join("git"), &script);
        let mut path = OsString::from(bin);
        path.push(":/usr/bin:/bin");
        environ::set(&mut self.environ, "PATH", path);
    }
}

fn refusal(result: Result<(), Error>) -> String {
    match result {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.code(), Code::ToolFailure, "{refusal}");
            refusal.reason().to_owned()
        }
        other => panic!("{other:?} is no refusal"),
    }
}

fn differs(entry: &str) -> String {
    format!("the sources the Quint lane builds differ from the commit: {entry}")
}

#[test]
fn a_clean_checkout_at_the_commit_read_passes_with_files_outside_the_built_paths() {
    let checkout = committed();
    let head = checkout.head();
    checkout.checked(&head).expect("the commit's files pass");
    for outside in [
        "crates/campaign-supervisor/src/extra.rs",
        ".cargo/mutants.toml",
        ".github/workflows/extra.yml",
    ] {
        checkout.write(outside, "\n");
    }
    checkout
        .checked(&head)
        .expect("a file outside the built paths passes");
    unborn()
        .checked("")
        .expect("an unborn HEAD passes an empty revision");
}

#[test]
fn an_untracked_file_under_each_built_path_is_refused_by_its_status_entry() {
    for file in FILES {
        let checkout = unborn();
        checkout.write(file, "\n");
        assert_eq!(
            refusal(checkout.checked("")),
            differs(&format!("?? {file}")),
            "{file}"
        );
    }
}

#[test]
fn an_ignored_file_under_each_built_directory_is_refused_by_its_status_entry() {
    for file in directory_files() {
        let checkout = committed();
        let extra = file
            .replace("lib.rs", "extra.rs")
            .replace("session.qnt", "extra.rs");
        checkout.write(".gitignore", "extra.rs\n");
        checkout.write(&extra, "\n");
        assert_eq!(
            refusal(checkout.checked(&checkout.head())),
            differs(&format!("!! {extra}")),
            "{file}"
        );
    }
}

#[test]
fn a_tracked_file_that_differs_from_the_commit_is_refused_by_its_status_entry() {
    for file in FILES {
        let checkout = committed();
        let head = checkout.head();
        checkout.write(file, "three\n");
        assert_eq!(
            refusal(checkout.checked(&head)),
            differs(&format!(" M {file}")),
            "{file}"
        );
        checkout.git(&["add", "--", file]);
        assert_eq!(
            refusal(checkout.checked(&head)),
            differs(&format!("M  {file}")),
            "{file}"
        );
        checkout.git(&["rm", "--quiet", "--force", "--cached", "--", file]);
        fs::remove_file(checkout.top.join(file)).expect("the file is removed");
        assert_eq!(
            refusal(checkout.checked(&head)),
            differs(&format!("D  {file}")),
            "{file}"
        );
    }
}

#[test]
fn a_changed_file_whose_index_entry_git_skips_is_refused_by_its_tag() {
    for (mark, tag) in [("--assume-unchanged", "h"), ("--skip-worktree", "S")] {
        let checkout = committed();
        checkout.git(&["update-index", mark, "scripts/tool.sh"]);
        checkout.write("scripts/tool.sh", "two\n");
        assert_eq!(
            refusal(checkout.checked(&checkout.head())),
            format!(
                "the sources the Quint lane builds hold an index entry marked to be skipped: \
                 {tag} scripts/tool.sh"
            ),
            "{mark}"
        );
    }
}

fn moved(read: &str, found: &str) -> String {
    format!(
        "the checkout moved from the commit {read} to the commit {found} while the Quint lane ran"
    )
}

#[test]
fn a_head_at_another_commit_than_the_one_read_is_refused_with_both_commits() {
    let checkout = committed();
    let before = checkout.head();
    checkout.git(&["commit", "--quiet", "--allow-empty", "-m", "two"]);
    let after = checkout.head();
    assert_ne!(before, after);
    assert_eq!(refusal(checkout.checked(&before)), moved(&before, &after));
    assert_eq!(refusal(checkout.checked("")), moved("none", &after));
    assert_eq!(refusal(unborn().checked(&before)), moved(&before, "none"));
    checkout.checked(&after).expect("the commit read passes");
}

fn hosted(checkout: &Checkout, words: &str) -> String {
    format!(
        "{} -C {} {} {words} || exit 70",
        shell_word(host_git()),
        shell_word(&checkout.top),
        COMMITTER.join(" ")
    )
}

/// The stand-in makes an empty commit ahead of one Git start that follows the check's first read
/// of HEAD. When HEAD already names a commit, the empty commit preserves that commit's tree.
/// For an unborn HEAD, the empty commit creates the root commit.
#[test]
fn a_head_that_moves_during_the_scans_to_a_commit_with_the_same_tree_is_refused() {
    let rows = [
        (true, "status"),
        (true, "ls-files"),
        (true, "ls-tree"),
        (false, "status"),
        (false, "ls-files"),
    ];
    for (born, word) in rows {
        let mut checkout = if born { committed() } else { unborn() };
        let before = if born { checkout.head() } else { String::new() };
        let commit = hosted(&checkout, "commit --quiet --allow-empty -m moved");
        checkout.stand_in(word, &commit);
        let refused = refusal(checkout.checked(&before));
        let after = checkout.head();
        assert_ne!(before, after, "{born} {word}");
        let read = if born {
            let tree = |commit: &str| checkout.git(&["rev-parse", &format!("{commit}^{{tree}}")]);
            assert_eq!(tree(&before), tree(&after), "{word}");
            before.as_str()
        } else {
            "none"
        };
        assert_eq!(refused, moved(read, &after), "{born} {word}");
    }
}

#[test]
fn a_read_of_head_that_fails_behind_the_scans_is_a_refusal() {
    let mut checkout = committed();
    let head = checkout.head();
    let passed = checkout.scratch.0.join("passed");
    let failing = format!(
        "[ ! -e {passed} ] || {{ echo broken >&2; exit 1; }}; : > {passed}",
        passed = shell_word(&passed)
    );
    checkout.stand_in("show-ref", &failing);
    assert_eq!(
        refusal(checkout.checked(&head)),
        "git show-ref could not read the checkout's commit: git exited 1: broken"
    );
    assert!(passed.is_file());
}

/// Git resolves the revision `HEAD` to `refs/tags/HEAD` while HEAD is unborn. The stand-in makes
/// HEAD unborn before `ls-tree` runs. Beside a born HEAD, Git's status warns of that tag on
/// standard error unless `core.warnAmbiguousRefs` is false, so one row sets it and the other
/// makes the tag in the stand-in.
#[test]
fn a_head_made_unborn_during_the_scans_is_refused_beside_a_tag_named_head() {
    for early in [true, false] {
        let mut checkout = committed();
        let before = checkout.head();
        let tag = format!("update-ref refs/tags/HEAD {before}");
        let mut unborn = hosted(&checkout, "symbolic-ref HEAD refs/heads/none");
        if early {
            checkout.git(&["config", "core.warnAmbiguousRefs", "false"]);
            checkout.git(&["update-ref", "refs/tags/HEAD", &before]);
        } else {
            unborn = format!("{}; {unborn}", hosted(&checkout, &tag));
        }
        checkout.stand_in("ls-tree", &unborn);
        assert_eq!(
            refusal(checkout.checked(&before)),
            moved(&before, "none"),
            "{early}"
        );
        assert_eq!(checkout.git(&["symbolic-ref", "HEAD"]), "refs/heads/none");
        assert_eq!(checkout.git(&["rev-parse", "--verify", "HEAD"]), before);
    }
}

#[test]
fn an_unborn_head_beside_a_tag_named_head_passes_an_empty_revision() {
    let checkout = unborn();
    let tree = checkout.git(&["hash-object", "-w", "-t", "tree", "/dev/null"]);
    let commit = checkout.git(&["commit-tree", &tree, "-m", "tagged"]);
    checkout.git(&["update-ref", "refs/tags/HEAD", &commit]);
    assert_eq!(checkout.git(&["rev-parse", "--verify", "HEAD"]), commit);
    checkout
        .checked("")
        .expect("an unborn HEAD passes an empty revision");
    assert_eq!(refusal(checkout.checked(&commit)), moved(&commit, "none"));
}

#[test]
fn an_unborn_head_that_a_failed_or_differing_read_does_not_show_is_a_refusal() {
    let target = unborn().git(&["symbolic-ref", "HEAD"]);
    let listed = format!("echo {target}");
    let named = format!("echo {target}; exit 1");
    let rows = [
        ("symbolic-ref", "exit 1"),
        ("symbolic-ref", named.as_str()),
        ("symbolic-ref", "echo refs/heads/other"),
        ("symbolic-ref", "echo HEAD; exit 0"),
        ("symbolic-ref", "echo broken >&2"),
        ("for-each-ref", "exit 1"),
        ("for-each-ref", "echo broken >&2"),
        ("for-each-ref", listed.as_str()),
    ];
    for (word, body) in rows {
        let mut checkout = unborn();
        checkout.stand_in(word, body);
        let refused = refusal(checkout.checked(""));
        let lead = "git show-ref could not read the checkout's commit: git exited 128: ";
        assert!(refused.starts_with(lead), "{word}: {body}: {refused}");
    }
}

/// For an unborn HEAD, `git show-ref` exits 128, leaves standard output empty, and writes exactly
/// one line to standard error: `fatal: 'HEAD' - not a valid ref`.
#[test]
fn a_read_of_head_that_fails_otherwise_than_git_does_at_an_unborn_head_is_a_refusal() {
    let unborn_line = "fatal: 'HEAD' - not a valid ref";
    let rows = [
        (
            "kill -KILL $$".to_owned(),
            "git died with signal 9: ".to_owned(),
        ),
        ("exit 1".to_owned(), "git exited 1: ".to_owned()),
        (
            format!("echo \"{unborn_line}\" >&2; exit 1"),
            format!("git exited 1: {unborn_line}"),
        ),
        (
            format!("echo \"{unborn_line}\" >&2; echo more >&2; exit 128"),
            format!("git exited 128: {unborn_line}\nmore"),
        ),
        (
            format!("echo printed; echo \"{unborn_line}\" >&2; exit 128"),
            format!("git exited 128: {unborn_line}"),
        ),
    ];
    for (body, end) in rows {
        let mut checkout = unborn();
        checkout.stand_in("show-ref", &body);
        assert_eq!(
            refusal(checkout.checked("")),
            format!("git show-ref could not read the checkout's commit: {end}"),
            "{body}"
        );
    }
    unborn()
        .checked("")
        .expect("Git's own read of an unborn HEAD passes an empty revision");
}

/// `git show-ref --exists` exits 2 for a ref that is absent, 0 for one that exists and 1 where its
/// lookup fails. A listing by `git for-each-ref` omits a ref it cannot read.
#[test]
fn a_head_whose_branch_git_does_not_report_absent_is_no_unborn_head() {
    let unborn_line = "fatal: 'HEAD' - not a valid ref";
    let unresolved = format!("*\" --verify \"*) echo \"{unborn_line}\" >&2; exit 128 ;;");
    let refused =
        format!("git show-ref could not read the checkout's commit: git exited 128: {unborn_line}");
    let read = |checkout: &Checkout| match head(&checkout.top, &checkout.environ) {
        Ok(commit) => format!("read {commit:?}"),
        Err(error) => refusal(Err(error)),
    };
    let mut hidden = committed();
    let cases = format!("case \" $* \" in {unresolved} *\" for-each-ref \"*) exit 0 ;; esac");
    hidden.stand_in("-C", &cases);
    assert_eq!(read(&hidden), refused, "a branch the listing omits");
    let rows = [
        "echo 'error: failed to look up reference: Permission denied' >&2; exit 1",
        "exit 0",
        "echo printed; exit 2",
    ];
    for body in rows {
        let mut checkout = unborn();
        checkout.stand_in("--exists", body);
        assert_eq!(read(&checkout), refused, "{body}");
    }
    assert_eq!(read(&unborn()), "read \"\"");
}

/// Git stores a ref's name as bytes, and `git symbolic-ref` prints the bytes of the name that HEAD
/// holds.
#[test]
fn an_unborn_head_whose_branch_name_is_no_utf_8_passes_an_empty_revision() {
    let checkout = unborn();
    fs::write(checkout.top.join(".git/HEAD"), b"ref: refs/heads/m\xffn\n")
        .expect("HEAD is rewritten");
    let read = head(&checkout.top, &checkout.environ).expect("the unborn HEAD reads");
    assert_eq!(read, "");
    checkout
        .checked("")
        .expect("an unborn HEAD passes an empty revision");
}

/// `git show-ref --verify --hash HEAD` prints the ID of the object that HEAD's ref names. For a
/// symbolic ref to an annotated tag that object is the tag, and `git cat-file -t` prints `tag`.
#[test]
fn a_head_that_names_another_object_than_a_commit_is_a_refusal() {
    let lead = "git show-ref could not read the checkout's commit";
    let checkout = committed();
    let commit = checkout.head();
    checkout.git(&["tag", "-a", "-m", "annotated", "held"]);
    let tag = checkout.git(&["rev-parse", "refs/tags/held"]);
    assert_ne!(tag, commit);
    checkout.git(&["symbolic-ref", "HEAD", "refs/tags/held"]);
    let refused = format!("{lead}: HEAD names the tag {tag}, and the Quint lane reads a commit");
    let read = head(&checkout.top, &checkout.environ).map(drop);
    assert_eq!(refusal(read), refused);
    assert_eq!(refusal(checkout.checked(&tag)), refused);
    assert_eq!(refusal(checkout.checked(&commit)), refused);
    let rows = [
        (
            "echo broken >&2; exit 3",
            "the type of the object could not be read: git exited 3: broken",
        ),
        (
            "kill -KILL $$",
            "the type of the object could not be read: git died with signal 9: ",
        ),
    ];
    for (body, end) in rows {
        let mut checkout = committed();
        let commit = checkout.head();
        checkout.stand_in("cat-file", body);
        assert_eq!(
            refusal(checkout.checked(&commit)),
            format!("{lead}: {end}"),
            "{body}"
        );
    }
}

/// Git's stat cache makes `git status` report `scripts/tool.sh` as clean despite its changed
/// contents. The stand-in writes one line for each read of HEAD.
#[test]
fn a_blob_difference_ends_the_check_ahead_of_its_second_read_of_head() {
    let mut checkout = committed();
    let head = checkout.head();
    let file = "scripts/tool.sh";
    checkout.cached(file);
    checkout.write(file, "two\n");
    checkout.dated(file, past());
    assert_eq!(checkout.status(), "");
    let reads = checkout.scratch.0.join("reads");
    checkout.stand_in("show-ref", &format!("echo read >> {}", shell_word(&reads)));
    assert_eq!(refusal(checkout.checked(&head)), blobs(file));
    assert_eq!(
        fs::read_to_string(&reads).expect("the reads are counted"),
        "read\n"
    );
}

#[test]
fn each_git_child_of_the_check_and_of_the_head_read_starts_with_lazy_fetch_off() {
    let mut checkout = committed();
    let commit = checkout.head();
    let record = checkout.scratch.0.join("lazy");
    let body = format!(
        "printf '%s\\n' \"${{GIT_NO_LAZY_FETCH-unset}}\" >> {}",
        shell_word(&record)
    );
    checkout.stand_in("-C", &body);
    checkout.checked(&commit).expect("the sources match");
    assert_eq!(
        head(&checkout.top, &checkout.environ).expect("HEAD reads"),
        commit
    );
    let lines = fs::read_to_string(&record).expect("the children are recorded");
    assert!(lines.lines().count() > 1, "{lines}");
    assert!(lines.lines().all(|line| line == "1"), "{lines}");
}

#[test]
fn a_revision_of_another_form_than_a_full_object_id_is_refused() {
    let checkout = committed();
    let head = checkout.head();
    let upper = head.to_uppercase();
    for (given, repr) in [
        ("HEAD", "'HEAD'".to_owned()),
        (&head[..12], format!("'{}'", &head[..12])),
        (upper.as_str(), format!("'{upper}'")),
        (" ", "' '".to_owned()),
    ] {
        assert_eq!(
            refusal(checkout.checked(given)),
            format!("--revision names no commit ID: {repr}")
        );
    }
    let bytes = <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff");
    let refused = refusal(sources(&checkout.top, bytes, &checkout.environ));
    assert_eq!(refused, "--revision names no commit ID: '\\udcff'");
}

#[test]
fn an_entry_at_the_root_cargo_config_is_refused_and_a_failed_lookup_is_no_pass() {
    let unbound =
        "the tools' build would read .cargo/config, which the Quint identity leaves unbound";
    for kind in ["file", "link", "directory"] {
        let checkout = committed();
        let config = checkout.top.join(".cargo/config");
        match kind {
            "file" => fs::write(&config, "").expect("the file is written"),
            "link" => symlink("absent", &config).expect("the link is made"),
            _ => fs::create_dir(&config).expect("the directory is made"),
        }
        assert_eq!(
            refusal(checkout.checked(&checkout.head())),
            unbound,
            "{kind}"
        );
    }
    let checkout = unborn();
    fs::write(checkout.top.join(".cargo"), "").expect("the file is written");
    checkout
        .checked("")
        .expect("a .cargo that is a file holds no configuration");
    let checkout = unborn();
    symlink(".cargo", checkout.top.join(".cargo")).expect("the loop is made");
    let refused = refusal(checkout.checked(""));
    assert!(
        refused.starts_with(".cargo/config could not be looked up: "),
        "{refused}"
    );
}

#[test]
fn the_checks_read_the_repository_at_the_top_under_each_repository_variable() {
    let mut checkout = committed();
    let head = checkout.head();
    let absent = checkout.scratch.0.join("absent");
    let own = checkout.environ.clone();
    for name in REPOSITORY_VARIABLES {
        environ::set(&mut checkout.environ, name, absent.clone().into());
    }
    checkout
        .checked(&head)
        .expect("the checkout's own files pass");
    checkout.write("scripts/tool.sh", "three\n");
    assert_eq!(
        refusal(checkout.checked(&head)),
        differs(" M scripts/tool.sh")
    );
    checkout.environ = own;
    assert_eq!(
        refusal(checkout.checked(&head)),
        differs(" M scripts/tool.sh")
    );
}

#[test]
fn a_changed_model_that_core_worktree_hides_behind_a_clean_second_tree_is_refused() {
    let model = "quint/session.qnt";
    assert!(model.starts_with(&format!("{MODELS}/")));
    let checkout = committed();
    let head = checkout.head();
    let clone = checkout.scratch.0.join("clone");
    let second = clone.to_str().expect("the scratch path is UTF-8");
    checkout.git(&["clone", "--quiet", "--template=", ".", second]);
    checkout.git(&["config", "core.worktree", second]);
    checkout
        .checked(&head)
        .expect("the top's own files at the commit pass");
    checkout.write(model, "three\n");
    assert_eq!(
        fs::read_to_string(clone.join(model)).expect("the second tree's model reads"),
        "one\n"
    );
    let status = [
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--",
        model,
    ];
    assert_eq!(
        checkout.git(&status),
        "",
        "a status without a pinned work tree reads the second tree"
    );
    assert_eq!(
        refusal(checkout.checked(&head)),
        differs(&format!(" M {model}"))
    );
}

/// Under a `core.worktree` above the top, Git reads each pathspec below the top's own
/// directory name, where the index holds no entry: an unpinned `ls-files -v` lists nothing.
#[test]
fn a_skipped_index_entry_is_refused_by_its_tag_under_a_core_worktree_above_the_top() {
    let model = "quint/session.qnt";
    let checkout = committed();
    let head = checkout.head();
    checkout.git(&["update-index", "--assume-unchanged", model]);
    let above = checkout
        .scratch
        .0
        .to_str()
        .expect("the scratch path is UTF-8");
    checkout.git(&["config", "core.worktree", above]);
    assert_eq!(
        checkout.git(&["ls-files", "-v", "--", MODELS]),
        "",
        "a listing without a pinned work tree names no entry of the top"
    );
    checkout.write(model, "three\n");
    assert_eq!(
        refusal(checkout.checked(&head)),
        format!(
            "the sources the Quint lane builds hold an index entry marked to be skipped: h {model}"
        )
    );
    checkout.git(&[
        "--work-tree=.",
        "update-index",
        "--no-assume-unchanged",
        model,
    ]);
    assert_eq!(
        refusal(checkout.checked(&head)),
        differs(&format!(" M {model}"))
    );
    checkout.write(model, "one\n");
    checkout
        .checked(&head)
        .expect("the top's own files at the commit pass");
}

/// The files under the top equal the commit's files, so a status that compares them with the
/// index of the repository above the top lists nothing.
#[test]
fn a_top_below_its_repository_s_top_level_is_refused_with_the_top_and_the_top_level() {
    let mut checkout = committed();
    let head = checkout.head();
    let level = checkout.top.clone();
    checkout.top = level.join("below");
    for file in FILES {
        checkout.write(file, "one\n");
    }
    assert_eq!(
        refusal(checkout.checked(&head)),
        format!(
            "git show-ref could not read the checkout's commit: {} is not the top level of its \
             repository, {}",
            checkout.top.display(),
            level.display()
        )
    );
}

#[test]
fn a_changed_file_that_a_replace_ref_shows_as_the_commit_s_is_refused() {
    let checkout = committed();
    checkout.write("scripts/tool.sh", "two\n");
    checkout.git(&["add", "scripts/tool.sh"]);
    checkout.git(&["commit", "--quiet", "-m", "two"]);
    checkout.git(&["reset", "--quiet", "--soft", "HEAD~1"]);
    checkout.git(&["replace", "HEAD", "ORIG_HEAD"]);
    let mut honouring = std::process::Command::new(host_git());
    honouring
        .env_clear()
        .envs(checkout.environ.iter().map(|(name, value)| (name, value)))
        .arg("-C")
        .arg(&checkout.top)
        .args(["status", "--porcelain", "--", "scripts/tool.sh"]);
    let hidden = honouring.output().expect("git starts");
    assert!(
        hidden.status.success() && hidden.stdout.is_empty(),
        "{hidden:?}"
    );
    assert_eq!(
        refusal(checkout.checked(&checkout.head())),
        differs("M  scripts/tool.sh")
    );
}

#[test]
fn a_git_that_fails_a_read_is_a_refusal_that_names_the_read_and_git_s_end() {
    let listing = "could not list the sources the Quint lane builds";
    let commit = "git show-ref could not read the checkout's commit";
    let rows = [
        (
            "status",
            "echo broken >&2; exit 3",
            format!("git status {listing}: git exited 3: broken"),
        ),
        (
            "ls-files",
            "echo broken >&2; exit 3",
            format!("git ls-files {listing}: git exited 3: broken"),
        ),
        (
            "ls-tree",
            "echo broken >&2; exit 3",
            format!("git ls-tree {listing}: git exited 3: broken"),
        ),
        (
            "ls-tree",
            "printf 'junk\\0'; exit 0",
            "git ls-tree printed a record that names no entry: junk".to_owned(),
        ),
        (
            "status",
            "kill -KILL $$",
            format!("git status {listing}: git died with signal 9: "),
        ),
        (
            "show-ref",
            "echo broken >&2; exit 128",
            format!("{commit}: git exited 128: broken"),
        ),
        (
            "show-ref",
            "echo broken >&2; exit 1",
            format!("{commit}: git exited 1: broken"),
        ),
        (
            "show-ref",
            "echo junk; exit 1",
            format!("{commit}: git exited 1: "),
        ),
        ("show-ref", "exit 1", format!("{commit}: git exited 1: ")),
        (
            "show-ref",
            "echo junk; exit 0",
            format!("{commit}: git printed \"junk\\n\""),
        ),
        ("show-ref", "exit 0", format!("{commit}: git printed \"\"")),
    ];
    for (word, body, refused) in rows {
        let mut checkout = committed();
        let head = checkout.head();
        checkout.stand_in(word, body);
        assert_eq!(refusal(checkout.checked(&head)), refused, "{word}: {body}");
    }
}

#[test]
fn a_git_that_does_not_start_or_runs_past_the_bound_is_a_refusal() {
    let mut checkout = committed();
    let head = checkout.head();
    let own = checkout.environ.clone();
    let empty = checkout.scratch.0.join("empty");
    fs::create_dir(&empty).expect("the directory is made");
    environ::set(&mut checkout.environ, "PATH", empty.into());
    let refused = refusal(checkout.checked(&head));
    let lead = "git show-ref could not read the checkout's commit: git did not start: ";
    assert!(refused.starts_with(lead), "{refused}");
    checkout.environ = own;
    checkout.stand_in("status", "exec sleep 60");
    let limit = Duration::from_millis(500);
    let refused = refusal(sources_within(
        &checkout.top,
        OsStr::new(&head),
        &checkout.environ,
        limit,
    ));
    assert_eq!(
        refused,
        "git status could not list the sources the Quint lane builds: git did not end within 0.5 \
         seconds"
    );
}

#[test]
fn the_built_paths_are_the_workspace_manifest_the_compiled_packages_and_the_writer_s_sources() {
    let listed: Vec<&str> = [
        &MANIFESTS[..1],
        &COMPILED[..],
        &WRITER[..],
        &EMBEDDED[..],
        &[MODELS],
    ]
    .concat();
    assert_eq!(BUILT.to_vec(), listed);
    for (built, file) in BUILT.iter().zip(FILES) {
        assert!(
            file == *built || file.starts_with(&format!("{built}/")),
            "{file}"
        );
    }
}

const SOURCE_LIMIT: u64 = 16 << 20;

fn source_text(path: &Path) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let file = match file {
        Ok(file) => file,
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return None,
        Err(error) => panic!("{path:?}: {error}"),
    };
    let status = file
        .metadata()
        .unwrap_or_else(|error| panic!("{path:?}: {error}"));
    if !status.is_file() {
        return None;
    }
    assert!(
        status.len() <= SOURCE_LIMIT,
        "{path:?} passes {SOURCE_LIMIT} bytes"
    );
    let mut bytes = Vec::new();
    file.take(SOURCE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .unwrap_or_else(|error| panic!("{path:?}: {error}"));
    assert!(
        bytes.len() as u64 <= SOURCE_LIMIT,
        "{path:?} passes {SOURCE_LIMIT} bytes"
    );
    Some(String::from_utf8(bytes).unwrap_or_else(|error| panic!("{path:?}: {error}")))
}

fn embedded(top: &Path) -> Vec<String> {
    let mut pending: Vec<PathBuf> = COMPILED.iter().map(|root| top.join(root)).collect();
    let mut found = Vec::new();
    while let Some(path) = pending.pop() {
        let status =
            fs::symlink_metadata(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
        if status.is_dir() {
            for entry in fs::read_dir(&path).unwrap_or_else(|error| panic!("{path:?}: {error}")) {
                pending.push(entry.expect("the directory lists").path());
            }
            continue;
        }
        if !status.is_file() || path.extension() != Some(OsStr::new("rs")) {
            continue;
        }
        let Some(text) = source_text(&path) else {
            continue;
        };
        for head in ["include_str!(", "include_bytes!("] {
            for (at, _) in text.match_indices(head) {
                let Some(rest) = text[at + head.len()..].trim_start().strip_prefix('"') else {
                    continue;
                };
                let (named, _) = rest.split_once('"').expect("the literal closes");
                let full = path
                    .parent()
                    .expect("a source has a directory")
                    .join(named)
                    .canonicalize()
                    .unwrap_or_else(|error| panic!("{path:?}: {named}: {error}"));
                let relative = full
                    .strip_prefix(top)
                    .unwrap_or_else(|_| panic!("{path:?}: {named} stands outside the checkout"));
                if !COMPILED.iter().any(|root| relative.starts_with(root)) {
                    found.push(relative.to_str().expect("the path is text").to_owned());
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn checkout_top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

fn directory_files() -> impl Iterator<Item = &'static &'static str> {
    FILES.iter().filter(|file| !BUILT.contains(file))
}

#[test]
fn each_file_outside_its_package_that_a_compiled_package_embeds_is_a_built_path() {
    let found = embedded(&checkout_top());
    let uncovered: Vec<&String> = found
        .iter()
        .filter(|path| {
            !BUILT
                .iter()
                .any(|built| *path == built || path.starts_with(&format!("{built}/")))
        })
        .collect();
    assert_eq!(uncovered, Vec::<&String>::new());
    for file in EMBEDDED {
        assert!(found.iter().any(|path| path == file), "{file}");
    }
}

#[test]
fn the_embedded_file_scan_reads_regular_sources_alone_and_returns_past_a_fifo() {
    let scratch = Scratch::new("embedded-scan");
    let top = scratch
        .0
        .canonicalize()
        .expect("the scratch directory resolves");
    let source = top.join("crates/kestrike/src");
    fs::create_dir_all(&source).expect("the source directory is made");
    fs::create_dir_all(top.join("crates/spdk-sys")).expect("the package directory is made");
    fs::create_dir_all(top.join("scripts")).expect("the data directory is made");
    for name in ["scripts/x.json", "scripts/y.json", "scripts/z.json"] {
        fs::write(top.join(name), "{}\n").expect("a data file is written");
    }
    fs::write(
        source.join("a.rs"),
        "const X: &str = include_str!(\"../../../scripts/x.json\");\n\
         const Z: &[u8] = include_bytes!(\n    \"../../../scripts/z.json\"\n);\n",
    )
    .expect("the source is written");
    fs::write(
        top.join("linked.rs"),
        "const Y: &str = include_str!(\"scripts/y.json\");\n",
    )
    .expect("the link's target is written");
    symlink(top.join("linked.rs"), source.join("linked.rs")).expect("the link is made");
    let fifo = source.join("fifo.rs");
    mkfifo(&fifo);
    let (sent, received) = std::sync::mpsc::channel();
    let scan = top.clone();
    std::thread::spawn(move || {
        let _ = sent.send(embedded(&scan));
    });
    let found = received.recv_timeout(Duration::from_secs(20));
    if found.is_err() {
        use std::os::unix::fs::OpenOptionsExt;
        drop(
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo),
        );
    }
    assert_eq!(
        found.expect("the scan returns within 20 seconds"),
        ["scripts/x.json", "scripts/z.json"]
    );
}

#[test]
fn a_source_read_returns_nothing_for_a_fifo_or_a_link_without_waiting() {
    let scratch = Scratch::new("source-text");
    let fifo = scratch.0.join("fifo.rs");
    mkfifo(&fifo);
    let link = scratch.0.join("link.rs");
    fs::write(scratch.0.join("target.rs"), "fn f() {}\n").expect("the target is written");
    symlink(scratch.0.join("target.rs"), &link).expect("the link is made");
    let (sent, received) = std::sync::mpsc::channel();
    let (read_fifo, read_link) = (fifo.clone(), link.clone());
    std::thread::spawn(move || {
        let _ = sent.send((source_text(&read_fifo), source_text(&read_link)));
    });
    let read = received.recv_timeout(Duration::from_secs(20));
    if read.is_err() {
        use std::os::unix::fs::OpenOptionsExt;
        drop(
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo),
        );
    }
    assert_eq!(
        read.expect("the reads return within 20 seconds"),
        (None, None)
    );
    assert_eq!(
        source_text(&scratch.0.join("target.rs")).as_deref(),
        Some("fn f() {}\n")
    );
}

#[test]
fn the_first_refusal_in_the_order_of_the_checks_is_the_one_returned() {
    let checkout = committed();
    let before = checkout.head();
    checkout.git(&["commit", "--quiet", "--allow-empty", "-m", "two"]);
    let after = checkout.head();
    fs::write(checkout.top.join(".cargo/config"), "").expect("the file is written");
    checkout.git(&["update-index", "--assume-unchanged", "scripts/tool.sh"]);
    checkout.write("scripts/tool.sh", "two\n");
    checkout.write("Cargo.toml", "three\n");
    assert_eq!(refusal(checkout.checked(&before)), moved(&before, &after));
    assert_eq!(
        refusal(checkout.checked(&after)),
        "the tools' build would read .cargo/config, which the Quint identity leaves unbound"
    );
    fs::remove_file(checkout.top.join(".cargo/config")).expect("the file is removed");
    assert_eq!(refusal(checkout.checked(&after)), differs(" M Cargo.toml"));
    checkout.write("Cargo.toml", "one\n");
    assert_eq!(
        refusal(checkout.checked(&after)),
        "the sources the Quint lane builds hold an index entry marked to be skipped: h \
         scripts/tool.sh"
    );
}

#[test]
fn a_status_that_could_not_scan_a_directory_is_a_refusal_with_git_s_words() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        println!("skipped: the superuser lists a directory of any mode");
        return;
    }
    let checkout = committed();
    let head = checkout.head();
    checkout.write("quint/sub/added.qnt", "\n");
    let hidden = checkout.top.join("quint/sub");
    let mode = |mode: u32| {
        fs::set_permissions(&hidden, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(0o311);
    let checked = checkout.checked(&head);
    mode(0o700);
    let reason = refusal(checked);
    assert!(
        reason.starts_with(
            "git status could not list the sources the Quint lane builds: git exited 0 and said: "
        ),
        "{reason}"
    );
    assert!(reason.contains("quint/sub"), "{reason}");
}

fn blobs(path: &str) -> String {
    format!("the sources the Quint lane builds differ from the commit's blobs: {path}")
}

impl Checkout {
    /// This status call uses the repository's Git settings.
    fn status(&self) -> String {
        let words = [
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored=matching",
            "--",
        ];
        self.git(&[&words[..], &BUILT[..]].concat())
    }

    fn dated(&self, path: &str, time: SystemTime) {
        File::options()
            .write(true)
            .open(self.top.join(path))
            .and_then(|file| file.set_modified(time))
            .unwrap_or_else(|error| panic!("{path}: {error}"));
    }

    /// Under `core.trustctime=false` and `core.checkStat=minimal` Git's status trusts the index
    /// entry of `file` while the file keeps its size and the old modification time set here.
    fn cached(&self, file: &str) {
        self.git(&["config", "core.trustctime", "false"]);
        self.git(&["config", "core.checkStat", "minimal"]);
        self.dated(file, past());
        self.git(&["update-index", "--refresh"]);
    }
}

fn past() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

type Hidden<'a> = &'a dyn Fn(&Checkout, &str);

type Put<'a> = &'a dyn Fn(&Checkout, &Path) -> PathBuf;

fn moded(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// Git can report a clean status while a built file's bytes differ from the committed blob: a clean
/// filter turns the new bytes into the committed ones, and under `core.trustctime=false` and
/// `core.checkStat=minimal` Git trusts an index entry whose size and modification time match the
/// file.
#[test]
fn a_changed_built_file_that_git_s_status_shows_unchanged_is_refused_by_its_bytes() {
    let filtered = |checkout: &Checkout, file: &str| {
        checkout.write(file, "two\n");
        checkout.dated(file, past());
        assert_ne!(checkout.status(), "", "{file}");
        checkout.write(".gitattributes", &format!("{file} filter=same\n"));
        checkout.git(&["config", "filter.same.clean", "sed s/two/one/"]);
    };
    let cached = |checkout: &Checkout, file: &str| {
        checkout.cached(file);
        checkout.write(file, "two\n");
        checkout.dated(file, past());
    };
    let rows: [(&str, Hidden); 2] = [("clean filter", &filtered), ("stat cache", &cached)];
    for file in FILES {
        for (row, hidden) in rows {
            let checkout = committed();
            let head = checkout.head();
            hidden(&checkout, file);
            assert_eq!(checkout.status(), "", "{row}: {file}");
            assert_eq!(
                refusal(checkout.checked(&head)),
                blobs(file),
                "{row}: {file}"
            );
            checkout.write(file, "one\n");
            checkout
                .checked(&head)
                .unwrap_or_else(|error| panic!("{row}: {file}: {error:?}"));
        }
    }
}

/// The clean filter emits the committed bytes, so Git reports each changed file as clean.
#[test]
fn a_changed_lock_or_embedded_file_that_a_clean_filter_hides_from_git_s_status_is_refused_by_its_bytes()
 {
    for file in ["Cargo.lock"].iter().chain(&EMBEDDED) {
        let checkout = committed();
        let head = checkout.head();
        checkout.write(".gitattributes", &format!("{file} filter=same\n"));
        checkout.git(&["config", "filter.same.clean", "sed s/two/one/"]);
        checkout.write(file, "two\n");
        assert_eq!(
            checkout.git(&["status", "--porcelain", "--", file]),
            "",
            "{file}"
        );
        assert_eq!(refusal(checkout.checked(&head)), blobs(file), "{file}");
        checkout.write(file, "one\n");
        checkout
            .checked(&head)
            .unwrap_or_else(|error| panic!("{file}: {error:?}"));
        checkout.git(&["rm", "--quiet", "--", file]);
        checkout.git(&["commit", "--quiet", "-m", "no file"]);
        checkout
            .checked(&checkout.head())
            .unwrap_or_else(|error| panic!("{file}: both lack it: {error:?}"));
    }
}

/// With `core.ignoreCase=true`, Git reports a clean status when an untracked path differs from a
/// tracked path only in case.
#[test]
fn a_file_named_as_a_tracked_file_in_other_case_is_refused_under_core_ignorecase() {
    for file in directory_files() {
        let checkout = committed();
        let head = checkout.head();
        checkout.git(&["config", "core.ignoreCase", "true"]);
        let other = file
            .replace("/lib.rs", "/Lib.rs")
            .replace("/session.qnt", "/Session.qnt");
        assert_ne!(&other, file);
        checkout.write(&other, "one\n");
        assert_eq!(checkout.status(), "", "{file}");
        assert_eq!(
            refusal(checkout.checked(&head)),
            differs(&format!("?? {other}")),
            "{file}"
        );
        fs::remove_file(checkout.top.join(&other)).expect("the file is removed");
        checkout
            .checked(&head)
            .unwrap_or_else(|error| panic!("{file}: {error:?}"));
    }
}

/// Git reports a clean status with a nested repository's `.git` below a built directory or directly
/// in one, with an empty directory and with a FIFO, all of which the commit lacks.
#[test]
fn an_entry_the_commit_lacks_that_git_s_status_leaves_out_is_refused_by_its_path() {
    let nested = |checkout: &Checkout, full: &Path| {
        let made = full.to_str().expect("the scratch path is UTF-8");
        checkout.git(&["init", "--quiet", "--template=", made]);
        full.join(".git")
    };
    let linked = |_: &Checkout, full: &Path| {
        fs::write(full, "gitdir: ../elsewhere\n").expect("the link file is written");
        full.to_owned()
    };
    let empty = |_: &Checkout, full: &Path| {
        fs::create_dir(full).expect("the directory is made");
        full.to_owned()
    };
    let pipe = |_: &Checkout, full: &Path| {
        mkfifo(full);
        full.to_owned()
    };
    let rows: [(&str, &str, Put); 5] = [
        (
            "crates/kestrike/src",
            "crates/kestrike/src/.git/HEAD",
            &nested,
        ),
        ("quint", "quint/.git", &nested),
        ("quint/.git", "quint/.git", &linked),
        ("quint/empty", "quint/empty", &empty),
        ("quint/pipe", "quint/pipe", &pipe),
    ];
    for (made, refused, put) in rows {
        let checkout = committed();
        let head = checkout.head();
        let made = put(&checkout, &checkout.top.join(made));
        assert_eq!(checkout.status(), "", "{refused}");
        assert_eq!(refusal(checkout.checked(&head)), blobs(refused));
        if made.is_dir() {
            fs::remove_dir_all(&made).expect("the directory is removed");
        } else {
            fs::remove_file(&made).expect("the entry is removed");
        }
        checkout
            .checked(&head)
            .unwrap_or_else(|error| panic!("{refused}: {error:?}"));
    }
    let checkout = unborn();
    fs::create_dir(checkout.top.join(MODELS)).expect("the directory is made");
    assert_eq!(checkout.status(), "");
    assert_eq!(refusal(checkout.checked("")), blobs(MODELS));
}

#[test]
fn a_built_file_the_check_cannot_read_is_a_refusal_that_names_it() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        println!("skipped: the superuser reads a file of any mode");
        return;
    }
    for file in ["scripts/tool.sh", "quint/session.qnt"] {
        let checkout = committed();
        let head = checkout.head();
        checkout.cached(file);
        let full = checkout.top.join(file);
        moded(&full, 0o000);
        let status = checkout.status();
        let checked = checkout.checked(&head);
        moded(&full, 0o644);
        assert_eq!(status, "", "{file}");
        assert_eq!(
            refusal(checked),
            format!(
                "the sources the Quint lane builds could not be compared with the commit's blobs: \
                 {}: Permission denied (os error 13)",
                full.display()
            ),
            "{file}"
        );
    }
    let checkout = committed();
    let head = checkout.head();
    checkout.git(&["config", "core.fileMode", "false"]);
    checkout.cached("Cargo.toml");
    let full = checkout.top.join("Cargo.toml");
    moded(&full, 0o100);
    let status = checkout.status();
    let checked = checkout.checked(&head);
    moded(&full, 0o644);
    assert_eq!(status, "");
    assert_eq!(refusal(checked), blobs("Cargo.toml"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_single_built_file_under_a_write_lease_is_read_once_the_lease_breaks() {
    let checkout = committed();
    let head = checkout.head();
    checkout.cached("scripts/tool.sh");
    let Some(lease) = Lease::take(&checkout.top.join("scripts/tool.sh")) else {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return;
    };
    let checked = checkout.checked(&head);
    assert!(lease.broken(), "the check opens the leased file");
    checked.expect("the leased file reads at the commit's bytes");
    checkout.write("scripts/tool.sh", "two\n");
    checkout.dated("scripts/tool.sh", past());
    assert_eq!(checkout.status(), "");
    let lease =
        Lease::take(&checkout.top.join("scripts/tool.sh")).expect("the lease is taken again");
    let checked = checkout.checked(&head);
    assert!(lease.broken(), "the check opens the leased file");
    assert_eq!(refusal(checked), blobs("scripts/tool.sh"));
}

/// The kernel refuses a write lease while another open file description of the file stands, as
/// one does in a child that another test thread forked while a descriptor of the file was open,
/// until that child's `execve`.
#[cfg(target_os = "linux")]
#[test]
fn a_second_write_lease_on_a_built_file_is_taken_once_its_other_open_file_description_closes() {
    let checkout = committed();
    let head = checkout.head();
    checkout.cached("scripts/tool.sh");
    let full = checkout.top.join("scripts/tool.sh");
    let Some(lease) = Lease::take(&full) else {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return;
    };
    let checked = checkout.checked(&head);
    assert!(lease.broken(), "the check opens the leased file");
    checked.expect("the leased file reads at the commit's bytes");
    let other = File::open(&full).expect("the file opens");
    let refused = Cell::new(false);
    let lease = Lease::take_behind_refusal(&full, || {
        refused.set(true);
        drop(other);
    })
    .expect("the lease is taken again");
    assert!(refused.get(), "the other description refuses the request");
    let checked = checkout.checked(&head);
    assert!(lease.broken(), "the check opens the leased file");
    checked.expect("the leased file reads at the commit's bytes");
}

fn linked(target: &str, link: &Path) {
    match fs::remove_file(link) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", link.display()),
    }
    symlink(target, link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
}

fn link_dated(link: &Path) {
    let dated = std::process::Command::new("touch")
        .args(["-h", "-d", "@1000000000"])
        .arg(link)
        .status()
        .expect("touch starts");
    assert!(dated.success(), "the link's time is set");
}

#[test]
fn a_single_built_file_the_commit_holds_as_a_link_compares_by_the_link_s_target() {
    let checkout = committed();
    let tool = checkout.top.join("scripts/tool.sh");
    linked("aaaa", &tool);
    checkout.git(&["add", "--", "scripts/tool.sh"]);
    checkout.git(&["commit", "--quiet", "-m", "link"]);
    let head = checkout.head();
    checkout
        .checked(&head)
        .expect("the link to the commit's target passes");
    checkout.git(&["config", "core.trustctime", "false"]);
    checkout.git(&["config", "core.checkStat", "minimal"]);
    link_dated(&tool);
    checkout.git(&["update-index", "--refresh"]);
    linked("bbbb", &tool);
    link_dated(&tool);
    assert_eq!(checkout.status(), "");
    assert_eq!(refusal(checkout.checked(&head)), blobs("scripts/tool.sh"));
    linked("aaaa", &tool);
    checkout
        .checked(&head)
        .expect("the link to the commit's target passes");
    checkout.git(&["config", "core.symlinks", "false"]);
    fs::remove_file(&tool).expect("the link is removed");
    fs::write(&tool, "aaaa").expect("the file is written");
    assert_eq!(checkout.status(), "");
    assert_eq!(refusal(checkout.checked(&head)), blobs("scripts/tool.sh"));
}

#[test]
fn a_single_built_file_whose_execute_bit_differs_from_its_mode_is_refused() {
    let checkout = committed();
    let tool = checkout.top.join("scripts/tool.sh");
    moded(&tool, 0o755);
    checkout.git(&["add", "--", "scripts/tool.sh"]);
    checkout.git(&["commit", "--quiet", "-m", "executable"]);
    let head = checkout.head();
    checkout
        .checked(&head)
        .expect("an executable entry with its execute bit passes");
    checkout.git(&["config", "core.fileMode", "false"]);
    moded(&tool, 0o644);
    assert_eq!(checkout.status(), "");
    assert_eq!(refusal(checkout.checked(&head)), blobs("scripts/tool.sh"));
    moded(&tool, 0o755);
    checkout
        .checked(&head)
        .expect("the execute bit back on passes");
    moded(&checkout.top.join("Cargo.toml"), 0o755);
    assert_eq!(checkout.status(), "");
    assert_eq!(refusal(checkout.checked(&head)), blobs("Cargo.toml"));
}

#[test]
fn built_names_outside_ascii_compare_under_their_own_paths() {
    let checkout = committed();
    let names: [&[u8]; 3] = [b"quint/\xc3\xa9.qnt", b"quint/\xc3\xa9", b"quint/\xff.qnt"];
    let at = |name: &[u8]| checkout.top.join(OsStr::from_bytes(name));
    for name in names {
        fs::write(at(name), "one\n").expect("the file is written");
    }
    checkout.git(&["add", "--", MODELS]);
    checkout.git(&["commit", "--quiet", "-m", "names"]);
    let head = checkout.head();
    checkout
        .checked(&head)
        .expect("the names at the commit's bytes pass");
    for name in [names[0], names[2]] {
        fs::write(at(name), "two\n").expect("the file is written");
        File::options()
            .write(true)
            .open(at(name))
            .and_then(|file| file.set_modified(past()))
            .expect("the time is set");
    }
    assert_ne!(checkout.status(), "");
    checkout.write(".gitattributes", "*.qnt filter=same\n");
    checkout.git(&["config", "filter.same.clean", "sed s/two/one/"]);
    for name in [names[0], names[2]] {
        fs::write(at(name), "one\n").expect("the file is written");
    }
    for (name, shown) in [
        (names[0], "quint/\u{e9}.qnt"),
        (names[2], "quint/\\udcff.qnt"),
    ] {
        fs::write(at(name), "two\n").expect("the file is written");
        assert_eq!(checkout.status(), "", "{shown}");
        assert_eq!(refusal(checkout.checked(&head)), blobs(shown));
        fs::write(at(name), "one\n").expect("the file is written");
    }
    checkout
        .checked(&head)
        .expect("the names at the commit's bytes pass");
}

#[test]
fn the_built_files_of_a_sha_256_repository_compare_by_their_sha_256_blobs() {
    let checkout = committed_in(initialized(&["--object-format=sha256"]));
    let head = checkout.head();
    assert_eq!(head.len(), 64);
    checkout.checked(&head).expect("the commit's files pass");
    checkout.write("Cargo.toml", "two\n");
    checkout.dated("Cargo.toml", past());
    assert_ne!(checkout.status(), "");
    checkout.write(".gitattributes", "Cargo.toml filter=same\n");
    checkout.git(&["config", "filter.same.clean", "sed s/two/one/"]);
    assert_eq!(checkout.status(), "");
    assert_eq!(refusal(checkout.checked(&head)), blobs("Cargo.toml"));
}

type Made<'a> = &'a dyn Fn(&Path);

#[test]
fn a_built_path_of_another_kind_than_the_commit_s_is_refused_behind_an_empty_status() {
    let nothing = |_: &Path| {};
    let fifo = |full: &Path| mkfifo(full);
    let directory = |full: &Path| fs::create_dir(full).expect("the directory is made");
    let file = |full: &Path| fs::write(full, "one\n").expect("the file is written");
    let link = |full: &Path| symlink("elsewhere", full).expect("the link is made");
    let rows: [(&str, Made); 6] = [
        ("Cargo.toml", &fifo),
        ("Cargo.toml", &directory),
        ("Cargo.toml", &link),
        ("Cargo.toml", &nothing),
        (MODELS, &file),
        (MODELS, &nothing),
    ];
    for (row, (refused, made)) in rows.into_iter().enumerate() {
        let mut checkout = committed();
        let head = checkout.head();
        let full = checkout.top.join(refused);
        if full.is_dir() {
            fs::remove_dir_all(&full).expect("the directory is removed");
        } else {
            fs::remove_file(&full).expect("the file is removed");
        }
        made(&full);
        checkout.stand_in("status", "exit 0");
        assert_eq!(
            refusal(checkout.checked(&head)),
            blobs(refused),
            "row {row}"
        );
    }
}

#[test]
fn a_pathspec_mode_the_caller_sets_leaves_each_listing_reading_the_built_paths() {
    let modes = [
        "GIT_GLOB_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
        "GIT_LITERAL_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
    ];
    for mode in modes {
        let mut checkout = committed();
        let head = checkout.head();
        environ::set(&mut checkout.environ, mode, "1".into());
        checkout
            .checked(&head)
            .unwrap_or_else(|error| panic!("{mode}: {error:?}"));
        checkout.write(".gitattributes", "Cargo.toml filter=same\n");
        checkout.git(&["config", "filter.same.clean", "sed s/two/one/"]);
        checkout.write("Cargo.toml", "two\n");
        checkout.dated("Cargo.toml", past());
        assert_eq!(
            refusal(checkout.checked(&head)),
            blobs("Cargo.toml"),
            "{mode}"
        );
        checkout.write("Cargo.toml", "three\n");
        assert_eq!(
            refusal(checkout.checked(&head)),
            differs(" M Cargo.toml"),
            "{mode}"
        );
    }
}

/// A gitlink's directory that holds no checkout reads clean in Git's status.
#[test]
fn a_gitlink_below_a_built_directory_is_refused_by_its_path() {
    let checkout = committed();
    let id = checkout.head();
    let link = "crates/kestrike/src/sub";
    let entry = format!("160000,{id},{link}");
    checkout.git(&["update-index", "--add", "--cacheinfo", &entry]);
    checkout.git(&["commit", "--quiet", "-m", "gitlink"]);
    let head = checkout.head();
    fs::create_dir(checkout.top.join(link)).expect("the directory is made");
    assert_eq!(checkout.status(), "");
    assert_eq!(refusal(checkout.checked(&head)), blobs(link));
}

#[test]
fn the_tools_guide_states_the_leased_single_file_s_retry_and_its_end_at_the_git_limit() {
    let guide = fs::read_to_string(checkout_top().join("docs/agents/tools.md"))
        .expect("the tools guide reads");
    let stated = "A single built file under another process's write lease opens by a retry that \
                  ends at the word's 60-second Git limit, and a lease that outlasts it ends the \
                  check with the open's error.";
    assert_eq!(guide.matches(stated).count(), 1);
    assert!(!guide.contains("write lease opens within"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_single_built_file_whose_write_lease_outlasts_the_bound_is_a_refusal_that_names_it() {
    let checkout = committed();
    let head = checkout.head();
    checkout.cached("scripts/tool.sh");
    let full = checkout.top.join("scripts/tool.sh");
    let held = File::open(&full).expect("the leased file opens");
    if !write_leased(&held, &full) {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return;
    }
    let limit = Duration::from_secs(2);
    let began = std::time::Instant::now();
    let checked = sources_within(&checkout.top, OsStr::new(&head), &checkout.environ, limit);
    let took = began.elapsed();
    drop(held);
    assert_eq!(
        refusal(checked),
        format!(
            "the sources the Quint lane builds could not be compared with the commit's blobs: {}: \
             Resource temporarily unavailable (os error 11)",
            full.display()
        )
    );
    assert!(took >= limit && took < Duration::from_secs(20), "{took:?}");
    checkout
        .checked(&head)
        .expect("the file reads once its lease is gone");
}
