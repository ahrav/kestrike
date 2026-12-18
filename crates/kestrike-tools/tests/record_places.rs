//! The fixture adds `docs/DECISIONS.md` after the commit the records cite, so a pass of `pinned`
//! shows that its quotation is read in the working tree.

#![cfg(target_os = "linux")]

use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::Path;

use kestrike_tools::tools::record_places::{NAME, RECORDS};

use crate::pre_push_checks::push::{BINARY, finished, spawn_with_input, top};
use crate::scan_research_artifacts::Repo;

const SOURCE: &str = "src/a.rs";
const DECISIONS: &str = "docs/DECISIONS.md";

const AT_COMMIT: &str = "//! ALPHA: the first rule\n//! holds here.\nfn one() {}\n// the same words\n// the same words\n";

const DECIDED: &str = "- **A decision that opens here.** Its reason.\n";

const ROWS: &str = "`src/a.rs`, the module: \"ALPHA: the first rule\" \"holds here.\"\n\n\
                    The decision in `docs/DECISIONS.md` opens \"A decision that opens here.\"\n\n\
                    | A cell | \"not stated\" |\n";

const OTHER_ROWS: &str = "`src/a.rs`, `one`: \"fn one() {}\"\n";

fn record(commit: &str, rows: &str) -> String {
    format!("# A record\n\nThe cited places were read at commit\n`{commit}`.\n{rows}")
}

struct Fixture {
    repo: Repo,
    commit: String,
}

impl Fixture {
    fn rows(&self, rows: &str) {
        let text = record(&self.commit, rows);
        self.repo.write(RECORDS[0].as_bytes(), text.as_bytes());
    }

    fn run(&self, reading: &str) -> (Option<i32>, String, String) {
        self.run_in(reading, &[])
    }

    fn run_in(&self, reading: &str, set: &[(&str, &Path)]) -> (Option<i32>, String, String) {
        let mut command = self.repo.command(BINARY);
        command.arg(&self.repo.repo).arg(NAME).arg(reading);
        command.envs(set.iter().copied());
        let run = finished(spawn_with_input(&mut command, ""));
        (run.code, run.stdout, run.stderr)
    }

    fn counts(&self, first: &str) -> String {
        let commit = &self.commit;
        format!(
            "{}: {first}\n{}: 1 of 1 quotations stand at commit {commit} and 0 of 0 in the tree, \
             0 on more than one line; 0 cells read \"not stated\"\n",
            RECORDS[0], RECORDS[1]
        )
    }
}

fn fixture(name: &str) -> Fixture {
    let repo = Repo::new(name);
    let commit = repo.commit(&[(SOURCE, AT_COMMIT)]);
    repo.commit(&[
        (RECORDS[0], record(&commit, ROWS).as_str()),
        (RECORDS[1], record(&commit, OTHER_ROWS).as_str()),
        (DECISIONS, DECIDED),
    ]);
    Fixture { repo, commit }
}

fn pinned_counts(fixture: &Fixture, stand: &str, several: usize) -> String {
    let commit = &fixture.commit;
    fixture.counts(&format!(
        "{stand} quotations stand at commit {commit} and 1 of 1 in the tree, {several} on more \
         than one line; 1 cells read \"not stated\""
    ))
}

fn fault_line(reading: &str) -> String {
    let advice = match reading {
        "pinned" => "bring each quotation to the words its path holds where the record reads it",
        _ => {
            "read each place and its row, bring the row to the tree's words and name a commit \
             that holds them"
        }
    };
    format!("{NAME}: 1 line states a fault; {advice}\n")
}

fn moved_counts(stand: &str, several: usize) -> String {
    format!(
        "{}: {stand} quotations stand in the tree, {several} on more than one line; 1 cells read \
         \"not stated\"\n{}: 1 of 1 quotations stand in the tree, 0 on more than one line; 0 cells \
         read \"not stated\"\n",
        RECORDS[0], RECORDS[1]
    )
}

#[test]
fn both_readings_pass_where_each_quotation_stands() {
    let fixture = fixture("record-places-pass");
    let pinned = pinned_counts(&fixture, "2 of 2", 0);
    assert_eq!(fixture.run("pinned"), (Some(0), pinned, String::new()));
    let moved = moved_counts("3 of 3", 0);
    assert_eq!(fixture.run("moved"), (Some(0), moved, String::new()));
}

#[test]
fn pinned_fails_a_quotation_that_is_absent_at_the_record_s_commit() {
    let fixture = fixture("record-places-absent");
    let later = format!("{AT_COMMIT}// BETA: a later rule\n");
    fixture.repo.commit(&[(SOURCE, later.as_str())]);
    fixture.rows(&format!("{ROWS}`src/a.rs`: \"BETA: a later rule\"\n"));
    let line = format!(
        "{}:10: src/a.rs at the commit holds \"BETA: a later rule\" on no line\n",
        RECORDS[0]
    );
    let report = line + &pinned_counts(&fixture, "2 of 3", 0);
    assert_eq!(
        fixture.run("pinned"),
        (Some(1), report, fault_line("pinned"))
    );
    let moved = moved_counts("4 of 4", 0);
    assert_eq!(fixture.run("moved"), (Some(0), moved, String::new()));
}

#[test]
fn moved_reports_a_quotation_that_the_working_tree_no_longer_holds() {
    let fixture = fixture("record-places-moved");
    let reworded = AT_COMMIT.replace("ALPHA: the first rule", "ALPHA: a reworded rule");
    fixture.repo.write(SOURCE.as_bytes(), reworded.as_bytes());
    let line = format!(
        "{}:5: src/a.rs in the tree holds \"ALPHA: the first rule\" on no line\n",
        RECORDS[0]
    );
    let report = line + &moved_counts("2 of 3", 0);
    assert_eq!(fixture.run("moved"), (Some(1), report, fault_line("moved")));
    let pinned = pinned_counts(&fixture, "2 of 2", 0);
    assert_eq!(fixture.run("pinned"), (Some(0), pinned, String::new()));
}

#[test]
fn a_quotation_on_two_lines_stands_and_the_report_names_its_lines() {
    let fixture = fixture("record-places-several");
    fixture.rows(&format!("{ROWS}`src/a.rs`: \"the same words\"\n"));
    let line = |place: &str| {
        format!(
            "{}:10: src/a.rs {place} holds \"the same words\" on lines 4 and 5\n",
            RECORDS[0]
        )
    };
    let pinned = line("at the commit") + &pinned_counts(&fixture, "3 of 3", 1);
    assert_eq!(fixture.run("pinned"), (Some(0), pinned, String::new()));
    let moved = line("in the tree") + &moved_counts("4 of 4", 1);
    assert_eq!(fixture.run("moved"), (Some(0), moved, String::new()));
}

#[test]
fn a_path_that_names_no_text_file_is_a_fault_in_both_readings() {
    let fixture = fixture("record-places-no-file");
    symlink("a.rs", fixture.repo.repo.join("src/link.rs")).expect("the link is made");
    let rows = "`src/missing.rs`: \"words\"\n`src/link.rs`: \"fn one() {}\"\n";
    fixture.rows(&format!("{ROWS}{rows}"));
    let lines = |place: &str| {
        format!(
            "{0}:10: src/missing.rs is no text file {place}: \"words\"\n{0}:11: src/link.rs is no \
             text file {place}: \"fn one() {{}}\"\n",
            RECORDS[0]
        )
    };
    let two = |reading: &str| fault_line(reading).replace("1 line states", "2 lines state");
    let pinned = lines("at the commit") + &pinned_counts(&fixture, "2 of 4", 0);
    assert_eq!(fixture.run("pinned"), (Some(1), pinned, two("pinned")));
    let moved = lines("in the tree") + &moved_counts("3 of 5", 0);
    assert_eq!(fixture.run("moved"), (Some(1), moved, two("moved")));
}

#[test]
fn a_line_that_breaks_the_form_is_a_fault_in_both_readings() {
    let fixture = fixture("record-places-form");
    fixture.rows(&format!("{ROWS}`src/a.rs`: \"open\n"));
    let line = format!("{}:10: the line ends inside a quotation\n", RECORDS[0]);
    let pinned = line.clone() + &pinned_counts(&fixture, "2 of 2", 0);
    assert_eq!(
        fixture.run("pinned"),
        (Some(1), pinned, fault_line("pinned"))
    );
    let moved = line + &moved_counts("3 of 3", 0);
    assert_eq!(fixture.run("moved"), (Some(1), moved, fault_line("moved")));
}

#[test]
fn pinned_has_no_verdict_without_one_commit_in_the_object_store() {
    let fixture = fixture("record-places-commit");
    let refused = |sentence: &str| (Some(2), String::new(), format!("{NAME}: {sentence}\n"));
    let unnamed = "# A record\n`src/a.rs`: \"fn one() {}\"\n";
    fixture
        .repo
        .write(RECORDS[0].as_bytes(), unnamed.as_bytes());
    let sentence = format!(
        "{}: no code span of a full commit id follows the words \"read at commit\"",
        RECORDS[0]
    );
    assert_eq!(fixture.run("pinned"), refused(&sentence));
    assert_eq!(fixture.run("moved").0, Some(0));
    let second = format!(
        "{}:10: a second commit follows the words \"read at commit\"",
        RECORDS[0]
    );
    let upper = fixture.commit.to_ascii_uppercase();
    assert_ne!(upper, fixture.commit, "the commit id holds a letter");
    for declared in [
        format!("read at commit `{}`\n", fixture.commit),
        format!("(read at commit `{}`)\n", fixture.commit),
        format!("read at commit `{upper}`\n"),
        format!("read at commit `{}`\n", &fixture.commit[..12]),
    ] {
        fixture.rows(&format!("{ROWS}{declared}"));
        assert_eq!(fixture.run("pinned"), refused(&second), "{declared}");
    }
    let short = record(&fixture.commit[..12], ROWS);
    fixture.repo.write(RECORDS[0].as_bytes(), short.as_bytes());
    let sentence = format!(
        "{}:4: the span behind the words \"read at commit\" is no full commit id",
        RECORDS[0]
    );
    assert_eq!(fixture.run("pinned"), refused(&sentence));
    let shouted = record(&upper, ROWS);
    fixture
        .repo
        .write(RECORDS[0].as_bytes(), shouted.as_bytes());
    let pinned = pinned_counts(&fixture, "2 of 2", 0);
    assert_eq!(fixture.run("pinned"), (Some(0), pinned, String::new()));
    let absent = "0123456789abcdef0123456789abcdef01234567";
    let text = record(absent, ROWS);
    fixture.repo.write(RECORDS[0].as_bytes(), text.as_bytes());
    let (code, stdout, stderr) = fixture.run("pinned");
    let opening = format!(
        "{NAME}: {}: the object store holds no commit {absent}: ",
        RECORDS[0]
    );
    assert_eq!((code, stdout.as_str()), (Some(2), ""), "{stderr}");
    assert!(stderr.starts_with(&opening), "{stderr}");
}

#[test]
fn a_missing_record_has_no_verdict_in_either_reading() {
    let fixture = fixture("record-places-record");
    fs::remove_file(fixture.repo.repo.join(RECORDS[1])).expect("the record is removed");
    let sentence = format!("{NAME}: {} is no text file of the tree\n", RECORDS[1]);
    for reading in ["pinned", "moved"] {
        let refused = (Some(2), String::new(), sentence.clone());
        assert_eq!(fixture.run(reading), refused, "{reading}");
    }
}

#[test]
fn pinned_reads_the_stored_object_under_a_replace_ref() {
    let fixture = fixture("record-places-replace");
    let stored = format!("{}:{SOURCE}", fixture.commit);
    let stored = fixture.repo.git(&["rev-parse", stored.as_str()]);
    let other = fixture.repo.blob(b"other words\n");
    fixture
        .repo
        .git(&["replace", stored.as_str(), other.as_str()]);
    let shown = fixture.repo.git(&["cat-file", "blob", stored.as_str()]);
    assert_eq!(
        shown, "other words",
        "Git serves the replacement by default"
    );
    let pinned = pinned_counts(&fixture, "2 of 2", 0);
    assert_eq!(fixture.run("pinned"), (Some(0), pinned, String::new()));
}

#[test]
fn pinned_reads_the_repository_at_the_top_under_a_caller_s_git_variables() {
    let fixture = fixture("record-places-redirect");
    let other = Repo::new("record-places-other");
    let elsewhere = other.repo.join(".git");
    let objects = elsewhere.join("objects");
    let pinned = pinned_counts(&fixture, "2 of 2", 0);
    for set in [
        vec![("GIT_DIR", elsewhere.as_path())],
        vec![("GIT_OBJECT_DIRECTORY", objects.as_path())],
        vec![
            ("GIT_DIR", elsewhere.as_path()),
            ("GIT_WORK_TREE", other.repo.as_path()),
            ("GIT_COMMON_DIR", elsewhere.as_path()),
        ],
    ] {
        let passed = (Some(0), pinned.clone(), String::new());
        assert_eq!(fixture.run_in("pinned", &set), passed, "{set:?}");
    }
    let lacking = fixture
        .repo
        .command("git")
        .args(["cat-file", "-e", &fixture.commit])
        .env("GIT_DIR", &elsewhere)
        .status();
    assert!(
        !lacking.expect("git starts").success(),
        "the other repository lacks the commit"
    );
}

#[test]
fn a_socket_and_a_name_past_the_limit_are_faults_beside_the_others() {
    let fixture = fixture("record-places-special");
    let directory = fs::File::open(fixture.repo.repo.join("src")).expect("the directory opens");
    let short = format!("/proc/self/fd/{}/socket", directory.as_raw_fd());
    let _socket = UnixListener::bind(short).expect("the socket is bound");
    let long = "a".repeat(300);
    let rows = format!(
        "`src/socket`: \"words\"\n`src/{long}`: \"words\"\n`.git/config`: \"bare\"\n`src/a.rs`: \"absent\"\n"
    );
    fixture.rows(&format!("{ROWS}{rows}"));
    let report = format!(
        "{0}:10: src/socket is no text file in the tree: \"words\"\n{0}:11: src/{long} is no text file in the tree: \"words\"\n{0}:12: .git/config is no text file in the tree: \"bare\"\n{0}:13: src/a.rs in the tree holds \"absent\" on no line\n",
        RECORDS[0]
    ) + &moved_counts("3 of 7", 0);
    let four = fault_line("moved").replace("1 line states", "4 lines state");
    assert_eq!(fixture.run("moved"), (Some(1), report, four));
}

#[test]
fn pinned_reads_no_tag_in_the_place_of_a_listed_file() {
    let fixture = fixture("record-places-tag");
    let repo = &fixture.repo;
    let raw = |id: &str| -> Vec<u8> {
        let digit = |at: usize| u8::from_str_radix(&id[at..at + 2], 16).expect("an id is hex");
        (0..id.len()).step_by(2).map(digit).collect()
    };
    let tree = |entry: &str, id: &str| {
        let file = repo.temp.join("tree");
        let bytes = [entry.as_bytes(), b"\0", raw(id).as_slice()].concat();
        fs::write(&file, bytes).expect("the tree's bytes are written");
        let file = file.to_str().expect("the path is UTF-8");
        repo.git(&["hash-object", "-t", "tree", "-w", "--literally", file])
    };
    let blob = repo.blob(AT_COMMIT.as_bytes());
    repo.git(&["tag", "-a", "-m", "a tag", "over-a-blob", blob.as_str()]);
    let tag = repo.git(&["rev-parse", "refs/tags/over-a-blob"]);
    assert_ne!(tag, blob);
    let commit_of = |file: &str| {
        let root = tree("40000 src", &tree("100644 a.rs", file));
        repo.git(&["commit-tree", "-m", "a tree", root.as_str()])
    };
    let rows = "`src/a.rs`, `one`: \"fn one() {}\"\n";
    let records = |commit: &str| {
        for name in RECORDS {
            repo.write(name.as_bytes(), record(commit, rows).as_bytes());
        }
    };
    let counts = |commit: &str, stand: &str| -> String {
        let line = |name: &str| {
            format!(
                "{name}: {stand} quotations stand at commit {commit} and 0 of 0 in the tree, 0 \
                 on more than one line; 0 cells read \"not stated\"\n"
            )
        };
        RECORDS.iter().map(|name| line(name)).collect()
    };
    let listed = commit_of(&blob);
    records(&listed);
    let passed = (Some(0), counts(&listed, "1 of 1"), String::new());
    assert_eq!(fixture.run("pinned"), passed);
    let tagged = commit_of(&tag);
    records(&tagged);
    let fault = |name: &str| {
        format!("{name}:5: src/a.rs is no text file at the commit: \"fn one() {{}}\"\n")
    };
    let lines = counts(&tagged, "0 of 1");
    let mut lines = lines.lines();
    let report = format!(
        "{}{}\n{}{}\n",
        fault(RECORDS[0]),
        lines.next().expect("a count line"),
        fault(RECORDS[1]),
        lines.next().expect("a count line")
    );
    let two = fault_line("pinned").replace("1 line states", "2 lines state");
    assert_eq!(fixture.run("pinned"), (Some(1), report, two));
}

#[test]
fn the_checkout_s_two_records_pass_pinned() {
    let mut command = std::process::Command::new(BINARY);
    command
        .arg(top())
        .arg(NAME)
        .arg("pinned")
        .current_dir(top());
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(run.code, Some(0), "{}{}", run.stdout, run.stderr);
    assert_eq!(run.stderr, "");
    for record in RECORDS {
        let counts = format!("{record}: ");
        let counted = run.stdout.lines().filter(|line| line.starts_with(&counts));
        assert_eq!(counted.count(), 1, "{record}: {}", run.stdout);
    }
}
