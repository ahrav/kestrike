use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

use super::*;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::measurement_frame::tracked_tree::{commit, environ, git, repository, sources};
use crate::paths::tests::Scratch;

fn committed_log() -> Vec<u8> {
    let path = top().join(RECORDS_PATH).join("revisions.json");
    fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn parsed_log() -> Value {
    hit_gate::parse(&committed_log(), &Text::from("revision log"))
        .expect("the committed log parses")
}

fn refused(result: Result<impl std::fmt::Debug, Refusal>) -> (Kind, String) {
    let refusal = result.expect_err("the call refuses");
    (refusal.kind(), refusal.sentence().to_string())
}

fn written(root: &Path, path: &str, bytes: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a file stands in a directory")).expect("made");
    fs::write(&path, bytes).expect("written");
}

fn removed(root: &Path, path: &str) {
    fs::remove_file(root.join(path)).expect("removed");
}

#[test]
fn the_base_log_is_read_from_the_named_commit() {
    let scratch = repository("base-log", &[("notes.md", b"notes\n")]);
    let root = &scratch.0;
    let reader = sources(root);
    let unnamed = Text::from("f".repeat(40));
    assert_eq!(
        refused(prior_log(&reader, &unnamed)),
        (
            Kind::Refused,
            format!("revision '{unnamed}' names no commit of this repository")
        )
    );
    written(root, "verification/revisions.json", &committed_log());
    let elsewhere = commit(root, "Hold the log beside the records directory");
    assert_eq!(prior_log(&reader, &Text::from(elsewhere)), Ok(None));
    removed(root, "verification/revisions.json");
    written(
        root,
        "verification/measurement/revisions.json",
        &committed_log(),
    );
    let copied = commit(root, "Hold a copy of the committed log");
    assert_eq!(
        prior_log(&reader, &Text::from(copied)),
        Ok(Some(parsed_log()))
    );
    written(
        root,
        "verification/measurement/revisions.json",
        br#"{"frame": [], "policy": []}"#,
    );
    let short = commit(root, "Hold a log that lists two kinds");
    assert_eq!(
        refused(prior_log(&reader, &Text::from(short.as_str()))),
        (
            Kind::Refused,
            format!(
                "the revision log at {short} does not list every kind of ('frame', 'statistics', 'policy')"
            )
        )
    );
}

#[test]
fn the_base_log_is_read_by_blob_from_a_real_commit() {
    let log = committed_log();
    let scratch = repository(
        "base-blob",
        &[
            ("verification/measurement/revisions.json", &log),
            ("big", &[b'x'; 64]),
        ],
    );
    let root = &scratch.0;
    commit(root, "Hold the log and a 64-byte file");
    let head = Text::from("HEAD");
    let reader = sources(root);
    assert_eq!(prior_log(&reader, &head), Ok(Some(parsed_log())));
    assert_eq!(
        git_show(&reader, &head, &Text::from("absent.json")),
        Ok(None)
    );
    let limited = sources(root).with_blob_limit(10);
    assert_eq!(
        refused(git_show(&limited, &head, &Text::from("big"))),
        (Kind::Refused, "big at HEAD exceeds 10 bytes".to_owned())
    );
    assert_eq!(
        refused(git_show(&reader, &head, &Text::from(RECORDS_PATH))),
        (
            Kind::Refused,
            "verification/measurement at HEAD is no readable blob".to_owned()
        )
    );
    assert_eq!(
        refused(git_show(&reader, &Text::new(), &Text::from("big"))),
        (
            Kind::Refused,
            "revision '' names no commit of this repository".to_owned()
        )
    );
}

#[test]
fn a_blob_at_its_limit_is_read_and_one_byte_over_is_refused() {
    let scratch = repository(
        "blob-limit",
        &[("ten", b"0123456789"), ("eleven", b"0123456789a")],
    );
    commit(&scratch.0, "Hold a file of ten bytes and one of eleven");
    let limited = sources(&scratch.0).with_blob_limit(10);
    let head = Text::from("HEAD");
    assert_eq!(
        git_show(&limited, &head, &Text::from("ten")),
        Ok(Some(b"0123456789".to_vec()))
    );
    assert_eq!(
        refused(git_show(&limited, &head, &Text::from("eleven"))),
        (Kind::Refused, "eleven at HEAD exceeds 10 bytes".to_owned())
    );
}

#[test]
fn a_tree_id_or_a_revision_spelled_as_an_option_names_no_commit_beside_a_commit_id() {
    let scratch = repository("tree-id", &[("file", b"bytes\n")]);
    let id = commit(&scratch.0, "Hold one file");
    let tree = git(&scratch.0, &["rev-parse", "HEAD^{tree}"]).stdout;
    let tree = String::from_utf8(tree)
        .expect("an id is UTF-8")
        .trim()
        .to_owned();
    let reader = sources(&scratch.0);
    for revision in [tree.as_str(), "--all", "--abbrev-ref=x"] {
        assert_eq!(
            refused(git_show(
                &reader,
                &Text::from(revision),
                &Text::from("file")
            )),
            (
                Kind::Refused,
                format!("revision '{revision}' names no commit of this repository")
            )
        );
    }
    assert_eq!(
        git_show(&reader, &Text::from(id), &Text::from("file")),
        Ok(Some(b"bytes\n".to_vec()))
    );
}

#[test]
fn a_git_that_cannot_start_is_a_fault_of_each_read_beside_one_on_the_path() {
    let scratch = repository("no-git", &[("file", b"bytes\n")]);
    commit(&scratch.0, "Hold one file");
    let empty = Scratch::new("no-git-path");
    let mut bare = environ();
    crate::environ::set(&mut bare, "PATH", empty.0.clone().into());
    let mut unstartable = Sources::new(scratch.0.clone(), scratch.0.clone(), bare);
    let head = Text::from("HEAD");
    let (kind, sentence) = refused(git_show(&unstartable, &head, &Text::from("file")));
    assert_eq!(kind, Kind::Fault);
    assert!(
        sentence.starts_with("git: No such file or directory"),
        "{sentence}"
    );
    assert_eq!(
        refused(tracked(&mut unstartable)),
        (
            Kind::Refused,
            "the tracked files cannot be listed: No such file or directory (os error 2)".to_owned()
        )
    );
    let reader = sources(&scratch.0);
    assert_eq!(
        git_show(&reader, &head, &Text::from("file")),
        Ok(Some(b"bytes\n".to_vec()))
    );
}

fn names(listed: &Tracked, folder: &str) -> BTreeSet<Text> {
    listed.get(&Text::from(folder)).cloned().unwrap_or_default()
}

#[test]
fn tracked_lists_staged_files_by_directory_and_passes_an_untracked_one_over() {
    let scratch = repository(
        "tracked",
        &[
            ("top.rs", b""),
            ("src/lib.rs", b""),
            ("src/deep/mod.rs", b""),
        ],
    );
    let root = &scratch.0;
    commit(root, "Hold three files");
    written(root, "src/staged.rs", b"");
    git(root, &["add", "src/staged.rs"]);
    written(root, "src/untracked.rs", b"");
    let mut reader = sources(root);
    let listed = tracked(&mut reader).expect("the checkout is listed");
    assert_eq!(
        listed.keys().cloned().collect::<Vec<_>>(),
        [Text::from(""), "src".into(), "src/deep".into()]
    );
    assert_eq!(names(&listed, ""), BTreeSet::from([Text::from("top.rs")]));
    assert_eq!(
        names(&listed, "src"),
        BTreeSet::from([Text::from("lib.rs"), Text::from("staged.rs")])
    );
    assert_eq!(
        names(&listed, "src/deep"),
        BTreeSet::from([Text::from("mod.rs")])
    );
    git(root, &["add", "src/untracked.rs"]);
    assert_eq!(
        tracked(&mut reader).expect("kept"),
        listed,
        "the value keeps its listing"
    );
    let fresh = tracked(&mut sources(root)).expect("the checkout is listed");
    assert!(names(&fresh, "src").contains(&Text::from("untracked.rs")));
}

#[test]
fn a_tracked_name_that_is_no_utf8_is_its_bytes() {
    let scratch = Scratch::new("tracked-bytes");
    let name = OsStr::from_bytes(b"caf\xe9.rs");
    fs::write(scratch.0.join(name), b"").expect("written");
    crate::measurement_frame::tracked_tree::tracked_tree(&scratch.0);
    let listed = tracked(&mut sources(&scratch.0)).expect("the checkout is listed");
    assert_eq!(names(&listed, ""), BTreeSet::from([Text::from_os(name)]));
    assert_eq!(Text::from_os(name).repr(), "'caf\\udce9.rs'");
}

#[test]
fn a_root_that_is_no_repository_is_refused_with_gits_code_and_message() {
    let scratch = Scratch::new("tracked-none");
    let (kind, sentence) = refused(tracked(&mut sources(&scratch.0)));
    assert_eq!(kind, Kind::Refused);
    assert_eq!(
        sentence,
        "the tracked files cannot be listed: git ls-files exited 128: fatal: not a git repository (or any \
         of the parent directories): .git"
    );
    crate::measurement_frame::tracked_tree::tracked_tree(&scratch.0);
    assert_eq!(
        tracked(&mut sources(&scratch.0)),
        Ok(Arc::new(Tracked::new()))
    );
}

#[test]
fn a_replace_ref_changes_no_listing_of_the_index() {
    let scratch = repository("replaced", &[("kept.rs", b"one\n")]);
    let root = &scratch.0;
    let first = commit(root, "Hold the first tree");
    written(root, "other.rs", b"two\n");
    let second = commit(root, "Hold a second tree");
    git(root, &["replace", &second, &first]);
    let raw = |replacing: bool| {
        let mut command = Command::new("git");
        command.arg("-C").arg(root).env_clear().envs(environ());
        if !replacing {
            command.env("GIT_NO_REPLACE_OBJECTS", "1");
        }
        command
            .args(["cat-file", "-p", "HEAD"])
            .output()
            .expect("git starts")
            .stdout
    };
    assert_ne!(raw(true), raw(false), "the replace ref stands in for HEAD");
    let listing = Command::new("git")
        .arg("-C")
        .arg(root)
        .env_clear()
        .envs(environ())
        .args(["--no-optional-locks", "ls-files", "-z"])
        .output()
        .expect("git starts");
    assert_eq!(listing.stdout, b"kept.rs\0other.rs\0");
    let listed = tracked(&mut sources(root)).expect("the checkout is listed");
    assert_eq!(
        names(&listed, ""),
        BTreeSet::from([Text::from("kept.rs"), Text::from("other.rs")])
    );
    assert_eq!(listed.len(), 1);
}

#[test]
fn test_code_holds_for_each_test_form_of_a_component_and_faults_on_no_component() {
    let parts = |path: &str| -> Vec<Text> { path.split('/').map(Text::from).collect() };
    for path in [
        "crates/a/tests/case.rs",
        "src/tests.rs",
        "src/json_tests/case.rs",
        "src/json_tests.rs",
        "scripts/test-frame.py",
    ] {
        assert_eq!(test_code(&parts(path)), Ok(true), "{path}");
    }
    for path in [
        "src/json.rs",
        "scripts/frame-test.py",
        "src/test-dir/main.rs",
    ] {
        assert_eq!(test_code(&parts(path)), Ok(false), "{path}");
    }
    assert_eq!(refused(test_code(&[])).0, Kind::Fault);
}
