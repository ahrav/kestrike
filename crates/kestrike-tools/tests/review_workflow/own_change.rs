//! The diff step's body on real git. A scratch history holds the commit the base branch held at a pull
//! request's last event, a commit that branch took in behind it and five heads above the event's
//! commit: one that merged the landed commit, one that merged nothing, one that moves a gitlink under
//! a `.gitmodules` that hides it, one that adds a file at a path the stat shortens, and one that
//! renames a file and adds two names that git quotes. Each arm and each case runs the committed body
//! of the step `Diff of the reviewed commits` in a checkout of one head, one commit deep as
//! `actions/checkout` leaves it, with a stand-in for the code host that asks git in the scratch
//! history; the case of the contained head takes the landed commit as its head. The child carries
//! the event's base commit and the base ref's name, as an event does, so a body that reads either
//! gets the event's value.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::pre_push_checks::repository::Repository;
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

use super::children::{LIMIT, first, on_path};
use super::workflow::{BASE_REF, REPO, Workflow, only};
use super::{Scratch, directory, shell_text, write};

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

/// The path of the history's gitlink.
const MODULE: &str = "module";

/// The commit the gitlink names in every commit of the history but the head that moves it. git takes
/// a gitlink by its mode and its id and reads no commit behind it, so the id names no object.
const OLD_LINK: &str = "1111111111111111111111111111111111111111";

/// The commit the gitlink names at the head that moves it.
const NEW_LINK: &str = "2222222222222222222222222222222222222222";

/// The `.gitmodules` of every commit of the history but the head that moves the gitlink: it maps
/// the gitlink's path and names no setting for a diff. git's submodule commands refuse a tree that
/// holds a gitlink with no mapping, so no head of the history is such a tree.
const MAPPED: &str = "[submodule \"module\"]\n  path = module\n  url = ./module\n";

/// The `.gitmodules` of the head that moves the gitlink: under `ignore = all` for a path, git's diff
/// leaves that path's gitlink out unless the command line overrides the setting.
const GITMODULES: &str =
    "[submodule \"module\"]\n  path = module\n  url = ./module\n  ignore = all\n";

/// A path longer than the columns git gives a name in a stat of 80 columns.
const LONG: &str = "a-directory-with-a-long-name/a-directory-with-a-long-name/\
                    a-directory-with-a-long-name/a-file-with-a-long-name.txt";

/// A name with a byte outside ASCII, which git writes in its quoted form.
const ACCENTED: &str = "caf\u{e9}.txt";

/// A name with a line feed, which git writes in its quoted form, on one line.
const BROKEN: &str = "line\nfeed.txt";

/// The names of the diff's three files in the review directory.
const DIFFS: [&str; 3] = ["pr.diffstat", "pr.files", "pr.diff"];

/// A scratch history and the commits a review of it names. Every commit holds the gitlink
/// [`MODULE`] and a `.gitmodules` that maps it, and every commit but `linked` holds the gitlink at
/// [`OLD_LINK`] and [`MAPPED`] as that file.
struct History {
    repository: Repository,
    /// The commit the base branch held at the pull request's last event.
    event_base: String,
    /// The commit the base branch took in behind that event, which alone adds `landed.txt`.
    landed: String,
    /// The tip of the base branch: the merge of `landed` into `event_base`.
    tip: String,
    /// A head above `event_base` that adds `head.txt` and merged nothing.
    alone: String,
    /// A head above `alone` that merged `landed`.
    merged: String,
    /// A head above `event_base` that sets `.gitmodules` to [`GITMODULES`] and moves the gitlink to
    /// [`NEW_LINK`].
    linked: String,
    /// A head above `event_base` that adds the one file [`LONG`].
    long: String,
    /// A head above `event_base` that renames `base.txt` to `moved.txt` and adds the files
    /// [`ACCENTED`] and [`BROKEN`].
    renamed: String,
}

/// `history` builds the scratch history under `root` as [`super::checked`] returns it, and leaves
/// its work tree on the base branch.
fn history(root: &Path) -> History {
    let root = super::checked(root);
    let repository = Repository::under(&root, "review-own-change");
    let link = |id: &str| format!("160000,{id},{MODULE}");
    repository.git(&["update-index", "--add", "--cacheinfo", &link(OLD_LINK)]);
    let event_base = repository.commit(&[("base.txt", "base\n"), (".gitmodules", MAPPED)]);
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
    repository.git(&["checkout", "-q", "-b", "linked", &event_base]);
    repository.git(&["update-index", "--cacheinfo", &link(NEW_LINK)]);
    let linked = repository.commit(&[(".gitmodules", GITMODULES)]);
    repository.git(&["checkout", "-q", "-b", "long", &event_base]);
    let long = repository.commit(&[(LONG, "long\n")]);
    repository.git(&["checkout", "-q", "-b", "renamed", &event_base]);
    repository.git(&["mv", "base.txt", "moved.txt"]);
    let renamed = repository.commit(&[(ACCENTED, "named\n"), (BROKEN, "fed\n")]);
    repository.git(&["checkout", "-q", BASE_REF]);
    History {
        repository,
        event_base,
        landed,
        tip,
        alone,
        merged,
        linked,
        long,
        renamed,
    }
}

/// The review directory that one run of the step's body wrote.
struct Review(Scratch);

impl Review {
    /// `held` reads the file `name` of the review directory as it is written, with no line ending
    /// changed: the format step's read of `merge-base` drops the line feeds at its end and passes the
    /// rest on to git, a carriage return among it.
    fn held(&self, name: &str) -> String {
        let path = self.path(name);
        let text = std::fs::read_to_string(&path);
        text.unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// The path of the file `name` of the review directory.
    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join("review").join(name)
    }

    /// The checkout of the head that the body ran in.
    fn checkout(&self) -> PathBuf {
        self.0.path().join("checkout")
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

/// `committed_body` cuts the diff step's body from the committed workflow by the step's first line
/// and compares no line of the workflow with the frame. The contract cases hold the step's keys; this
/// case judges what the body does, so it reaches its own assertions on a body that reads other
/// variables than the frame's keys pass.
fn committed_body() -> String {
    let lines = Workflow::read().lines;
    let first = only(&lines, "      - name: Diff of the reviewed commits");
    let behind = lines[first + 1..].iter();
    let behind = behind.take_while(|line| !line.starts_with("      - "));
    let step: Vec<&str> = std::iter::once(&lines[first])
        .chain(behind)
        .map(String::as_str)
        .collect();
    shell_text(&step.join("\n"))
}

/// `git_in` runs `git args paths` in `directory` with the history's environment and fails the case
/// unless it passes. A path goes to git as an `OsStr`, as the file system holds it, so a name
/// outside UTF-8 reaches git whole.
fn git_in(repository: &Repository, directory: &Path, args: &[&str], paths: &[&Path]) {
    let mut command = repository.command("git");
    command.current_dir(directory).args(args).args(paths);
    let output = command.output().expect("git starts");
    let failure = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?} {paths:?}: {failure}");
}

/// `stepped` checks `head` out one commit deep from the history, as the workflow's checkout step
/// does, in a scratch directory under `root`, and writes an empty file named with the landed
/// commit's id at the checkout's top, as a head
/// that holds a path of that name leaves one: git refuses a revision that is also a file's name
/// unless `--` stands behind the revisions. That id is the commit the diff starts from for the head
/// that merged it, the head itself where the head is the landed commit, and no revision of the
/// diff for any other head. It then runs the
/// committed body of the diff step there as
/// `bash --noprofile --norc -eo pipefail -c <body>`, with the `gh` stand-in first on `PATH` and the
/// step's variables set for an event whose base commit is `event_base` and whose base ref is
/// `BASE_REF`. The child gets `PATH`, the Git variables of the history's repository, the step's
/// variables and `HISTORY` for the stand-in, and no other variable of the test process. It returns
/// the review directory with what the child left: its status and both its streams.
///
/// # Panics
///
/// `stepped` panics where the checkout cannot be made.
fn stepped(root: &Path, history: &History, head: &str) -> (Review, Output) {
    let scratch = Scratch::under(root);
    let root = scratch.path();
    let binaries = root.join("bin");
    directory(&binaries);
    executable(&binaries.join("gh"), GH);
    let path = on_path(&binaries);
    first(&binaries, &path, "gh");
    let repository = &history.repository;
    let checkout = root.join("checkout");
    let (init, remote) = (["init", "-q", "--template="], ["remote", "add", "origin"]);
    git_in(repository, root, &init, &[&checkout]);
    // The step writes `info/attributes`, and a repository made from no template holds no `info`.
    directory(&checkout.join(".git/info"));
    git_in(repository, &checkout, &remote, &[&repository.top]);
    let fetch = ["fetch", "-q", "--depth=1", "origin", head];
    git_in(repository, &checkout, &fetch, &[]);
    let detach = ["checkout", "-q", "--detach", "FETCH_HEAD"];
    git_in(repository, &checkout, &detach, &[]);
    write(&checkout.join(&history.landed), "");
    let isolated = repository.command("git");
    let git = isolated.get_envs().filter_map(|(name, value)| {
        let kept = name.as_encoded_bytes().starts_with(b"GIT_");
        value.filter(|_| kept).map(|value| (name, value))
    });
    let mut command = Command::new("bash");
    command
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c"])
        .arg(committed_body())
        .current_dir(&checkout)
        .env_clear()
        .envs(git)
        .env("PATH", path)
        .env("GH_TOKEN", "token")
        .env("GITHUB_REPOSITORY", REPO)
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env("BASE_SHA", &history.event_base)
        .env("BASE_REF", BASE_REF)
        .env("HEAD_SHA", head)
        .env("RUNNER_TEMP", root)
        .env("HISTORY", &repository.top);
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

/// `written` returns the standard output of `git args` in `directory`, with the history's
/// environment, as git wrote it, with nothing trimmed.
///
/// # Panics
///
/// git does not start, fails, or writes bytes outside UTF-8.
fn written(repository: &Repository, directory: &Path, args: &[&str]) -> String {
    let mut command = repository.command("git");
    let output = command.current_dir(directory).args(args).output();
    let output = output.expect("git starts");
    let failure = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {failure}");
    String::from_utf8(output.stdout).expect("git writes UTF-8")
}

/// The base branch's tip holds the landed commit, so for the head that merged it the merge base is
/// that commit and the diff holds the head's own file alone; from the event's base commit the diff
/// would hold `landed.txt` as well. For the head that merged nothing the merge base with the tip is
/// the one with the event's base commit, and the stat and the patch are the ones git gives from it.
/// Each of the first two arms first holds the files that the stat and the patch name and the list of
/// the changed files, then the stat and the patch byte for byte to git's own diff in the history
/// from the arm's merge base, so a patch of headers alone is refused, and then the merge base's file
/// to its id and one line feed. The last arm is [`moved_gitlink`], which states what it holds.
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
        for (file, options) in [
            ("pr.diffstat", &["diff", "--stat"][..]),
            ("pr.diff", &["diff"][..]),
        ] {
            let diff = [options, &[base.as_str(), head.as_str()]].concat();
            assert_eq!(
                review.held(file),
                written(repository, &repository.top, &diff),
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
        written(&history.repository, &review.checkout(), &unset),
        ".gitmodules\n",
        "git's diff in the checkout of {arm}, with no option for submodules, leaves the gitlink out"
    );
    review.0.path().to_path_buf()
}

/// git shortens a path in the stat to the columns it gives a name, so the stat names no file whole
/// that it shortened. The list holds one path a line, none shortened: the case reads the name from
/// the list file, holds the stat's path to be `...` and a proper end of that name, and then holds
/// the name and the patch's name to the committed path.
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
        kept.len() < name.len() && name.ends_with(kept),
        "the stat's path {shortened:?} is the end of the list's name {name:?} and no more"
    );
    assert_eq!(name, LONG, "the list's name is the committed path, whole");
    assert_eq!(patch, [LONG], "the patch names the committed path");
}

/// Behind a pull request's merge the base branch's tip holds the head, so the merge base is the
/// head and a diff from it is empty for a change that the run did not read. The head here is the
/// landed commit, which the tip holds. The body ends with the status 1 behind its line for the
/// job's log, names the contained head on standard error and writes none of the diff's three
/// files: no entry of any kind stands at one of their names, a link among them. Standard error
/// holds that sentence alone, so the body ended ahead of its fetch, which names its origin there.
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
    let left: Vec<&str> = DIFFS
        .into_iter()
        .filter(|file| {
            let entry = std::fs::symlink_metadata(review.path(file));
            !matches!(entry, Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        })
        .collect();
    assert!(left.is_empty(), "the body wrote {left:?}");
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
    let header = r#"diff --git "a/caf\303\251.txt" "b/caf\303\251.txt""#;
    assert!(
        patch.contains(&format!("{header}\n"))
            && patch.contains("rename from base.txt\nrename to moved.txt\n"),
        "the patch writes the quoted name as the list does and holds the rename as one entry: {patch}"
    );
}
