use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

use super::*;
use crate::environ::Environ;
use crate::fixtures::tests::script;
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
    assert_eq!(
        refused(git_show(&unstartable, &Text::new(), &Text::from("file"))),
        (
            Kind::Refused,
            "revision '' names no commit of this repository".to_owned()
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
    let mut reader = sources(&scratch.0);
    let (kind, sentence) = refused(tracked(&mut reader));
    assert_eq!(kind, Kind::Refused);
    assert!(
        sentence.starts_with(
            "the tracked files cannot be listed: git ls-files exited 128: fatal: not a git repository"
        ),
        "{sentence}"
    );
    crate::measurement_frame::tracked_tree::tracked_tree(&scratch.0);
    assert_eq!(tracked(&mut reader), Ok(Arc::new(Tracked::new())));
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
        "src/contests/case.rs",
        "src/contests.rs",
        "src/a_tests_b.rs",
        "scripts/testing.py",
        "src/tests.py",
    ] {
        assert_eq!(test_code(&parts(path)), Ok(false), "{path}");
    }
    assert_eq!(
        refused(test_code(&[])),
        (
            Kind::Fault,
            "a path of no component names no file".to_owned()
        )
    );
}

fn git_stand_in(directory: &Path, log: &Path, answers: &str) -> Environ {
    script(
        &directory.join("git"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncase \"$*\" in\n{answers}\nesac\nexec /usr/bin/git \"$@\"\n",
            log.display()
        ),
    );
    let mut environ = environ();
    let path = crate::environ::get(&environ, "PATH")
        .cloned()
        .unwrap_or_default();
    let mut joined = directory.as_os_str().to_owned();
    joined.push(":");
    joined.push(path);
    crate::environ::set(&mut environ, "PATH", joined);
    environ
}

fn logged(log: &Path) -> Vec<String> {
    let text = fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    fs::remove_file(log).ok();
    lines
}

#[test]
fn git_show_starts_five_reads_in_order_and_reads_no_blob_past_its_limit() {
    let scratch = repository(
        "show-starts",
        &[("ten", b"0123456789"), ("eleven", b"0123456789a")],
    );
    commit(&scratch.0, "Hold a file of ten bytes and one of eleven");
    let bin = Scratch::new("show-starts-bin");
    let log = bin.0.join("git.log");
    let environ = git_stand_in(&bin.0, &log, "");
    let limited = Sources::new(scratch.0.clone(), scratch.0.clone(), environ).with_blob_limit(10);
    let head = Text::from("HEAD");
    assert_eq!(
        git_show(&limited, &head, &Text::from("ten")),
        Ok(Some(b"0123456789".to_vec()))
    );
    let id = String::from_utf8(git(&scratch.0, &["rev-parse", "HEAD:ten"]).stdout)
        .expect("an id is UTF-8")
        .trim()
        .to_owned();
    let prefix = format!("--no-replace-objects -C {}", scratch.0.display());
    assert_eq!(
        logged(&log),
        [
            format!("{prefix} rev-parse --verify --quiet --end-of-options HEAD^{{commit}}"),
            format!("{prefix} rev-parse --verify --quiet --end-of-options HEAD:ten"),
            format!("{prefix} cat-file -t {id}"),
            format!("{prefix} cat-file -s {id}"),
            format!("{prefix} cat-file blob {id}"),
        ]
    );
    assert_eq!(
        refused(git_show(&limited, &head, &Text::from("eleven"))),
        (Kind::Refused, "eleven at HEAD exceeds 10 bytes".to_owned())
    );
    let starts = logged(&log);
    assert_eq!(starts.len(), 4, "{starts:?}");
    assert!(
        !starts.iter().any(|start| start.contains("cat-file blob")),
        "{starts:?}"
    );
}

#[test]
fn each_answer_git_gives_a_read_of_a_blob_has_its_own_outcome() {
    let scratch = repository("show-answers", &[("file", b"bytes\n")]);
    commit(&scratch.0, "Hold one file");
    let head = Text::from("HEAD");
    let file = Text::from("file");
    for (answers, expected) in [
        (
            "*\"cat-file -s\"*) echo 5x; exit 0;;",
            (
                Kind::Fault,
                "the size of file at HEAD is no decimal number: 5x\n",
            ),
        ),
        (
            "*\"cat-file -s\"*) echo 99999999999999999999999; exit 0;;",
            (Kind::Refused, "file at HEAD exceeds 1073741824 bytes"),
        ),
        (
            "*\"cat-file -s\"*) exit 1;;",
            (Kind::Refused, "file at HEAD is no readable blob"),
        ),
        (
            "*\"cat-file blob\"*) exit 1;;",
            (Kind::Refused, "file at HEAD cannot be read"),
        ),
        (
            "*\"--end-of-options HEAD:file\"*) printf '\\377\\n'; exit 0;;",
            (
                Kind::Fault,
                "the object id of file at HEAD is not UTF-8: invalid utf-8 sequence of 1 bytes from index 0",
            ),
        ),
    ] {
        let bin = Scratch::new("show-answers-bin");
        let log = bin.0.join("git.log");
        let environ = git_stand_in(&bin.0, &log, answers);
        let reader = Sources::new(scratch.0.clone(), scratch.0.clone(), environ);
        assert_eq!(
            refused(git_show(&reader, &head, &file)),
            (expected.0, expected.1.to_owned()),
            "{answers}"
        );
    }
    let bin = Scratch::new("show-answers-bin");
    let log = bin.0.join("git.log");
    let honest = Sources::new(
        scratch.0.clone(),
        scratch.0.clone(),
        git_stand_in(&bin.0, &log, ""),
    );
    assert_eq!(
        git_show(&honest, &head, &file),
        Ok(Some(b"bytes\n".to_vec()))
    );
}

#[test]
fn a_base_log_that_is_no_json_no_utf8_or_no_object_of_lists_is_refused() {
    let scratch = repository("log-shapes", &[("notes.md", b"notes\n")]);
    let root = &scratch.0;
    let reader = sources(root);
    let mut utf16 = vec![0xff, 0xfe];
    for unit in r#"{"frame": [], "statistics": [], "policy": []}"#.encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    let kinds = "does not list every kind of ('frame', 'statistics', 'policy')";
    for (bytes, expected) in [
        (
            b"not json".to_vec(),
            "is not JSON: expected a value at byte 0".to_owned(),
        ),
        (
            utf16,
            "is not JSON: the bytes are not UTF-8 from byte 0".to_owned(),
        ),
        (b"[]".to_vec(), kinds.to_owned()),
        (
            br#"{"frame": [], "statistics": {}, "policy": []}"#.to_vec(),
            kinds.to_owned(),
        ),
    ] {
        written(root, "verification/measurement/revisions.json", &bytes);
        let id = commit(root, "Hold a log of another shape");
        assert_eq!(
            refused(prior_log(&reader, &Text::from(id.as_str()))),
            (
                Kind::Refused,
                format!("the revision log at {id} {expected}")
            )
        );
    }
    written(
        root,
        "verification/measurement/revisions.json",
        br#"{"frame": [], "statistics": [], "policy": []}"#,
    );
    let id = commit(root, "Hold a log that lists every kind");
    assert!(prior_log(&reader, &Text::from(id)).expect("read").is_some());
}

#[test]
fn a_repeated_variable_reaches_git_with_its_first_value() {
    let scratch = repository("repeated", &[("file", b"bytes\n")]);
    commit(&scratch.0, "Hold one file");
    let empty = Scratch::new("repeated-path");
    let mut given = environ();
    given.push(("PATH".into(), empty.0.clone().into()));
    let reader = Sources::new(scratch.0.clone(), scratch.0.clone(), given);
    assert_eq!(
        git_show(&reader, &Text::from("HEAD"), &Text::from("file")),
        Ok(Some(b"bytes\n".to_vec()))
    );
    let mut later: Environ = environ();
    later.retain(|(name, _)| name != "PATH");
    later.push(("PATH".into(), empty.0.clone().into()));
    later.extend(environ().into_iter().filter(|(name, _)| name == "PATH"));
    let blind = Sources::new(scratch.0.clone(), scratch.0.clone(), later);
    assert_eq!(
        refused(git_show(&blind, &Text::from("HEAD"), &Text::from("file"))).0,
        Kind::Fault
    );
}
