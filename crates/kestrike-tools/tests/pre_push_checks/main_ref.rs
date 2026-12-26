//! Pushes through the tool in clones where another ref answers to `origin/main` or to the full name
//! `refs/remotes/origin/main`: the scan's base and the admission's base are the merge base of the
//! remote-tracking ref, and a clone without that ref whose listing still prints a line ends with exit 2.

use super::admit_base::{taught, words};
use super::push::{ADMISSION, ADMIT, Fixture, VERUS_PACKAGE, ZERO, masked, reconcile_line};
use super::sent::tracks_an_unrelated_root;

const FULL: &str = "refs/remotes/origin/main";
const LOGGED: &str = r#"printf '%s\n' "$*" >> "$STUB_LOG.git""#;
const GIT_ERROR: &str = "pre-push: git merge-base refs/remotes/origin/main ";
const REFUSED: &str = "pre-push: no remote-tracking ref refs/remotes/origin/main is listed in this \
                       clone, and git merge-base still answered for that name\n";

/// The commit a row's ref stands at: the pushed tip, the commit below it, or the fixture's base.
#[derive(Clone, Copy, Debug)]
enum At {
    Tip,
    Mid,
    Base,
}

/// The words of the Git command that makes a ref, and where the ref stands.
type Named = (&'static [&'static str], At);

const BRANCH: &[Named] = &[(&["branch", "origin/main"], At::Tip)];
const TAG: &[&str] = &["tag", "origin/main"];
const TAGS: [&[Named]; 4] = [
    &[(TAG, At::Tip)],
    &[(&["tag", "-a", "-m", "annotated", "origin/main"], At::Tip)],
    &[(TAG, At::Tip), (&["branch", "origin/main"], At::Mid)],
    &[(TAG, At::Mid), (&["branch", "origin/main"], At::Tip)],
];

/// The refs that Git's lookup of the full name reaches where the remote-tracking ref is absent.
const ALIASES: [&[&str]; 5] = [
    &["branch", FULL],
    &["tag", FULL],
    &["update-ref", "refs/refs/remotes/origin/main"],
    &["update-ref", "refs/remotes/refs/remotes/origin/main"],
    &["update-ref", "refs/remotes/refs/remotes/origin/main/HEAD"],
];

/// The stand-ins' log, the admissions the hook announced, and the lines that announce the scan and
/// the admission.
type Shown = (Vec<String>, Vec<String>, Vec<String>);

/// Two commits over the fixture's base; `main` is the commit `refs/remotes/origin/main` names.
struct History {
    fx: Fixture,
    mid: String,
    tip: String,
    main: String,
    admits: bool,
}

/// `history` commits `mid` and then `tip`, a file each, over the fixture's base.
fn history(mid: (&str, &str), tip: (&str, &str), admits: bool) -> History {
    let fx = Fixture::admitting();
    let (mid, tip, main) = (fx.commit(&[mid]), fx.commit(&[tip]), fx.base.clone());
    History {
        fx,
        mid,
        tip,
        main,
        admits,
    }
}

/// Only a range that starts at the fixture's base holds the Verus source's change, which runs
/// reconciliation.
fn source() -> History {
    let (mid, tip) = (
        (VERUS_PACKAGE, "// edited\n"),
        ("crates/plain.rs", "edited\n"),
    );
    history(mid, tip, false)
}

/// The tip changes the obligation catalog and [`ADMISSION`] at the tip holds the quoted `"--base"`, so a
/// range that ends at the tip runs the admission with a base.
fn catalog() -> History {
    let tip = ("verification/obligations.json", "{}");
    history((ADMISSION, &taught()), tip, true)
}

impl History {
    /// `moved` puts the remote-tracking ref at the middle commit.
    fn moved(mut self) -> Self {
        self.fx.git(&["update-ref", FULL, &self.mid]);
        self.main = self.mid.clone();
        self
    }

    /// `name` makes each ref of `refs`, a tag as the command's words give it whatever the caller's
    /// signing configuration.
    fn name(&self, refs: &[Named]) {
        for (words, at) in refs {
            let at = match at {
                At::Tip => &self.tip,
                At::Mid => &self.mid,
                At::Base => &self.fx.base,
            };
            let unsigned: &[&str] = &["-c", "tag.gpgSign=false"];
            self.fx.git(&[unsigned, *words, &[at.as_str()]].concat());
        }
    }

    /// `expected` is what a push of the tip shows when its scan starts at `from` and its admission
    /// names the commit of the remote-tracking ref.
    fn expected(&self, from: &str) -> Shown {
        let tip = &self.tip[..12];
        let scan = format!(
            "pre-push: {tip}: tool.sh scan-weakened-tests --base {}",
            &from[..12]
        );
        if !self.admits {
            let reconciled = from == self.fx.base;
            let ran = reconciled.then(|| reconcile_line(&self.tip).trim_end().to_owned());
            return (ran.into_iter().collect(), vec![], vec![scan]);
        }
        let announced = vec![scan, format!("pre-push: {tip}: {}", words(&self.main))];
        (vec![], vec![words(&self.main)], announced)
    }

    /// `refused` replaces the remote-tracking ref by the ref `below` under its name, pushes the tip
    /// over `remote` and asserts exit 2, a standard error that is `refusal` where that ends in a line
    /// feed and starts with it otherwise, that no check ran, and that the merge base was the last Git
    /// command the push started.
    fn refused(&self, below: &str, remote: &str, refusal: &str) {
        self.fx.git(&["update-ref", "-d", FULL]);
        let below = format!("{FULL}/{below}");
        self.fx.git(&["update-ref", &below, &self.fx.base]);
        self.fx.wrap_git_around(LOGGED);
        self.fx.clear();
        let run = self.fx.push(&[(&self.tip, remote)]);
        assert_eq!(run.code, Some(2), "{below} {remote}: {}", run.stderr);
        let whole = refusal.ends_with('\n');
        let matched = run.stderr.starts_with(refusal) && (!whole || run.stderr == refusal);
        assert!(matched, "{below} {remote}: {}", run.stderr);
        run.admitted(&[]);
        assert_eq!(self.fx.ran(), Vec::<String>::new(), "{below} {remote}");
        let last = self.fx.lines(".git").pop().unwrap_or_default();
        let asked = format!("merge-base {FULL} {}", self.tip);
        assert_eq!(last, asked, "{below} {remote}");
    }

    /// `holds` pushes the tip over each of `remotes`, and once more with `refs` added where it names
    /// any, and asserts each time that the push shows [`expected`] from the remote commit, or from the
    /// commit of the remote-tracking ref for a new branch. A push that admits exits 1, since the
    /// tool's image refuses the fixture's tree, and any other push exits 0.
    ///
    /// [`expected`]: History::expected
    fn holds(&self, refs: &[Named], remotes: &[&str]) {
        for arm in ["control", "named"] {
            if arm == "named" {
                if refs.is_empty() {
                    return;
                }
                self.name(refs);
            }
            for remote in remotes {
                let from = if *remote == ZERO {
                    self.main.as_str()
                } else {
                    *remote
                };
                self.fx.clear();
                let run = self.fx.push(&[(&self.tip, remote)]);
                let failed = i32::from(self.admits);
                assert_eq!(
                    run.code,
                    Some(failed),
                    "{arm} {refs:?} {remote}: {}",
                    run.stderr
                );
                let admissions = run.admissions();
                run.admitted(&admissions);
                let admissions = admissions.into_iter().map(str::to_owned).collect();
                let announced = run
                    .stderr
                    .lines()
                    .filter(|line| line.contains(" --base ") && !line.contains(": failed: "))
                    .filter(|line| masked(line) == **line)
                    .map(str::to_owned)
                    .collect();
                let reconciled = run
                    .stderr
                    .lines()
                    .filter(|line| line.ends_with(" judge-verus reconcile"))
                    .map(str::to_owned);
                let ran = self.fx.ran().into_iter().chain(reconciled).collect();
                let shown = (ran, admissions, announced);
                assert_eq!(shown, self.expected(from), "{arm} {refs:?} {remote}");
            }
        }
    }
}

#[test]
fn a_branch_named_origin_main_leaves_a_new_branch_s_scan_at_the_remote_tracking_ref_s_merge_base() {
    source().holds(BRANCH, &[ZERO]);
}

#[test]
fn a_branch_named_origin_main_leaves_an_update_s_admission_at_the_remote_tracking_ref_s_merge_base()
{
    let history = catalog();
    history.holds(BRANCH, &[&history.mid]);
}

/// Git reads a tag of a short name ahead of a branch of that name; the last two rows put the two at
/// different commits, the tag at the tip in one and below it in the other.
#[test]
fn a_tag_named_origin_main_leaves_both_bases_at_the_remote_tracking_ref_s_merge_base() {
    for refs in TAGS {
        source().holds(refs, &[ZERO]);
        let history = catalog();
        history.holds(refs, &[&history.mid]);
    }
}

/// A new branch's scan and its admission name one commit; over a remote commit the clone holds, the
/// scan starts at that commit and the admission names the merge base.
#[test]
fn the_scan_and_the_admission_of_one_push_read_the_remote_tracking_ref_s_merge_base() {
    let history = catalog();
    history.holds(BRANCH, &[ZERO, &history.mid]);
}

/// With the remote-tracking ref at the middle commit and a branch `origin/main` below it, a new
/// branch's scan starts at the middle commit, past the Verus source's change, and an update's
/// admission names the middle commit.
#[test]
fn a_branch_named_origin_main_below_the_remote_tracking_ref_leaves_both_bases_at_that_ref() {
    let below: &[Named] = &[(&["branch", "origin/main"], At::Base)];
    source().moved().holds(below, &[ZERO]);
    let history = catalog().moved();
    history.holds(below, &[&history.fx.base]);
}

/// Each row's refs leave a push as it is while the remote-tracking ref stands, which is the control.
/// With that ref replaced by a ref below its name, which the listing still prints, a new branch and an
/// admitting update exit 2 and run no check: on Git's error where no ref answers to the full name, and
/// on the tool's sentence where a ref that Git's lookup reaches carries the full name as its own.
#[test]
fn a_clone_without_the_remote_tracking_ref_whose_listing_prints_a_line_exits_2() {
    let mut rows: Vec<(Vec<Named>, &str, &str)> = vec![
        (vec![], "child", GIT_ERROR),
        (BRANCH.to_vec(), "child", GIT_ERROR),
        (vec![], "HEAD", GIT_ERROR),
    ];
    rows.extend(ALIASES.map(|words| (vec![(words, At::Tip)], "child", REFUSED)));
    for (refs, below, refusal) in rows {
        for history in [source(), catalog()] {
            let remote = if history.admits { &history.mid } else { ZERO };
            history.holds(&refs, &[remote]);
            history.refused(below, remote, refusal);
        }
    }
}

/// A branch that carries the full name and shares no history with the tip gives Git no merge base to
/// print, and the tool refuses that answer as it refuses a commit.
#[test]
fn a_ref_of_the_full_name_without_shared_history_is_refused_where_no_remote_tracking_ref_stands() {
    let history = source();
    let tree = format!("{}^{{tree}}", history.tip);
    let root = history.fx.git(&["commit-tree", "-m", "unrelated", &tree]);
    history.fx.git(&["branch", FULL, &root]);
    history.holds(&[], &[ZERO]);
    history.refused("child", ZERO, REFUSED);
}

/// With no ref under the name the listing is empty: the push starts no merge base and has no base from
/// `origin/main`, also where a branch that carries the full name would answer one. The control adds a
/// ref below the name, and the merge base is then the last Git command of a refused push.
#[test]
fn an_empty_listing_starts_no_merge_base_where_a_branch_carries_the_full_name() {
    let history = catalog();
    history.fx.git(&["update-ref", "-d", FULL]);
    tracks_an_unrelated_root(|args| history.fx.git(args));
    history.fx.git(&["branch", FULL, &history.tip]);
    history.fx.wrap_git_around(LOGGED);
    for remote in [ZERO, history.mid.as_str()] {
        history.fx.clear();
        let run = history.fx.push(&[(&history.tip, remote)]);
        assert_eq!(run.code, Some(1), "{remote}: {}", run.stderr);
        run.admitted(&[ADMIT]);
        assert!(history.fx.ran().is_empty(), "{remote}");
        assert_eq!(run.reconciled(&history.tip), remote == ZERO, "{remote}");
        let skipped = run
            .stderr
            .contains("no comparison base; weakened-test scan skipped");
        assert_eq!(skipped, remote == ZERO, "{remote}: {}", run.stderr);
        let reads = history.fx.lines(".git");
        let listed = format!("for-each-ref --format=%(refname) {FULL}");
        assert!(reads.contains(&listed), "{remote}: {reads:?}");
        let asked = reads
            .iter()
            .any(|read| read.starts_with("merge-base refs/"));
        assert!(!asked, "{remote}: {reads:?}");
    }
    history.refused("child", ZERO, REFUSED);
}
