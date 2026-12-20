//! The diff step's body on real git. A scratch history holds the commit the base branch held at a pull
//! request's last event, a commit that branch took in behind it and two heads above the event's
//! commit: one that merged the landed commit and one that merged nothing. Each arm of the case runs the
//! committed body of the step `Diff of the reviewed commits` in a checkout of one head, one commit
//! deep as `actions/checkout` leaves it, with a stand-in for the code host that asks git in the
//! scratch history. The child carries the event's base commit and the base ref's name, as an event
//! does, so a body that reads either gets the event's value.

use std::path::{Path, PathBuf};
use std::process::Command;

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

/// A scratch history and the commits a review of it names.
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
}

/// `history` builds the scratch history under `root`, which [`Repository::under`] judges ahead of
/// its first directory and resolves.
fn history(root: &Path) -> History {
    let repository = Repository::under(root, "review-own-change");
    let event_base = repository.commit(&[("base.txt", "base\n")]);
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
    History {
        repository,
        event_base,
        landed,
        tip,
        alone,
        merged,
    }
}

/// The review directory that one run of the step's body wrote.
struct Review(Scratch);

impl Review {
    /// `held` reads the file `name` of the review directory as it is written, with no line ending
    /// changed: the format step's read of `merge-base` drops the line feeds at its end and passes the
    /// rest on to git, a carriage return among it.
    fn held(&self, name: &str) -> String {
        let path = self.0.path().join("review").join(name);
        let text = std::fs::read_to_string(&path);
        text.unwrap_or_else(|error| panic!("{}: {error}", path.display()))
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

/// `reviewed` checks `head` out one commit deep from the history, as the workflow's checkout step
/// does, in a scratch directory under `root`, and writes an empty file named with the landed
/// commit's id at the checkout's top, as a head
/// that holds a path of that name leaves one: git refuses a revision that is also a file's name
/// unless `--` stands behind the revisions. That id is the commit the diff starts from for the head
/// that merged it, and no revision of the diff for the head that merged nothing. It then runs the
/// committed body of the diff step there as
/// `bash --noprofile --norc -eo pipefail -c <body>`, with the `gh` stand-in first on `PATH` and the
/// step's variables set for an event whose base commit is `event_base` and whose base ref is
/// `BASE_REF`. The child gets `PATH`, the Git variables of the history's repository, the step's
/// variables and `HISTORY` for the stand-in, and no other variable of the test process. Git's fetch
/// names its origin on standard error, so the child's standard error is read as text only for the
/// message of a failed run, a byte outside UTF-8 as U+FFFD.
///
/// # Panics
///
/// `reviewed` panics where the checkout cannot be made or the body exits with another status than 0.
fn reviewed(root: &Path, history: &History, head: &str) -> Review {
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
    let failure = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(0), "{failure}");
    Review(scratch)
}

/// `written` returns the standard output of `git args` in the history as git wrote it, with nothing
/// trimmed.
///
/// # Panics
///
/// git does not start, fails, or writes bytes outside UTF-8.
fn written(repository: &Repository, args: &[&str]) -> String {
    let output = repository.command("git").args(args).output();
    let output = output.expect("git starts");
    let failure = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {failure}");
    String::from_utf8(output.stdout).expect("git writes UTF-8")
}

/// The base branch's tip holds the landed commit, so for the head that merged it the merge base is
/// that commit and the diff holds the head's own file alone; from the event's base commit the diff
/// would hold `landed.txt` as well. For the head that merged nothing the merge base with the tip is
/// the one with the event's base commit, and the stat and the patch are the ones git gives from it.
/// Each arm first holds the files that the stat and the patch name, then the stat and the patch byte
/// for byte to git's own diff in the history from the arm's merge base, so a patch of headers alone
/// is refused, and then each id file to its id and one line feed.
#[test]
fn the_diff_holds_the_heads_own_change_whatever_commit_the_event_names_as_its_base() {
    own_change_under(scratch_root());
}

/// `own_change_under` runs both arms of the case on real git with the history and each checkout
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
        for (file, options) in [
            ("pr.diffstat", &["diff", "--stat"][..]),
            ("pr.diff", &["diff"][..]),
        ] {
            let diff = [options, &[base.as_str(), head.as_str()]].concat();
            assert_eq!(
                review.held(file),
                written(repository, &diff),
                "{file} for {arm}, against git's diff from the merge base {base}"
            );
        }
        assert_eq!(
            [review.held("base-tip"), review.held("merge-base")],
            [format!("{}\n", history.tip), format!("{base}\n")],
            "the tip of the base branch and the merge base, for {arm}"
        );
    }
    made
}
