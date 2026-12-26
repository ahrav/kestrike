use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use super::super::source::LIVE;
use super::super::top::{ALTERNATES, unredirected};
use super::{KEPT, Kept, RECORDS, Reading, judged, listed};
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
        unredirected(&mut git);
        git.env_remove(ALTERNATES);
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

    fn write(&self, path: &str, text: &str) {
        let file = self.top().join(path);
        fs::create_dir_all(file.parent().expect("a parent")).expect("the directory is made");
        fs::write(&file, text).expect("the file is written");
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
    let whole = judged(&start, tree.top(), Reading::Pinned, size, KEPT);
    let whole = whole.expect("a file of the bound's size is read");
    assert_eq!(whole.faults, 0, "{:?}", whole.lines);
    assert!(starts.borrow().contains(&read), "{starts:?}");
    starts.borrow_mut().clear();
    let above = format!("src/large.rs: the file holds more than {} bytes", size - 1);
    let refused = judged(&start, tree.top(), Reading::Pinned, size - 1, KEPT);
    assert_eq!(refused, Err(above.clone()));
    assert!(starts.borrow().contains(&stated), "{starts:?}");
    assert!(!starts.borrow().contains(&read), "{starts:?}");
    let moved = judged(&start, tree.top(), Reading::Moved, size - 1, KEPT);
    assert_eq!(moved, Err(above));
    let moved = judged(&start, tree.top(), Reading::Moved, size, KEPT);
    let moved = moved.expect("a working-tree file of the bound's size is read");
    assert_eq!(moved.faults, 0, "{:?}", moved.lines);
}

#[test]
fn a_cited_path_that_git_s_look_up_resolves_to_another_object_has_no_verdict() {
    let tree = Tree::new();
    tree.write("src/small.rs", "fn small() {}\n");
    tree.write("src/other.rs", "fn other() {}\n");
    let commit = tree.commit();
    let rows = "`src/small.rs`: \"fn small() {}\"\n";
    tree.records(&commit, [rows, rows]);
    let place = format!("{commit}:src/small.rs");
    let listed = tree.git(&["rev-parse", &place]);
    let other = tree.git(&["rev-parse", &format!("{commit}:src/other.rs")]);
    let looked = format!("rev-parse --verify --default {place}");
    let read = format!("cat-file blob {listed}");
    let starts = RefCell::new(Vec::new());
    let real = tree.start(&starts);
    let answered = |script: &'static str| {
        let (real, place, other) = (&real, &place, &other);
        move |args: &[&str], piped: bool| match args {
            ["rev-parse", .., named] if named == place => Command::new("sh")
                .args(["-c", script, "sh", other])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn(),
            _ => real(args, piped),
        }
    };
    let another = judged(
        &answered("printf '%s\\n' \"$1\""),
        tree.top(),
        Reading::Pinned,
        WHOLE,
        KEPT,
    );
    let named = format!(
        "src/small.rs: git ls-tree lists the object {listed} at commit {commit} and git \
         rev-parse names \"{other}\\n\""
    );
    let unread = || {
        let blob = |call: &String| call.starts_with("cat-file blob ");
        !starts.borrow().iter().any(blob)
    };
    assert_eq!(another, Err(named));
    assert!(unread(), "{starts:?}");
    let absent = judged(
        &answered("echo 'fatal: the path is absent' >&2; exit 128"),
        tree.top(),
        Reading::Pinned,
        WHOLE,
        KEPT,
    );
    let absent = absent.expect_err("a failed look-up has no verdict");
    assert!(absent.starts_with(&format!("git {looked}: ")), "{absent}");
    assert!(unread(), "{starts:?}");
    let passed = judged(&real, tree.top(), Reading::Pinned, WHOLE, KEPT);
    let passed = passed.expect("the reading has a verdict");
    assert_eq!(passed.faults, 0, "{:?}", passed.lines);
    assert!(starts.borrow().contains(&looked), "{starts:?}");
    assert!(starts.borrow().contains(&read), "{starts:?}");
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
        let verdict = judged(&tree.start(&starts), tree.top(), reading, WHOLE, KEPT);
        let verdict = verdict.expect("the reading has a verdict");
        assert_eq!(LIVE.get(), (0, RECORDS.len() + 1), "{reading:?}");
        assert_eq!(verdict.lines, lines, "{reading:?}");
        assert_eq!(verdict.faults, 1, "{reading:?}");
    }
}

#[test]
fn a_reading_at_its_limits_has_its_verdict_and_one_past_either_has_none() {
    let tree = Tree::new();
    tree.write("src/a.rs", "// shared\n// shared\n// shared\n");
    let commit = tree.commit();
    let rows = "`src/a.rs`: \"// shared\" \"absent\"\n";
    tree.records(&commit, [rows, rows]);
    let starts = RefCell::new(Vec::new());
    let start = tree.start(&starts);
    for reading in [Reading::Pinned, Reading::Moved] {
        let judged = |numbers, bytes| {
            let kept = Kept { numbers, bytes };
            judged(&start, tree.top(), reading, WHOLE, kept)
        };
        let free = judged(usize::MAX, usize::MAX).expect("the reading has a verdict");
        let above = |line: &&String| line.contains(" holds ");
        let bytes: usize = free.lines.iter().filter(above).map(String::len).sum();
        assert_eq!(free.lines.iter().filter(above).count(), 4, "{free:?}");
        assert_eq!(free.faults, 2, "{free:?}");
        assert_eq!(judged(6, bytes).as_ref(), Ok(&free), "{reading:?}");
        let lines = "src/a.rs: the quotations stand on more than 5 lines in all".to_owned();
        assert_eq!(judged(5, bytes), Err(lines), "{reading:?}");
        let report = format!(
            "the report holds more than {} bytes above its count lines",
            bytes - 1
        );
        assert_eq!(judged(6, bytes - 1), Err(report), "{reading:?}");
    }
}

#[test]
fn each_record_is_read_at_the_commit_it_names() {
    let tree = Tree::new();
    tree.write("src/a.rs", "fn first() {}\n");
    let first = tree.commit();
    tree.write("src/a.rs", "fn second() {}\n");
    let second = tree.commit();
    let starts = RefCell::new(Vec::new());
    let start = tree.start(&starts);
    let own = ["fn first() {}", "fn second() {}"];
    let crossed = ["fn second() {}", "fn first() {}"];
    for (words, faults) in [(own, 0), (crossed, 2)] {
        for ((name, commit), words) in RECORDS.iter().zip([&first, &second]).zip(words) {
            let text = format!("read at commit `{commit}`\n`src/a.rs`: \"{words}\"\n");
            tree.write(name, &text);
        }
        let verdict = judged(&start, tree.top(), Reading::Pinned, WHOLE, KEPT);
        let verdict = verdict.expect("the reading has a verdict");
        assert_eq!(verdict.faults, faults, "{:?}", verdict.lines);
    }
}
