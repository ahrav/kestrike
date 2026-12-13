use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use super::{live, member};
use crate::paths::tests::Scratch;

fn planted() -> Scratch {
    let root = Scratch::new("lane-supervise");
    record_status(&root.0, "NStgid:\t4\n");
    root
}

fn record_status(root: &Path, line: &str) {
    let directory = root.join("self");
    let _ = fs::DirBuilder::new().mode(0o700).create(&directory);
    fs::write(directory.join("status"), format!("Name:\tcase\n{line}"))
        .expect("the status is written");
}

fn record(root: &Path, entry: &str, stat: &str) {
    let directory = root.join(entry);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("the entry is made");
    fs::write(directory.join("stat"), stat).expect("the record is written");
}

fn stat(pid: u32, name: &str, state: char, group: u32, threads: u32) -> String {
    format!(
        "{pid} ({name}) {state} 1 {group} {group} 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 {threads} 0 100 0 0\n"
    )
}

#[test]
fn a_record_is_a_member_where_it_names_the_group_and_runs() {
    let rows = [
        (stat(8, "sleep", 'S', 7, 1), 7, Some(true)),
        (stat(8, "sleep", 'R', 7, 1), 7, Some(true)),
        (stat(8, "sleep", 'S', 9, 1), 7, Some(false)),
        (stat(8, "sleep", 'Z', 7, 1), 7, Some(false)),
        (stat(8, "sleep", 'Z', 7, 3), 7, Some(true)),
        (stat(8, "a) S 1 7 7 (b", 'S', 9, 1), 7, Some(false)),
        (stat(8, "a\nb c", 'T', 7, 1), 7, Some(true)),
        (
            "8 (gone) Z 0 -1 -1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 100 0 0\n".to_owned(),
            7,
            Some(false),
        ),
        ("8 (cut) S 1 7".to_owned(), 7, None),
        (
            "8 (wide) SS 1 7 7 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 100 0 0\n".to_owned(),
            7,
            None,
        ),
        ("8 sleep S 1 7 7".to_owned(), 7, None),
        (String::new(), 7, None),
    ];
    for (record, group, read) in rows {
        assert_eq!(member(record.as_bytes(), group), read, "{record:?}");
    }
}

#[test]
fn a_pass_finds_a_running_member_other_than_the_leader() {
    let rows: [(&[(&str, String)], bool); 5] = [
        (&[("7", stat(7, "leader", 'Z', 7, 1))], false),
        (
            &[
                ("7", stat(7, "leader", 'S', 7, 1)),
                ("9", stat(9, "other", 'S', 9, 1)),
            ],
            false,
        ),
        (
            &[
                ("7", stat(7, "leader", 'Z', 7, 1)),
                ("8", stat(8, "left", 'S', 7, 1)),
            ],
            true,
        ),
        (
            &[
                ("7", stat(7, "leader", 'Z', 7, 1)),
                ("8", stat(8, "dead", 'Z', 7, 1)),
            ],
            false,
        ),
        (
            &[
                ("thread-self", stat(8, "named", 'S', 7, 1)),
                ("08x", stat(8, "named", 'S', 7, 1)),
            ],
            false,
        ),
    ];
    for (records, found) in rows {
        let root = planted();
        for (entry, text) in records {
            record(&root.0, entry, text);
        }
        assert_eq!(live(&root.0, 4, 7).ok(), Some(found), "{records:?}");
    }
}

#[test]
fn a_pass_fails_at_a_record_it_cannot_judge() {
    let root = planted();
    record(&root.0, "8", "8 (cut) S 1");
    let error = live(&root.0, 4, 7).expect_err("a cut record is no answer");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("/8/stat"), "{error}");

    let root = planted();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(root.0.join("9"))
        .expect("the entry is made");
    assert_eq!(
        live(&root.0, 4, 7).ok(),
        Some(false),
        "an entry without a record left"
    );

    let missing = root.0.join("absent");
    assert!(
        live(&missing, 4, 7).is_err(),
        "a root that does not list is no answer"
    );
}

#[test]
fn a_pass_reads_no_record_of_a_proc_that_shows_another_pid_namespace() {
    let rows = [
        ("NStgid:\t4\n", true),
        ("NStgid:\t4\t4\n", false),
        ("NStgid:\t9\t4\n", false),
        ("NStgid:\t5\n", false),
        ("Tgid:\t4\n", false),
    ];
    for (line, answers) in rows {
        let root = planted();
        record(&root.0, "8", &stat(8, "left", 'S', 7, 1));
        record_status(&root.0, line);
        assert_eq!(
            live(&root.0, 4, 7).ok(),
            answers.then_some(true),
            "{line:?}"
        );
    }
    let root = planted();
    fs::remove_file(root.0.join("self/status")).expect("the status is removed");
    assert!(
        live(&root.0, 4, 7).is_err(),
        "a root without a status is no answer"
    );
}
