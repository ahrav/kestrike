//! The diff step's body and the format step's body on real git. A scratch history holds the commit
//! the base branch held at a pull request's last event, a commit that branch took in behind it,
//! five heads above the event's commit for the diff step and one above the base branch's tip: one
//! that merged the landed commit, one that merged nothing, one that moves a gitlink under a
//! `.gitmodules` that hides it, one that adds a file at a path the stat shortens, one that renames a
//! file and adds two names that git quotes, and the one that stands on the tip. Each arm and each
//! case of the diff step runs the committed body of the step `Diff of the reviewed commits` in a
//! checkout of one head, one commit deep as `actions/checkout` leaves it, with a stand-in for the
//! code host that asks git in the scratch history; the case of the contained head takes the landed
//! commit as its head. The child carries the event's base commit and the base ref's name, as an
//! event does, so a body that reads either gets the event's value. The history also holds a merge
//! base and a head for the format step, whose case runs the committed body of the step `Rust
//! format check` with a stand-in for rustup.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::pre_push_checks::repository::Repository;
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

use super::children::{LIMIT, bash, first, on_path, recorded};
use super::workflow::{BASE_REF, REPO, STABLE, Workflow, only, regular_below};
use super::{LAUNCH, Tree, directory, launched, panic_of, shell_text, write};

/// The `gh` stand-in answers the two calls of the diff step by asking git in the repository that
/// `$HISTORY` names: for `api repos/<repository>/git/ref/heads/<name> --jq .object.sha` the commit of
/// the branch whose whole name is `<name>`, and for `api repos/<repository>/compare/<base>...<head>
/// --jq .merge_base_commit.sha` the merge base of the two commits. It takes the call by its four
/// arguments, the endpoint and the filter each whole. For any other arguments it names them on
/// standard error and exits 1.
const GH: &str = "#!/bin/sh\n\
refused() { echo \"gh: the stand-in answers no call of: $*\" >&2; exit 1; }\n\
[ \"$#\" -eq 4 ] && [ \"$1\" = api ] && [ \"$3\" = --jq ] || refused \"$@\"\n\
case \"$2\" in\n\
  \"repos/$GITHUB_REPOSITORY/git/ref/heads/\"*)\n\
    [ \"$4\" = .object.sha ] || refused \"$@\"\n\
    git -C \"$HISTORY\" show-ref --verify --hash \"refs/heads/${2#*/git/ref/heads/}\" ;;\n\
  \"repos/$GITHUB_REPOSITORY/compare/\"*...*)\n\
    [ \"$4\" = .merge_base_commit.sha ] || refused \"$@\"\n\
    pair=${2#*/compare/}\n\
    git -C \"$HISTORY\" merge-base \"${pair%%...*}\" \"${pair#*...}\" ;;\n\
  *) refused \"$@\" ;;\n\
esac\n";

/// The `rustup` stand-in appends each of its arguments, ended by a NUL, to the file `rustup.arguments`
/// beside itself, which [`Review::handed`] reads, and prints one line.
const RUSTUP: &str = "#!/bin/sh\n\
printf '%s\\0' \"$@\" >> \"$0.arguments\" || exit 1\n\
echo checked\n";

/// The first line of the diff step.
const DIFF_STEP: &str = "      - name: Diff of the reviewed commits";

/// The first line of the format step.
const FORMAT_STEP: &str = "      - name: Rust format check";

/// The path of the history's gitlink.
const MODULE: &str = "module";

/// The commit the gitlink names in every commit of the history but the head that moves it. git takes
/// a gitlink by its mode and its id and reads no commit behind it, so the id names no object.
const OLD_LINK: &str = "1111111111111111111111111111111111111111";

/// The commit the gitlink names at the head that moves it.
const NEW_LINK: &str = "2222222222222222222222222222222222222222";

/// `mapped` returns a `.gitmodules` that maps each of `paths` and names no setting for a diff. The
/// pinned checkout step runs `git submodule foreach` when it clears its credentials, and that
/// command refuses a tree that holds a gitlink with no mapping, so a head of a pull request that
/// reaches the diff step maps each of its gitlinks, and so does each head of the history.
fn mapped(paths: &[&str]) -> String {
    let section =
        |path: &&str| format!("[submodule \"{path}\"]\n  path = {path}\n  url = ./{path}\n");
    paths.iter().map(section).collect()
}

/// The setting that the head that moves the gitlink adds to the mapping of [`MODULE`]: under
/// `ignore = all` for a path, git's diff leaves that path's gitlink out unless the command line
/// overrides the setting.
const IGNORED: &str = "  ignore = all\n";

/// A path longer than the columns git gives a name in a stat of 80 columns.
const LONG: &str = "a-directory-with-a-long-name/a-directory-with-a-long-name/\
                    a-directory-with-a-long-name/a-file-with-a-long-name.txt";

/// A name with a byte outside ASCII, which git writes in its quoted form.
const ACCENTED: &str = "caf\u{e9}.txt";

/// A name with a line feed, which git writes in its quoted form, on one line.
const BROKEN: &str = "line\nfeed.txt";

/// A Rust file's name with a line feed.
const BROKEN_RUST: &str = "line\nfeed.rs";

/// The names of the diff's three files in the review directory.
const DIFFS: [&str; 3] = ["pr.diffstat", "pr.files", "pr.diff"];

/// A gitlink of the format step's two commits whose name ends as a Rust file's does.
const VENDOR: &str = "vendor.rs";

/// A path that the base of the format step's case holds as a Rust file and its head as a gitlink.
const SWAPPED: &str = "swap.rs";

/// A scratch history and the commits a review of it names. Every commit holds the gitlink
/// [`MODULE`] and a `.gitmodules` that maps it, and every commit but `linked` holds the gitlink at
/// [`OLD_LINK`].
struct History {
    repository: Repository,
    /// The commit the base branch held at the pull request's last event.
    event_base: String,
    /// The commit the base branch took in behind that event, which alone adds `landed.txt`.
    landed: String,
    /// The tip of the base branch: the merge of `landed` into `event_base`.
    tip: String,
    /// A head above `tip` that adds `head.txt`, so its merge base with the tip is the tip.
    fresh: String,
    /// A head above `event_base` that adds `head.txt` and merged nothing.
    alone: String,
    /// A head above `alone` that merged `landed`.
    merged: String,
    /// A head above `event_base` that adds [`IGNORED`] to the mapping of [`MODULE`] and moves the
    /// gitlink to [`NEW_LINK`].
    linked: String,
    /// A head above `event_base` that adds the one file [`LONG`].
    long: String,
    /// A head above `event_base` that renames `base.txt` to `moved.txt` and adds the files
    /// [`ACCENTED`] and [`BROKEN`].
    renamed: String,
    /// A commit above `event_base` that adds the Rust files `lib.rs`, `old.rs` and [`SWAPPED`] and
    /// the gitlink [`VENDOR`]: the merge base of the format step's case.
    rust_base: String,
    /// A head above `rust_base` that changes `lib.rs`, renames `old.rs` to `new.rs`, adds `run.rs`
    /// with the execute bit, adds [`BROKEN_RUST`], adds the symbolic link `link.rs`, turns [`SWAPPED`]
    /// into a gitlink and moves the gitlink [`VENDOR`].
    rust_head: String,
}

/// `history` builds the scratch history under `root`, which [`Repository::under`] judges ahead of
/// its first directory and resolves, and leaves its work tree on the base branch.
fn history(root: &Path) -> History {
    let repository = Repository::under(root, "review-own-change");
    let link = |id: &str, path: &str| format!("160000,{id},{path}");
    let staged = |entry: &str| repository.git(&["update-index", "--add", "--cacheinfo", entry]);
    staged(&link(OLD_LINK, MODULE));
    let mapping = mapped(&[MODULE]);
    let event_base =
        repository.commit(&[("base.txt", "base\n"), (".gitmodules", mapping.as_str())]);
    repository.git(&["checkout", "-q", "-b", "landed"]);
    let landed = repository.commit(&[("landed.txt", "landed\n")]);
    repository.git(&["checkout", "-q", "-b", "head", &event_base]);
    // The head's line ends in a blank and a carriage return, so a read of the review directory that
    // trims or changes a line ending no longer equals git's own diff.
    let alone = repository.commit(&[("head.txt", "head \r\n")]);
    repository.git(&["merge", "-q", "--no-ff", "-m", "merge", &landed]);
    let merged = repository.git(&["rev-parse", "HEAD"]);
    repository.git(&["checkout", "-q", BASE_REF]);
    repository.git(&["merge", "-q", "--no-ff", "-m", "merge", &landed]);
    let tip = repository.git(&["rev-parse", "HEAD"]);
    repository.git(&["checkout", "-q", "-b", "fresh"]);
    let fresh = repository.commit(&[("head.txt", "head\n")]);
    repository.git(&["checkout", "-q", "-b", "linked", &event_base]);
    staged(&link(NEW_LINK, MODULE));
    let ignored = format!("{mapping}{IGNORED}");
    let linked = repository.commit(&[(".gitmodules", ignored.as_str())]);
    repository.git(&["checkout", "-q", "-b", "long", &event_base]);
    let long = repository.commit(&[(LONG, "long\n")]);
    repository.git(&["checkout", "-q", "-b", "renamed", &event_base]);
    repository.git(&["mv", "base.txt", "moved.txt"]);
    let renamed = repository.commit(&[(ACCENTED, "named\n"), (BROKEN, "fed\n")]);
    repository.git(&["checkout", "-q", "-b", "rust-base", &event_base]);
    staged(&link(OLD_LINK, VENDOR));
    let mapping = mapped(&[MODULE, VENDOR]);
    let rust_base = repository.commit(&[
        ("lib.rs", "fn lib() {}\n"),
        ("old.rs", "fn renamed() {}\n"),
        (SWAPPED, "fn swapped() {}\n"),
        (".gitmodules", mapping.as_str()),
    ]);
    repository.git(&["checkout", "-q", "-b", "rust-head"]);
    repository.git(&["mv", "old.rs", "new.rs"]);
    // The index takes the executable file by its mode and the blob of `lib.rs`.
    let blob = repository.git(&["rev-parse", &format!("{rust_base}:lib.rs")]);
    staged(&format!("100755,{blob},run.rs"));
    repository.git(&["rm", "-q", "--", SWAPPED]);
    staged(&link(OLD_LINK, SWAPPED));
    staged(&link(NEW_LINK, VENDOR));
    std::os::unix::fs::symlink("lib.rs", repository.top.join("link.rs")).expect("the link is made");
    repository.git(&["add", "--", "link.rs"]);
    let mapping = mapped(&[MODULE, VENDOR, SWAPPED]);
    let rust_head = repository.commit(&[
        ("lib.rs", "fn lib() {\n}\n"),
        (BROKEN_RUST, "fn broken() {}\n"),
        (".gitmodules", mapping.as_str()),
    ]);
    repository.git(&["checkout", "-q", BASE_REF]);
    History {
        repository,
        event_base,
        landed,
        tip,
        fresh,
        alone,
        merged,
        linked,
        long,
        renamed,
        rust_base,
        rust_head,
    }
}

/// The review directory that one run of the step's body wrote.
struct Review(Tree);

impl Review {
    /// `held` reads the file `name` of the review directory as it is written, with no line ending
    /// changed: the format step's read of `merge-base` drops the line feeds at its end and passes the
    /// rest on to git, a carriage return among it. The file stands in that directory itself: a link
    /// there is refused, and so is a link in the directory's own place.
    fn held(&self, name: &str) -> String {
        let path = self.path(name);
        let bytes = regular_below(self.0.path(), &path);
        let bytes = bytes.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        String::from_utf8(bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// The review directory, which the diff step makes ahead of its writes.
    fn directory(&self) -> PathBuf {
        self.0.path().join("review")
    }

    /// The path of the file `name` of the review directory.
    fn path(&self, name: &str) -> PathBuf {
        self.directory().join(name)
    }

    /// The checkout of the head that the body ran in.
    fn checkout(&self) -> PathBuf {
        self.0.path().join("checkout")
    }

    /// `handed` returns the arguments that the [`RUSTUP`] stand-in got, each behind the one ahead of it
    /// and ended by a NUL, or `None` where it was not started.
    fn handed(&self) -> Option<Vec<u8>> {
        recorded(&self.0.path().join("bin/rustup.arguments"))
    }

    /// `files` returns the paths that the stat names and the paths that the patch names, each in the
    /// diff's order.
    fn files(&self) -> [Vec<String>; 2] {
        let (stat, patch) = (self.held("pr.diffstat"), self.held("pr.diff"));
        let stat = stat.lines().filter_map(|line| line.split_once(" | "));
        let patch = patch
            .lines()
            .filter_map(|line| line.strip_prefix("diff --git a/"))
            .filter_map(|names| names.split_once(" b/"));
        [
            stat.map(|(name, _)| name.trim().to_owned()).collect(),
            patch.map(|(name, _)| name.to_owned()).collect(),
        ]
    }
}

/// `committed_body` cuts the body of the step whose first line is `first` from the committed
/// workflow and compares no line of the workflow with the frame. The contract cases hold the step's
/// keys; these cases judge what the body does, so they reach their own assertions on a body that
/// reads other variables than the frame's keys pass.
pub fn committed_body(first: &str) -> String {
    let workflow = Workflow::read();
    let lines = &workflow.lines;
    let first = only(lines, first);
    let behind = lines[first + 1..].iter();
    let behind = behind
        .take_while(|line| !line.starts_with("      - "))
        .count();
    shell_text(&workflow.source(&lines[first..=first + behind]))
}

/// `checked_out` makes a scratch directory under `root`, writes `stand_in` as the program `name`
/// into its `bin/`, and checks `head` out one commit deep from the history into its `checkout/`,
/// as the workflow's checkout step does. It returns the directory and the `PATH` that holds `bin/`
/// first.
///
/// # Panics
///
/// `checked_out` panics where the checkout cannot be made.
fn checked_out(
    root: &Path,
    repository: &Repository,
    head: &str,
    name: &str,
    stand_in: &str,
) -> (Tree, OsString) {
    let scratch = Tree::under(root);
    let root = scratch.path();
    let binaries = root.join("bin");
    directory(&binaries);
    executable(&binaries.join(name), stand_in);
    let path = on_path(&binaries);
    first(&binaries, &path, name);
    let checkout = root.join("checkout");
    let (init, remote) = (["init", "-q", "--template="], ["remote", "add", "origin"]);
    repository.run(root, &init, &[&checkout]);
    // The diff step writes `info/attributes`, and a repository made from no template holds no `info`.
    directory(&checkout.join(".git/info"));
    repository.run(&checkout, &remote, &[&repository.top]);
    crate::pre_push_checks::push::unpacked(&checkout);
    let fetch = ["fetch", "-q", "--depth=1", "origin", head];
    repository.run(&checkout, &fetch, &[]);
    let detach = ["checkout", "-q", "--detach", "FETCH_HEAD"];
    repository.run(&checkout, &detach, &[]);
    // The pinned checkout step runs this traversal when it removes its credentials, and git refuses
    // it for a tree that holds a gitlink with no mapping in `.gitmodules`.
    let traversal = ["submodule", "foreach", "--quiet", "true"];
    repository.run(&checkout, &traversal, &[]);
    (scratch, path)
}

/// `shell` writes `body` to the file `step.sh` of `scratch`, outside the checkout, and returns the
/// command `bash -e <file>` in the checkout. The hosted runner starts a step so where the step names no
/// `shell` and neither the workflow nor the job sets `defaults.run.shell`. The child gets `path` as its
/// `PATH`, the Git variables of the history's repository, the job's `STABLE`, `RUNNER_TEMP` as the
/// scratch directory, and no other variable of the test process; a caller adds the variables of its
/// step.
fn shell(scratch: &Tree, repository: &Repository, path: OsString, body: &str) -> Command {
    let isolated = repository.command("git");
    let git = isolated.get_envs().filter_map(|(name, value)| {
        let kept = name.as_encoded_bytes().starts_with(b"GIT_");
        value.filter(|_| kept).map(|value| (name, value))
    });
    let script = scratch.path().join("step.sh");
    write(&script, body);
    let mut command = bash(&path);
    command
        .arg("-e")
        .arg(script)
        .current_dir(scratch.path().join("checkout"))
        .env_clear()
        .envs(git)
        .env("PATH", path)
        .env("STABLE", STABLE)
        .env("RUNNER_TEMP", scratch.path());
    command
}

/// `stepped` checks `head` out with [`checked_out`] and writes an empty file named with the landed
/// commit's id at the checkout's top, as a head that holds a path of that name leaves one: git
/// refuses a revision that is also a file's name unless `--` stands behind the revisions. That id
/// is the commit the diff starts from for the head that merged it, the head itself where the head
/// is the landed commit, and no revision of the diff for any other head. It then runs the committed
/// body of the diff step there through [`shell`], with the `gh` stand-in first on `PATH` and the
/// step's variables set for an event whose base commit is `event_base` and whose base ref is
/// `BASE_REF`. The child gets the step's variables and `HISTORY` for the stand-in beside what
/// [`shell`] gives it. It returns the review directory with what the child left: its status and
/// both its streams.
///
/// # Panics
///
/// `stepped` panics where the checkout cannot be made.
fn stepped(root: &Path, history: &History, head: &str) -> (Review, Output) {
    let repository = &history.repository;
    let (scratch, path) = checked_out(root, repository, head, "gh", GH);
    write(&scratch.path().join("checkout").join(&history.landed), "");
    let mut command = shell(&scratch, repository, path, &committed_body(DIFF_STEP));
    command
        .env("GH_TOKEN", "token")
        .env("GITHUB_REPOSITORY", REPO)
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env("BASE_SHA", &history.event_base)
        .env("BASE_REF", BASE_REF)
        .env("HEAD_SHA", head)
        .env("HISTORY", &repository.top);
    let run = bounded(command, LIMIT);
    (Review(scratch), run)
}

/// `formatted` checks `checkout` out with [`checked_out`], fetches `merge_base` one commit deep and
/// writes it to the review directory's `merge-base`, as the diff step does ahead of the format step. It
/// then runs the committed body of the format step through [`shell`] with `head` as the reviewed head,
/// which is `checkout` but for a head that names no object, and `rustup` as the program of that name
/// first on `PATH`, and returns the review directory with what the child left.
///
/// # Panics
///
/// `formatted` panics where the checkout or the fetch cannot be made.
fn formatted(
    root: &Path,
    history: &History,
    checkout: &str,
    merge_base: &str,
    head: &str,
    rustup: &str,
) -> (Review, Output) {
    let repository = &history.repository;
    let (scratch, path) = checked_out(root, repository, checkout, "rustup", rustup);
    let fetch = ["fetch", "-q", "--depth=1", "origin", merge_base];
    repository.run(&scratch.path().join("checkout"), &fetch, &[]);
    let review = scratch.path().join("review");
    directory(&review);
    write(&review.join("merge-base"), &format!("{merge_base}\n"));
    let mut command = shell(&scratch, repository, path, &committed_body(FORMAT_STEP));
    command.env("GITHUB_SHA_HEAD", head);
    let run = bounded(command, LIMIT);
    (Review(scratch), run)
}

/// `reviewed` is [`stepped`] for a run that passes. Git's fetch names its origin on standard error,
/// so the child's standard error is read as text only for the message of a failed run, a byte
/// outside UTF-8 as U+FFFD.
///
/// # Panics
///
/// `reviewed` panics where [`stepped`] panics or the body exits with another status than 0.
fn reviewed(root: &Path, history: &History, head: &str) -> Review {
    let (review, run) = stepped(root, history, head);
    let failure = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(0), "{failure}");
    review
}

/// [`shell`] starts a body as the other launch of the suite does: as a script file, here outside the
/// checkout that the body runs in, and under `errexit` alone. [`LAUNCH`] states what each wrong start
/// prints in the place of [`launched`].
#[test]
fn a_body_on_real_git_starts_as_a_script_file_under_errexit_alone() {
    let repository = Repository::under(scratch_root(), "review-launch");
    let scratch = Tree::new();
    directory(&scratch.path().join("checkout"));
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let run = bounded(shell(&scratch, &repository, path, LAUNCH), LIMIT);
    let streams = [run.stdout, run.stderr].map(|stream| String::from_utf8_lossy(&stream).into());
    assert_eq!(
        (run.status.code(), streams),
        (Some(1), [launched(), String::new()])
    );
}

/// The base branch's tip holds the landed commit, so for the head that merged it the merge base is
/// that commit and the diff holds the head's own file alone; from the event's base commit the diff
/// would hold `landed.txt` as well. For the head that merged nothing the merge base with the tip is
/// the one with the event's base commit, and the stat and the patch are the ones git gives from it.
/// For the head that stands on the tip the merge base is the tip, and the step goes on to its
/// diffs: a body that also ends where the merge base is the base branch's tip fails that arm.
/// Each of the first three arms first holds the files that the stat and the patch name and the list
/// of the changed files, then the entries of the review directory, which are the merge base's file
/// and the diff's three files, so a body that writes a further file there, such as one that holds
/// the base branch's tip, is refused. It then holds the stat and the patch byte for byte to git's
/// own diff in the history from the arm's merge base, so a patch of headers alone is refused, and
/// then the merge base's file to its id and one line feed. The last arm is [`moved_gitlink`], which
/// states what it holds.
#[test]
fn the_diff_holds_the_heads_own_change_whatever_commit_the_event_names_as_its_base() {
    own_change_under(scratch_root());
}

/// `own_change_under` runs the arms of the case on real git with the history and each checkout
/// under `root`, and returns the directories it made there: the one that holds the history's
/// repository and the scratch directory of each arm.
pub fn own_change_under(root: &Path) -> Vec<PathBuf> {
    let history = history(root);
    let repository = &history.repository;
    let held = repository.top.parent();
    let mut made = vec![
        held.expect("the repository stands in a directory")
            .to_path_buf(),
    ];
    let own = || vec!["head.txt".to_owned()];
    let event_merge_base = repository.git(&["merge-base", &history.event_base, &history.alone]);
    let arms = [
        (
            &history.merged,
            &history.landed,
            "the head that merged the landed commit",
        ),
        (
            &history.alone,
            &event_merge_base,
            "the head that merged nothing",
        ),
        (
            &history.fresh,
            &history.tip,
            "the head that stands on the base branch's tip",
        ),
    ];
    for (head, base, arm) in arms {
        let review = reviewed(root, &history, head);
        made.push(review.0.path().to_path_buf());
        assert_eq!(
            review.files(),
            [own(), own()],
            "the files of the stat and of the patch for {arm}"
        );
        assert_eq!(
            review.held("pr.files"),
            "head.txt\n",
            "the list of the changed files for {arm}"
        );
        assert_eq!(
            super::names(&review.directory()),
            ["merge-base", "pr.diff", "pr.diffstat", "pr.files"],
            "the entries of the review directory for {arm}"
        );
        for (file, options) in [
            ("pr.diffstat", &["diff", "--stat"][..]),
            ("pr.diff", &["diff"][..]),
        ] {
            let diff = [options, &[base.as_str(), head.as_str()]].concat();
            // The runner returns git's standard output as git wrote it, with nothing trimmed.
            let written = String::from_utf8(repository.run(&repository.top, &diff, &[]));
            assert_eq!(
                review.held(file),
                written.expect("git writes UTF-8"),
                "{file} for {arm}, against git's diff from the merge base {base}"
            );
        }
        assert_eq!(
            review.held("merge-base"),
            format!("{base}\n"),
            "the merge base, for {arm}"
        );
    }
    made.push(moved_gitlink(root, &history));
    made
}

/// The arm of the head that moves a gitlink. The head's `.gitmodules` sets `ignore = all` for the
/// gitlink's path, so a diff that follows the head's settings holds `.gitmodules` alone. The stat,
/// the patch and the list each name the gitlink beside it, and the patch holds the commit the
/// gitlink left and the commit it moved to. The arm states the names itself: git's diff of the two
/// commits in the history's work tree, which stands on the base branch, reads no `.gitmodules` of
/// the head. Its last run is that diff in the head's checkout with no option for submodules, which
/// leaves the gitlink out: the head's setting hides the gitlink there, so the step's files hold it
/// by the step's own option. `moved_gitlink` returns the arm's scratch directory.
fn moved_gitlink(root: &Path, history: &History) -> PathBuf {
    let arm = "the head that moves a gitlink";
    let review = reviewed(root, history, &history.linked);
    let changed = || vec![".gitmodules".to_owned(), MODULE.to_owned()];
    assert_eq!(
        review.files(),
        [changed(), changed()],
        "the files of the stat and of the patch for {arm}"
    );
    assert_eq!(
        review.held("pr.files"),
        format!(".gitmodules\n{MODULE}\n"),
        "the list of the changed files for {arm}"
    );
    let moved = format!("-Subproject commit {OLD_LINK}\n+Subproject commit {NEW_LINK}\n");
    let patch = review.held("pr.diff");
    assert!(
        patch.contains(&moved),
        "the patch for {arm} names the commit the gitlink left and the commit it moved to: {patch}"
    );
    let unset = ["diff", "--name-only", &history.event_base, &history.linked];
    assert_eq!(
        String::from_utf8(history.repository.run(&review.checkout(), &unset, &[]))
            .expect("git writes UTF-8"),
        ".gitmodules\n",
        "git's diff in the checkout of {arm}, with no option for submodules, leaves the gitlink out"
    );
    review.0.path().to_path_buf()
}

/// git shortens a path in the stat to the columns it gives a name, so the stat names no file whole
/// that it shortened. The list holds one path a line, none shortened: the case reads the name from
/// the list file, holds the stat's path to be `...` and a proper end of that name, which is not empty,
/// and then holds the name and the patch's name to the committed path. A stat of names three columns
/// wide keeps no end of a name.
#[test]
fn a_path_that_the_stat_shortens_stands_whole_in_the_list() {
    let root = scratch_root();
    let history = history(root);
    let review = reviewed(root, &history, &history.long);
    let listed = review.held("pr.files");
    let name = listed.strip_suffix('\n');
    let name = name.unwrap_or_else(|| panic!("the list ends with a line feed: {listed:?}"));
    let [stat, patch] = review.files();
    let [shortened] = &stat[..] else {
        panic!("the stat names one file: {stat:?}")
    };
    let kept = shortened.strip_prefix("...");
    let kept = kept.unwrap_or_else(|| panic!("git shortens the stat's path: {shortened:?}"));
    assert!(
        !kept.is_empty() && kept.len() < name.len() && name.ends_with(kept),
        "the stat's path {shortened:?} is the end of the list's name {name:?} and no more"
    );
    assert_eq!(name, LONG, "the list's name is the committed path, whole");
    assert_eq!(patch, [LONG], "the patch names the committed path");
}

/// Behind a pull request's merge the base branch's tip holds the head, so the merge base is the
/// head and a diff from it is empty for a change that the run did not read. The head here is the
/// landed commit, which the tip holds. The body ends with the status 1 behind its line for the
/// job's log, names the contained head on standard error and writes none of the diff's three
/// files: it makes no review directory, and no entry of any kind stands at that directory's path, a
/// link among them. Standard error holds that sentence alone, so the body ended ahead of its fetch,
/// which names its origin there.
#[test]
fn a_head_that_the_base_branchs_tip_holds_ends_the_step_with_no_diff() {
    let root = scratch_root();
    let history = history(root);
    let (review, run) = stepped(root, &history, &history.landed);
    let streams =
        [run.stdout, run.stderr].map(|stream| String::from_utf8_lossy(&stream).into_owned());
    assert_eq!(run.status.code(), Some(1), "{streams:?}");
    let logged = format!("base tip {}, merge base {}\n", history.tip, history.landed);
    let said = "the base branch's tip holds the head, so the merge base is the head and the run has \
                no change to review\n";
    assert_eq!(
        streams,
        [logged, said.to_owned()],
        "the body logs both ids and then names the contained head, and git's fetch writes nothing"
    );
    // The body ends ahead of the line that makes the review directory. The read does not follow a
    // link at that path, so an entry of any kind there fails the case.
    let made = std::fs::symlink_metadata(review.directory());
    assert!(
        matches!(&made, Err(error) if error.kind() == std::io::ErrorKind::NotFound),
        "the body made no review directory, so none of {DIFFS:?} stands: {made:?}"
    );
}

/// With its rename detection git's list of names holds a renamed file under its new name alone, and
/// git writes a name with a byte outside ASCII or a control character in its quoted form. The list
/// holds every path the diff touches, one a line: both names of the renamed file, the quoted name
/// as the patch's header writes it, and the name with a line feed as one quoted line. The patch
/// keeps the rename as one entry.
#[test]
fn the_list_holds_both_names_of_a_renamed_file_and_a_quoted_name_as_the_patch_writes_it() {
    let root = scratch_root();
    let history = history(root);
    let review = reviewed(root, &history, &history.renamed);
    let quoted = r#""caf\303\251.txt""#;
    let one_line = r#""line\nfeed.txt""#;
    assert_eq!(
        review.held("pr.files"),
        format!("base.txt\n{quoted}\n{one_line}\nmoved.txt\n"),
        "the list of the paths that the head's diff touches"
    );
    let patch = review.held("pr.diff");
    let headers = [
        r#"diff --git "a/caf\303\251.txt" "b/caf\303\251.txt""#,
        r#"diff --git "a/line\nfeed.txt" "b/line\nfeed.txt""#,
    ];
    assert!(
        headers
            .iter()
            .all(|header| patch.contains(&format!("{header}\n")))
            && patch.contains("rename from base.txt\nrename to moved.txt\n"),
        "the patch writes each quoted name as the list does and holds the rename as one entry: {patch}"
    );
}

/// rustfmt follows a symbolic link and answers a directory with an error, so the format step's
/// list holds the regular files among the changed paths whose names end in `.rs`, by each entry's
/// mode at the head. The head of the case changes one Rust file, renames one, adds one with the
/// execute bit, adds one whose name holds a line feed, adds a symbolic link named as a Rust file, turns
/// a Rust file into a gitlink and moves a gitlink named as a Rust file. The committed body of the
/// format step ends at status 0, its list holds the four regular files in the byte order of their
/// names, the renamed one under the name the head gives it, and the `rustup` stand-in's record shows
/// that rustfmt's arguments end with `--` and those files, each name whole. A
/// diff that detects renames writes the renamed file as one entry of two paths, of which the filter
/// prints the name the file left and passes over the entry behind it, and a filter that takes the
/// mode 100644 alone leaves the executable file out. The case first holds git's own summary of the
/// two commits, with rename detection on, to that rename and to the mode 100755 of the added file,
/// so the list holds both by the step's own `--no-renames` and by its second mode and not by a
/// scratch history that holds neither.
#[test]
fn the_format_steps_list_holds_the_regular_rust_files_of_the_head_alone() {
    let root = scratch_root();
    let history = history(root);
    let repository = &history.repository;
    let (base, head) = (history.rust_base.as_str(), history.rust_head.as_str());
    let summary = [
        "diff",
        "--summary",
        "-M",
        base,
        head,
        "--",
        "old.rs",
        "new.rs",
        "run.rs",
    ];
    assert_eq!(
        String::from_utf8(repository.run(&repository.top, &summary, &[]))
            .expect("git writes UTF-8"),
        " rename old.rs => new.rs (100%)\n create mode 100755 run.rs\n",
        "git's summary of the file that the head renames and of the one it adds with the execute bit"
    );
    let (review, run) = formatted(root, &history, head, base, head, RUSTUP);
    let failure = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(0), "{failure}");
    let files = "lib.rs\0line\nfeed.rs\0new.rs\0run.rs\0";
    assert_eq!(
        review.held("changed-rust-files"),
        files,
        "the list of the changed Rust files, each name behind a NUL"
    );
    let handed = format!("run\0{STABLE}\0rustfmt\0--check\0--edition\02024\0--\0{files}");
    assert_eq!(
        review.handed(),
        Some(handed.into_bytes()),
        "the arguments the step handed to the pinned toolchain's rustfmt"
    );
    assert_eq!(
        review.held("rustfmt.txt"),
        "checked\n\nrustfmt exit status: 0\n",
        "what the check printed, and the status line"
    );
}

/// The head adds one file to the merge base, and that file is no Rust file. The step ends at status 0
/// with an empty list and starts no rustfmt: the stand-in has no record, and no `rustfmt.txt` tells the
/// review of a check. A body that asks whether the list exists, and not whether it holds a name, starts
/// rustfmt with no file.
#[test]
fn a_head_with_no_changed_rust_file_leaves_an_empty_list_and_no_check() {
    let root = scratch_root();
    let history = history(root);
    let (base, head) = (history.event_base.as_str(), history.landed.as_str());
    let (review, run) = formatted(root, &history, head, base, head, RUSTUP);
    let failure = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(0), "{failure}");
    assert_eq!(review.held("changed-rust-files"), "");
    assert_eq!(review.handed(), None, "the step starts no rustfmt");
    assert_eq!(
        super::names(&review.directory()),
        ["changed-rust-files", "merge-base"]
    );
}

/// A failed format check is a finding of the review and no failure of the job: the step ends at status
/// 0, and the last line of `rustfmt.txt` holds the status of `xargs`: 123 where a command that it
/// started ended with a status from 1 to 125, and 124 where one ended with 255. A body that loses the
/// status reports a passed check, and one that writes a fixed status reports another failure.
#[test]
fn a_failed_format_check_leaves_its_status_on_the_last_line() {
    let root = scratch_root();
    let history = history(root);
    let (base, head) = (history.rust_base.as_str(), history.rust_head.as_str());
    for (ended, told) in [(1, 123), (255, 124)] {
        let failing = format!("{RUSTUP}exit {ended}\n");
        let (review, run) = formatted(root, &history, head, base, head, &failing);
        let failure = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.code(), Some(0), "{failure}");
        let checked = review.held("rustfmt.txt");
        let told = format!("rustfmt exit status: {told}");
        assert_eq!(checked.lines().last(), Some(told.as_str()));
    }
}

/// The list's `git diff` stands left of a pipe, so under `errexit` alone its failure passes, the list is
/// empty and the step ends at 0 as if the head changed no Rust file. The body sets `pipefail` itself.
/// The head's id here names no object, for which git ends at 128, and the step ends with that status and
/// starts no rustfmt.
#[test]
fn a_failed_diff_ends_the_format_step_with_no_check() {
    let root = scratch_root();
    let history = history(root);
    let absent = "3333333333333333333333333333333333333333";
    let (base, head) = (history.rust_base.as_str(), history.rust_head.as_str());
    let (review, run) = formatted(root, &history, head, base, absent, RUSTUP);
    assert_eq!(run.status.code(), Some(128), "{run:?}");
    assert_eq!(review.handed(), None, "the step starts no rustfmt");
    let made = super::names(&review.directory());
    assert!(!made.iter().any(|name| name == "rustfmt.txt"), "{made:?}");
}

/// The step writes its files into the review directory itself, so a file that a case finds there behind
/// a link is none that the step wrote.
#[test]
fn a_file_of_the_review_directory_behind_a_link_is_refused() {
    let review = Review(Tree::new());
    directory(&review.directory());
    write(&review.0.path().join("elsewhere"), "a patch\n");
    std::os::unix::fs::symlink("../elsewhere", review.path("pr.diff")).expect("the link is made");
    let refused = panic_of(|| review.held("pr.diff"));
    let refused = refused.expect("a file behind a link is refused");
    assert!(refused.contains("review/pr.diff: "), "{refused}");
}

/// The step makes the review directory itself, so a regular file that a case finds through a link in that
/// directory's place is none that the step wrote. The refusal names the directory and not the file.
#[test]
fn a_file_of_a_review_directory_that_is_a_link_is_refused_by_the_directorys_name() {
    let review = Review(Tree::new());
    let elsewhere = review.0.path().join("elsewhere");
    directory(&elsewhere);
    write(&elsewhere.join("pr.diff"), "a patch\n");
    std::os::unix::fs::symlink("elsewhere", review.directory()).expect("the link is made");
    let refused = panic_of(|| review.held("pr.diff"));
    let refused = refused.expect("a file behind a linked directory is refused");
    assert!(refused.ends_with("/review is a link"), "{refused}");
}
