//! The forms of entry, difference, revision and configuration that a repository can give the
//! read.

use std::ffi::{OsStr, OsString};

use super::history::{faults, granted, judged, read_in, row, within};
use crate::scan_research_artifacts::Repo;

const FILE: &str = "scripts/a.py";

fn held(name: &str) -> (Repo, String) {
    let repo = granted(name);
    let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "3\n")]);
    (repo, base)
}

/// Git reads a blob with a NUL in its first bytes as binary and prints `-` for its lines, so the
/// read holds no count for it: the file fails as added or as uncounted, and deleting it passes.
#[test]
fn a_file_git_reads_as_binary_fails_where_it_is_added_or_changed_and_passes_by_its_row_file() {
    let (repo, base) = held("binary");
    let added = repo.commit(&[("scripts/b.py", &b"\0a = 1\n"[..])]);
    let changed = repo.commit(&[("scripts/b.py", &b"\0"[..])]);
    assert_eq!(
        faults(&repo, &base, &changed),
        [
            format!(
                "{added} scripts/b.py: lines not counted, Git reads the file as binary: the \
                 commit adds the file"
            ),
            format!(
                "{changed} scripts/b.py: lines not counted, Git reads the file as binary: no \
                 count shows that the commit adds no more lines than it removes"
            ),
        ],
        "the second commit removes the file's one line and still fails: no count shows it"
    );
    let rowed = repo.commit(&[
        ("scripts/b.py", &b"\0a = 1\nb = 2\n"[..]),
        (row("scripts/b.py").as_str(), &b"2\n"[..]),
    ]);
    assert_eq!(faults(&repo, &changed, &rowed), [] as [&str; 0]);
    repo.git(&["rm", "-q", "--", "scripts/b.py"]);
    let gone = repo.commit(&[] as &[(&str, &str)]);
    assert_eq!(faults(&repo, &rowed, &gone), [] as [&str; 0]);
}

/// Git counts a last line with no line feed as a line, and the row files count line feed bytes.
#[test]
fn the_lines_added_and_removed_are_git_s_and_the_row_file_s_count_is_of_line_feed_bytes() {
    let (repo, base) = held("open");
    let open = repo.commit(&[(FILE, "one\ntwo\nthree\nfour")]);
    assert_eq!(
        faults(&repo, &base, &open),
        [format!(
            "{open} {FILE}: +1 -0 lines: the commit adds more lines than it removes"
        )],
        "three line feed bytes before and after, and one line more in Git's count"
    );
    let closed = repo.commit(&[(FILE, "one\ntwo\nthree\nfour\n")]);
    assert_eq!(
        faults(&repo, &open, &closed),
        [] as [&str; 0],
        "one line added and one removed, and one line feed byte more"
    );
    let rowed = repo.commit(&[
        (FILE, "one\ntwo\nthree\nfour\nfive"),
        (row(FILE).as_str(), "5\n"),
    ]);
    assert_eq!(
        faults(&repo, &closed, &rowed),
        [format!(
            "{rowed} {FILE}: +1 -0 lines: the commit adds more lines than it removes; the row \
             file {} holds 5 at the commit and the file 4 lines",
            row(FILE)
        )]
    );
}

#[test]
fn a_row_file_whose_mode_alone_the_commit_changes_lifts_no_fault() {
    let repo = granted("mode");
    let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "4\n")]);
    repo.git(&["update-index", "--chmod=+x", "--", &row(FILE)]);
    let head = repo.commit(&[(FILE, "one\ntwo\nthree\nfour\n")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} {FILE}: +1 -0 lines: the commit adds more lines than it removes"
        )],
        "the row file holds the file's count and the commit leaves its bytes as they were"
    );
}

#[test]
fn a_python_path_or_a_row_file_that_is_a_link_or_a_gitlink_gets_no_exception() {
    let (repo, base) = held("irregular");
    let target = repo.blob(b"a.py");
    repo.stage("120000", &target, b"scripts/link.py");
    let linked = repo.commit(&[(row("scripts/link.py").as_str(), "0\n")]);
    let commit = repo.git(&["rev-parse", "HEAD"]);
    repo.stage("160000", &commit, b"vendored.py");
    repo.git(&["config", "diff.ignoreSubmodules", "all"]);
    let vendored = repo.commit(&[(row("vendored.py").as_str(), "1\n")]);
    let count = repo.blob(b"1\n");
    repo.stage("120000", &count, row("scripts/new.py").as_bytes());
    let rowed = repo.commit(&[("scripts/new.py", "a = 1\n")]);
    let irregular = |path: &str| {
        format!(
            "the commit adds the file; the row file {} or the Python file is no regular file at \
             the commit",
            row(path)
        )
    };
    assert_eq!(
        faults(&repo, &base, &rowed),
        [
            format!(
                "{linked} scripts/link.py: +1 -0 lines: {}",
                irregular("scripts/link.py")
            ),
            format!(
                "{vendored} vendored.py: +1 -0 lines: {}",
                irregular("vendored.py")
            ),
            format!(
                "{rowed} scripts/new.py: +1 -0 lines: {}",
                irregular("scripts/new.py")
            ),
        ]
    );
}

#[test]
fn a_repository_s_difference_settings_leave_the_verdict_as_it_is() {
    let (repo, base) = held("settings");
    repo.git(&["mv", FILE, "scripts/b.py"]);
    repo.commit(&[("scripts/b.py", "one\n2\n2b\nthree\n")]);
    let head = repo.commit(&[("z.py", "z = 1\n"), ("a/b.py", "")]);
    let plain = faults(&repo, &base, &head);
    assert_eq!(plain.len(), 3, "{plain:?}");
    assert!(plain[0].contains(" scripts/b.py: +4 -0 lines: the commit adds the file"));
    assert!(plain[1].contains(" a/b.py: +0 -0 lines: "), "{plain:?}");
    assert!(plain[2].contains(" z.py: +1 -0 lines: "), "{plain:?}");
    repo.write(b"order", b"z.py\n");
    for (name, value) in [
        ("diff.renames", "copies"),
        ("diff.relative", "true"),
        ("diff.algorithm", "histogram"),
        ("diff.orderFile", "order"),
        ("diff.noprefix", "true"),
        ("core.quotePath", "true"),
        ("color.ui", "always"),
    ] {
        repo.git(&["config", name, value]);
        assert_eq!(faults(&repo, &base, &head), plain, "{name}");
    }
}

#[test]
fn a_base_and_a_head_are_names_git_resolves_to_one_commit_each() {
    let (repo, base) = held("names");
    let head = repo.commit(&[("scripts/new.py", "a = 1\n")]);
    repo.git(&["tag", "-a", "-m", "the base of the range", "before", &base]);
    repo.git(&["branch", "tip", &head]);
    for (from, to) in [
        ("before", "tip"),
        ("HEAD~1", "HEAD"),
        ("tip^", "main"),
        (&base[..12], &head[..12]),
    ] {
        let read = judged(&repo, from, to).expect("the range has a verdict");
        assert_eq!(
            (read.base.as_str(), read.head.as_str(), read.faults.len()),
            (base.as_str(), head.as_str(), 1),
            "{from}..{to}"
        );
    }
    for (from, to, refusal) in [
        ("^HEAD", "HEAD", "--base '^HEAD' names no single commit"),
        ("HEAD~1", "^HEAD", "--head '^HEAD' names no single commit"),
    ] {
        assert_eq!(judged(&repo, from, to), Err(refusal.to_owned()));
    }
    for (from, to) in [
        ("absent", "HEAD"),
        ("HEAD", "absent"),
        ("", "HEAD"),
        ("HEAD~1..HEAD", "HEAD"),
        ("HEAD^{tree}", "HEAD"),
        ("--all", "HEAD"),
        ("HEAD", "-n1"),
    ] {
        let refusal = judged(&repo, from, to).expect_err("the name is refused");
        assert!(
            refusal.starts_with("git rev-parse --verify --end-of-options "),
            "{from} {to}: {refusal}"
        );
    }
}

#[test]
fn a_path_an_attribute_marks_as_binary_fails_where_it_changes() {
    let (repo, base) = held("attribute");
    let head = repo.commit(&[(FILE, "one\nthree\n")]);
    assert_eq!(faults(&repo, &base, &head), [] as [&str; 0]);
    repo.write(b".git/info/attributes", b"*.py -diff\n");
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} {FILE}: lines not counted, Git reads the file as binary: no count shows \
             that the commit adds no more lines than it removes"
        )],
        "the commit removes one line, and under the attribute Git counts none"
    );
    repo.write(b".git/info/attributes", b"*.py diff\n");
    let nul = repo.commit(&[(FILE, &b"one\n\0\n"[..])]);
    assert_eq!(
        faults(&repo, &head, &nul),
        [] as [&str; 0],
        "under an attribute that marks the path as text Git counts the lines of a file with a NUL"
    );
}

#[test]
fn a_graft_and_a_file_named_as_a_commit_leave_the_range_as_the_commits_store_it() {
    let (repo, base) = held("stored");
    let shrunk = repo.commit(&[(FILE, "one\n")]);
    let grown = repo.commit(&[(FILE, "one\ntwo\nthree\n")]);
    let plain = faults(&repo, &base, &grown);
    assert_eq!(
        plain,
        [format!(
            "{grown} {FILE}: +2 -0 lines: the commit adds more lines than it removes"
        )]
    );
    repo.write(b".git/info/grafts", format!("{grown} {base}\n").as_bytes());
    let listed = repo.git(&["rev-list", "--first-parent", &format!("{base}..{grown}")]);
    assert_eq!(
        listed, grown,
        "under the graft Git's own walk leaves the shrinking commit {shrunk} out"
    );
    assert_eq!(faults(&repo, &base, &grown), plain, "the graft is unread");
    for id in [&grown, &shrunk, &base] {
        repo.write(id.as_bytes(), b"");
    }
    assert_eq!(
        faults(&repo, &base, &grown),
        plain,
        "a file of the work tree named as a commit's id stays out of the revisions"
    );
}

/// A shallow repository lists a commit at its boundary with no parent. The read takes each
/// commit's stored parents there too: a clone that holds every commit of the range gives the
/// verdict of the full repository, and a clone that lacks one is refused with Git's failure.
#[test]
fn a_shallow_repository_is_read_by_its_commits_stored_parents() {
    let (repo, _) = held("shallow");
    repo.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let base = repo.commit(&[("crates/demo/src/lib.rs", "// one\n")]);
    let grown = repo.commit(&[(FILE, "one\ntwo\nthree\nfour\n")]);
    let head = repo.commit(&[("crates/demo/src/lib.rs", "// two\n")]);
    let full = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((full.commits, full.files), (2, 1));
    assert_eq!(
        full.faults,
        [format!(
            "{grown} {FILE}: +1 -0 lines: the commit adds more lines than it removes"
        )]
    );
    let mut source = OsString::from("file://");
    source.push(&repo.repo);
    let cloned = |name: &str, depth: &str| {
        let top = repo.temp.join(name);
        repo.git(&[
            OsStr::new("clone"),
            OsStr::new("-q"),
            OsStr::new("--depth"),
            OsStr::new(depth),
            &source,
            top.as_os_str(),
        ]);
        repo.git(&[
            OsStr::new("-C"),
            top.as_os_str(),
            OsStr::new("fetch"),
            OsStr::new("-q"),
            OsStr::new("--depth"),
            OsStr::new("1"),
            OsStr::new("origin"),
            OsStr::new(&base),
        ]);
        top
    };
    let between = cloned("between", "2");
    assert_eq!(
        repo.git(&[
            OsStr::new("-C"),
            between.as_os_str(),
            OsStr::new("rev-list"),
            OsStr::new("--first-parent"),
            OsStr::new("--parents"),
            OsStr::new(&head),
        ]),
        format!("{head} {grown}\n{grown}"),
        "Git's own walk of the clone ends at the boundary {grown}, ahead of the base"
    );
    assert_eq!(read_in(&within(&repo, &between), &base, &head), Ok(full));
    let lacking = cloned("lacking", "1");
    let refusal = read_in(&within(&repo, &lacking), &base, &head)
        .expect_err("the clone lacks the commit between the head and the base");
    assert!(
        refusal.starts_with(&format!(
            "git rev-list --first-parent --parents {head} ^{base} --: "
        )),
        "{refusal}"
    );
}

#[test]
fn a_row_file_past_the_bound_lifts_no_fault_and_is_named_by_the_bound() {
    let (repo, base) = held("long");
    let long = "4".repeat(100_000);
    let head = repo.commit(&[(FILE, "one\n2\n2b\nthree\n"), (row(FILE).as_str(), &long)]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} {FILE}: +2 -1 lines: the commit adds more lines than it removes; the row \
             file {} holds more than 64 bytes at the commit, where a count of lines and one \
             line feed take 21 at most",
            row(FILE)
        )]
    );
}
