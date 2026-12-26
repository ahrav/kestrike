//! The fixture adds `docs/DECISIONS.md` after the commit the records cite, so a pass of `pinned`
//! shows that its quotation is read in the working tree.

#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::Path;

use kestrike_tools::tools::record_places::{NAME, RECORDS};

use crate::native_install::modules;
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
        self.run_at(&self.repo.repo, reading, set)
    }

    fn run_at(
        &self,
        top: &Path,
        reading: &str,
        set: &[(&str, &Path)],
    ) -> (Option<i32>, String, String) {
        self.run_from(&self.repo.repo, top, reading, set)
    }

    fn run_from(
        &self,
        here: &Path,
        top: &Path,
        reading: &str,
        set: &[(&str, &Path)],
    ) -> (Option<i32>, String, String) {
        let mut command = self.repo.command(BINARY);
        command.arg(top).arg(NAME).arg(reading).current_dir(here);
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

    fn copied(&self, top: &Path) {
        for (name, text) in [
            (RECORDS[0], record(&self.commit, ROWS)),
            (RECORDS[1], record(&self.commit, OTHER_ROWS)),
            (DECISIONS, DECIDED.to_owned()),
            (SOURCE, AT_COMMIT.to_owned()),
        ] {
            let file = top.join(name);
            fs::create_dir_all(file.parent().expect("a parent")).expect("the directory is made");
            fs::write(file, text).expect("the file is written");
        }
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

fn fault_line(reading: &str, faults: usize) -> String {
    let advice = match reading {
        "pinned" => "bring each quotation to the words its path holds where the record reads it",
        _ => {
            "read each place and its row, bring the row to the tree's words and name a commit \
             that holds them"
        }
    };
    let lines = match faults {
        1 => "1 line states".to_owned(),
        faults => format!("{faults} lines state"),
    };
    format!("{NAME}: {lines} a fault; {advice}\n")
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
        (Some(1), report, fault_line("pinned", 1))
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
    assert_eq!(
        fixture.run("moved"),
        (Some(1), report, fault_line("moved", 1))
    );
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
    let two = |reading: &str| fault_line(reading, 2);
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
        (Some(1), pinned, fault_line("pinned", 1))
    );
    let moved = line + &moved_counts("3 of 3", 0);
    assert_eq!(
        fixture.run("moved"),
        (Some(1), moved, fault_line("moved", 1))
    );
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
    let short = record(&fixture.commit[..12], ROWS);
    fixture.repo.write(RECORDS[0].as_bytes(), short.as_bytes());
    let sentence = format!(
        "{}:4: the span behind the words \"read at commit\" is no full commit id",
        RECORDS[0]
    );
    assert_eq!(fixture.run("pinned"), refused(&sentence));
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
fn pinned_has_no_verdict_for_a_second_code_span_behind_the_words() {
    let fixture = fixture("record-places-second");
    let second = format!(
        "{NAME}: {}:10: a second code span follows the words \"read at commit\"\n",
        RECORDS[0]
    );
    let upper = fixture.commit.to_ascii_uppercase();
    for declared in [
        format!("read at commit `{}`\n", fixture.commit),
        format!("(read at commit `{}`)\n", fixture.commit),
        format!("read at commit `{upper}`\n"),
        format!("read at commit `{}`\n", &fixture.commit[..12]),
        format!("Read at commit `{}`\n", fixture.commit),
        format!("READ AT COMMIT `{}`\n", fixture.commit),
        format!("read at commit: `{}`\n", fixture.commit),
        format!("read at commit, `{}`\n", fixture.commit),
        format!("read at commit (`{}`)\n", fixture.commit),
        format!("read at **commit** `{}`\n", fixture.commit),
        format!("**Read at commit:** `{}`\n", fixture.commit),
        format!("read at commit **`{}`**\n", fixture.commit),
        "read at commit `src/a.rs`\n".to_owned(),
    ] {
        fixture.rows(&format!("{ROWS}{declared}"));
        let refused = (Some(2), String::new(), second.clone());
        assert_eq!(fixture.run("pinned"), refused, "{declared}");
    }
}

#[test]
fn pinned_reads_a_commit_id_written_in_upper_case() {
    let fixture = fixture("record-places-upper");
    let upper = fixture.commit.to_ascii_uppercase();
    assert_ne!(upper, fixture.commit, "the commit id holds a letter");
    let shouted = record(&upper, ROWS);
    fixture
        .repo
        .write(RECORDS[0].as_bytes(), shouted.as_bytes());
    let pinned = pinned_counts(&fixture, "2 of 2", 0);
    assert_eq!(fixture.run("pinned"), (Some(0), pinned, String::new()));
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
        vec![("GIT_COMMON_DIR", elsewhere.as_path())],
        vec![
            ("GIT_DIR", elsewhere.as_path()),
            ("GIT_WORK_TREE", other.repo.as_path()),
            ("GIT_COMMON_DIR", elsewhere.as_path()),
        ],
    ] {
        let passed = (Some(0), pinned.clone(), String::new());
        assert_eq!(fixture.run_in("pinned", &set), passed, "{set:?}");
        let top = &fixture.repo.repo;
        let from = fixture.run_from(&other.repo, top, "pinned", &set);
        assert_eq!(from, passed, "from the other repository: {set:?}");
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
    let foreign = other.commit(&[(SOURCE, AT_COMMIT), ("src/b.rs", "fn two() {}\n")]);
    let alternate = [("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects.as_path())];
    let held = |set: &[(&str, &Path)]| {
        let mut git = fixture.repo.command("git");
        git.args(["cat-file", "-e", &foreign])
            .envs(set.iter().copied());
        git.status().expect("git starts").success()
    };
    assert!(!held(&[]), "the repository lacks the other one's commit");
    assert!(held(&alternate), "the alternate directory serves it");
    for (name, rows) in RECORDS.iter().zip([ROWS, OTHER_ROWS]) {
        let text = record(&foreign, rows);
        fixture.repo.write(name.as_bytes(), text.as_bytes());
    }
    let (code, stdout, stderr) = fixture.run_in("pinned", &alternate);
    let opening = format!(
        "{NAME}: {}: the object store holds no commit {foreign}: ",
        RECORDS[0]
    );
    assert_eq!((code, stdout.as_str()), (Some(2), ""), "{stderr}");
    assert!(stderr.starts_with(&opening), "{stderr}");
}

#[test]
fn a_socket_and_a_name_past_the_limit_are_faults_beside_the_others() {
    let fixture = fixture("record-places-special");
    let source = fixture.repo.repo.join("src");
    let directory = fs::File::open(&source).expect("the directory opens");
    let short = format!("/proc/self/fd/{}/socket", directory.as_raw_fd());
    let _socket = UnixListener::bind(short).expect("the socket is bound");
    let fifo = CString::new(source.join("fifo").as_os_str().as_bytes()).expect("no NUL");
    // SAFETY: `fifo` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o000) }, 0);
    let none = fs::Permissions::from_mode(0o000);
    fs::set_permissions(source.join("socket"), none).expect("the mode is set");
    let long = "a".repeat(300);
    let rows = format!(
        "`src/socket`: \"words\"\n`src/fifo`: \"words\"\n`src/{long}`: \"words\"\n`.git/config`: \"bare\"\n`src/a.rs`: \"absent\"\n"
    );
    fixture.rows(&format!("{ROWS}{rows}"));
    let report = format!(
        "{0}:10: src/socket is no text file in the tree: \"words\"\n{0}:11: src/fifo is no text file in the tree: \"words\"\n{0}:12: src/{long} is no text file in the tree: \"words\"\n{0}:13: .git/config is no text file in the tree: \"bare\"\n{0}:14: src/a.rs in the tree holds \"absent\" on no line\n",
        RECORDS[0]
    ) + &moved_counts("3 of 8", 0);
    let five = fault_line("moved", 5);
    assert_eq!(fixture.run("moved"), (Some(1), report, five));
}

#[test]
fn pinned_reads_no_tag_in_the_place_of_a_listed_file() {
    let fixture = fixture("record-places-tag");
    let repo = &fixture.repo;
    let blob = repo.blob(AT_COMMIT.as_bytes());
    repo.git(&["tag", "-a", "-m", "a tag", "over-a-blob", blob.as_str()]);
    let tag = repo.git(&["rev-parse", "refs/tags/over-a-blob"]);
    assert_ne!(tag, blob);
    let commit_of = |file: &str| {
        let source = repo.tree(&[("100644", b"a.rs", file)]);
        let root = repo.tree(&[("40000", b"src", source.as_str())]);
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
    let two = fault_line("pinned", 2);
    assert_eq!(fixture.run("pinned"), (Some(1), report, two));
}

#[test]
fn a_quotation_behind_the_record_s_own_path_is_a_fault_in_both_readings() {
    let fixture = fixture("record-places-own");
    fixture.rows(&format!("{ROWS}`{}`: \"A record\"\n", RECORDS[0]));
    let line = format!(
        "{}:10: \"A record\" follows the record's own path\n",
        RECORDS[0]
    );
    let pinned = line.clone() + &pinned_counts(&fixture, "2 of 2", 0);
    assert_eq!(
        fixture.run("pinned"),
        (Some(1), pinned, fault_line("pinned", 1))
    );
    let moved = line + &moved_counts("3 of 3", 0);
    assert_eq!(
        fixture.run("moved"),
        (Some(1), moved, fault_line("moved", 1))
    );
}

#[test]
fn a_faulted_line_ends_the_words_a_commit_declaration_follows() {
    let fixture = fixture("record-places-faulted");
    let rows = "These were read at commit \"unfinished\n`src/a.rs`: \"fn one() {}\"\n";
    fixture.rows(&format!("{ROWS}{rows}"));
    let line = format!("{}:10: the line ends inside a quotation\n", RECORDS[0]);
    let pinned = line + &pinned_counts(&fixture, "3 of 3", 0);
    assert_eq!(
        fixture.run("pinned"),
        (Some(1), pinned, fault_line("pinned", 1))
    );
}

#[test]
fn pinned_has_no_verdict_for_records_nested_in_another_repository() {
    let fixture = fixture("record-places-nested");
    let export = fixture.repo.repo.join("export");
    fixture.copied(&export);
    let moved = moved_counts("3 of 3", 0);
    let passed = (Some(0), moved, String::new());
    assert_eq!(fixture.run_at(&export, "moved", &[]), passed);
    let (code, stdout, stderr) = fixture.run_at(&export, "pinned", &[]);
    let opening = format!("{NAME}: git rev-parse --show-toplevel: ");
    assert_eq!((code, stdout.as_str()), (Some(2), ""), "{stderr}");
    assert!(stderr.starts_with(&opening), "{stderr}");
    assert!(stderr.contains("not a git repository"), "{stderr}");
}

#[test]
fn pinned_reads_a_checkout_below_a_directory_whose_name_holds_a_colon() {
    let fixture = fixture("record-places-colon");
    let above = fixture.repo.temp.join("with:colon");
    fs::create_dir(&above).expect("the directory is made");
    let top = above.join("top");
    let path = top.to_str().expect("the path is UTF-8");
    fixture
        .repo
        .git(&["worktree", "add", "--quiet", "--detach", path]);
    let pinned = pinned_counts(&fixture, "2 of 2", 0);
    let passed = (Some(0), pinned, String::new());
    assert_eq!(fixture.run_at(&top, "pinned", &[]), passed);
    let export = top.join("export");
    fixture.copied(&export);
    let level = fs::canonicalize(&top).expect("the top resolves");
    let strayed = format!(
        "{NAME}: {} is not the top level of its repository, {}\n",
        export.display(),
        level.display()
    );
    let refused = (Some(2), String::new(), strayed);
    assert_eq!(fixture.run_at(&export, "pinned", &[]), refused);
}

#[test]
fn pinned_has_no_verdict_for_a_bare_repository_at_the_top() {
    let fixture = fixture("record-places-bare");
    let bare = fixture.repo.temp.join("bare");
    let path = bare.to_str().expect("the path is UTF-8");
    fixture.repo.git(&["clone", "--quiet", "--bare", ".", path]);
    fixture.copied(&bare);
    let held = fixture
        .repo
        .command("git")
        .args(["cat-file", "-e", &fixture.commit])
        .current_dir(&bare)
        .status();
    assert!(
        held.expect("git starts").success(),
        "Git finds the record's commit from the bare repository's directory"
    );
    let moved = moved_counts("3 of 3", 0);
    let passed = (Some(0), moved, String::new());
    assert_eq!(fixture.run_at(&bare, "moved", &[]), passed);
    let (code, stdout, stderr) = fixture.run_at(&bare, "pinned", &[]);
    let opening = format!("{NAME}: git rev-parse --show-toplevel: ");
    assert_eq!((code, stdout.as_str()), (Some(2), ""), "{stderr}");
    assert!(stderr.starts_with(&opening), "{stderr}");
    assert!(stderr.contains("must be run in a work tree"), "{stderr}");
}

fn printed_level(fixture: &Fixture, top: &Path) -> String {
    let mut level = fixture.repo.command("git");
    level
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(top);
    let level = level.output().expect("git starts");
    String::from_utf8(level.stdout).expect("git writes UTF-8")
}

fn no_own_repository(top: &Path) -> String {
    format!(
        "{NAME}: {} holds no repository of its own: git rev-parse --resolve-git-dir .git: exit \
         status: 128: fatal: not a gitdir '.git'\n",
        top.display()
    )
}

#[test]
fn pinned_has_no_verdict_for_a_copy_that_the_repository_above_names_as_its_work_tree() {
    let fixture = fixture("record-places-work-tree");
    let copy = fixture.repo.repo.join("with:colon").join("copy");
    fixture.copied(&copy);
    let copy = fs::canonicalize(&copy).expect("the copy resolves");
    let named = copy.to_str().expect("the path is UTF-8");
    fixture.repo.git(&["config", "core.worktree", named]);
    assert_eq!(printed_level(&fixture, &copy), format!("{named}\n"));
    let refused = (Some(2), String::new(), no_own_repository(&copy));
    assert_eq!(fixture.run_at(&copy, "pinned", &[]), refused);
}

/// A Git directory with `core.bare` false and `core.worktree` set to its own path reports that
/// path as its top level. `pinned` holds the top level to a `.git` entry inside it.
#[test]
fn pinned_has_no_verdict_for_a_git_directory_that_names_itself_as_its_work_tree() {
    let fixture = fixture("record-places-own-work-tree");
    let bare = fixture.repo.temp.join("bare");
    let path = bare.to_str().expect("the path is UTF-8");
    fixture.repo.git(&["clone", "--quiet", "--bare", ".", path]);
    let bare = fs::canonicalize(&bare).expect("the directory resolves");
    let named = bare.to_str().expect("the path is UTF-8");
    for setting in [["core.bare", "false"], ["core.worktree", named]] {
        let mut set = fixture.repo.command("git");
        set.arg("config").args(setting).current_dir(&bare);
        assert!(set.status().expect("git starts").success());
    }
    fixture.copied(&bare);
    assert_eq!(printed_level(&fixture, &bare), format!("{named}\n"));
    let refused = (Some(2), String::new(), no_own_repository(&bare));
    assert_eq!(fixture.run_at(&bare, "pinned", &[]), refused);
}

#[test]
fn pinned_reads_a_packed_blob_under_a_caller_s_trace_variables() {
    let fixture = fixture("record-places-trace");
    let repo = &fixture.repo;
    let blob = repo.git(&["rev-parse", &format!("{}:{SOURCE}", fixture.commit)]);
    let mut pack = repo.command("git");
    pack.args(["pack-objects", "--quiet", ".git/objects/pack/pack"]);
    let packed = finished(spawn_with_input(&mut pack, format!("{blob}\n")));
    assert_eq!(packed.code, Some(0), "{}", packed.stderr);
    repo.git(&["prune-packed"]);
    let loose = repo.repo.join(".git/objects").join(&blob[..2]);
    assert!(!loose.join(&blob[2..]).exists(), "the blob stands packed");
    fixture.rows(&format!("{ROWS}`src/a.rs`: \"objects/pack/pack-\"\n"));
    let line = format!(
        "{}:10: src/a.rs at the commit holds \"objects/pack/pack-\" on no line\n",
        RECORDS[0]
    );
    let report = line + &pinned_counts(&fixture, "2 of 3", 0);
    let absent = (Some(1), report, fault_line("pinned", 1));
    let out = Path::new("/dev/stdout");
    for set in [
        vec![("GIT_TRACE_PACK_ACCESS", out)],
        vec![("GIT_TRACE", out), ("GIT_TRACE_SETUP", out)],
    ] {
        assert_eq!(fixture.run_in("pinned", &set), absent, "{set:?}");
    }
}

#[test]
fn pinned_reads_no_line_of_a_trace2_target_that_git_s_configuration_names() {
    let fixture = fixture("record-places-trace2");
    let repo = &fixture.repo;
    let traced = repo.temp.join("traced");
    let targets = "[trace2]\n\tnormalTarget = /dev/stdout\n\teventTarget = /dev/stdout\n\t\
                   perfTarget = /dev/stdout\n";
    fs::write(&traced, targets).expect("the configuration is written");
    let shown = repo
        .command("git")
        .args(["rev-parse", "HEAD"])
        .env("GIT_CONFIG_GLOBAL", &traced)
        .output()
        .expect("git starts");
    let shown = String::from_utf8_lossy(&shown.stdout);
    assert!(
        shown.lines().count() > 1,
        "Git writes its trace to standard output: {shown}"
    );
    let pinned = pinned_counts(&fixture, "2 of 2", 0);
    let off = Path::new("0");
    for set in [
        vec![("GIT_CONFIG_GLOBAL", traced.as_path())],
        vec![("GIT_CONFIG_GLOBAL", traced.as_path()), ("GIT_TRACE2", off)],
    ] {
        let passed = (Some(0), pinned.clone(), String::new());
        assert_eq!(fixture.run_in("pinned", &set), passed, "{set:?}");
    }
}

#[test]
fn pinned_has_no_verdict_for_a_tree_that_names_a_path_twice() {
    let fixture = fixture("record-places-twice");
    let repo = &fixture.repo;
    let first = repo.blob(AT_COMMIT.as_bytes());
    let second = repo.blob(b"other words\n");
    let twice: [(&str, &[u8], &str); 2] = [
        ("100644", b"a.rs", first.as_str()),
        ("100644", b"a.rs", second.as_str()),
    ];
    let source = repo.tree(&twice);
    let root = repo.tree(&[("40000", b"src", source.as_str())]);
    let commit = repo.git(&["commit-tree", "-m", "a tree", root.as_str()]);
    for name in RECORDS {
        let text = record(&commit, OTHER_ROWS);
        repo.write(name.as_bytes(), text.as_bytes());
    }
    let (code, stdout, stderr) = fixture.run("pinned");
    let refused = format!(
        "{NAME}: git ls-tree -r -t -z --full-tree {commit}: the record of the path src/a.rs \
         repeats a path or breaks Git's order\n"
    );
    assert_eq!((code, stdout.as_str(), stderr), (Some(2), "", refused));
}

#[test]
fn pinned_lists_the_tree_of_a_declared_commit_that_no_row_cites() {
    let fixture = fixture("record-places-uncited");
    let repo = &fixture.repo;
    let first = repo.blob(AT_COMMIT.as_bytes());
    let second = repo.blob(b"other words\n");
    let twice: [(&str, &[u8], &str); 2] = [
        ("100644", b"a.rs", first.as_str()),
        ("100644", b"a.rs", second.as_str()),
    ];
    let source = repo.tree(&twice);
    let root = repo.tree(&[("40000", b"src", source.as_str())]);
    let commit = repo.git(&["commit-tree", "-m", "a tree", root.as_str()]);
    let rows = "The decision in `docs/DECISIONS.md` opens \"A decision that opens here.\"\n";
    let refused = format!(
        "{NAME}: git ls-tree -r -t -z --full-tree {commit}: the record of the path src/a.rs \
         repeats a path or breaks Git's order\n"
    );
    for name in [RECORDS[1], RECORDS[0]] {
        let text = record(&commit, rows);
        repo.write(name.as_bytes(), text.as_bytes());
        let run = fixture.run("pinned");
        assert_eq!(run, (Some(2), String::new(), refused.clone()), "{name}");
    }
}

#[test]
fn pinned_has_no_verdict_for_a_tree_that_names_a_directory_twice() {
    let fixture = fixture("record-places-directory-twice");
    let repo = &fixture.repo;
    let first = repo.blob(AT_COMMIT.as_bytes());
    let second = repo.blob(b"fn two() {}\n");
    let one = repo.tree(&[("100644", b"a.rs", first.as_str())]);
    let other = repo.tree(&[("100644", b"b.rs", second.as_str())]);
    let twice: [(&str, &[u8], &str); 2] = [
        ("40000", b"src", one.as_str()),
        ("40000", b"src", other.as_str()),
    ];
    let root = repo.tree(&twice);
    let commit = repo.git(&["commit-tree", "-m", "a tree", root.as_str()]);
    let absent = repo
        .command("git")
        .args(["cat-file", "-e", &format!("{commit}:src/b.rs")])
        .status();
    assert!(
        !absent.expect("git starts").success(),
        "Git finds no src/b.rs in the commit"
    );
    for name in RECORDS {
        let text = record(&commit, "`src/b.rs`, `two`: \"fn two() {}\"\n");
        repo.write(name.as_bytes(), text.as_bytes());
    }
    let (code, stdout, stderr) = fixture.run("pinned");
    let refused = format!(
        "{NAME}: git ls-tree -r -t -z --full-tree {commit}: the record of the path src repeats \
         a path or breaks Git's order\n"
    );
    assert_eq!((code, stdout.as_str(), stderr), (Some(2), "", refused));
}

#[test]
fn pinned_has_no_verdict_for_a_tree_that_holds_a_file_and_a_directory_of_one_name() {
    let fixture = fixture("record-places-file-and-directory");
    let repo = &fixture.repo;
    let blob = repo.blob(AT_COMMIT.as_bytes());
    let below = repo.tree(&[("100644", b"a.rs", blob.as_str())]);
    let both: [(&str, &[u8], &str); 2] = [
        ("100644", b"src", blob.as_str()),
        ("40000", b"src", below.as_str()),
    ];
    let root = repo.tree(&both);
    let commit = repo.git(&["commit-tree", "-m", "a tree", root.as_str()]);
    let checked = repo.command("git").args(["fsck", "--no-dangling"]).output();
    let checked = checked.expect("git starts");
    let said = String::from_utf8_lossy(&checked.stderr);
    let duplicate = format!("error in tree {root}: duplicateEntries");
    assert!(!checked.status.success(), "{said}");
    assert!(said.contains(&duplicate), "{said}");
    for name in RECORDS {
        let text = record(&commit, OTHER_ROWS);
        repo.write(name.as_bytes(), text.as_bytes());
    }
    let (code, stdout, stderr) = fixture.run("pinned");
    let refused = format!(
        "{NAME}: git ls-tree -r -t -z --full-tree {commit}: the record of the path src repeats \
         a path or breaks Git's order\n"
    );
    assert_eq!((code, stdout.as_str(), stderr), (Some(2), "", refused));
}

#[test]
fn pinned_has_no_verdict_for_a_tree_entry_whose_name_holds_a_slash() {
    let fixture = fixture("record-places-slash");
    let repo = &fixture.repo;
    let blob = repo.blob(AT_COMMIT.as_bytes());
    let root = repo.tree(&[("100644", b"src/a.rs", blob.as_str())]);
    let commit = repo.git(&["commit-tree", "-m", "a tree", root.as_str()]);
    let found = repo.git(&["rev-parse", "--verify", &format!("{commit}:{SOURCE}")]);
    assert_eq!(found, blob, "Git finds the entry by its whole name");
    let checked = repo.command("git").args(["fsck", "--no-dangling"]).output();
    let checked = checked.expect("git starts");
    let said = String::from_utf8_lossy(&checked.stderr);
    let warned = format!("warning in tree {root}: fullPathname");
    assert!(said.contains(&warned), "{said}");
    for name in RECORDS {
        let text = record(&commit, OTHER_ROWS);
        repo.write(name.as_bytes(), text.as_bytes());
    }
    let (code, stdout, stderr) = fixture.run("pinned");
    let refused = format!(
        "{NAME}: git ls-tree -r -t -z --full-tree {commit}: the record of the path src/a.rs \
         repeats a path or breaks Git's order\n"
    );
    assert_eq!((code, stdout.as_str(), stderr), (Some(2), "", refused));
}

fn named_below_a_directory(repo: &Repo) -> String {
    let first = repo.blob(AT_COMMIT.as_bytes());
    let second = repo.blob(b"fn two() {}\n");
    let source = repo.tree(&[("100644", b"a.rs", first.as_str())]);
    let entries: [(&str, &[u8], &str); 2] = [
        ("40000", b"src", source.as_str()),
        ("100644", b"src/b.rs", second.as_str()),
    ];
    let root = repo.tree(&entries);
    repo.git(&["commit-tree", "-m", "a tree", root.as_str()])
}

#[test]
fn pinned_has_no_verdict_for_a_root_entry_named_as_a_path_below_a_directory() {
    let fixture = fixture("record-places-slash-behind");
    let repo = &fixture.repo;
    let commit = named_below_a_directory(repo);
    for name in RECORDS {
        let text = record(&commit, "`src/b.rs`, `two`: \"fn two() {}\"\n");
        repo.write(name.as_bytes(), text.as_bytes());
    }
    let (code, stdout, stderr) = fixture.run("pinned");
    assert_eq!((code, stdout.as_str()), (Some(2), ""), "{stderr}");
    let opening = format!("{NAME}: git rev-parse --verify --default {commit}:src/b.rs: ");
    assert!(stderr.starts_with(&opening), "{stderr}");
}

#[test]
fn pinned_reads_a_commit_whose_root_entry_named_as_a_path_below_a_directory_no_row_cites() {
    let fixture = fixture("record-places-slash-uncited");
    let repo = &fixture.repo;
    let commit = named_below_a_directory(repo);
    let listed = repo.git(&["ls-tree", "-r", "--name-only", commit.as_str()]);
    assert_eq!(
        listed, "src/a.rs\nsrc/b.rs",
        "Git lists the entry below src"
    );
    for name in RECORDS {
        let text = record(&commit, OTHER_ROWS);
        repo.write(name.as_bytes(), text.as_bytes());
    }
    let (code, stdout, stderr) = fixture.run("pinned");
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    let stand = format!("1 of 1 quotations stand at commit {commit}");
    assert_eq!(stdout.matches(&stand).count(), 2, "{stdout}");
}

#[test]
fn pinned_reads_a_cited_path_that_holds_two_dots_as_one_object_name() {
    let fixture = fixture("record-places-dots");
    let repo = &fixture.repo;
    let commit = repo.commit(&[
        ("src/a", "fn plain() {}\n"),
        ("src/a..HEAD", "fn dotted() {}\n"),
        ("src/a..", "fn trailing() {}\n"),
    ]);
    for path in ["src/a..HEAD", "src/a.."] {
        let place = format!("{commit}:{path}");
        let ranged = ["rev-parse", "--verify", "--end-of-options", &place];
        let ranged = repo.command("git").args(ranged).output();
        let ranged = ranged.expect("git starts");
        let said = String::from_utf8_lossy(&ranged.stderr);
        assert!(said.contains("Needed a single revision"), "{path}: {said}");
    }
    let rows = "`src/a..HEAD`, `dotted`: \"fn dotted() {}\"\n`src/a..`: \"fn trailing() {}\"\n";
    for name in RECORDS {
        repo.write(name.as_bytes(), record(&commit, rows).as_bytes());
    }
    let counts = |name: &str| {
        format!(
            "{name}: 2 of 2 quotations stand at commit {commit} and 0 of 0 in the tree, 0 on more \
             than one line; 0 cells read \"not stated\"\n"
        )
    };
    let passed = counts(RECORDS[0]) + &counts(RECORDS[1]);
    assert_eq!(fixture.run("pinned"), (Some(0), passed, String::new()));
}

#[test]
fn moved_runs_with_sigchld_ignored_and_pinned_refuses_it() {
    let fixture = fixture("record-places-sigchld");
    let window = |reading: &str| {
        let mut command = fixture.repo.command("env");
        command.arg("--ignore-signal=CHLD").arg(BINARY);
        command.arg(&fixture.repo.repo).arg(NAME).arg(reading);
        let run = finished(spawn_with_input(&mut command, ""));
        (run.code, run.stdout, run.stderr)
    };
    let moved = moved_counts("3 of 3", 0);
    assert_eq!(window("moved"), (Some(0), moved, String::new()));
    let (code, stdout, stderr) = window("pinned");
    assert_eq!((code, stdout.as_str()), (Some(2), ""), "{stderr}");
    assert!(stderr.starts_with(&format!("{NAME}: ")), "{stderr}");
    assert!(stderr.contains("SIGCHLD"), "{stderr}");
}

#[test]
fn a_fifo_named_as_the_top_has_no_verdict() {
    let fixture = fixture("record-places-fifo-top");
    let top = fixture.repo.temp.join("top");
    let name = CString::new(top.as_os_str().as_bytes()).expect("no NUL");
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    for (reading, place) in [
        ("moved", RECORDS[0]),
        ("pinned", "git rev-parse --show-toplevel"),
    ] {
        let sentence = format!("{NAME}: {place}: Not a directory (os error 20)\n");
        let refused = (Some(2), String::new(), sentence);
        assert_eq!(fixture.run_at(&top, reading, &[]), refused, "{reading}");
    }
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

#[test]
fn each_line_that_names_a_linux_only_library_module_stands_behind_a_linux_gate() {
    let source = top().join("crates/kestrike-tools/src");
    let library = fs::read_to_string(source.join("lib.rs")).expect("the library's root reads");
    let (linux_only, _) = modules(&library);
    assert!(
        linux_only.contains("kani") && linux_only.contains("process"),
        "the reader finds the library's Linux gates: {linux_only:?}"
    );
    assert!(!linux_only.contains("tools") && !linux_only.contains("paths"));
    let tool = source.join("tools/record_places");
    let mut files: Vec<String> = fs::read_dir(&tool)
        .expect("the tool's directory lists")
        .map(|entry| entry.expect("an entry reads").file_name())
        .map(|name| name.into_string().expect("a name is UTF-8"))
        .filter(|name| name.ends_with(".rs") && !name.ends_with("_tests.rs"))
        .collect();
    files.sort();
    files.push("../../kani/top.rs".to_owned());
    assert!(files.contains(&"command.rs".to_owned()), "{files:?}");
    let planted = "use std::path::Path;\n\nuse crate::{\n    kani::top::CEILING,\n    paths,\n};\n\
                   #[cfg(target_os = \"linux\")]\nuse crate::{\n    paths,\n    \
                   process::{Held, refuse_ignored_sigchld},\n};\n\
                   pub(crate) use crate::stream::{\n    emit,\n};\n\
                   let held = crate::process::Held::new();\n";
    let (gated, bare) = gates("planted.rs", planted, &linux_only);
    assert_eq!(gated, ["planted.rs:8"]);
    let found = [
        "planted.rs:3: use crate::{ kani::top::CEILING, paths, };",
        "planted.rs:15: let held = crate::process::Held::new();",
    ];
    assert_eq!(bare, found);
    let commented = "use crate::{\n    // The lane's bound; see the guide.\n    \
                     kani::top::CEILING,\n    paths,\n};\n";
    let (_, bare) = gates("commented.rs", commented, &linux_only);
    assert_eq!(bare.len(), 1, "{bare:?}");
    let (mut gated, mut bare) = (Vec::new(), Vec::new());
    for file in &files {
        let text = fs::read_to_string(tool.join(file)).expect("a source file reads");
        let (behind, ahead) = gates(file, &text, &linux_only);
        gated.extend(behind);
        bare.extend(ahead);
    }
    assert_eq!(bare, Vec::<String>::new());
    assert!(
        gated.iter().any(|place| place.starts_with("command.rs:")),
        "the reader finds the gated import of the SIGCHLD check: {gated:?}"
    );
}

/// `items` returns each `use` item of `text` as one string that runs through the line with
/// its `;`, and every other line, each paired with the 1-based number of its first line.
fn items(text: &str) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut open = false;
    for (at, line) in text.lines().enumerate() {
        let line = line.trim();
        match found.last_mut() {
            Some((_, item)) if open => {
                item.push(' ');
                item.push_str(line);
            }
            _ => found.push((at + 1, line.to_owned())),
        }
        let public = line.starts_with("pub") && line.contains(" use ");
        open = (open || public || line.starts_with("use ")) && !line.contains(';');
    }
    found
}

/// `named` returns each name that `item` writes directly behind `crate::`. For a braced group
/// it returns the first word of each top-level entry.
fn named(item: &str) -> Vec<&str> {
    let word = |text: &str| {
        let end = text.find(|sign: char| !(sign.is_ascii_alphanumeric() || sign == '_'));
        end.unwrap_or(text.len())
    };
    let mut names = Vec::new();
    for rest in item.split("crate::").skip(1) {
        let Some(group) = rest.trim_start().strip_prefix('{') else {
            names.push(&rest[..word(rest)]);
            continue;
        };
        let (mut depth, mut opens) = (0_usize, true);
        for (at, sign) in group.char_indices() {
            match sign {
                '{' => depth += 1,
                '}' if depth == 0 => break,
                '}' => depth -= 1,
                ',' if depth == 0 => opens = true,
                sign if opens && !sign.is_whitespace() => {
                    names.push(&group[at..at + word(&group[at..])]);
                    opens = false;
                }
                _ => {}
            }
        }
    }
    names
}

/// `gates` splits the items of `text` that name a module of `linux_only`. The first list
/// holds `file:line` for each item directly below `#[cfg(target_os = "linux")]`, and the
/// second holds `file:line: item` for every other.
fn gates(file: &str, text: &str, linux_only: &BTreeSet<&str>) -> (Vec<String>, Vec<String>) {
    let code = kestrike_tools::rust_text::code_text(text, Path::new(file));
    let code = code.expect("each block comment of the source closes");
    let lines: Vec<&str> = code.lines().collect();
    let (mut gated, mut bare) = (Vec::new(), Vec::new());
    for (number, item) in items(&code) {
        if !named(&item).iter().any(|name| linux_only.contains(name)) {
            continue;
        }
        let above = number.checked_sub(2).map(|above| lines[above].trim());
        if above == Some("#[cfg(target_os = \"linux\")]") {
            gated.push(format!("{file}:{number}"));
        } else {
            bare.push(format!("{file}:{number}: {item}"));
        }
    }
    (gated, bare)
}
