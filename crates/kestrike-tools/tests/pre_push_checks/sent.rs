//! The hook announces each sent commit before scanning it once. A scan that refuses a tree or cannot judge
//! it fails the push with the scan's command, and the checks still run. The scan covers the commits
//! reachable from the pushed tips, minus those reachable from the push's bounds: the line's remote commit
//! where the clone holds it, and `refs/remotes/origin/main` in a clone whose `origin` has the project's
//! URL or the destination's remote-tracking refs in any other clone. A tip with a parent that no bound
//! reaches, and a push whose lines together send more than [`SENT_LIMIT`] commits, end the push with
//! exit 2 before any scan. Like the ref-line tests, the plan rows read the push plan's sent commits in
//! a child process.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use kestrike_tools::hook::{Check, Failure, Plan, SENT_LIMIT};

use super::chaos_checks::{CONTRACT_CHECK, contract, contract_command};
use super::file_size::{ROOM, appending, behind, started};
use super::lines::{fixture, line, planned};
use super::push::{
    BINARY, Fixture, Run, VERUS_PACKAGE, ZERO, executable, finished, signal_tool, spawn_with_input,
    which,
};
use super::repository::{child, id};

/// The check a file under `chaos/` selects at a tip above the base of [`Fixture::checking`].
const SELECTION: [&str; 2] = [CONTRACT_CHECK; 2];

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The project's repository, as the crate's manifest declares it.
pub(crate) const PROJECT: &str = env!("CARGO_PKG_REPOSITORY");

/// The second half of the refusal of a tip whose history no bound reaches: in a clone of the project, in
/// another clone for a destination that it lists as a remote, and there for every other destination.
const FETCH_MAIN: &str = "fetch main from origin and push again";
const FETCH: &str = "fetch the destination with pruning and push again";
const BY_NAME: &str = "the destination's name selects no remote-tracking ref of this clone, so push to it \
                       by the name of a remote whose refs this clone has fetched";

/// `unscanned` is the line that refuses `tip` where no bound names a commit, ending in `remedy`.
fn unscanned(tip: &str, remedy: &str) -> String {
    format!(
        "pre-push: {tip}: its history was not scanned: this clone knows no commit that the destination \
         holds; {remedy}\n"
    )
}

/// `spellings` returns URLs that name the project's host and path, the last with the host in upper
/// case, then texts that name another place or none: a longer path, another owner, another host, a host
/// with a port, a host with a trailing dot, a path in upper case, a local path, a bare word, a
/// host that ends at `?` or at `#` ahead of the project's, a `file` URL, a local path with a colon behind
/// the project's host, and a remote helper's form.
fn spellings() -> (Vec<String>, Vec<String>) {
    let place = PROJECT
        .strip_prefix("https://")
        .expect("the manifest declares an https URL");
    let (host, path) = place.split_once('/').expect("the URL has a path");
    let name = path.rsplit('/').next().expect("the path has a last part");
    let project = vec![
        PROJECT.to_owned(),
        format!("{PROJECT}.git"),
        format!("{PROJECT}/"),
        format!("{PROJECT}.git/"),
        format!("https://someone@{place}.git"),
        format!("ssh://git@{place}.git"),
        format!("git://{place}"),
        format!("git@{host}:{path}.git"),
        format!("{host}:{path}"),
        format!("https://{}/{path}", host.to_ascii_uppercase()),
    ];
    let other = vec![
        format!("{PROJECT}-fork"),
        format!("https://{host}/someone/{name}"),
        format!("https://mirror.example/{path}"),
        format!("ssh://git@{host}:22/{path}"),
        format!("https://{host}./{path}"),
        format!("https://{host}/{}", path.to_ascii_uppercase()),
        format!("/srv/git/{path}"),
        "elsewhere".to_owned(),
        format!("https://mirror.example?@{place}"),
        format!("https://mirror.example#@{place}"),
        format!("file://{place}"),
        format!("/srv/x@{host}:{path}"),
        format!("helper::{PROJECT}"),
    ];
    (project, other)
}

/// `tracks_an_unrelated_root` gives the clone that `git` runs in one remote-tracking ref of `origin`, at
/// a root commit of its own. A push to `origin` then has a bound that names a commit and reaches none
/// of a tip's history, so a line with the null remote id keeps no comparison base and sends every commit
/// its tip reaches.
pub(crate) fn tracks_an_unrelated_root(git: impl Fn(&[&str]) -> String) {
    let root = git(&["commit-tree", EMPTY_TREE, "-m", "an unrelated root"]);
    git(&["update-ref", "refs/remotes/origin/unrelated", &root]);
}

fn announced(commit: &str) -> String {
    format!(
        "pre-push: {}: tool.sh scan-research-artifacts",
        &commit[..12]
    )
}

fn failed(commit: &str) -> String {
    format!("failed: scripts/tool.sh scan-research-artifacts --head {commit}")
}

/// `pushed_to` starts the tool with the destination `to`, where [`Fixture::push`] names `origin`.
pub(crate) fn pushed_to(fx: &Fixture, to: &str, pairs: &[(&str, &str)]) -> Run {
    pushed_at(fx, to, "url", pairs)
}

/// Git passes the destination URL (`url`) as the pre-push hook's second argument.
pub(crate) fn pushed_at(fx: &Fixture, to: &str, url: &str, pairs: &[(&str, &str)]) -> Run {
    let mut command = fx.command(BINARY);
    command.arg(&fx.top).args(["pre-push-checks", to, url]);
    finished(spawn_with_input(&mut command, Fixture::input(pairs)))
}

fn swept(run: &Run) -> Vec<String> {
    run.stderr
        .lines()
        .filter_map(|line| line.strip_prefix("pre-push: "))
        .filter_map(|line| line.strip_suffix(": tool.sh scan-research-artifacts"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_pushed_tip_that_holds_a_bench_target_fails_the_push_and_the_checks_still_run() {
    let fx = Fixture::checking();
    let manifest = "[package]\nname = \"demo\"\n\n[[bench]]\nname = \"paths\"\npath = \"src/bench.rs\"\nharness = false\n";
    let head = fx.commit(&[
        ("crates/demo/Cargo.toml", manifest),
        ("chaos/notes.md", "n\n"),
    ]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("refuses bench-target:crates/demo/Cargo.toml paths\n"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert!(
        !run.stderr
            .contains("failed: scripts/tool.sh scan-weakened-tests"),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), SELECTION);
    let scanned = run
        .stderr
        .find(&announced(&head))
        .expect("the scan is announced");
    let refused = run
        .stderr
        .find("refuses bench-target:")
        .expect("the scan refuses the tree");
    let checked = run
        .stderr
        .find(&format!(
            "pre-push: {}: {}",
            &head[..12],
            contract_command()
        ))
        .expect("the contract check is announced");
    assert!(scanned < refused && refused < checked, "{}", run.stderr);
}

#[test]
fn a_tip_the_artifact_rule_allows_passes_the_push() {
    let fx = Fixture::new();
    let manifest = "[package]\nname = \"demo\"\n\n[lib]\nbench = false\n\n[[test]]\nname = \"worker\"\npath = \"src/worker.rs\"\nharness = false\n";
    let head = fx.commit(&[
        ("crates/demo/Cargo.toml", manifest),
        ("crates/demo/src/workbench.rs", "\n"),
        ("crates/demo/src/benches.rs", "\n"),
        ("docs/profile.data", "\n"),
    ]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains(&announced(&head)), "{}", run.stderr);
    assert!(!run.stderr.contains("refuses"), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn a_tip_without_a_comparison_base_is_scanned_for_research_artifacts() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    let head = fx.commit(&[("crates/demo/benches/hot.rs", "fn main() {}\n")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.contains(
            "refuses benches-path:crates/demo/benches/hot.rs lies under a benches directory\n"
        ),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(run.reconciled(&head), "{}", run.stderr);
}

#[test]
fn a_profiler_s_output_the_push_did_not_add_is_refused_in_the_pushed_tip_s_tree() {
    let fx = Fixture::new();
    let held = fx.commit(&[("perf.data", "\n")]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("refuses profile-output:perf.data is named as perf data\n"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn each_pushed_tip_is_scanned_for_research_artifacts_and_the_checkout_is_not() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("a.folded", "\n")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let clean = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&clean, &fx.base), (&planted, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("refuses profile-output:a.folded is named as folded stacks\n"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&planted)), "{}", run.stderr);
    assert!(!run.stderr.contains(&failed(&clean)), "{}", run.stderr);
    let run = fx.push(&[(&clean, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    fx.git(&["checkout", "-q", "--detach", &planted]);
    let run = fx.push(&[(&clean, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
}

#[test]
fn a_pushed_commit_with_a_research_artifact_fails_a_push_whose_tip_removed_it() {
    let fx = Fixture::new();
    let planted = fx.commit(&[
        ("perf.data", "\n"),
        ("crates/demo/benches/hot.rs", "fn main() {}\n"),
    ]);
    fx.git(&["rm", "-q", "--", "perf.data", "crates/demo/benches/hot.rs"]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    for refused in [
        "refuses profile-output:perf.data is named as perf data\n",
        "refuses benches-path:crates/demo/benches/hot.rs lies under a benches directory\n",
    ] {
        assert!(run.stderr.contains(refused), "{refused}: {}", run.stderr);
    }
    assert!(run.stderr.contains(&failed(&planted)), "{}", run.stderr);
    assert!(!run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert_eq!(fx.ran(), Vec::<String>::new());
}

#[test]
fn a_commit_the_destination_holds_is_not_scanned_again() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let removed = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let head = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    for held in ["the pushed ref", "a remote-tracking ref"] {
        if held == "a remote-tracking ref" {
            fx.git(&["update-ref", "refs/remotes/origin/other", &removed]);
        }
        let remote = if held == "the pushed ref" {
            removed.as_str()
        } else {
            ZERO
        };
        let run = fx.push(&[(&head, remote)]);
        assert_eq!(run.code, Some(0), "{held}: {}", run.stderr);
        assert_eq!(
            swept(&run),
            [head[..12].to_owned()],
            "{held}: {}",
            run.stderr
        );
    }
    fx.git(&["update-ref", "-d", "refs/remotes/origin/other"]);
    let control = fx.push(&[(&head, ZERO)]);
    assert_eq!(control.code, Some(1), "{}", control.stderr);
    assert!(
        control.stderr.contains(&failed(&planted)),
        "{}",
        control.stderr
    );
}

/// The clone has the project's URL for `origin` in the first arm and another repository's in the second
/// and the third has none. A push to `origin` is bounded by the refs of `origin` in each, so the branch's
/// own commit is the one scanned and the commit of `main` that holds `perf.data` is not.
#[test]
fn a_topic_branch_to_origin_scans_the_branch_s_own_commits() {
    let fx = Fixture::new();
    fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let main = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    let topic = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    let (project, other) = spellings();
    for url in [Some(&project[0]), Some(&other[1]), None] {
        match url {
            Some(url) => fx.git(&["config", "remote.origin.url", url]),
            None => fx.git(&["config", "--unset", "remote.origin.url"]),
        };
        let run = fx.push(&[(&topic, ZERO)]);
        assert_eq!(run.code, Some(0), "{url:?}: {}", run.stderr);
        assert_eq!(
            swept(&run),
            [topic[..12].to_owned()],
            "{url:?}: {}",
            run.stderr
        );
    }
}

/// The fork's remote-tracking ref stands at the fixture's base, behind `origin/main`, whose history
/// holds `perf.data` in one commit. With each spelling of the project's URL for `origin`, the commits
/// of `origin/main` are not sent to the scan and the branch's own commit is. With each URL of another
/// place, and with no URL, the fork's refs bound the range alone and the commit that holds `perf.data`
/// fails the push.
#[test]
fn a_topic_branch_to_a_lagging_fork_from_a_clone_of_the_project_scans_no_commit_of_main() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let main = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    fx.git(&["config", "remote.fork.url", "elsewhere"]);
    fx.git(&["update-ref", "refs/remotes/fork/main", &fx.base]);
    let topic = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    let (project, other) = spellings();
    for url in &project {
        fx.git(&["config", "remote.origin.url", url]);
        let run = pushed_to(&fx, "fork", &[(&topic, ZERO)]);
        assert_eq!(run.code, Some(0), "{url}: {}", run.stderr);
        assert_eq!(
            swept(&run),
            [topic[..12].to_owned()],
            "{url}: {}",
            run.stderr
        );
    }
    let sent = [&topic, &main, &planted].map(|commit| commit[..12].to_owned());
    for url in other.iter().map(Some).chain([None]) {
        match url {
            Some(url) => fx.git(&["config", "remote.origin.url", url]),
            None => fx.git(&["config", "--unset", "remote.origin.url"]),
        };
        let run = pushed_to(&fx, "fork", &[(&topic, ZERO)]);
        assert_eq!(run.code, Some(1), "{url:?}: {}", run.stderr);
        assert_eq!(swept(&run), sent, "{url:?}: {}", run.stderr);
        assert!(
            run.stderr.contains(&failed(&planted)),
            "{url:?}: {}",
            run.stderr
        );
    }
}

/// The remote `mirror` has a URL and no ref in the clone. In a clone of the project, `origin/main` at
/// the pushed tip bounds the range, so the push sends nothing to the scan. The control arm differs in
/// the URL of `origin` alone: no bound names a commit, and the push is refused before any scan.
#[test]
fn main_to_a_new_empty_remote_from_a_clone_of_the_project_sends_nothing_to_the_scan() {
    let fx = Fixture::new();
    fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let main = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    fx.git(&["config", "remote.mirror.url", "elsewhere"]);
    let (project, other) = spellings();
    fx.git(&["config", "remote.origin.url", &project[0]]);
    let run = pushed_to(&fx, "mirror", &[(&main, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(swept(&run).is_empty(), "{}", run.stderr);
    fx.git(&["config", "remote.origin.url", &other[1]]);
    let control = pushed_to(&fx, "mirror", &[(&main, ZERO)]);
    assert_eq!(control.code, Some(2), "{}", control.stderr);
    assert_eq!(control.stderr, unscanned(&main, FETCH));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// The clone's `origin` is a fork whose `main` holds `perf.data` in one commit, and `upstream` stands at
/// the fixture's base. The refs of `upstream` bound the range alone, so the fork's commit that holds
/// `perf.data` is scanned and fails the push. The control arm differs in the URL of `origin` alone: with
/// the project's URL, `origin/main` bounds the range and the branch's own commit is the one scanned.
#[test]
fn a_topic_branch_to_upstream_from_a_clone_of_a_fork_scans_what_upstream_does_not_hold() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let forked = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &forked]);
    let (project, other) = spellings();
    fx.git(&["config", "remote.upstream.url", &project[0]]);
    fx.git(&["update-ref", "refs/remotes/upstream/main", &fx.base]);
    let topic = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    fx.git(&["config", "remote.origin.url", &other[1]]);
    let run = pushed_to(&fx, "upstream", &[(&topic, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        swept(&run),
        [&topic, &forked, &planted].map(|commit| commit[..12].to_owned()),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&planted)), "{}", run.stderr);
    fx.git(&["config", "remote.origin.url", &project[0]]);
    let control = pushed_to(&fx, "upstream", &[(&topic, ZERO)]);
    assert_eq!(control.code, Some(0), "{}", control.stderr);
    assert_eq!(
        swept(&control),
        [topic[..12].to_owned()],
        "{}",
        control.stderr
    );
}

/// A destination given by a URL, or by a name under another remote's name, selects no remote-tracking
/// ref. In a clone of the project, `origin/main` bounds a new branch pushed to it, and the branch's own
/// commit is scanned. The second arm differs in the URL of `origin` alone: no bound names a commit, and
/// the push is refused before any scan with the sentence that says to push by a remote's name.
#[test]
fn a_new_branch_pushed_by_a_url_is_bounded_by_main_in_a_clone_of_the_project_and_refused_elsewhere()
{
    let fx = Fixture::new();
    fx.git(&["config", "remote.team.url", "elsewhere"]);
    fx.git(&["config", "remote.team/fork.url", "elsewhere"]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let (project, other) = spellings();
    for to in ["team/fork", "https://[2001:db8::1]/elsewhere.git"] {
        fx.git(&["config", "remote.origin.url", &project[0]]);
        let run = pushed_to(&fx, to, &[(&head, ZERO)]);
        assert_eq!(run.code, Some(0), "{to}: {}", run.stderr);
        assert_eq!(swept(&run), [head[..12].to_owned()], "{to}: {}", run.stderr);
        fx.clear();
        fx.git(&["config", "remote.origin.url", &other[1]]);
        let refused = pushed_to(&fx, to, &[(&head, ZERO)]);
        assert_eq!(refused.code, Some(2), "{to}: {}", refused.stderr);
        assert_eq!(refused.stderr, unscanned(&head, BY_NAME), "{to}");
        assert!(fx.ran().is_empty(), "{to}: {:?}", fx.ran());
    }
}

#[test]
fn a_ref_at_a_commit_main_or_the_destination_holds_is_pushed_unscanned() {
    let fx = Fixture::new();
    let old = fx.commit(&[
        ("perf.data", "\n"),
        ("crates/demo/benches/hot.rs", "fn main() {}\n"),
    ]);
    fx.git(&["rm", "-q", "--", "perf.data", "crates/demo/benches/hot.rs"]);
    let main = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    for held in ["origin/main", "a remote-tracking ref"] {
        if held == "a remote-tracking ref" {
            fx.git(&["update-ref", "refs/remotes/origin/main", &fx.base]);
            fx.git(&["update-ref", "refs/remotes/origin/release", &main]);
        }
        let run = fx.push(&[(&old, ZERO)]);
        assert_eq!(run.code, Some(0), "{held}: {}", run.stderr);
        assert!(
            !run.stderr.contains("scan-research-artifacts"),
            "{held}: {}",
            run.stderr
        );
    }
    fx.git(&["update-ref", "refs/remotes/origin/main", &fx.base]);
    fx.git(&["update-ref", "refs/remotes/origin/release", &fx.base]);
    let control = fx.push(&[(&old, ZERO)]);
    assert_eq!(control.code, Some(1), "{}", control.stderr);
    assert!(control.stderr.contains(&failed(&old)), "{}", control.stderr);
}

#[test]
fn a_merged_side_branch_with_a_research_artifact_fails_the_push() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("crates/demo/benches/hot.rs", "fn main() {}\n")]);
    fx.git(&["rm", "-q", "--", "crates/demo/benches/hot.rs"]);
    let side = fx.commit(&[(VERUS_PACKAGE, "// edited\n")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["merge", "-q", "--no-ff", "-m", "merge", &side]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        run.stderr
            .matches("failed: scripts/tool.sh scan-research-artifacts")
            .count(),
        1,
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&planted)), "{}", run.stderr);
}

/// The clone holds no ref of `origin`, so no bound names a commit, and the pushed tip has a parent: the
/// push ends with exit 2 behind the note of the skipped weakened-test scan, and no scan and no check
/// starts. The sentence says what gives a bound in the clone: a push by a remote's name where the clone
/// lists no remote `origin`, a fetch of `origin`'s main branch where `origin` has the project's URL, and
/// a fetch of the destination with pruning where it has another. The control arm differs from the last
/// in one remote-tracking ref of `origin` at an unrelated root: the tip's whole history is then scanned,
/// and the commit that holds `perf.data` fails the push.
#[test]
fn a_tip_with_a_parent_that_no_bound_reaches_is_refused_before_any_scan() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let skipped = format!(
        "pre-push: {}: no comparison base; weakened-test scan skipped\n",
        &head[..12]
    );
    for (url, remedy) in [
        (None, BY_NAME),
        (Some(PROJECT), FETCH_MAIN),
        (Some("elsewhere"), FETCH),
    ] {
        if let Some(url) = url {
            fx.git(&["config", "remote.origin.url", url]);
        }
        let run = fx.push(&[(&head, ZERO)]);
        assert_eq!(run.code, Some(2), "{url:?}: {}", run.stderr);
        assert_eq!(
            run.stderr,
            format!("{skipped}{}", unscanned(&head, remedy)),
            "{url:?}"
        );
        assert!(fx.ran().is_empty(), "{url:?}: {:?}", fx.ran());
    }
    tracks_an_unrelated_root(|args| fx.git(args));
    let control = fx.push(&[(&head, ZERO)]);
    assert_eq!(control.code, Some(1), "{}", control.stderr);
    assert_eq!(
        swept(&control),
        [&head, &planted, &fx.base].map(|commit| commit[..12].to_owned()),
        "{}",
        control.stderr
    );
    assert!(
        control.stderr.contains(&failed(&planted)),
        "{}",
        control.stderr
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(control.reconciled(&head), "{}", control.stderr);
}

/// The fork's remote-tracking ref reaches a commit that holds `perf.data` and that `origin/main` does
/// not reach. In a clone whose `origin` has the project's URL, also with its host in upper case, that
/// ref is no bound: the push of a new ref above it scans the commit and fails. The control arm differs
/// in the URL of `origin` alone: with
/// another repository's, the fork's ref bounds the range and the tip alone is scanned.
#[test]
fn a_tracking_ref_of_the_destination_is_no_bound_in_a_clone_of_the_project() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let stale = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["config", "remote.fork.url", "elsewhere"]);
    fx.git(&["update-ref", "refs/remotes/fork/topic", &stale]);
    let head = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    let (project, other) = spellings();
    let upper = project
        .last()
        .expect("the list ends in the upper-case host");
    for url in [&project[0], upper] {
        fx.git(&["config", "remote.origin.url", url]);
        let run = pushed_to(&fx, "fork", &[(&head, ZERO)]);
        assert_eq!(run.code, Some(1), "{url}: {}", run.stderr);
        assert_eq!(
            swept(&run),
            [&head, &stale, &planted].map(|commit| commit[..12].to_owned()),
            "{url}: {}",
            run.stderr
        );
        assert!(
            run.stderr.contains(&failed(&planted)),
            "{url}: {}",
            run.stderr
        );
    }
    fx.git(&["config", "remote.origin.url", &other[1]]);
    let control = pushed_to(&fx, "fork", &[(&head, ZERO)]);
    assert_eq!(control.code, Some(0), "{}", control.stderr);
    assert_eq!(
        swept(&control),
        [head[..12].to_owned()],
        "{}",
        control.stderr
    );
}

/// A root commit that no bound reaches is scanned alone, by the id the line gives, and once where two
/// lines push it. The first arm's
/// stand-in for Git refuses the read of the tip's parents, and the push ends with exit 2 and Git's words
/// in place of a scan.
#[test]
fn a_root_tip_that_no_bound_reaches_is_scanned_alone() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let planted = fx.commit(&[("perf.data", "\n")]);
    let tree = format!("{planted}^{{tree}}");
    let root = fx.git(&["commit-tree", &tree, "-m", "a root"]);
    fx.wrap_git_around(
        r#"if [ "$1 $2 $3" = 'rev-list --max-count=1 --parents' ] && [ -e "$STUB_LOG.refuse" ]; then echo 'fatal: refused by the stand-in' >&2; exit 128; fi"#,
    );
    fs::write(fx.logged(".refuse"), "").expect("the stand-in is told to refuse");
    let refused = fx.push(&[(&root, ZERO)]);
    assert_eq!(refused.code, Some(2), "{}", refused.stderr);
    let last = refused.stderr.lines().last().unwrap_or_default();
    assert!(
        last.starts_with(&format!(
            "pre-push: git rev-list --max-count=1 --parents {root} --: "
        )),
        "{}",
        refused.stderr
    );
    assert!(swept(&refused).is_empty(), "{}", refused.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fs::remove_file(fx.logged(".refuse")).expect("the stand-in is told to go on");
    let run = fx.push(&[(&root, ZERO), (&root, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(swept(&run), [root[..12].to_owned()], "{}", run.stderr);
    assert!(run.stderr.contains(&failed(&root)), "{}", run.stderr);
}

/// The clone holds no ref of `origin`. Where it holds the remote commit of the line, that commit bounds
/// the range and the commits above it are scanned. The second arm differs in the remote id alone, a
/// commit the clone lacks: no bound names a commit, and the push is refused before any scan.
#[test]
fn the_remote_commit_of_a_line_bounds_the_range_where_the_clone_holds_it() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let held = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let middle = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    let head = fx.commit(&[("crates/plain.rs", "edited three times\n")]);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        swept(&run),
        [&head, &middle].map(|commit| commit[..12].to_owned()),
        "{}",
        run.stderr
    );
    fx.clear();
    let lacked = "1".repeat(held.len());
    let refused = fx.push(&[(&head, &lacked)]);
    assert_eq!(refused.code, Some(2), "{}", refused.stderr);
    assert!(
        refused.stderr.ends_with(&unscanned(&head, BY_NAME)),
        "{}",
        refused.stderr
    );
    assert!(swept(&refused).is_empty(), "{}", refused.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// `chain` makes `count` commits above `from`, each with the tree of the fixture's base and a message
/// that holds `name`, and returns them oldest first.
fn chain(fx: &Fixture, from: &str, name: &str, count: usize) -> Vec<String> {
    let tree = format!("{}^{{tree}}", fx.base);
    let mut commits: Vec<String> = Vec::with_capacity(count);
    for at in 0..count {
        let parent = commits.last().map_or(from, String::as_str);
        let message = format!("{name} {at}");
        commits.push(fx.git(&["commit-tree", &tree, "-p", parent, "-m", &message]));
    }
    commits
}

/// `oversized` is the line that refuses `tip` for a push that sends `count` commits, in a clone of the
/// project where `project` holds.
fn oversized(tip: &str, count: usize, project: bool) -> String {
    let fetch = if project {
        "fetch main from origin so that it bounds the range"
    } else {
        "fetch the destination with pruning so that its remote-tracking refs bound the range"
    };
    format!(
        "pre-push: {tip}: the push sends {count} commits that the destination is not known to hold, \
         above the bound of {SENT_LIMIT} commits; push the range in parts, or {fetch}\n"
    )
}

/// A line whose range holds [`SENT_LIMIT`] commits has each of them scanned, and a line with one commit
/// more is refused before any scan with the count it found and the bound. The sentence names the fetch
/// that bounds the range in the clone: of the destination, and of `origin`'s main branch once `origin`
/// has the project's URL.
#[test]
fn a_range_of_the_bound_s_count_is_scanned_and_one_commit_more_is_refused_before_any_scan() {
    let fx = Fixture::new();
    let commits = chain(&fx, &fx.base, "commit", SENT_LIMIT + 1);
    let (most, over) = (&commits[SENT_LIMIT - 1], &commits[SENT_LIMIT]);
    let run = fx.push(&[(most, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let sent: Vec<String> = commits[..SENT_LIMIT]
        .iter()
        .rev()
        .map(|commit| commit[..12].to_owned())
        .collect();
    assert_eq!(swept(&run), sent, "{}", run.stderr);
    fx.clear();
    let refused = fx.push(&[(over, &fx.base)]);
    assert_eq!(refused.code, Some(2), "{}", refused.stderr);
    assert_eq!(refused.stderr, oversized(over, SENT_LIMIT + 1, false));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fx.git(&["config", "remote.origin.url", PROJECT]);
    let refused = fx.push(&[(over, &fx.base)]);
    assert_eq!(refused.code, Some(2), "{}", refused.stderr);
    assert_eq!(refused.stderr, oversized(over, SENT_LIMIT + 1, true));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// Two ref lines on branches that share the fixture's base alone send their commits apart, and a commit
/// two lines send counts once. Lines of 100 and 100 commits reach [`SENT_LIMIT`] and are scanned. Lines
/// of 150 and 150 are each under the bound, and the push is refused at the second line with the count
/// of 300, before any scan.
#[test]
fn a_push_whose_lines_together_send_more_than_the_bound_is_refused_before_any_scan() {
    let fx = Fixture::new();
    let (half, most) = (SENT_LIMIT / 2, SENT_LIMIT * 3 / 4);
    let left = chain(&fx, &fx.base, "left", most);
    let right = chain(&fx, &fx.base, "right", most);
    let run = fx.push(&[
        (&left[half - 1], &fx.base),
        (&right[half - 1], &fx.base),
        (&left[half - 2], &fx.base),
    ]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let sent: Vec<String> = left[..half]
        .iter()
        .rev()
        .chain(right[..half].iter().rev())
        .map(|commit| commit[..12].to_owned())
        .collect();
    assert_eq!(swept(&run), sent, "{}", run.stderr);
    fx.clear();
    let (first, second) = (&left[most - 1], &right[most - 1]);
    let refused = fx.push(&[(first, &fx.base), (second, &fx.base)]);
    assert_eq!(refused.code, Some(2), "{}", refused.stderr);
    assert_eq!(refused.stderr, oversized(second, most * 2, false));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// The clone has the project's URL for `origin`, and the line's remote commit is the fixture's base. With
/// `refs/remotes/origin/main` at the commit below the tip, that ref bounds the range and the tip alone is
/// scanned. The second arm differs in the ref's name alone: the same commit under
/// `refs/remotes/origin/main/topic` bounds no range, so the commit that holds `perf.data` is scanned and
/// fails the push.
#[test]
fn a_ref_below_the_name_of_origin_main_bounds_no_range() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let below = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let head = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    fx.git(&["config", "remote.origin.url", PROJECT]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &below]);
    let control = pushed_to(&fx, "fork", &[(&head, &fx.base)]);
    assert_eq!(control.code, Some(0), "{}", control.stderr);
    assert_eq!(
        swept(&control),
        [head[..12].to_owned()],
        "{}",
        control.stderr
    );
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    fx.git(&["update-ref", "refs/remotes/origin/main/topic", &below]);
    let run = pushed_to(&fx, "fork", &[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        swept(&run),
        [&head, &below, &planted].map(|commit| commit[..12].to_owned()),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&planted)), "{}", run.stderr);
}

#[test]
fn a_tip_the_artifact_scan_cannot_judge_fails_the_push() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/demo/Cargo.toml", "[package\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("scan-research-artifacts: crates/demo/Cargo.toml is not TOML"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn a_failed_scan_leaves_the_later_scans_and_the_checks_to_run() {
    let fx = Fixture::checking();
    let older = fx.commit(&[("a.folded", "\n")]);
    fx.git(&["rm", "-q", "--", "a.folded"]);
    let head = fx.commit(&[("perf.data", "\n"), ("chaos/notes.md", "n\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        swept(&run),
        [head[..12].to_owned(), older[..12].to_owned()],
        "{}",
        run.stderr
    );
    for refused in [
        "refuses profile-output:perf.data is named as perf data\n",
        "refuses profile-output:a.folded is named as folded stacks\n",
    ] {
        assert!(run.stderr.contains(refused), "{refused}: {}", run.stderr);
    }
    let failures: Vec<&str> = run
        .stderr
        .lines()
        .filter(|line| line.starts_with("pre-push: failed: "))
        .collect();
    assert_eq!(
        failures,
        [
            format!("pre-push: {}", failed(&head)),
            format!("pre-push: {}", failed(&older)),
        ],
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), SELECTION);
}

/// The scan announcements fill `errors` to the soft file size limit, so the scan's write of its refusal
/// of `perf.data` fails and the scan returns 120. The `git` wrapper copies `errors` to `errors.kept`, then
/// empties `errors`, at `git diff-tree`, which the guard runs after the scans.
#[test]
fn a_scan_that_cannot_write_its_refusal_is_a_failed_check_and_the_checks_still_run() {
    let mut fx = Fixture::new();
    let base = fx.commit(&[("scripts/tool.sh", super::chaos_checks::TOOL)]);
    let head = fx.commit(&[
        ("perf.data", "\n"),
        ("chaos/tests/runs/run/run.json", "{}"),
        ("scripts/tool.sh", super::chaos_checks::TOOL),
    ]);
    let errors = fx.temp.join("errors");
    fx.set("STUB_ERRORS", &errors);
    fx.wrap_git_around(
        r#"for word; do if [ "$word" = diff-tree ]; then cp "$STUB_ERRORS" "$STUB_ERRORS.kept"; : > "$STUB_ERRORS"; fi; done"#,
    );
    let rows = [Check::Contract].map(|check| check.row().argv);
    let checks: Vec<String> = rows
        .iter()
        .map(|argv| {
            let script = Path::new(argv[2])
                .file_name()
                .and_then(|name| name.to_str())
                .expect("the script has a name");
            [&[script], &argv[3..]].concat().join(" ")
        })
        .flat_map(|line| [line.clone(), line])
        .collect();
    let announcements: String = rows
        .iter()
        .map(|argv| super::chaos_checks::paired_lines(&head, &base, argv))
        .collect();
    let opened = format!(
        "pre-push: {}: tool.sh scan-weakened-tests --base {}\n{}\n",
        &head[..12],
        &base[..12],
        announced(&head)
    );
    let room = usize::try_from(ROOM).expect("the limit fits usize");
    fs::write(&errors, "x".repeat(room - opened.len())).expect("the file is written");
    let mut command = fx.tool();
    started(&mut command, libc::SIG_DFL, Some(ROOM));
    let run = appending(command, &Fixture::input(&[(&head, &base)]), &errors);
    let kept = fx.temp.join("errors.kept");
    assert_eq!(behind(&kept, room - opened.len()), opened);
    assert_eq!(
        super::push::masked(&super::file_size::unplaced(&behind(&errors, 0))),
        format!("{announcements}pre-push: {}\n", failed(&head))
    );
    assert_eq!(run.code, Some(1));
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert_eq!(fx.ran(), checks);
    assert_eq!(fx.worktrees(), 1);
}

/// The ref line names `head` and `fx.base`; the reads of the sent commits alone name `main`'s id,
/// through `refs/remotes/origin/main`.
#[test]
fn an_entry_named_for_a_bound_s_id_at_the_work_tree_s_top_ends_the_push_with_exit_2() {
    let fx = Fixture::new();
    let main = fx.commit(&[(VERUS_PACKAGE, "// edited\n")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    fx.git(&["config", "remote.origin.url", PROJECT]);
    let control = fx.push(&[(&head, &fx.base)]);
    assert_eq!(control.code, Some(0), "{}", control.stderr);
    fs::write(fx.repo.join(&main), "").expect("the entry is written");
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let last = run
        .stderr
        .lines()
        .rfind(|line| line.starts_with("pre-push: "))
        .unwrap_or_default();
    assert!(
        last.starts_with("pre-push: git rev-list --max-count=1 ") && last.contains("ambiguous"),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("tool.sh scan-"), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// The range from `fx.base` to `second` includes `first`, so both ref lines send `first` in either order.
#[test]
fn a_commit_two_lines_send_is_scanned_once_in_first_seen_order() {
    let fx = Fixture::new();
    let first = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let second = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    let short = |commit: &str| commit[..12].to_owned();
    for (pairs, order) in [
        ([(&first, &fx.base), (&second, &fx.base)], [&first, &second]),
        ([(&second, &fx.base), (&first, &fx.base)], [&second, &first]),
    ] {
        let pairs = pairs.map(|(local, remote)| (local.as_str(), remote.as_str()));
        let run = fx.push(&pairs);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(
            swept(&run),
            order.map(|commit| short(commit)),
            "{}",
            run.stderr
        );
    }
}

/// With a URL-less `origin`, a push to `fork` passes even when `refs/remotes/origin/main` names a missing object.
/// In a clone of the project, the first read that names the ref's object fails.
/// For a push to `fork`, `git rev-list --max-count=1` fails because it cannot resolve the object named by `refs/remotes/origin/main`.
/// For a push to `origin`, `git rev-list --full-history` fails first because `--remotes=origin` selects that ref.
#[test]
fn an_origin_main_at_a_missing_object_ends_a_push_that_holds_its_remote_commit_with_exit_2() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let reference = fx.repo.join(".git/refs/remotes/origin/main");
    super::push::directory(reference.parent().expect("the ref has a parent"), 0o755);
    fs::write(&reference, format!("{}\n", "1".repeat(40))).expect("the ref is written");
    let unread = pushed_to(&fx, "fork", &[(&head, &fx.base)]);
    assert_eq!(unread.code, Some(0), "{}", unread.stderr);
    assert_eq!(swept(&unread), [head[..12].to_owned()], "{}", unread.stderr);
    fx.git(&["config", "remote.origin.url", PROJECT]);
    let reads = [
        ("fork", "pre-push: git rev-list --max-count=1 "),
        ("origin", "pre-push: git rev-list --full-history "),
    ];
    for (to, read) in reads {
        let run = pushed_at(&fx, to, PROJECT, &[(&head, &fx.base)]);
        assert_eq!(run.code, Some(2), "{to}: {}", run.stderr);
        let last = run.stderr.lines().last().unwrap_or_default();
        assert!(last.starts_with(read), "{to}: {}", run.stderr);
        assert!(
            !run.stderr.contains("tool.sh scan-"),
            "{to}: {}",
            run.stderr
        );
        assert!(fx.ran().is_empty(), "{to}: {:?}", fx.ran());
    }
    fx.git(&["update-ref", "refs/remotes/origin/main", &fx.base]);
    let control = pushed_to(&fx, "fork", &[(&head, &fx.base)]);
    assert_eq!(control.code, Some(0), "{}", control.stderr);
    assert_eq!(
        swept(&control),
        [head[..12].to_owned()],
        "{}",
        control.stderr
    );
}

/// With `errors` full behind the weakened-test scan's line, the research-artifact scan's announcement
/// is the first write that fails. The control arm leaves room for that announcement and differs in the
/// padding alone.
#[test]
fn a_failed_announcement_of_the_scan_ends_the_push_with_120_before_the_scan_starts() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.wrap_git_around(r#"printf '%s\n' "$*" >> "$STUB_LOG.git""#);
    let weakened = format!(
        "pre-push: {}: tool.sh scan-weakened-tests --base {}\n",
        &head[..12],
        &fx.base[..12]
    );
    let announcement = format!("{}\n", announced(&head));
    let room = usize::try_from(ROOM).expect("the limit fits usize");
    let errors = fx.temp.join("errors");
    for (pad, code, scanned) in [
        (room - weakened.len(), 120, false),
        (room - weakened.len() - announcement.len(), 0, true),
    ] {
        fx.clear();
        fs::write(&errors, "x".repeat(pad)).expect("the file is written");
        let mut command = fx.tool();
        started(&mut command, libc::SIG_DFL, Some(ROOM));
        let run = appending(command, &Fixture::input(&[(&head, &fx.base)]), &errors);
        assert_eq!(run.code, Some(code), "{pad}");
        let written = if scanned {
            format!("{weakened}{announcement}")
        } else {
            weakened.clone()
        };
        assert_eq!(behind(&errors, pad), written, "{pad}");
        let started_scan = fx
            .lines(".git")
            .iter()
            .any(|command| command.starts_with("--no-replace-objects "));
        assert_eq!(started_scan, scanned, "{pad}: {:?}", fx.lines(".git"));
        assert!(fx.ran().is_empty(), "{pad}: {:?}", fx.ran());
    }
}

/// The control arm writes the stand-in's `.signalled` mark ahead of the push and sends no signal, so the
/// guard's reads follow the scan's in the log; the signalled arm differs only by the signal. Its log from
/// the scan's `--no-replace-objects ls-tree` command onward equals the control arm's scan reads, and its
/// standard error ends with the control arm's verdict on `crates/demo/src/hot.rs`.
#[test]
fn a_signal_during_a_scan_ends_the_push_once_the_scan_returns_and_starts_no_guard_read() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let head = fx.commit(&[
        ("chaos/receipts/run/row.json", r#"{"a": 1}"#),
        ("crates/demo/src/hot.rs", "#[bench]\nfn hot() {}\n"),
    ]);
    fx.wrap_git_around(&format!(
        "printf '%s\\n' \"$*\" >> \"$STUB_LOG.git\"\nif [ \"$1 $2\" = '--no-replace-objects ls-tree' ]; then {}; fi",
        signal_tool()
    ));
    let behind_scan = |fx: &Fixture| -> Vec<String> {
        let log = fx.lines(".git");
        let at = log
            .iter()
            .position(|command| command.starts_with("--no-replace-objects ls-tree "))
            .expect("the scan lists the tree");
        log[at..].to_vec()
    };
    let guard_read = |command: &String| {
        command.starts_with("ls-tree -r -t -z --full-tree ") || command.starts_with("diff-tree ")
    };
    fs::write(fx.logged(".signalled"), "").expect("the stand-in is told to go on");
    let control = fx.push(&[(&head, &base)]);
    let after = behind_scan(&fx);
    assert!(
        after.iter().any(guard_read),
        "{after:?}: {}",
        control.stderr
    );
    let reads: Vec<String> = after
        .iter()
        .take_while(|command| command.starts_with("--no-replace-objects "))
        .cloned()
        .collect();
    assert!(reads.len() > 1, "{reads:?}");
    let opened = format!("{}\n", announced(&head));
    let start = control.stderr.find(&opened).expect("the scan is announced") + opened.len();
    let lines = &control.stderr[start..];
    let verdict = &lines[..lines.find("pre-push: ").unwrap_or(lines.len())];
    assert!(
        verdict.contains("refuses bench-line:crates/demo/src/hot.rs "),
        "{}",
        control.stderr
    );
    fx.clear();
    let run = fx.push_signalled(&[(&head, &base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "pre-push: {}: tool.sh scan-weakened-tests --base {}\n{opened}{verdict}",
            &head[..12],
            &base[..12],
        )
    );
    assert_eq!(behind_scan(&fx), reads);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
}

/// Each refused prefix fails one read of the sent commits with every earlier read passing, in a clone
/// whose `origin` has the project's URL: the listing of `refs/remotes/origin/main`, the test that a
/// bound names a commit, the count of the range, and the list itself. The
/// stand-in rejects commands that begin with `ROW_REFUSED` while `ROW_FLAG` exists and runs `REAL_GIT`
/// for every other command. The commit below `head` holds a malformed JSON receipt that `head` removes.
#[test]
fn a_failed_read_of_the_sent_commits_leaves_the_plan_as_it_was() {
    if let Some(row) = child() {
        let (base, head) = (row.get("BASE"), row.get("HEAD"));
        let flag = std::path::PathBuf::from(row.get("FLAG"));
        let pushed = line(&head, &base);
        let mut plan = Plan::new("origin".as_ref(), || Ok(())).expect("the plan starts");
        let before = format!("{plan:?}");
        fs::File::create_new(&flag).expect("the flag is made");
        let error = plan
            .line(&pushed, |_| panic!("a based line has no note"))
            .expect_err("the stand-in refuses the read");
        fs::remove_file(&flag).expect("the flag is removed");
        assert_eq!(format!("{plan:?}"), before);
        assert!(plan.sent().is_empty());
        let expected = format!("git {}", row.get("REFUSED"));
        assert!(
            matches!(&error, Failure::Git(_)) && error.to_string().starts_with(&expected),
            "{error}"
        );
        plan.line(&pushed, |_| panic!("a based line has no note"))
            .expect("the line reads once the flag is gone");
        let control = planned(std::slice::from_ref(&pushed));
        assert_eq!(format!("{plan:?}"), format!("{control:?}"));
        assert_eq!(plan.sent().len(), 2, "{plan:?}");
        let guarded = control.guard().expect("the guard reads");
        assert!(!guarded.is_empty(), "{control:?}");
        assert_eq!(plan.guard().expect("the guard reads"), guarded);
        return;
    }
    let (repository, base) = fixture("sent-read");
    repository.commit(&[("chaos/receipts/run/bad.json", "{")]);
    repository.git(&["rm", "-q", "--", "chaos/receipts/run/bad.json"]);
    let head = repository.commit(&[("crates/plain.rs", "edited\n")]);
    let bin = repository.top.join(".git/stand-in");
    DirBuilder::new()
        .mode(0o700)
        .create(&bin)
        .expect("the stand-in's directory is made");
    let git = which("git");
    executable(
        &bin.join("git"),
        &crate::scratch_support::delegating(
            true,
            "case \"$*\" in \"$ROW_REFUSED\"*) if [ -e \"$ROW_FLAG\" ]; then echo 'fatal: refused by the stand-in' >&2; exit 128; fi;; esac",
            "REAL_GIT",
        ),
    );
    let flag = bin.join("refuse");
    let mut path = bin.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    repository.git(&["config", "remote.origin.url", PROJECT]);
    for refused in [
        "for-each-ref --format=%(refname) %(objectname) refs/remotes/origin/main".to_owned(),
        "rev-list --max-count=1 ".to_owned(),
        format!("rev-list --count {head} --not "),
        format!("rev-list {head} --not "),
    ] {
        repository.in_child_with(
            &repository.top,
            &id(
                module_path!(),
                "a_failed_read_of_the_sent_commits_leaves_the_plan_as_it_was",
            ),
            &[
                ("BASE", &base),
                ("HEAD", &head),
                ("REFUSED", &refused),
                ("FLAG", &flag.to_string_lossy()),
            ],
            &[("PATH", path.as_os_str()), ("REAL_GIT", git.as_os_str())],
        );
    }
}

#[test]
fn a_plan_keeps_a_commit_two_lines_send_once_in_first_seen_order() {
    if let Some(row) = child() {
        let (base, first, second) = (row.get("BASE"), row.get("FIRST"), row.get("SECOND"));
        for (lines, order) in [
            ([(&first, &base), (&second, &base)], [&first, &second]),
            ([(&second, &base), (&first, &base)], [&second, &first]),
        ] {
            let plan = planned(&lines.map(|(local, remote)| line(local, remote)));
            let sent: Vec<String> = plan.sent().iter().map(ToString::to_string).collect();
            assert_eq!(sent, order.map(|commit| commit.clone()));
        }
        return;
    }
    let (repository, base) = fixture("sent-once");
    let first = repository.commit(&[("crates/plain.rs", "edited\n")]);
    let second = repository.commit(&[("crates/plain.rs", "edited twice\n")]);
    repository.in_child(
        &id(
            module_path!(),
            "a_plan_keeps_a_commit_two_lines_send_once_in_first_seen_order",
        ),
        &[("BASE", &base), ("FIRST", &first), ("SECOND", &second)],
    );
}
