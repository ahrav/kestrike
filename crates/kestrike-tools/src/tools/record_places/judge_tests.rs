use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use super::super::source::LIVE;
use super::{RECORDS, Reading, judged, listed};
use crate::paths::tests::Scratch;
use crate::tools::no_python::{SETS, STORED, WHOLE};

#[test]
fn line_numbers_join_with_commas_and_a_last_and() {
    assert_eq!(listed(&[13]), "13");
    assert_eq!(listed(&[13, 201]), "13 and 201");
    assert_eq!(listed(&[43, 44, 45]), "43, 44 and 45");
}

struct Tree {
    scratch: Scratch,
}

impl Tree {
    fn new() -> Self {
        let tree = Self {
            scratch: Scratch::new("record-places"),
        };
        tree.git(&["init", "--quiet", "--template="]);
        tree
    }

    fn top(&self) -> &Path {
        &self.scratch.0
    }

    fn command(&self) -> Command {
        let mut git = Command::new("git");
        git.current_dir(self.top())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CEILING_DIRECTORIES",
                self.top().parent().expect("a parent"),
            );
        for name in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
        ] {
            git.env_remove(name);
        }
        git
    }

    fn git(&self, args: &[&str]) -> String {
        let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let run = self.command().args(identity).args(args).output();
        let run = run.expect("git starts");
        let said = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "git {args:?}: {said}");
        String::from_utf8(run.stdout)
            .expect("git writes UTF-8")
            .trim()
            .to_owned()
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let file = self.top().join(path);
        fs::create_dir_all(file.parent().expect("a parent")).expect("the directory is made");
        fs::write(&file, text).expect("the file is written");
        file
    }

    fn commit(&self) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", "files"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn records(&self, commit: &str, rows: [&str; 2]) {
        for (name, rows) in RECORDS.iter().zip(rows) {
            self.write(name, &format!("read at commit `{commit}`\n{rows}"));
        }
    }

    fn start<'a>(
        &'a self,
        starts: &'a RefCell<Vec<String>>,
    ) -> impl Fn(&[&str], bool) -> std::io::Result<Child> + 'a {
        move |args, _| {
            starts.borrow_mut().push(args.join(" "));
            self.command()
                .args(STORED)
                .args(args)
                .envs(SETS)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
        }
    }
}

#[test]
fn a_committed_file_above_the_bound_is_refused_with_its_bytes_unread() {
    let tree = Tree::new();
    let large = "// the large file\n".repeat(64);
    tree.write("src/large.rs", &large);
    tree.write("src/small.rs", "fn small() {}\n");
    let commit = tree.commit();
    let rows = "`src/small.rs`: \"fn small() {}\"\n";
    let first = format!("{rows}`src/large.rs`: \"// the large file\"\n");
    tree.records(&commit, [&first, rows]);
    let size = u64::try_from(large.len()).expect("the length fits");
    let starts = RefCell::new(Vec::new());
    let start = tree.start(&starts);
    let id = tree.git(&["rev-parse", &format!("{commit}:src/large.rs")]);
    let (stated, read) = (format!("cat-file -s {id}"), format!("cat-file blob {id}"));
    let whole = judged(&start, tree.top(), Reading::Pinned, size);
    let whole = whole.expect("a file of the bound's size is read");
    assert_eq!(whole.faults, 0, "{:?}", whole.lines);
    assert!(starts.borrow().contains(&read), "{starts:?}");
    starts.borrow_mut().clear();
    let above = format!("src/large.rs: the file holds more than {} bytes", size - 1);
    let refused = judged(&start, tree.top(), Reading::Pinned, size - 1);
    assert_eq!(refused, Err(above.clone()));
    assert!(starts.borrow().contains(&stated), "{starts:?}");
    assert!(!starts.borrow().contains(&read), "{starts:?}");
    let moved = judged(&start, tree.top(), Reading::Moved, size - 1);
    assert_eq!(moved, Err(above));
}

#[test]
fn the_two_records_and_one_cited_file_are_held_at_a_time() {
    let tree = Tree::new();
    for name in ["a", "b", "c", "d"] {
        let text = format!("fn {name}() {{}}\n// shared words\n");
        tree.write(&format!("src/{name}.rs"), &text);
    }
    let commit = tree.commit();
    tree.write("docs/DECISIONS.md", "- **A decision.** Its reason.\n");
    let first = "`src/c.rs`: \"fn c() {}\"\n`src/a.rs`: \"fn a() {}\" \"absent\"\n\
                 `src/c.rs`: \"// shared words\"\n`docs/DECISIONS.md`: \"A decision.\"\n\
                 `src/b.rs`: \"fn b() {}\"\n`docs/storage-assumptions.md`: \"fn d() {}\"\n";
    let second = "`src/d.rs`: \"fn d() {}\"\n`src/a.rs`: \"fn a() {}\"\n\
                  `docs/DECISIONS.md`: \"A decision.\"\n";
    tree.records(&commit, [first, second]);
    let cells = "0 on more than one line; 0 cells read \"not stated\"";
    let pinned = [
        format!(
            "{}:3: src/a.rs at the commit holds \"absent\" on no line",
            RECORDS[0]
        ),
        format!(
            "{}: 4 of 5 quotations stand at commit {commit} and 2 of 2 in the tree, {cells}",
            RECORDS[0]
        ),
        format!(
            "{}: 2 of 2 quotations stand at commit {commit} and 1 of 1 in the tree, {cells}",
            RECORDS[1]
        ),
    ];
    let moved = [
        format!(
            "{}:3: src/a.rs in the tree holds \"absent\" on no line",
            RECORDS[0]
        ),
        format!(
            "{}: 6 of 7 quotations stand in the tree, {cells}",
            RECORDS[0]
        ),
        format!(
            "{}: 3 of 3 quotations stand in the tree, {cells}",
            RECORDS[1]
        ),
    ];
    for (reading, lines) in [(Reading::Pinned, pinned), (Reading::Moved, moved)] {
        let starts = RefCell::new(Vec::new());
        LIVE.set((0, 0));
        let verdict = judged(&tree.start(&starts), tree.top(), reading, WHOLE);
        let verdict = verdict.expect("the reading has a verdict");
        assert_eq!(LIVE.get(), (0, RECORDS.len() + 1), "{reading:?}");
        assert_eq!(verdict.lines, lines, "{reading:?}");
        assert_eq!(verdict.faults, 1, "{reading:?}");
    }
}

/// The expected lines are worked by hand from the three lines of `src/a.rs`. The case rejects
/// a report that counts a quotation whose words run across a line break as standing, and one
/// that names a place for a quotation whose words the file does not hold.
#[test]
fn a_quotation_on_no_line_names_the_lines_its_words_run_across_and_stays_a_fault() {
    let tree = Tree::new();
    tree.write("src/a.rs", "alpha beta\ngamma delta\nepsilon  zeta\n");
    let commit = tree.commit();
    let first = "`src/a.rs`: \"beta gamma\" \"beta delta\"\n`src/a.rs`: \"epsilon zeta\"\n";
    tree.records(&commit, [first, "`src/a.rs`: \"alpha beta\"\n"]);
    let cells = "0 on more than one line; 0 cells read \"not stated\"";
    let at_commit = format!("at commit {commit} and 0 of 0 in the tree");
    for (reading, place, stand) in [
        (Reading::Pinned, "at the commit", at_commit.as_str()),
        (Reading::Moved, "in the tree", "in the tree"),
    ] {
        let holds = format!("{}:2: src/a.rs {place} holds", RECORDS[0]);
        let lines = [
            format!("{holds} \"beta gamma\" on no line; its words run from line 1 to line 2"),
            format!("{holds} \"beta delta\" on no line"),
            format!(
                "{}:3: src/a.rs {place} holds \"epsilon zeta\" on no line; its words stand on \
                 line 3 under other white space",
                RECORDS[0]
            ),
            format!("{}: 0 of 3 quotations stand {stand}, {cells}", RECORDS[0]),
            format!("{}: 1 of 1 quotations stand {stand}, {cells}", RECORDS[1]),
        ];
        let starts = RefCell::new(Vec::new());
        let verdict = judged(&tree.start(&starts), tree.top(), reading, WHOLE);
        let verdict = verdict.expect("the reading has a verdict");
        assert_eq!(verdict.lines, lines, "{reading:?}");
        assert_eq!(verdict.faults, 3, "{reading:?}");
    }
}
