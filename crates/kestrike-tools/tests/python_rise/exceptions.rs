//! The range uses the exceptions file from its base commit.

use kestrike_tools::tools::python_rise::{EXCEPTIONS, MEMBERS, named, raised};

use super::history::{excepting, faults, judged, removed, row};
use crate::scan_research_artifacts::Repo;

const NEW: &str = "scripts/new.py";

/// `unnamed` returns the fault-line suffix for a `path` missing from the base commit's
/// exceptions file.
pub fn unnamed(path: &str) -> String {
    format!("; {EXCEPTIONS} at the base does not name {path}")
}

fn rowed() -> Vec<(String, String)> {
    vec![
        (NEW.to_owned(), "a = 1\nb = 2\n".to_owned()),
        (row(NEW), "2\n".to_owned()),
    ]
}

#[test]
fn a_commit_that_adds_a_python_file_with_its_row_file_fails_where_the_base_names_no_path() {
    let repo = Repo::new("unnamed");
    let head = repo.commit(&rowed());
    let added = format!(
        " {NEW}: +2 -0 lines: the commit adds the file{}",
        unnamed(NEW)
    );
    assert_eq!(
        faults(&repo, &repo.base, &head),
        [
            format!(
                "{head} {}: the commit adds the row file{}",
                row(NEW),
                unnamed(NEW)
            ),
            format!("{head}{added}"),
        ],
        "the base holds no exceptions file"
    );
    for (held, name) in [
        ("[]\n".to_owned(), "empty"),
        (excepting(&["scripts/other.py", "scripts"]), "others"),
        (excepting(&[&row(NEW)]), "the-row-file"),
    ] {
        let repo = Repo::new(name);
        let base = repo.commit(&[(EXCEPTIONS, held.as_str())]);
        let head = repo.commit(&rowed());
        let found = faults(&repo, &base, &head);
        assert_eq!(found.len(), 2, "{name}: {found:?}");
        assert_eq!(found[1], format!("{head}{added}"), "{name}");
    }
}

#[test]
fn the_same_commit_passes_where_the_base_s_exceptions_file_names_the_path() {
    let repo = Repo::new("named");
    let base = repo.commit(&[(EXCEPTIONS, excepting(&["scripts/other.py", NEW]).as_str())]);
    let head = repo.commit(&rowed());
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults), (1, 1, Vec::new()));
    let bare = repo.commit(&[("scripts/other.py", "a = 1\n")]);
    assert_eq!(
        faults(&repo, &head, &bare),
        [format!(
            "{bare} scripts/other.py: +1 -0 lines: the commit adds the file"
        )],
        "a named path fails without its row file"
    );
}

/// The range reads exceptions from its base commit, so an entry added within the range takes
/// effect only when a later range uses a base that contains the entry.
#[test]
fn a_commit_that_adds_the_entry_and_the_file_together_fails() {
    let repo = Repo::new("together");
    let mut files = rowed();
    files.push((EXCEPTIONS.to_owned(), excepting(&[NEW])));
    let both = repo.commit(&files);
    let found = faults(&repo, &repo.base, &both);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[1].ends_with(&format!("the commit adds the file{}", unnamed(NEW))),
        "{found:?}"
    );
    let grown = repo.commit(&[(NEW, "a = 1\nb = 2\nc = 3\n"), (row(NEW).as_str(), "3\n")]);
    assert_eq!(
        faults(&repo, &repo.base, &grown).len(),
        4,
        "the base of the range holds no entry, whatever a commit of the range adds"
    );
    assert_eq!(
        faults(&repo, &both, &grown),
        [] as [&str; 0],
        "the base of this range is the commit that added the entry"
    );
}

#[test]
fn a_commit_that_removes_or_breaks_the_entry_keeps_the_exception_of_its_range() {
    let repo = Repo::new("removed");
    let base = repo.commit(&[(EXCEPTIONS, excepting(&[NEW]).as_str())]);
    let emptied = repo.commit(&[(EXCEPTIONS, "[]\n")]);
    repo.commit(&rowed());
    let broken = repo.commit(&[(EXCEPTIONS, "{")]);
    let head = removed(&repo, EXCEPTIONS);
    assert_eq!(faults(&repo, &base, &head), [] as [&str; 0]);
    assert_eq!(
        faults(&repo, &emptied, &head).len(),
        2,
        "the same commits fail from the base that holds an empty list"
    );
    assert_eq!(
        judged(&repo, &broken, &head).map(|read| read.commits),
        Err(format!(
            "{EXCEPTIONS} at the base {broken} is no JSON: expected a key at byte 1"
        ))
    );
}

#[test]
fn a_raised_row_file_with_no_added_line_fails() {
    const FILE: &str = "scripts/a.py";
    let repo = Repo::new("raised");
    let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "3\n")]);
    let raised = repo.commit(&[(row(FILE).as_str(), "9\n")]);
    let line =
        |commit: &str, fault: &str| format!("{commit} {}: {fault}{}", row(FILE), unnamed(FILE));
    assert_eq!(
        faults(&repo, &base, &raised),
        [line(
            &raised,
            "the commit raises the row file's count from 3 to 9"
        )]
    );
    let lowered = repo.commit(&[(row(FILE).as_str(), "3\n")]);
    assert_eq!(faults(&repo, &raised, &lowered), [] as [&str; 0]);
    let formless = repo.commit(&[(row(FILE).as_str(), "3")]);
    let counted = repo.commit(&[(row(FILE).as_str(), "2\n")]);
    let uncounted = "no count shows that the commit leaves the row file's count unraised";
    assert_eq!(
        faults(&repo, &lowered, &counted),
        [line(&formless, uncounted), line(&counted, uncounted)]
    );
    let gone = removed(&repo, &row(FILE));
    let back = repo.commit(&[(row(FILE).as_str(), "1\n"), (row("x.txt").as_str(), "0\n")]);
    assert_eq!(
        faults(&repo, &counted, &back),
        [
            line(&back, "the commit adds the row file"),
            format!(
                "{back} {}: the commit adds the row file{}",
                row("x.txt"),
                unnamed("x.txt")
            ),
        ],
        "the commit {gone} that deletes the row file passes"
    );
    let named = Repo::new("raised-named");
    let base = named.commit(&[
        (FILE, "one\ntwo\nthree\n"),
        (row(FILE).as_str(), "3\n"),
        (EXCEPTIONS, excepting(&[FILE]).as_str()),
    ]);
    let raised = named.commit(&[(row(FILE).as_str(), "9\n")]);
    assert_eq!(faults(&named, &base, &raised), [] as [&str; 0]);
}

#[test]
fn a_row_file_s_change_fails_unless_both_counts_show_no_rise() {
    for (held, before) in [
        ("3\n", "3\n"),
        ("2\n", "3\n"),
        ("0\n", "18446744073709551615\n"),
    ] {
        assert_eq!(
            raised(false, Some(held.as_bytes()), Some(before.as_bytes())),
            None,
            "{before:?} to {held:?}"
        );
    }
    assert_eq!(
        raised(false, Some(b"4\n"), Some(b"3\n")),
        Some("the commit raises the row file's count from 3 to 4".to_owned())
    );
    for (held, before) in [
        (Some(&b"3"[..]), Some(&b"3\n"[..])),
        (Some(b"3\n"), Some(b"03\n")),
        (Some(b"3\n"), None),
        (None, Some(b"3\n")),
        (None, None),
    ] {
        assert_eq!(
            raised(false, held, before),
            Some("no count shows that the commit leaves the row file's count unraised".to_owned()),
            "{before:?} to {held:?}"
        );
    }
    for held in [Some(&b"0\n"[..]), None] {
        assert_eq!(
            raised(true, held, None),
            Some("the commit adds the row file".to_owned())
        );
    }
}

fn entry(members: &[(&str, &str)]) -> String {
    let texts: Vec<String> = members
        .iter()
        .map(|(name, value)| format!("\"{name}\": {value}"))
        .collect();
    format!("{{{}}}", texts.join(", "))
}

const WHOLE: [(&str, &str); 5] = [
    ("path", "\"scripts/a.py\""),
    ("reason", "\"The port is open.\""),
    ("decision", "\"2026-12-07. A rise needs an exception.\""),
    ("issue", "\"#358\""),
    ("leaves", "\"2027-01-31\""),
];

#[test]
fn an_exceptions_file_names_the_path_of_each_entry() {
    assert_eq!(MEMBERS, WHOLE.map(|(name, _)| name));
    assert_eq!(named(b"[]"), Ok(Default::default()));
    assert_eq!(named(b" [ ]\n"), Ok(Default::default()));
    let mut other = WHOLE;
    other[0].1 = "\".github/workflows/agent-checks.yml\"";
    let read = named(format!("[{}, {}]", entry(&WHOLE), entry(&other)).as_bytes());
    let paths: Vec<Vec<u8>> = read.expect("the file is read").into_iter().collect();
    assert_eq!(
        paths,
        [
            b".github/workflows/agent-checks.yml".to_vec(),
            b"scripts/a.py".to_vec()
        ]
    );
    for day in [
        "2028-02-29",
        "2000-02-29",
        "2027-12-31",
        "2027-04-30",
        "0001-01-01",
    ] {
        let mut dated = WHOLE;
        let value = format!("\"{day}\"");
        dated[4].1 = &value;
        let read = named(format!("[{}]", entry(&dated)).as_bytes());
        assert_eq!(read.map(|paths| paths.len()), Ok(1), "{day}");
    }
    assert_eq!(
        named(excepting(&["scripts/a.py", "tools/b.sh"]).as_bytes()).map(|paths| paths.len()),
        Ok(2),
        "the text the cases commit is an exceptions file"
    );
}

#[test]
fn an_exceptions_file_of_another_form_is_refused() {
    let with = |name: &str, value: &str| {
        let mut members = WHOLE;
        let at = MEMBERS.iter().position(|member| *member == name);
        members[at.expect("the member is one of an entry")].1 = value;
        format!("[{}]", entry(&members))
    };
    let mut extra = WHOLE.to_vec();
    extra.push(("owner", "\"a\""));
    let twice = format!("[{0}, {0}]", entry(&WHOLE));
    let repeated = format!("[{}]", entry(&[WHOLE[0], WHOLE[0]]));
    for (held, reason) in [
        (String::new(), "is no JSON: "),
        ("[".to_owned(), "is no JSON: "),
        ("[] []".to_owned(), "is no JSON: "),
        (repeated, "is no JSON: repeated member path"),
        ("{}".to_owned(), "is no array of entries"),
        ("null".to_owned(), "is no array of entries"),
        ("[\"scripts/a.py\"]".to_owned(), "entry 0 is no object"),
        ("[[]]".to_owned(), "entry 0 is no object"),
        (
            format!("[{}]", entry(&WHOLE[1..])),
            "entry 0 holds no text as its member path",
        ),
        (
            format!("[{}]", entry(&WHOLE[..4])),
            "entry 0 holds no text as its member leaves",
        ),
        (
            with("issue", "358"),
            "entry 0 holds no text as its member issue",
        ),
        (
            with("reason", "null"),
            "entry 0 holds no text as its member reason",
        ),
        (
            with("reason", "\" \""),
            "entry 0 holds no text as its member reason",
        ),
        (
            with("decision", "\"\""),
            "entry 0 holds no text as its member decision",
        ),
        (
            with("path", "[\"a.py\"]"),
            "entry 0 holds no text as its member path",
        ),
        (
            format!("[{}]", entry(&extra)),
            "entry 0 holds a member that an entry does not have",
        ),
        (
            with("path", "\"/scripts/a.py\""),
            "entry 0 names no path from the top of the tree",
        ),
        (
            with("path", "\"./a.py\""),
            "entry 0 names no path from the top of the tree",
        ),
        (
            with("path", "\"scripts/../a.py\""),
            "entry 0 names no path from the top of the tree",
        ),
        (
            with("path", "\"scripts/\""),
            "entry 0 names no path from the top of the tree",
        ),
        (
            with("leaves", "\"2027-1-31\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"31-01-2027\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2028-02-30\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2027-01-31 \""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2027-02-29\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2027-13-01\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2027-00-10\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2027-04-31\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2027-01-00\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2100-02-29\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"2027/01/31\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (
            with("leaves", "\"20270131--\""),
            "entry 0 holds no day of the calendar as YYYY-MM-DD in its member leaves",
        ),
        (twice, "entry 1 names the path of an earlier entry"),
    ] {
        let refusal = named(held.as_bytes()).expect_err("the file is refused");
        assert!(refusal.starts_with(reason), "{held:?}: {refusal}");
    }
    assert!(
        named(b"[\xff]").is_err_and(|reason| reason.starts_with("is no UTF-8: ")),
        "a byte that is no UTF-8"
    );
}

/// `cited` counts the entries of the decisions' text `decisions` whose bold heading opens with
/// `decision` and goes on with a character that is no letter and no digit.
fn cited(decisions: &str, decision: &str) -> usize {
    let opening = format!("- **{decision}");
    let ends = |line: &&str| {
        let next = line.strip_prefix(opening.as_str());
        next.is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    };
    decisions.lines().filter(ends).count()
}

#[test]
fn a_decision_cites_the_one_entry_whose_heading_it_opens() {
    let decisions = "# Decisions\n\n- **2026-12-07. No change adds a Python file: the case \
                     holds.** Reason.\n- **2026-12-07. No change adds a shell file.** Reason.\n\
                     text 2026-12-07. No change adds a Python file\n";
    for (decision, count) in [
        ("2026-12-07. No change adds a Python file", 1),
        (
            "2026-12-07. No change adds a Python file: the case holds.",
            1,
        ),
        ("2026-12-07. No change adds a shell file", 1),
        ("2026-12-07.", 2),
        ("2026-12-07. No change adds a", 2),
        ("2026-12-07. No change adds a Py", 0),
        ("2026-12-07. No change adds a Python files", 0),
        ("No change adds a Python file", 0),
    ] {
        assert_eq!(cited(decisions, decision), count, "{decision:?}");
    }
}

#[test]
fn a_change_of_type_at_a_python_path_is_judged_as_a_file_added() {
    let repo = Repo::new("retyped-python");
    let held = repo.blob(b"pass");
    for path in ["a.py", "c.py", "d.py"] {
        repo.stage("120000", &held, path.as_bytes());
    }
    repo.stage("100644", &held, b"b.py");
    let base = repo.commit(&[(EXCEPTIONS, excepting(&["c.py", "d.py"]))]);
    for path in ["a.py", "c.py", "d.py"] {
        repo.stage("100644", &held, path.as_bytes());
    }
    repo.stage("120000", &held, b"b.py");
    let head = repo.commit(&[(row("c.py").as_str(), "0\n")]);
    assert_eq!(
        repo.git(&["diff-tree", "-r", "--numstat", &base, &head, "--", "a.py"]),
        "0\t0\ta.py",
        "Git counts no line for a link that becomes a regular file of the same bytes"
    );
    let added = |path: &str| format!("{head} {path}: +0 -0 lines: the commit adds the file");
    assert_eq!(
        faults(&repo, &base, &head),
        [
            added("a.py") + &unnamed("a.py"),
            added("b.py") + &unnamed("b.py"),
            added("d.py"),
        ],
        "the named path whose row file the commit adds at the file's count passes"
    );
}

#[test]
fn the_checkout_s_exceptions_file_is_one_the_tool_reads_and_names_entries_of_the_decisions() {
    use kestrike_tools::json::{Value, parse};
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let file = top.join(EXCEPTIONS);
    let kind = std::fs::symlink_metadata(&file).expect("the exceptions file stands");
    assert!(kind.is_file(), "the exceptions file is a regular file");
    let staged = std::process::Command::new("git")
        .args(["ls-files", "--stage", "--full-name", "--", EXCEPTIONS])
        .current_dir(&top)
        .output()
        .expect("git starts");
    let staged = String::from_utf8(staged.stdout).expect("git writes UTF-8");
    assert!(
        (staged.starts_with("100644 ") || staged.starts_with("100755 "))
            && staged.ends_with(&format!(" 0\t{EXCEPTIONS}\n")),
        "the index holds the exceptions file as one regular file: {staged:?}"
    );
    let held = std::fs::read(file).expect("the exceptions file is read");
    assert_eq!(
        named(&held).map(|_| ()),
        Ok(()),
        "the exceptions file has the form the tool reads"
    );
    let decisions =
        std::fs::read_to_string(top.join("docs/DECISIONS.md")).expect("the decisions are read");
    let text = String::from_utf8(held).expect("the tool read the file as UTF-8");
    let Ok(Value::Array(entries)) = parse(&text) else {
        panic!("the tool read the file as an array");
    };
    for entry in entries {
        let Value::Object(members) = entry else {
            panic!("the tool read each entry as an object");
        };
        let Some(Value::String(decision)) = members.get("decision") else {
            panic!("the tool read each decision as a text");
        };
        let decision = decision
            .to_str()
            .expect("the tool read the decision as UTF-8");
        assert_eq!(
            cited(&decisions, decision),
            1,
            "{decision:?} opens exactly one entry of docs/DECISIONS.md"
        );
    }
}

/// The step's text in `.github/workflows/agent-checks.yml`: its range on a pull request is the
/// test merge against its first parent, and on a push the commits behind the commit before it.
const RISE_STEP: &str = "      - name: Python rise\n        if: github.event_name == \
                         'pull_request' || github.event_name == 'push'\n        env:\n          \
                         RISE_BASE: ${{ github.event_name == 'pull_request' && 'HEAD^1' || \
                         github.event.before }}\n          RUSTUP_TOOLCHAIN: ${{ env.STABLE \
                         }}\n        run: bash scripts/tool.sh python-rise --base \
                         \"$RISE_BASE\"\n";

#[test]
fn the_workflow_runs_the_tool_once_in_the_job_whose_checkout_holds_the_history() {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = std::fs::read_to_string(top.join(".github/workflows/agent-checks.yml"))
        .expect("the workflow is read");
    assert_eq!(workflow.matches("python-rise").count(), 1);
    let (ahead, behind) = workflow
        .split_once(RISE_STEP)
        .expect("the workflow holds the step's text");
    let job = ahead
        .rsplit_once("\n  comment-policy:\n")
        .expect("the step stands behind the opening of the job comment-policy")
        .1;
    assert!(
        !job.lines()
            .any(|line| line.starts_with("  ") && !line.starts_with("   ")),
        "no other job opens between the job's opening and the step"
    );
    assert!(
        job.contains("\n          fetch-depth: 0\n"),
        "the job's checkout fetches the history that HEAD^1 and the commit before a push need"
    );
    assert!(
        behind.starts_with("\n  lane-script:\n"),
        "the step is the job's last: {:?}",
        &behind[..behind.len().min(40)]
    );
}

/// A row file that a commit turns into a link over the same blob holds no count at the commit.
#[test]
fn a_row_file_that_becomes_a_link_over_the_same_blob_fails_as_uncounted() {
    const FILE: &str = "scripts/a.py";
    let repo = Repo::new("row-link");
    let base = repo.commit(&[(FILE, "one\n"), (row(FILE).as_str(), "1\n")]);
    let count = repo.blob(b"1\n");
    repo.stage("120000", &count, row(FILE).as_bytes());
    let head = repo.commit(&[] as &[(&str, &str)]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} {}: no count shows that the commit leaves the row file's count unraised{}",
            row(FILE),
            unnamed(FILE)
        )]
    );
}

/// A link at the exceptions file's path fails in the commit that stages it, and a base that
/// holds it is refused by its mode, whatever the link's target holds.
#[test]
fn an_exceptions_file_that_is_a_link_fails_at_its_commit_and_is_refused_as_a_base() {
    let repo = Repo::new("exceptions-link");
    let base = repo.commit(&[("verification/list.json", excepting(&[NEW]))]);
    let target = repo.blob(b"list.json");
    repo.stage("120000", &target, EXCEPTIONS.as_bytes());
    let linked = repo.commit(&[] as &[(&str, &str)]);
    assert_eq!(
        faults(&repo, &base, &linked),
        [format!(
            "{linked} {EXCEPTIONS}: the commit leaves the exceptions file as no regular file"
        )]
    );
    let head = repo.commit(&rowed());
    assert_eq!(
        judged(&repo, &linked, &head).map(|read| read.commits),
        Err(format!(
            "{EXCEPTIONS} at the base {linked} is no regular file"
        ))
    );
    let json = repo.blob(b"[]\n");
    repo.stage("120000", &json, EXCEPTIONS.as_bytes());
    let valid = repo.commit(&[] as &[(&str, &str)]);
    let after = repo.commit(&[("notes.txt", "x\n")]);
    assert_eq!(
        judged(&repo, &valid, &after).map(|read| read.commits),
        Err(format!(
            "{EXCEPTIONS} at the base {valid} is no regular file"
        )),
        "a link whose stored target reads as a list is no exceptions file"
    );
    repo.git(&["rm", "-q", "--cached", "--", EXCEPTIONS]);
    let tree = repo.commit(&[
        ("verification/python-exceptions.json/inner", "[]\n"),
        ("verification/python-exceptions.json/a.py", ""),
        ("verification/python-exceptions.jsonx", "[]\n"),
    ]);
    let no_file = "the commit leaves the exceptions file as no regular file";
    assert_eq!(
        faults(&repo, &base, &tree)[4..],
        [
            format!(
                "{tree} {EXCEPTIONS}/a.py: +0 -0 lines: the commit adds the file{}",
                unnamed(&format!("{EXCEPTIONS}/a.py"))
            ),
            format!("{tree} {EXCEPTIONS}/a.py: {no_file}"),
            format!("{tree} {EXCEPTIONS}/inner: {no_file}"),
        ],
        "a directory at the path fails for each file it holds, a Python file among them, and a \
         longer name beside it passes"
    );
    let last = repo.commit(&[("notes.txt", "y\n")]);
    assert_eq!(
        judged(&repo, &tree, &last).map(|read| read.commits),
        Err(format!(
            "{EXCEPTIONS} at the base {tree} is no regular file"
        )),
        "a directory at the path"
    );
}
