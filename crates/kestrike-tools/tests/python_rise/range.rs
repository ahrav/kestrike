//! The verdict of a range of commits, read from a repository the case writes.

use std::ffi::OsString;

use super::history::{faults, granted, judged, removed, row};
use crate::scan_research_artifacts::Repo;

const FILE: &str = "scripts/a.py";
const GROWN: &str = "+2 -1 lines: the commit adds more lines than it removes";

/// `held` makes a repository whose head holds [`FILE`] with three lines under a row file of 3,
/// and returns it with that commit, the base of the case's range.
fn held(name: &str) -> (Repo, String) {
    let repo = granted(name);
    let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "3\n")]);
    (repo, base)
}

/// The file of [`held`] with its second line replaced by two: two lines added and one removed.
const TWO_FOR_ONE: &str = "one\n2\n2b\nthree\n";

#[test]
fn a_range_with_no_python_change_passes_and_counts_its_commits() {
    let (repo, base) = held("none");
    repo.commit(&[("crates/demo/src/lib.rs", "// one\n")]);
    repo.commit(&[("notes.pyc", "x\n"), ("py", "x\n"), ("a.py.txt", "x\n")]);
    let head = repo.commit(&[(row(FILE).as_str(), "9\n")]);
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!(
        (read.commits, read.files, read.faults.len()),
        (3, 0, 0),
        "a row file's own change and a name that only holds `py` are no Python change"
    );
    assert_eq!((read.base, read.head), (base, head));
}

#[test]
fn a_range_of_no_commit_passes() {
    let (repo, base) = held("empty");
    let read = judged(&repo, &base, &base).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults.len()), (0, 0, 0));
}

#[test]
fn a_commit_that_deletes_lines_or_the_file_passes_and_its_file_is_counted() {
    let (repo, base) = held("fewer");
    repo.commit(&[(FILE, "one\nthree\n")]);
    repo.commit(&[(FILE, "1\n3\n")]);
    repo.commit(&[("scripts/b.py", "")]);
    let before = repo.git(&["rev-parse", "HEAD"]);
    let head = removed(&repo, "scripts/b.py");
    let read = judged(&repo, &before, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults.len()), (1, 1, 0));
    let whole = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((whole.commits, whole.files), (4, 2));
    assert_eq!(
        whole.faults,
        [format!(
            "{before} scripts/b.py: +0 -0 lines: the commit adds the file"
        )],
        "the commits that shrink, rewrite and delete pass, and the one that adds is named"
    );
}

#[test]
fn a_commit_that_adds_a_python_file_fails() {
    let (repo, base) = held("added");
    let head = repo.commit(&[("scripts/new.py", "a = 1\nb = 2\n")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} scripts/new.py: +2 -0 lines: the commit adds the file"
        )]
    );
}

#[test]
fn a_commit_that_adds_two_lines_and_removes_one_fails() {
    let (repo, base) = held("grown");
    let head = repo.commit(&[(FILE, TWO_FOR_ONE)]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!("{head} {FILE}: {GROWN}")]
    );
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files), (1, 1));
}

#[test]
fn a_rise_passes_where_the_same_commit_sets_the_row_file_to_the_file_s_count() {
    let (repo, base) = held("granted");
    let head = repo.commit(&[(FILE, TWO_FOR_ONE), (row(FILE).as_str(), "4\n")]);
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults.len()), (1, 1, 0));
}

#[test]
fn a_rise_fails_where_the_same_commit_sets_the_row_file_to_another_count() {
    for (count, name) in [("5\n", "above"), ("3\n", "below")] {
        let repo = granted(name);
        let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "9\n")]);
        let head = repo.commit(&[(FILE, TWO_FOR_ONE), (row(FILE).as_str(), count)]);
        assert_eq!(
            faults(&repo, &base, &head),
            [format!(
                "{head} {FILE}: {GROWN}; the row file {} holds {} at the commit and the file 4 \
                 lines",
                row(FILE),
                count.trim_end()
            )]
        );
    }
}

#[test]
fn a_rise_fails_where_the_same_commit_lowers_the_row_file_to_the_file_s_count() {
    let repo = granted("lowered");
    let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "9\n")]);
    let head = repo.commit(&[(FILE, TWO_FOR_ONE), (row(FILE).as_str(), "4\n")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} {FILE}: {GROWN}; the row file {} holds 4 at the commit and 9 at its first \
             parent, and only a row file the commit adds or raises lifts the fault",
            row(FILE)
        )],
        "the file grew inside the room under its row file, and no row file's count rose"
    );
    let repo = granted("lowered-first");
    let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "9\n")]);
    let lowered = repo.commit(&[(row(FILE).as_str(), "3\n")]);
    let raised = repo.commit(&[(FILE, TWO_FOR_ONE), (row(FILE).as_str(), "4\n")]);
    assert_eq!(
        (
            faults(&repo, &base, &lowered),
            faults(&repo, &lowered, &raised)
        ),
        (Vec::new(), Vec::new()),
        "a commit that only lowers the row file passes, and the next raises it with the file"
    );
}

#[test]
fn a_rise_fails_where_the_first_parent_s_row_file_holds_no_count() {
    let none = |head: &str| {
        format!(
            "{head} {FILE}: {GROWN}; the row file {} holds 4 at the commit and no count of \
             lines at its first parent, and only a row file the commit adds or raises lifts the \
             fault",
            row(FILE)
        )
    };
    let repo = granted("formless");
    let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "3")]);
    let head = repo.commit(&[(FILE, TWO_FOR_ONE), (row(FILE).as_str(), "4\n")]);
    assert_eq!(faults(&repo, &base, &head), [none(&head)]);

    let repo = granted("linked");
    repo.commit(&[(FILE, "one\ntwo\nthree\n")]);
    let count = repo.blob(b"3\n");
    repo.stage("120000", &count, row(FILE).as_bytes());
    let base = repo.commit(&[] as &[(&str, &str)]);
    let head = repo.commit(&[(FILE, TWO_FOR_ONE), (row(FILE).as_str(), "4\n")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [none(&head)],
        "a link whose target reads as a lower count is no row file at the first parent"
    );
}

#[test]
fn a_new_python_file_over_a_row_file_of_the_first_parent_passes_only_where_the_commit_raises_it() {
    let (repo, _) = held("stale");
    let base = repo.commit(&[
        (row("scripts/low.py").as_str(), "1\n"),
        (row("scripts/high.py").as_str(), "9\n"),
    ]);
    let head = repo.commit(&[
        ("scripts/low.py", "a = 1\nb = 2\n"),
        (row("scripts/low.py").as_str(), "2\n"),
        ("scripts/high.py", "a = 1\nb = 2\n"),
        (row("scripts/high.py").as_str(), "2\n"),
    ]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} scripts/high.py: +2 -0 lines: the commit adds the file; the row file {} \
             holds 2 at the commit and 9 at its first parent, and only a row file the commit \
             adds or raises lifts the fault",
            row("scripts/high.py")
        )],
        "the row file raised from 1 to 2 lifts its file's fault"
    );
}

#[test]
fn a_rise_fails_where_the_same_commit_sets_the_row_file_in_another_form() {
    let (repo, base) = held("form");
    let head = repo.commit(&[(FILE, TWO_FOR_ONE), (row(FILE).as_str(), "4")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} {FILE}: {GROWN}; the row file {} holds \"4\" at the commit, which is not a \
             count of lines, decimal digits with no leading zero that fit 64 bits, and one line \
             feed",
            row(FILE)
        )]
    );
}

#[test]
fn a_rise_fails_for_its_commit_where_a_later_commit_of_the_range_sets_the_row_file() {
    let (repo, base) = held("later");
    let rise = repo.commit(&[(FILE, TWO_FOR_ONE)]);
    let head = repo.commit(&[(row(FILE).as_str(), "4\n")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!("{rise} {FILE}: {GROWN}")]
    );
}

#[test]
fn a_new_python_file_passes_where_the_same_commit_adds_its_row_file_at_the_file_s_count() {
    let (repo, base) = held("new-row");
    let head = repo.commit(&[
        ("scripts/new.py", "a = 1\nb = 2\n"),
        (row("scripts/new.py").as_str(), "2\n"),
    ]);
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults.len()), (1, 1, 0));
    let other = repo.commit(&[
        ("scripts/more.py", "a = 1\nb = 2\n"),
        (row("scripts/new.py").as_str(), "3\n"),
    ]);
    assert_eq!(
        faults(&repo, &head, &other),
        [format!(
            "{other} scripts/more.py: +2 -0 lines: the commit adds the file"
        )],
        "the row file of another path lifts nothing"
    );
}

#[test]
fn a_rename_fails_as_an_addition_unless_the_commit_adds_the_new_path_s_row_file() {
    let (repo, base) = held("renamed");
    repo.git(&["mv", FILE, "scripts/b.py"]);
    let moved = repo.commit(&[] as &[(&str, &str)]);
    assert_eq!(
        faults(&repo, &base, &moved),
        [format!(
            "{moved} scripts/b.py: +3 -0 lines: the commit adds the file"
        )],
        "the unchanged bytes under a new name are an added file"
    );
    repo.git(&["mv", "scripts/b.py", "scripts/c.py"]);
    repo.git(&["mv", &row(FILE), &row("scripts/c.py")]);
    let rowed = repo.commit(&[] as &[(&str, &str)]);
    let read = judged(&repo, &moved, &rowed).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults.len()), (1, 2, 0));
}

#[test]
fn a_merge_is_judged_by_its_difference_from_its_first_parent() {
    let (repo, base) = held("merged");
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.commit(&[(FILE, TWO_FOR_ONE)]);
    repo.commit(&[(FILE, "one\nthree\n")]);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[("crates/demo/src/lib.rs", "// one\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join the side", "side"]);
    let shrunk = repo.git(&["rev-parse", "HEAD"]);
    let read = judged(&repo, &base, &shrunk).expect("the range has a verdict");
    assert_eq!(
        (read.commits, read.files, read.faults.len()),
        (2, 1, 0),
        "the rise stands in a commit of the second parent's line, which the range leaves unread"
    );
    repo.git(&["checkout", "-q", "-b", "rise"]);
    let risen = repo.commit(&[(FILE, "one\nthree\nfour\nfive\n")]);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[("crates/demo/src/lib.rs", "// two\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join the rise", "rise"]);
    let merged = repo.git(&["rev-parse", "HEAD"]);
    assert_ne!(merged, risen);
    assert_eq!(
        faults(&repo, &shrunk, &merged),
        [format!(
            "{merged} {FILE}: +2 -0 lines: the commit adds more lines than it removes"
        )],
        "the merge is named, and the commit of its second parent is not"
    );
    repo.commit(&[(row(FILE).as_str(), "9\n")]);
    let roomy = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "-b", "lower"]);
    repo.commit(&[(row(FILE).as_str(), "4\n")]);
    repo.commit(&[
        (FILE, "one\nthree\nfour\nfive\nsix\n"),
        (row(FILE).as_str(), "5\n"),
    ]);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[("crates/demo/src/lib.rs", "// three\n")]);
    let ahead = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join the lower", "lower"]);
    let joined = repo.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        faults(&repo, &roomy, &joined),
        [format!(
            "{joined} {FILE}: +1 -0 lines: the commit adds more lines than it removes; the row \
             file {} holds 5 at the commit and 9 at its first parent, and only a row file the \
             commit adds or raises lifts the fault",
            row(FILE)
        )],
        "the side lowers the row file and then raises it, and the merge's first parent {ahead} \
         holds 9"
    );
}

#[test]
fn a_branch_s_merge_into_its_target_is_judged_by_the_branch_s_net_change() {
    let (repo, forked) = held("target");
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.commit(&[("crates/demo/src/lib.rs", "// topic\n")]);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[
        (FILE, "one\ntwo\nthree\nfour\nfive\n"),
        (row(FILE).as_str(), "5\n"),
    ]);
    let target = repo.commit(&[(FILE, "one\ntwo\nthree\nfour\n")]);
    repo.git(&["checkout", "-q", "topic"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join the target", "main"]);
    let kept_up = repo.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        faults(&repo, &forked, &kept_up),
        [format!(
            "{kept_up} {FILE}: +1 -0 lines: the commit adds more lines than it removes; the row \
             file {} holds 5 at the commit and the file 4 lines",
            row(FILE)
        )],
        "the merge of the target into the branch answers for the target's rise and its cut"
    );
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "land the topic", "topic"]);
    let landed = repo.git(&["rev-parse", "HEAD"]);
    let read = judged(&repo, &target, &landed).expect("the range has a verdict");
    assert_eq!(
        (read.commits, read.files, read.faults.len()),
        (1, 0, 0),
        "the merge of the branch into the target holds the branch's own change alone"
    );
}

#[test]
fn two_faults_in_two_commits_of_one_range_are_two_lines_oldest_first() {
    let (repo, base) = held("two");
    let first = repo.commit(&[("scripts/z.py", "z = 1\n")]);
    repo.commit(&[("crates/demo/src/lib.rs", "// one\n")]);
    let second = repo.commit(&[(FILE, TWO_FOR_ONE), ("scripts/b.py", "b = 1\n")]);
    assert_eq!(
        faults(&repo, &base, &second),
        [
            format!("{first} scripts/z.py: +1 -0 lines: the commit adds the file"),
            format!("{second} {FILE}: {GROWN}"),
            format!("{second} scripts/b.py: +1 -0 lines: the commit adds the file"),
        ]
    );
}

#[test]
fn a_base_off_the_head_s_first_parent_line_is_refused() {
    let (repo, base) = held("off");
    repo.git(&["checkout", "-q", "-b", "side"]);
    let side = repo.commit(&[("crates/demo/src/lib.rs", "// side\n")]);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[("crates/demo/src/main.rs", "fn main() {}\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join the side", "side"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        judged(&repo, &side, &head),
        Err(format!(
            "the base {side} is not on the first-parent line of the head {head}"
        )),
        "an ancestor of the head through a second parent is off the line"
    );
    assert_eq!(
        judged(&repo, &head, &base),
        Err(format!(
            "the base {head} is not on the first-parent line of the head {base}"
        )),
        "a base that descends from the head is off the line"
    );
    assert!(judged(&repo, &base, &head).is_ok());
}

/// Git bounds its walk of the base's ancestors by commit dates, so the listing for a base off
/// the line can hold further rows. The read takes the listing only as a chain of first parents
/// from the head to the base, whatever the dates.
#[test]
fn commit_dates_out_of_order_leave_a_base_on_or_off_the_line_as_the_parents_place_it() {
    let mut repo = granted("dated");
    let dated = |repo: &mut Repo, year: &str| {
        for name in ["GIT_AUTHOR_DATE", "GIT_COMMITTER_DATE"] {
            let date = OsString::from(format!("{year}-06-01T00:00:00Z"));
            kestrike_tools::environ::set(&mut repo.env, name, date);
        }
    };
    let root = repo.git(&["rev-parse", "HEAD"]);
    dated(&mut repo, "2030");
    let fork = repo.commit(&[("crates/demo/src/lib.rs", "// fork\n")]);
    repo.git(&["checkout", "-q", "-b", "side"]);
    dated(&mut repo, "1990");
    let side = repo.commit(&[("crates/demo/src/side.rs", "// side\n")]);
    repo.git(&["checkout", "-q", "main"]);
    dated(&mut repo, "1980");
    let next = repo.commit(&[("crates/demo/src/lib.rs", "// next\n")]);
    dated(&mut repo, "1975");
    repo.git(&["merge", "-q", "--no-ff", "-m", "join the side", "side"]);
    dated(&mut repo, "2035");
    let head = repo.commit(&[("crates/demo/src/lib.rs", "// head\n")]);
    for (base, commits) in [(&next, 2), (&fork, 3), (&root, 4)] {
        let read = judged(&repo, base, &head).expect("the base is on the line");
        assert_eq!(read.commits, commits, "{base}");
    }
    for (base, head) in [
        (&side, &head),
        (&head, &fork),
        (&head, &next),
        (&side, &next),
    ] {
        assert_eq!(
            judged(&repo, base, head),
            Err(format!(
                "the base {base} is not on the first-parent line of the head {head}"
            )),
            "a base through a second parent, a base that descends from the head, and a base \
             on another line are off the line"
        );
    }
}
