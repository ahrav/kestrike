//! The diff step's body on real git. A scratch history holds the commit the base branch held at a pull
//! request's last event, a commit that branch took in behind it and two heads above the event's
//! commit: one that merged the landed commit and one that merged nothing. Each arm of the case runs the
//! committed body of the step `Diff of the reviewed commits` in a checkout of one head, one commit
//! deep as `actions/checkout` leaves it, with a stand-in for the code host that asks git in the
//! scratch history. The child carries the event's base commit and the base ref's name, as an event
//! does, so a body that reads either gets the event's value.

use std::path::Path;

use crate::pre_push_checks::repository::Repository;
use crate::restart::{bounded, executable};

use super::children::{LIMIT, decoded, first, on_path};
use super::workflow::{BASE_REF, REPO, Workflow};
use super::{Scratch, diff_body, directory, read};

/// The `gh` stand-in answers the two calls of the diff step by asking git in the repository that
/// `$HISTORY` names: for `api <repository>/git/ref/heads/<name> --jq .object.sha` the commit of the
/// branch `<name>`, and for `api <repository>/compare/<base>...<head> --jq .merge_base_commit.sha` the
/// merge base of the two commits. For any other arguments it prints nothing and exits 1.
const GH: &str = "#!/bin/sh\n\
[ \"$#\" -eq 4 ] && [ \"$1\" = api ] && [ \"$3\" = --jq ] || exit 1\n\
case \"$2 $4\" in\n\
  \"repos/$GITHUB_REPOSITORY/git/ref/heads/\"*' .object.sha')\n\
    git -C \"$HISTORY\" rev-parse --verify --quiet \"refs/heads/${2#*/git/ref/heads/}^{commit}\" ;;\n\
  \"repos/$GITHUB_REPOSITORY/compare/\"*...*' .merge_base_commit.sha')\n\
    pair=${2#*/compare/}\n\
    git -C \"$HISTORY\" merge-base \"${pair%%...*}\" \"${pair#*...}\" ;;\n\
  *) exit 1 ;;\n\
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

fn history() -> History {
    let repository = Repository::new("review-own-change");
    // The code host serves a commit by its id. A repository on disk serves the tips of its refs alone
    // until this setting stands, and the event's base commit is the tip of no branch here.
    repository.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let event_base = repository.commit(&[("base.txt", "base\n")]);
    repository.git(&["checkout", "-q", "-b", "landed"]);
    let landed = repository.commit(&[("landed.txt", "landed\n")]);
    repository.git(&["checkout", "-q", "-b", "head", &event_base]);
    let alone = repository.commit(&[("head.txt", "head\n")]);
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
    /// `held` reads the file `name` of the review directory.
    fn held(&self, name: &str) -> String {
        read(&self.0.path().join("review").join(name))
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

/// `git` runs `git args` in `directory` with the environment of the history's repository.
///
/// # Panics
///
/// `git` panics where the command cannot start or fails.
fn git(history: &History, directory: &Path, args: &[&str]) {
    let mut command = history.repository.command("git");
    let output = command.current_dir(directory).args(args).output();
    let output = output.expect("git starts");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `reviewed` checks `head` out one commit deep from the history, as the workflow's checkout step
/// does, and runs the committed body of the diff step there as `bash --noprofile --norc -eo pipefail
/// -c <body>`, with the `gh` stand-in first on `PATH` and the step's variables set for an event whose
/// base commit is `event_base` and whose base ref is `BASE_REF`.
///
/// # Panics
///
/// `reviewed` panics where the checkout cannot be made or the body exits with another status than 0.
fn reviewed(history: &History, head: &str) -> Review {
    let scratch = Scratch::new();
    let root = scratch.path();
    let binaries = root.join("bin");
    directory(&binaries);
    executable(&binaries.join("gh"), GH);
    let path = on_path(&binaries);
    first(&binaries, &path, "gh");
    let checkout = root.join("checkout");
    let origin = history.repository.top.to_str();
    let origin = origin.expect("the scratch root's path is UTF-8");
    git(history, root, &["init", "-q", "--template=", "checkout"]);
    // The step writes `info/attributes`, and a repository made from no template holds no `info`.
    directory(&checkout.join(".git/info"));
    git(history, &checkout, &["remote", "add", "origin", origin]);
    git(
        history,
        &checkout,
        &["fetch", "-q", "--depth=1", "origin", head],
    );
    git(
        history,
        &checkout,
        &["checkout", "-q", "--detach", "FETCH_HEAD"],
    );
    let body = diff_body(&Workflow::read());
    let mut command = history.repository.command("bash");
    command
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", &body])
        .current_dir(&checkout)
        .env("PATH", path)
        .env("GH_TOKEN", "token")
        .env("GITHUB_REPOSITORY", REPO)
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env("BASE_SHA", &history.event_base)
        .env("BASE_REF", BASE_REF)
        .env("HEAD_SHA", head)
        .env("RUNNER_TEMP", root)
        .env("HISTORY", &history.repository.top);
    let run = decoded(bounded(command, LIMIT));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    Review(scratch)
}

/// The base branch's tip holds the landed commit, so for the head that merged it the merge base is
/// that commit and the diff holds the head's own file alone; from the event's base commit the diff
/// would hold `landed.txt` as well. For the head that merged nothing the merge base with the tip is
/// the one with the event's base commit, and the stat and the patch are the ones git gives from it.
#[test]
fn the_diff_holds_the_heads_own_change_whatever_commit_the_event_names_as_its_base() {
    let history = history();
    let own = || vec!["head.txt".to_owned()];
    let ids = |review: &Review| [review.held("base-tip"), review.held("merge-base")];
    let line = |id: &str| format!("{id}\n");

    let review = reviewed(&history, &history.merged);
    assert_eq!(
        review.files(),
        [own(), own()],
        "the files of the stat and of the patch for the head that merged the landed commit"
    );
    assert_eq!(
        ids(&review),
        [line(&history.tip), line(&history.landed)],
        "the tip of the base branch and the merge base, for the head that merged the landed commit"
    );

    let review = reviewed(&history, &history.alone);
    let repository = &history.repository;
    let today = repository.git(&["merge-base", &history.event_base, &history.alone]);
    assert_eq!(review.files(), [own(), own()]);
    for (file, mut diff) in [
        ("pr.diffstat", vec!["diff", "--stat"]),
        ("pr.diff", vec!["diff"]),
    ] {
        diff.extend([today.as_str(), history.alone.as_str()]);
        assert_eq!(
            review.held(file).trim(),
            repository.git(&diff),
            "{file} for the head that merged nothing, against git's diff from the event's merge base"
        );
    }
    assert_eq!(
        ids(&review),
        [line(&history.tip), line(&today)],
        "the tip of the base branch and the merge base, for the head that merged nothing"
    );
}
