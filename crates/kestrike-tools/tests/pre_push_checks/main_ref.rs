//! Pushes through the tool in clones where another ref answers to `origin/main` or to the full name
//! `refs/remotes/origin/main`: the scan's base and the admission's base are the merge base of the
//! remote-tracking ref, and a clone without that ref whose listing still prints a line ends with exit 2.

use super::push::{Fixture, STUB, ZERO};

const SCRIPT: &str = "scripts/verify-receipts.py";
const FULL: &str = "refs/remotes/origin/main";

/// The words of the Git command that makes a ref, and whether the ref stands at the pushed tip or at
/// the commit below it.
type Named = (&'static [&'static str], bool);

const BRANCH: &[Named] = &[(&["branch", "origin/main"], true)];
const TAG: &[&str] = &["tag", "origin/main"];
const TAGS: [&[Named]; 4] = [
    &[(TAG, true)],
    &[(&["tag", "-a", "-m", "annotated", "origin/main"], true)],
    &[(TAG, true), (&["branch", "origin/main"], false)],
    &[(TAG, false), (&["branch", "origin/main"], true)],
];

/// The stand-ins' log, the admission's arguments, and the lines that announce the scan and the
/// admission.
type Shown = (Vec<String>, Vec<String>, Vec<String>);

/// Two commits over the fixture's base, where `refs/remotes/origin/main` stands.
struct History {
    fx: Fixture,
    mid: String,
    tip: String,
    admits: bool,
}

/// Only a range that starts below the middle commit holds the Verus source's change, which runs
/// reconciliation.
fn source() -> History {
    let fx = Fixture::new();
    let mid = fx.commit(&[("crates/v.rs", "edited\n")]);
    let tip = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let admits = false;
    History {
        fx,
        mid,
        tip,
        admits,
    }
}

/// The tip changes the obligation catalog and its admission script holds the quoted `"--base"`, so a
/// range that ends at the tip runs the admission with a base.
fn catalog() -> History {
    let fx = Fixture::new();
    let mid = fx.commit(&[(SCRIPT, &format!("{STUB}BASE = \"--base\"\n# argv\n"))]);
    let tip = fx.commit(&[("verification/obligations.json", "{}")]);
    let admits = true;
    History {
        fx,
        mid,
        tip,
        admits,
    }
}

impl History {
    fn name(&self, refs: &[Named]) {
        for (words, at_tip) in refs {
            let at = if *at_tip { &self.tip } else { &self.mid };
            self.fx.git(&[*words, &[at.as_str()]].concat());
        }
    }

    /// `expected` is what a push of the tip shows when its scan starts at `from` and its admission
    /// names the fixture's base.
    fn expected(&self, from: &str) -> Shown {
        let (tip, base) = (&self.tip[..12], &self.fx.base);
        let scan = format!(
            "pre-push: {tip}: tool.sh scan-weakened-tests --base {}",
            &from[..12]
        );
        if !self.admits {
            let ran = vec!["judge-verus.py reconcile".to_owned()];
            return (ran, vec![], vec![scan]);
        }
        let admit = format!("verify-receipts.py admit --base {base}");
        let argv = ["3", "admit", "--base", base].map(str::to_owned).to_vec();
        let announced = vec![scan, format!("pre-push: {tip}: python3 scripts/{admit}")];
        let ran = vec!["test-select-tests.py".to_owned(), admit];
        (ran, argv, announced)
    }

    /// `refused` replaces the remote-tracking ref by a ref below its name, pushes the tip over `remote`
    /// and asserts exit 2, a last line that starts with `refusal`, and that no check ran.
    fn refused(&self, remote: &str, refusal: &str) {
        self.fx.git(&["update-ref", "-d", FULL]);
        let below = format!("{FULL}/child");
        self.fx.git(&["update-ref", &below, &self.fx.base]);
        self.fx.clear();
        let run = self.fx.push(&[(&self.tip, remote)]);
        assert_eq!(run.code, Some(2), "{remote}: {}", run.stderr);
        let last = run.stderr.lines().last().unwrap_or_default();
        assert!(last.starts_with(refusal), "{remote}: {last}");
        assert_eq!(self.fx.ran(), Vec::<String>::new(), "{remote}");
    }

    /// `holds` pushes the tip over each of `remotes`, first in the clone as the fixture made it and
    /// then with `refs` added, and asserts both times that the push exits 0 and shows [`expected`]
    /// from the remote commit, or from the fixture's base for a new branch.
    ///
    /// [`expected`]: History::expected
    fn holds(&self, refs: &[Named], remotes: &[&str]) {
        for arm in ["control", "named"] {
            if arm == "named" {
                self.name(refs);
            }
            for remote in remotes {
                let from = if *remote == ZERO {
                    self.fx.base.as_str()
                } else {
                    *remote
                };
                self.fx.clear();
                let run = self.fx.push(&[(&self.tip, remote)]);
                assert_eq!(run.code, Some(0), "{arm} {refs:?} {remote}: {}", run.stderr);
                let announced = run
                    .stderr
                    .lines()
                    .filter(|line| line.contains(" --base "))
                    .map(str::to_owned)
                    .collect();
                let shown = (self.fx.ran(), self.fx.lines(".argv"), announced);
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

/// Each row's refs leave a push as it is while the remote-tracking ref stands, which is the control.
/// With that ref replaced by a ref below its name, which the listing still prints, a new branch and an
/// admitting update exit 2 and run no check: on Git's error where no ref answers to the full name, and
/// on the tool's sentence where a branch or a tag carries the full name as its own.
#[test]
fn a_clone_without_the_remote_tracking_ref_whose_listing_prints_a_line_exits_2() {
    let merge_base = format!("pre-push: git merge-base {FULL} ");
    let refused = format!("pre-push: no remote-tracking ref {FULL} stands ");
    let rows: [(&[Named], &str); 4] = [
        (&[], &merge_base),
        (BRANCH, &merge_base),
        (&[(&["branch", FULL], true)], &refused),
        (&[(&["tag", FULL], true)], &refused),
    ];
    for (refs, refusal) in rows {
        for history in [source(), catalog()] {
            let remote = if history.admits { &history.mid } else { ZERO };
            history.holds(refs, &[remote]);
            history.refused(remote, refusal);
        }
    }
}

/// A branch that carries the full name and shares no history with the tip gives Git no merge base to
/// print, and the tool refuses that answer as it refuses a commit.
#[test]
fn a_ref_of_the_full_name_without_shared_history_is_refused_where_no_remote_tracking_ref_stands() {
    let history = source();
    let tree = history
        .fx
        .git(&["hash-object", "-w", "-t", "tree", "/dev/null"]);
    let root = history.fx.git(&["commit-tree", &tree, "-m", "unrelated"]);
    history.fx.git(&["branch", FULL, &root]);
    history.holds(&[], &[ZERO]);
    history.refused(
        ZERO,
        &format!("pre-push: no remote-tracking ref {FULL} stands "),
    );
}
