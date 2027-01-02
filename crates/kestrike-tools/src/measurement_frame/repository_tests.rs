use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use super::*;
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::measurement_frame::test_support::shell_word;
use crate::measurement_frame::tracked_tree::{
    annotated, answer, commit, damaged, environ, fed, git, git_stand_in, isolated, output,
    real_git, refused, repository, repository_in, sources, starts, tracked_tree, unread,
};
use crate::paths::tests::Scratch;
use crate::restart::{Start, started_again};

fn committed_log() -> Vec<u8> {
    let path = top().join(RECORDS_PATH).join("revisions.json");
    fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn parsed_log() -> Value {
    hit_gate::parse(&committed_log(), &Text::from("revision log"))
        .expect("the committed log parses")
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
    removed(root, "verification/revisions.json");
    written(
        root,
        "verification/measurement/revisions.json",
        &committed_log(),
    );
    let copied = commit(root, "Hold a copy of the committed log");
    written(
        root,
        "verification/measurement/revisions.json",
        br#"{"frame": [], "policy": []}"#,
    );
    let short = commit(root, "Hold a log that lists two kinds");
    assert_eq!(prior_log(&reader, &Text::from(elsewhere)), Ok(None));
    assert_eq!(
        prior_log(&reader, &Text::from(copied)),
        Ok(Some(parsed_log()))
    );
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
        git_show(&reader, &Text::from(id.as_str()), &Text::from("file")),
        Ok(Some(b"bytes\n".to_vec()))
    );
    git(&scratch.0, &["update-ref", "refs/heads/-x", &id]);
    assert_eq!(
        git_show(&reader, &Text::from("-x"), &Text::from("file")),
        Ok(Some(b"bytes\n".to_vec())),
        "a branch whose name begins with a dash is read as a revision"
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
    let id = Text::from("0".repeat(40));
    for (kind, sentence) in [
        refused(own_commit(&unstartable, &id)),
        refused(held_show(&unstartable, &id, &Text::from("file"))),
    ] {
        assert_eq!(kind, Kind::Fault);
        assert!(
            sentence.starts_with("git: No such file or directory"),
            "{sentence}"
        );
    }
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
        let mut environ = environ();
        if !replacing {
            crate::environ::set(&mut environ, "GIT_NO_REPLACE_OBJECTS", "1".into());
        }
        let read = output(root, &environ, &["cat-file", "-p", "HEAD"]);
        assert!(
            read.status.success(),
            "git cat-file: {}",
            String::from_utf8_lossy(&read.stderr)
        );
        String::from_utf8(read.stdout).expect("a commit of the case is UTF-8")
    };
    let (replaced, stored) = (raw(true), raw(false));
    assert!(
        replaced.ends_with("\n\nHold the first tree\n"),
        "the replace ref stands in for HEAD: {replaced}"
    );
    assert!(
        stored.ends_with("\n\nHold a second tree\n"),
        "the stored commit is read where no replace ref counts: {stored}"
    );
    let listing = git(root, &["--no-optional-locks", "ls-files", "-z"]);
    assert_eq!(listing.stdout, b"kept.rs\0other.rs\0");
    let listed = tracked(&mut sources(root)).expect("the checkout is listed");
    assert_eq!(
        names(&listed, ""),
        BTreeSet::from([Text::from("kept.rs"), Text::from("other.rs")])
    );
    assert_eq!(listed.len(), 1);
}

/// Git runs the hook `post-index-change` of its hooks path when `git add` writes the index.
#[test]
fn the_fixture_s_git_runs_no_hook_that_an_inherited_variable_names() {
    let outside = Scratch::new("hooked");
    let (hooks, log) = (outside.0.join("hooks"), outside.0.join("ran.log"));
    fs::create_dir(&hooks).expect("the hooks directory is made");
    script(
        &hooks.join("post-index-change"),
        &format!("#!/bin/sh\necho planted-hook >> {}\n", shell_word(&log)),
    );
    let home = outside.0.join("home");
    fs::create_dir_all(home.join("git")).expect("the configuration directory is made");
    fs::write(home.join("git/ignore"), "kept.rs\n").expect("the ignore file is written");
    let mut inherited = environ();
    for (name, value) in [
        ("XDG_CONFIG_HOME", home.clone().into_os_string()),
        ("GIT_CONFIG_COUNT", OsString::from("2")),
        ("GIT_CONFIG_KEY_1", OsString::from("core.hooksPath")),
        ("GIT_CONFIG_VALUE_1", hooks.clone().into_os_string()),
    ] {
        crate::environ::set(&mut inherited, name, value);
    }
    let mut quoted = environ();
    crate::environ::set(&mut quoted, "XDG_CONFIG_HOME", home.into_os_string());
    let parameter = shell_word(format!("core.hooksPath={}", hooks.display()));
    crate::environ::set(&mut quoted, "GIT_CONFIG_PARAMETERS", parameter.into());
    let files: [(&str, &[u8]); 1] = [("kept.rs", b"one\n")];
    let kept = BTreeSet::from([Text::from("kept.rs")]);
    for (form, inherited) in [("counted", inherited), ("quoted", quoted)] {
        let planted = repository_in("hooked-tree", &files, &isolated(inherited.clone()));
        let listed = tracked(&mut sources(&planted.0)).expect("the checkout is listed");
        assert_eq!(names(&listed, ""), kept, "{form}");
        assert_eq!(
            starts(&log),
            Vec::<String>::new(),
            "{form}: the isolated environment names no hooks path"
        );
        let control = repository_in("hooked-control", &files, &inherited);
        let ran = starts(&log);
        assert!(
            !ran.is_empty() && ran.iter().all(|line| line == "planted-hook"),
            "{form}: the planted hook runs where the environment keeps its variables: {ran:?}"
        );
        let listed = tracked(&mut sources(&control.0)).expect("the control is listed");
        assert_eq!(
            names(&listed, ""),
            kept,
            "{form}: the control keeps the fixture's excludes file beside its hooks path"
        );
        fs::remove_file(&log).expect("the log is emptied");
    }
}

#[test]
fn the_isolated_environment_leaves_git_s_variables_out_and_gives_an_empty_template() {
    let mut inherited: Environ = Vec::new();
    for (name, value) in [
        ("PATH", "/usr/bin:/bin"),
        ("GIT_TEMPLATE_DIR", "/elsewhere/templates"),
        ("GIT_DIR", "/elsewhere/.git"),
        ("GITHUB_TOKEN", "kept"),
    ] {
        inherited.push((OsString::from(name), OsString::from(value)));
    }
    let isolated = isolated(inherited);
    let value = |name: &str| crate::environ::get(&isolated, name).cloned();
    assert_eq!(value("GIT_DIR"), None);
    assert_eq!(value("GIT_TEMPLATE_DIR"), Some(OsString::new()));
    assert_eq!(value("GITHUB_TOKEN"), Some(OsString::from("kept")));
    assert_eq!(value("PATH"), Some(OsString::from("/usr/bin:/bin")));
    let planted = repository("templated", &[("kept.rs", b"one\n")]);
    assert!(
        !planted.0.join(".git/hooks").exists(),
        "a repository of the fixture holds no template's hooks directory"
    );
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

fn logged(log: &Path) -> Vec<String> {
    let lines = starts(log);
    if !lines.is_empty() {
        fs::remove_file(log).expect("the log is emptied");
    }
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
    let resolved = answer(&scratch.0, &["rev-parse", "HEAD"]);
    let prefix = format!(
        "--no-replace-objects -c core.useReplaceRefs=false -C {}",
        scratch.0.display()
    );
    assert_eq!(
        logged(&log),
        [
            format!("{prefix} rev-parse --verify --quiet --end-of-options HEAD^{{commit}}"),
            format!("{prefix} ls-tree -z --full-tree {resolved} -- :(literal)ten"),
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
                "the size of file at HEAD is no decimal number: '5x\\n'",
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
            "*\"cat-file -t\"*) echo blob; exit 1;;",
            (Kind::Refused, "file at HEAD is no readable blob"),
        ),
        (
            "*\"cat-file blob\"*) exit 1;;",
            (Kind::Refused, "file at HEAD cannot be read"),
        ),
        (
            "*\"cat-file blob\"*) printf 'bytes and more\\n'; exit 0;;",
            (
                Kind::Fault,
                "file at HEAD holds 15 bytes where Git gave its size as 6",
            ),
        ),
        (
            "*\"cat-file blob\"*) printf 'byte'; exit 0;;",
            (
                Kind::Fault,
                "file at HEAD holds 4 bytes where Git gave its size as 6",
            ),
        ),
        (
            "*\"ls-tree\"*) printf '\\377\\n'; exit 0;;",
            (
                Kind::Fault,
                "the entry of file at HEAD is no one record of a full object id: '\u{fffd}\\n'",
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

#[test]
fn a_size_int_reads_is_compared_with_the_limit_and_one_it_refuses_is_a_fault() {
    let scratch = repository("show-sizes", &[("ten", b"0123456789")]);
    commit(&scratch.0, "Hold a file of ten bytes");
    let head = Text::from("HEAD");
    let ten = Text::from("ten");
    for (size, limit, expected) in [
        ("+10", 10, Ok(Some(b"0123456789".to_vec()))),
        ("1_0", 10, Ok(Some(b"0123456789".to_vec()))),
        (" 10 ", 10, Ok(Some(b"0123456789".to_vec()))),
        (
            "-5",
            10,
            Err((
                Kind::Fault,
                "the size of ten at HEAD is negative: '-5\\n'".to_owned(),
            )),
        ),
        (
            "+11",
            10,
            Err((Kind::Refused, "ten at HEAD exceeds 10 bytes".to_owned())),
        ),
        (
            "1__0",
            10,
            Err((
                Kind::Fault,
                "the size of ten at HEAD is no decimal number: '1__0\\n'".to_owned(),
            )),
        ),
        (
            "\u{a0}10",
            10,
            Err((
                Kind::Fault,
                "the size of ten at HEAD is no decimal number: '\\xa010\\n'".to_owned(),
            )),
        ),
    ] {
        let bin = Scratch::new("show-sizes-bin");
        let log = bin.0.join("git.log");
        let answers = format!("*\"cat-file -s\"*) echo '{size}'; exit 0;;");
        let reader = Sources::new(
            scratch.0.clone(),
            scratch.0.clone(),
            git_stand_in(&bin.0, &log, &answers),
        )
        .with_blob_limit(limit);
        let shown = git_show(&reader, &head, &ten);
        match expected {
            Ok(bytes) => assert_eq!(shown, Ok(bytes), "{size}"),
            Err(refusal) => assert_eq!(refused(shown), refusal, "{size}"),
        }
        let blob_read = logged(&log)
            .iter()
            .any(|start| start.contains("cat-file blob"));
        assert_eq!(
            blob_read,
            !size.starts_with("+11") && size != "1__0" && size != "-5" && size.is_ascii(),
            "{size}"
        );
    }
    assert_eq!(
        crate::python::int(&Value::String(Text::from("\u{a0}10"))),
        Ok(Integer::from(10_u64)),
        "a text with a no-break space ahead of its digits reads as ten where the reply's bytes are not held to ASCII"
    );
}

#[test]
fn a_text_git_cannot_be_given_is_a_fault_before_any_start() {
    let scratch = repository("show-surrogate", &[("file", b"bytes\n")]);
    commit(&scratch.0, "Hold one file");
    let bin = Scratch::new("show-surrogate-bin");
    let log = bin.0.join("git.log");
    let reader = Sources::new(
        scratch.0.clone(),
        scratch.0.clone(),
        git_stand_in(&bin.0, &log, ""),
    );
    let lone = Text::from_code_points([u32::from('a'), 0xd800]).expect("code points");
    assert_eq!(
        refused(git_show(&reader, &lone, &Text::from("file"))),
        (
            Kind::Fault,
            "the argument 'a\\ud800^{commit}' cannot be encoded for git".to_owned()
        )
    );
    for found in [
        refused(own_commit(&reader, &lone)),
        refused(held_show(&reader, &lone, &Text::from("file"))),
    ] {
        assert_eq!(
            found,
            (
                Kind::Fault,
                "the argument 'a\\ud800^{commit}' cannot be encoded for git".to_owned()
            )
        );
    }
    assert!(logged(&log).is_empty(), "no Git starts");
    assert_eq!(
        refused(git_show(&reader, &Text::from("HEAD"), &lone)),
        (
            Kind::Fault,
            "the argument 'HEAD:a\\ud800' cannot be encoded for git".to_owned()
        )
    );
    assert_eq!(logged(&log).len(), 1, "the commit check alone starts");
    assert_eq!(
        git_show(&reader, &Text::from("HEAD"), &Text::from("file")),
        Ok(Some(b"bytes\n".to_vec()))
    );
}

#[test]
fn a_variable_name_holding_an_equals_sign_starts_no_git_beside_a_value_that_holds_one() {
    let scratch = repository("show-names", &[("file", b"bytes\n")]);
    commit(&scratch.0, "Hold one file");
    let bin = Scratch::new("show-names-bin");
    let log = bin.0.join("git.log");
    let mut named = git_stand_in(&bin.0, &log, "");
    named.push(("CASE=NAME".into(), "1".into()));
    let mut illegal = Sources::new(scratch.0.clone(), scratch.0.clone(), named);
    let head = Text::from("HEAD");
    let file = Text::from("file");
    assert_eq!(
        refused(git_show(&illegal, &head, &file)),
        (
            Kind::Fault,
            "git: illegal environment variable name".to_owned()
        )
    );
    assert_eq!(
        refused(tracked(&mut illegal)),
        (
            Kind::Refused,
            "the tracked files cannot be listed: illegal environment variable name".to_owned()
        )
    );
    assert!(logged(&log).is_empty(), "no Git starts");
    let mut valued = git_stand_in(&bin.0, &log, "");
    valued.push(("CASE".into(), "NAME=1".into()));
    let mut legal = Sources::new(scratch.0.clone(), scratch.0.clone(), valued);
    assert_eq!(
        git_show(&legal, &head, &file),
        Ok(Some(b"bytes\n".to_vec()))
    );
    assert!(
        tracked(&mut legal)
            .expect("listed")
            .contains_key(&Text::new())
    );
    assert_eq!(logged(&log).len(), 6, "five reads and one listing start");
}

#[test]
fn a_failed_listing_gives_gits_code_and_its_stripped_standard_error_whole() {
    let scratch = repository("tracked-failed", &[("file", b"bytes\n")]);
    let bin = Scratch::new("tracked-failed-bin");
    let log = bin.0.join("git.log");
    let environ = git_stand_in(
        &bin.0,
        &log,
        "*\"ls-files\"*) printf '  fatal: \\377 broke  \\n\\n' >&2; exit 3;;",
    );
    let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), environ);
    assert_eq!(
        refused(tracked(&mut reader)),
        (
            Kind::Refused,
            "the tracked files cannot be listed: git ls-files exited 3: fatal: \u{fffd} broke"
                .to_owned()
        )
    );
    assert_eq!(
        logged(&log),
        [format!(
            "--no-replace-objects -c core.useReplaceRefs=false --no-optional-locks -C {} ls-files -z",
            scratch.0.display()
        )]
    );
}

/// A listing that reports an error is refused and not kept. Git can leave a directory it cannot
/// read out of its listing, write a line that opens with `error:` on its standard error and exit
/// 0. The stand-in prints a framed listing of one name with such a line behind a line of another
/// kind, and then with a line that opens with `fatal:`, at exit 0: `tracked` refuses each with
/// the line, and a second call on the same `Sources` starts Git again. A line that opens with
/// `warning:` beside the same listing passes, and that listing is kept. The `Sources` hold
/// `LC_ALL=de_DE.UTF-8`, and the stand-in records `C` as its own `LC_ALL`, the locale in which
/// Git writes the two words in English. That rejects a reader that keeps a listing whatever Git
/// reported, one that refuses any standard error, and a child started in the caller's locale.
#[test]
fn a_listing_that_reports_an_error_or_a_fatal_line_at_exit_0_is_refused_and_not_kept() {
    let scratch = repository("tracked-reported", &[("file", b"bytes\n")]);
    let bin = Scratch::new("tracked-reported-bin");
    let (log, seen) = (bin.0.join("git.log"), bin.0.join("seen"));
    let reading = |line: &str| {
        let answers = format!(
            "*\"ls-files\"*) printf '%s\\n' \"${{LC_ALL-unset}}\" > {}; printf 'one.py\\000'; \
             printf '%s\\n' 'hint: a line of another kind' '{line}' >&2; exit 0;;",
            shell_word(&seen)
        );
        let mut environ = git_stand_in(&bin.0, &log, &answers);
        crate::environ::set(&mut environ, "LC_ALL", "de_DE.UTF-8".into());
        Sources::new(scratch.0.clone(), scratch.0.clone(), environ)
    };
    for line in [
        "error: unable to read tree 1234",
        "fatal: unable to read tree 1234",
    ] {
        let mut reader = reading(line);
        for _ in 0..2 {
            assert_eq!(
                refused(tracked(&mut reader)),
                (
                    Kind::Refused,
                    format!("the tracked files cannot be listed: git ls-files exited 0: {line}")
                )
            );
            assert_eq!(starts(&seen), ["C"], "{line}");
        }
        assert_eq!(
            logged(&log).len(),
            2,
            "{line}: the refused listing is not kept, so the second call starts Git again"
        );
    }
    let mut reader = reading("warning: a line that reports no error");
    let listed = tracked(&mut reader).expect("a warning beside the listing passes");
    assert_eq!(names(&listed, ""), BTreeSet::from([Text::from("one.py")]));
    assert_eq!(tracked(&mut reader).expect("the listing is kept"), listed);
    assert_eq!(
        logged(&log).len(),
        1,
        "the kept listing starts no second Git"
    );
}

#[test]
fn a_listing_whose_git_does_not_exit_is_refused_at_the_limit_of_its_sources() {
    let scratch = repository("tracked-limit", &[("file", b"bytes\n")]);
    let bin = Scratch::new("tracked-limit-bin");
    let log = bin.0.join("git.log");
    let held = git_stand_in(&bin.0, &log, "*\"ls-files\"*) exec /usr/bin/sleep 30;;");
    let limit = Duration::from_millis(300);
    let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), held).with_limit(limit);
    let started = std::time::Instant::now();
    let found = refused(tracked(&mut reader));
    let took = started.elapsed();
    assert_eq!(
        found,
        (
            Kind::Refused,
            "the tracked files cannot be listed: git ls-files timed out after 0.3 seconds"
                .to_owned()
        )
    );
    assert!(took >= limit, "{took:?}");
    let exiting = git_stand_in(&bin.0, &log, "");
    let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), exiting.clone())
        .with_limit(Duration::ZERO);
    assert_eq!(
        refused(tracked(&mut reader)),
        (
            Kind::Refused,
            "the tracked files cannot be listed: git ls-files timed out after 0 seconds".to_owned()
        ),
        "a limit of zero refuses a Git that exits, so the runner counts the limit of its sources"
    );
    let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), exiting);
    let listed = tracked(&mut reader).expect("a Git that exits is listed");
    assert_eq!(names(&listed, ""), BTreeSet::from([Text::from("file")]));
}

const ROLE: &str = "KESTRIKE_LISTING_ROLE";
const STARTED: &str = "KESTRIKE_LISTING_STARTED";

fn told<T>(read: Result<T, Refusal>, shown: impl FnOnce(T) -> String) -> String {
    match read {
        Ok(value) => shown(value),
        Err(refusal) => format!("{:?}: {}", refusal.kind(), refusal.sentence()),
    }
}

fn listing(listed: Result<Arc<Tracked>, Refusal>) -> String {
    told(listed, |listed| {
        names(&listed, "")
            .iter()
            .map(Text::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// In the mode `searched` the role lists under its own process's environment, so the child's `PATH`
/// is the process's, and then lists again from a working directory that denies search. In the modes
/// `ignored` and `default` the role runs all three Git reads. In `ignored` mode, `SIGCHLD` is
/// ignored for all three. A mode that ends in `-searched` sets the disposition its first word names
/// and gives the reads one more `PATH` entry, an empty directory, ahead of the role's own, so the
/// child's `PATH` differs from the process's.
#[test]
fn role_of_the_listing_cases() {
    if started_again(STARTED).is_none() {
        return;
    }
    let top = PathBuf::from(std::env::var_os(ROLE).expect("the role is given a directory"));
    let mode = fs::read_to_string(top.join("mode")).expect("the mode is read");
    if mode != "searched" {
        return reads_under(&top, &mode);
    }
    let listed = || {
        let own: Environ = std::env::vars_os().collect();
        listing(tracked(&mut Sources::new(
            top.join("root"),
            top.join("root"),
            own,
        )))
    };
    fs::write(top.join("searched"), listed()).expect("the first result is written");
    let closed = top.join("closed");
    std::env::set_current_dir(&closed).expect("the role enters the directory");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let inherited = listed();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("the mode is restored");
    fs::write(top.join("inherited"), inherited).expect("the second result is written");
}

fn reads_under(top: &Path, mode: &str) {
    let disposition = mode.strip_suffix("-searched").unwrap_or(mode);
    if disposition == "ignored" {
        // SAFETY: This process runs the role alone, and `SIG_IGN` is a valid signal disposition.
        let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        assert_ne!(previous, libc::SIG_ERR);
    }
    if disposition == "nocldwait" {
        // SAFETY: This process runs the role alone, and all-zero bytes are a valid `sigaction`
        // whose action is the default.
        let set = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_flags = libc::SA_NOCLDWAIT;
            libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
        };
        assert_eq!(set, 0, "sigaction: {}", std::io::Error::last_os_error());
    }
    let mut reader = sources(&top.join("root"));
    if mode != disposition {
        let empty = top.join("empty");
        fs::create_dir(&empty).expect("the directory is made");
        let mut searched = environ();
        let own = crate::environ::get(&searched, "PATH").expect("the role holds PATH");
        let entries = [empty].into_iter().chain(std::env::split_paths(own));
        let path = std::env::join_paths(entries).expect("the entries join");
        crate::environ::set(&mut searched, "PATH", path);
        reader = Sources::new(top.join("root"), top.join("root"), searched);
    }
    let head = Text::from("HEAD");
    let show = told(git_show(&reader, &head, &Text::from("file")), |bytes| {
        format!("{bytes:?}")
    });
    let log = told(prior_log(&reader, &head), |log| {
        format!("{}", log.is_some())
    });
    let lines = [
        format!("show: {show}"),
        format!("log: {log}"),
        format!("listing: {}", listing(tracked(&mut reader))),
    ];
    fs::write(top.join("result"), lines.join("\n")).expect("the result is written");
}

fn in_role(bench: &Path, mode: &str, path: Option<OsString>) {
    fs::write(bench.join("mode"), mode).expect("the mode is written");
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    command
        .args([
            "--exact",
            "measurement_frame::repository::tests::role_of_the_listing_cases",
            "--test-threads=1",
        ])
        .env(ROLE, bench);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let start = Start::of(&mut command, STARTED);
    let output = command.output().expect("the role starts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    start.expect_taken();
}

/// The role's `PATH` holds an executable `git` whose interpreter line names no file ahead of a
/// stand-in that writes its working directory to `places` and one record to its output. The
/// shared start tries each candidate of the role's `PATH` by one start of the standard library:
/// the start of the executable with the missing interpreter fails with `ENOENT`, the search
/// passes on, and the stand-in starts.
#[test]
fn the_listing_starts_git_by_the_caller_s_own_search_and_in_the_inherited_directory() {
    let bench = Scratch::new("tracked-role");
    let made = |name: &str| {
        let made = bench.0.join(name);
        fs::create_dir(&made).expect("a directory of the case is made");
        made
    };
    let (broken, working) = (made("broken"), made("working"));
    made("root");
    let closed = made("closed");
    let unmade = Path::new("/kestrike-unmade/interpreter");
    assert!(!unmade.exists(), "{} names no file", unmade.display());
    script(&broken.join("git"), &format!("#!{}\n", unmade.display()));
    let places = bench.0.join("places");
    script(
        &working.join("git"),
        &format!(
            "#!/bin/sh\n/usr/bin/pwd -P >> {}\nprintf 'from-the-second-entry.rs\\000'\n",
            shell_word(&places)
        ),
    );
    let host = std::env::var_os("PATH").unwrap_or_default();
    let entries = [broken, working]
        .into_iter()
        .chain(std::env::split_paths(&host));
    let path = std::env::join_paths(entries).expect("the entries join");
    in_role(&bench.0, "searched", Some(path));
    for result in ["searched", "inherited"] {
        assert_eq!(
            fs::read_to_string(bench.0.join(result)).expect("the role wrote its result"),
            "from-the-second-entry.rs",
            "{result}"
        );
    }
    let here = std::env::current_dir()
        .and_then(|here| here.canonicalize())
        .expect("the test process has a directory");
    assert_ne!(here, closed, "the role starts in another directory");
    assert_eq!(
        starts(&places),
        [here.display().to_string(), closed.display().to_string()],
        "Git ran in the role's directory at each listing"
    );
}

#[test]
fn the_git_reads_under_an_ignored_sigchld_fault_beside_the_default_that_reads() {
    let unwaited = "Fault: git: No child processes (os error 10)";
    let unstarted = |reason: &str| format!("listing: Fault: `git` is not started: {reason}");
    for (mode, expected) in [
        (
            "ignored-searched",
            [
                format!("show: {unwaited}"),
                format!("log: {unwaited}"),
                unstarted(crate::process::SIGCHLD_IGNORED),
            ],
        ),
        (
            "nocldwait-searched",
            [
                format!("show: {unwaited}"),
                format!("log: {unwaited}"),
                unstarted(crate::process::SIGCHLD_NOCLDWAIT),
            ],
        ),
        (
            "ignored",
            [
                format!("show: {unwaited}"),
                format!("log: {unwaited}"),
                unstarted(crate::process::SIGCHLD_IGNORED),
            ],
        ),
        (
            "nocldwait",
            [
                format!("show: {unwaited}"),
                format!("log: {unwaited}"),
                unstarted(crate::process::SIGCHLD_NOCLDWAIT),
            ],
        ),
        (
            "default",
            [
                "show: Some([98, 121, 116, 101, 115, 10])".to_owned(),
                "log: true".to_owned(),
                "listing: file".to_owned(),
            ],
        ),
    ] {
        let bench = Scratch::new("reads-role");
        let root = bench.0.join("root");
        fs::create_dir(&root).expect("the root is made");
        written(&root, "file", b"bytes\n");
        written(
            &root,
            "verification/measurement/revisions.json",
            &committed_log(),
        );
        crate::measurement_frame::tracked_tree::tracked_tree(&root);
        commit(&root, "Hold one file and the log");
        in_role(&bench.0, mode, None);
        assert_eq!(
            fs::read_to_string(bench.0.join("result")).expect("the role wrote its result"),
            expected.join("\n"),
            "{mode}"
        );
    }
}

#[test]
fn the_listing_role_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        "role_of_the_listing_cases",
        STARTED,
        &[ROLE],
        &|directory| {
            fs::write(directory.join("mode"), "default").expect("the mode is written");
            fs::create_dir(directory.join("root")).expect("the root is made");
        },
        "the mode is read",
    );
    for (name, claims) in [
        (
            "the_listing_starts_git_by_the_caller_s_own_search_and_in_the_inherited_directory",
            1,
        ),
        (
            "the_git_reads_under_an_ignored_sigchld_fault_beside_the_default_that_reads",
            5,
        ),
    ] {
        crate::restart::runs_its_own_rows(module_path!(), name, STARTED, &[ROLE], claims);
    }
}

/// GNU `cat` names itself in its messages by the name it was started under and refuses Git's first
/// option with exit 1.
#[test]
fn the_listing_s_git_keeps_its_own_name_where_the_caller_s_search_selects_its_path() {
    let scratch = repository("tracked-name", &[("file", b"bytes\n")]);
    let bin = Scratch::new("tracked-name-bin");
    let named = bin.0.join("git");
    std::os::unix::fs::symlink("/usr/bin/cat", &named).expect("the stand-in is linked");
    let by_path = Command::new(&named)
        .arg("--no-optional-locks")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the stand-in starts");
    let whole = format!("{}: ", named.display());
    assert!(
        by_path.status.code() == Some(1) && by_path.stderr.starts_with(whole.as_bytes()),
        "started by its path, the stand-in names that path: {}",
        String::from_utf8_lossy(&by_path.stderr)
    );
    let mut environ = environ();
    let host = crate::environ::get(&environ, "PATH")
        .cloned()
        .unwrap_or_default();
    let entries = std::iter::once(bin.0.clone()).chain(std::env::split_paths(&host));
    let path = std::env::join_paths(entries).expect("the entries join");
    crate::environ::set(&mut environ, "PATH", path);
    let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), environ);
    let (kind, sentence) = refused(tracked(&mut reader));
    assert_eq!(kind, Kind::Refused);
    assert!(
        sentence.starts_with("the tracked files cannot be listed: git ls-files exited 1: git: "),
        "{sentence}"
    );
}

/// The stand-in closes both streams and sleeps so the wait loop checks its status. The case sends
/// SIGSTOP and then SIGKILL to a Git the runner leaves running. If the runner's SIGKILL reaches
/// Git first, the case observes its end in place of a stop.
#[test]
fn a_listing_whose_look_fails_is_a_fault_with_its_git_killed_and_reaped_beside_echild() {
    use crate::measurement_frame::child::tests::{Looking, status_of, stopped_then_killed};
    let scratch = repository("tracked-look", &[("file", b"bytes\n")]);
    for (number, text) in [
        (libc::EPERM, "Operation not permitted (os error 1)"),
        (libc::ECHILD, "No child processes (os error 10)"),
    ] {
        let bin = Scratch::new("tracked-look-bin");
        let log = bin.0.join("git.log");
        let answers = "*\"ls-files\"*) exec >/dev/null 2>/dev/null; exec /usr/bin/sleep 60;;";
        let environ = git_stand_in(&bin.0, &log, answers);
        let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), environ);
        let (looking, seen) = Looking::failing(number);
        let started = std::time::Instant::now();
        let found = tracked(&mut reader);
        let took = started.elapsed();
        drop(looking);
        let child = seen.get().expect("the runner looked at its Git");
        let left = status_of(child);
        let ended = left.map(|_| stopped_then_killed(child));
        assert_eq!(
            refused(found),
            (
                Kind::Fault,
                format!("`git`: it cannot be waited for: {text}")
            )
        );
        if number == libc::ECHILD {
            assert_eq!(left, Some(false), "the listing's Git runs on");
            assert_eq!(
                ended,
                Some((true, Some(libc::SIGKILL))),
                "Git stopped at the case's SIGSTOP, so the runner sent it no SIGKILL"
            );
        } else {
            assert_eq!(left, None, "the listing's Git was reaped");
            assert!(
                took < Duration::from_secs(30),
                "the kill ended Git ahead of its 60 seconds: {took:?}"
            );
        }
    }
}

/// The case of a listing's failed look passes in a test process that ignores `SIGTERM` and in one
/// that blocks it: the case sends its stand-in SIGSTOP and SIGKILL alone.
#[test]
fn the_case_of_a_listing_s_failed_look_passes_under_an_ignored_and_under_a_blocked_sigterm() {
    let name = "a_listing_whose_look_fails_is_a_fault_with_its_git_killed_and_reaped_beside_echild";
    for option in ["--ignore-signal=TERM", "--block-signal=TERM"] {
        crate::restart::passes_under(module_path!(), name, &[option]);
    }
}

#[test]
fn the_listing_s_git_starts_in_the_caller_s_directory_with_no_input_and_replace_objects_off() {
    let scratch = repository("tracked-start", &[("file", b"bytes\n")]);
    let bin = Scratch::new("tracked-start-bin");
    let (log, seen) = (bin.0.join("git.log"), bin.0.join("seen"));
    let shown = shell_word(&seen);
    let answers = format!(
        "*\"ls-files\"*) printf '%s\\n' \"${{GIT_NO_REPLACE_OBJECTS-unset}}\" > {shown}; /usr/bin/pwd -P >> {shown}; /usr/bin/readlink /proc/$$/fd/0 >> {shown}; printf 'one.py\\000'; exit 0;;"
    );
    let mut environ = git_stand_in(&bin.0, &log, &answers);
    crate::environ::set(&mut environ, "GIT_NO_REPLACE_OBJECTS", "0".into());
    let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), environ);
    let listed = tracked(&mut reader).expect("the stand-in's listing is read");
    assert_eq!(names(&listed, ""), BTreeSet::from([Text::from("one.py")]));
    let here = std::env::current_dir()
        .and_then(|here| here.canonicalize())
        .expect("the test process has a directory");
    assert_eq!(
        starts(&seen),
        [
            "1".to_owned(),
            here.display().to_string(),
            "/dev/null".to_owned()
        ]
    );
}

#[test]
fn a_listing_that_leaves_the_framing_of_its_records_is_refused() {
    let scratch = repository("tracked-framing", &[("file", b"bytes\n")]);
    let bin = Scratch::new("tracked-framing-bin");
    let log = bin.0.join("git.log");
    let listing = |written: &str| {
        let answers = format!("*\"ls-files\"*) printf '{written}'; exit 0;;");
        let environ = git_stand_in(&bin.0, &log, &answers);
        tracked(&mut Sources::new(
            scratch.0.clone(),
            scratch.0.clone(),
            environ,
        ))
    };
    for (written, reason) in [
        ("one.py", "git ls-files ended its last record with no NUL"),
        (
            "one.py\\000src/two.py",
            "git ls-files ended its last record with no NUL",
        ),
        (
            "/one.py\\000",
            "git ls-files listed a record that starts with `/`",
        ),
        (
            "one.py\\000/src/two.py\\000",
            "git ls-files listed a record that starts with `/`",
        ),
    ] {
        assert_eq!(
            refused(listing(written)),
            (
                Kind::Refused,
                format!("the tracked files cannot be listed: {reason}")
            ),
            "{written}"
        );
    }
    let listed = listing("one.py\\000src/two.py\\000").expect("framed records are listed");
    assert_eq!(names(&listed, ""), BTreeSet::from([Text::from("one.py")]));
    assert_eq!(
        names(&listed, "src"),
        BTreeSet::from([Text::from("two.py")])
    );
    assert_eq!(listing(""), Ok(Arc::new(Tracked::new())));
}

#[test]
fn a_fresh_value_holds_the_defaults_and_a_setting_drops_the_kept_listing() {
    let scratch = repository("defaults", &[("kept.rs", b"")]);
    let mut reader = sources(&scratch.0);
    assert_eq!(reader.cargo(), OsStr::new("cargo"));
    assert_eq!(reader.limit(), Duration::from_secs(600));
    assert_eq!(reader.blob_limit(), READ_LIMIT);
    assert_eq!(reader.root(), scratch.0.as_path());
    assert_eq!(reader.build(), scratch.0.as_path());
    let first = tracked(&mut reader).expect("listed");
    written(&scratch.0, "added.rs", b"");
    git(&scratch.0, &["add", "added.rs"]);
    assert_eq!(tracked(&mut reader).expect("kept"), first);
    for reset in [
        |sources: Sources| sources.with_limit(Duration::from_secs(600)),
        |sources: Sources| sources.with_blob_limit(READ_LIMIT),
        |sources: Sources| sources.with_cargo("cargo".into()),
    ] {
        let mut again = reset(sources(&scratch.0));
        tracked(&mut again).expect("listed");
        written(&scratch.0, "later.rs", b"");
        git(&scratch.0, &["add", "later.rs"]);
        let mut again = reset(again);
        let listed = tracked(&mut again).expect("listed again");
        assert!(names(&listed, "").contains(&Text::from("later.rs")));
        git(&scratch.0, &["rm", "--cached", "--quiet", "later.rs"]);
    }
}

/// A scratch repository of two commits in a row, the second of which holds the committed revision
/// log at its path, with an annotated tag of the second commit. Each id is the one Git gives.
struct Tagged {
    scratch: Scratch,
    first: String,
    second: String,
    tag: String,
}

impl Tagged {
    /// The tag is named `tagged`.
    fn new(label: &str) -> Self {
        let scratch = repository(label, &[("file", b"one\n")]);
        let root = &scratch.0;
        let first = commit(root, "Hold one file");
        written(
            root,
            "verification/measurement/revisions.json",
            &committed_log(),
        );
        let second = commit(root, "Hold the committed log");
        let tag = annotated(root, "tagged", &second, &second);
        Self {
            scratch,
            first,
            second,
            tag,
        }
    }

    /// `watched` reads the repository through a Git that logs each start to the returned path and
    /// answers as `answers` say, a start that no answer names as Git does.
    fn watched(&self, bin: &Scratch, answers: &str) -> (Sources, PathBuf) {
        let log = bin.0.join("git.log");
        let environ = git_stand_in(&bin.0, &log, answers);
        let root = self.scratch.0.clone();
        (Sources::new(root.clone(), root, environ), log)
    }

    /// The common arguments of each start, ahead of the command's own.
    fn prefix(&self) -> String {
        format!(
            "--no-replace-objects -c core.useReplaceRefs=false -C {}",
            self.scratch.0.display()
        )
    }

    /// The one start of the lookup that resolves `name` to a commit.
    fn lookup(&self, name: &str) -> String {
        format!(
            "{} rev-parse --verify --quiet --end-of-options {name}^{{commit}}",
            self.prefix()
        )
    }

    /// The sentence of an id that Git resolves to the second commit.
    fn peeled(&self, id: &str) -> String {
        format!(
            "revision '{id}' is the id of no commit: it resolves to commit {}",
            self.second
        )
    }
}

/// `own_commit` passes an id that Git resolves to itself as a commit, and makes one lookup a
/// probe. Both commits of the repository pass. An annotated tag of the second commit, a second
/// tag of it and a tag of the tag each resolve to that commit and are refused with the sentence
/// that names it, which rejects a check of the id's spelling alone and a check that takes any id
/// Git peels to a commit. A unique abbreviation of the second commit is refused the same way. A
/// tree's id, a blob's id and an id of no object are refused as naming no commit. So is the second
/// commit's id behind a `^`, which Git prints back as it was given: a reply that is no full object
/// id names no commit, which rejects a comparison of the bytes alone. An empty id is refused with
/// no start.
#[test]
fn own_commit_passes_a_commit_s_own_id_alone_with_one_lookup_a_probe() {
    let ids = Tagged::new("own-commit");
    let root = &ids.scratch.0;
    let twin = annotated(root, "twin", &ids.second, &ids.second);
    let nested = annotated(root, "nested", &ids.tag, &ids.second);
    assert_ne!(ids.tag, twin);
    let bin = Scratch::new("own-commit-bin");
    let (reader, log) = ids.watched(&bin, "");
    for id in [&ids.first, &ids.second] {
        assert_eq!(own_commit(&reader, &Text::from(id.as_str())), Ok(()));
        assert_eq!(logged(&log), [ids.lookup(id)]);
    }
    let short = &ids.second[..12];
    assert_eq!(
        answer(root, &["rev-parse", short]),
        ids.second,
        "the abbreviation names the second commit alone"
    );
    for id in [ids.tag.as_str(), &twin, &nested, short] {
        assert_eq!(
            refused(own_commit(&reader, &Text::from(id))),
            (Kind::Refused, ids.peeled(id))
        );
        assert_eq!(logged(&log), [ids.lookup(id)]);
    }
    let tree = answer(root, &["rev-parse", &format!("{}^{{tree}}", ids.second)]);
    let blob = answer(root, &["rev-parse", &format!("{}:file", ids.second)]);
    let absent = "f".repeat(40);
    let missing = output(root, &environ(), &["cat-file", "-e", &absent]);
    assert!(!missing.status.success(), "no object has the id {absent}");
    let negated = format!("^{}", ids.second);
    assert_eq!(
        answer(root, &["rev-parse", &format!("{negated}^{{commit}}")]),
        negated,
        "Git prints the id behind a caret back"
    );
    for id in [&tree, &blob, &absent, &negated] {
        assert_eq!(
            refused(own_commit(&reader, &Text::from(id.as_str()))),
            (
                Kind::Refused,
                format!("revision '{id}' names no commit of this repository")
            )
        );
        assert_eq!(logged(&log), [ids.lookup(id)]);
    }
    assert_eq!(
        refused(own_commit(&reader, &Text::new())),
        (
            Kind::Refused,
            "revision '' names no commit of this repository".to_owned()
        )
    );
    assert_eq!(logged(&log), Vec::<String>::new());
}

/// `held_show` reads a blob only at a commit's own id, while the read of `check`'s base keeps its
/// names. At the second commit `held_show` starts the five reads of `git_show`, with the one
/// lookup of the commit, and two for a path the commit lacks; at the id of an annotated tag of
/// that commit it refuses behind one start and reads no blob. `HEAD` is a third commit, which
/// holds another log: `git_show` and `prior_log` read the second commit's log at the tag's id, at
/// the tag's name and at a branch, and the other log at `HEAD`, each with five starts. That
/// rejects a comparison placed in `git_show`, which would refuse a base named by a tag's id, and a
/// read that takes `HEAD` for every name.
#[test]
fn held_show_reads_at_a_commit_s_own_id_alone_and_the_base_log_at_every_name() {
    let ids = Tagged::new("held-show");
    let root = &ids.scratch.0;
    git(root, &["branch", "side", &ids.second]);
    let other = br#"{"frame": [], "statistics": [], "policy": []}"#;
    written(root, "verification/measurement/revisions.json", other);
    let third = commit(root, "Hold another log");
    assert_ne!(third, ids.second);
    let bin = Scratch::new("held-show-bin");
    let (reader, log) = ids.watched(&bin, "");
    let path = Text::from("verification/measurement/revisions.json");
    let second = Text::from(ids.second.as_str());
    assert_eq!(
        held_show(&reader, &second, &path),
        Ok(Some(committed_log()))
    );
    let blob = answer(root, &["rev-parse", &format!("{second}:{path}")]);
    let prefix = ids.prefix();
    assert_eq!(
        logged(&log),
        [
            ids.lookup(&ids.second),
            format!("{prefix} ls-tree -z --full-tree {second} -- :(literal){path}"),
            format!("{prefix} cat-file -t {blob}"),
            format!("{prefix} cat-file -s {blob}"),
            format!("{prefix} cat-file blob {blob}"),
        ]
    );
    let lacking = Text::from("absent.json");
    assert_eq!(held_show(&reader, &second, &lacking), Ok(None));
    assert_eq!(
        logged(&log),
        [
            ids.lookup(&ids.second),
            format!("{prefix} ls-tree -z --full-tree {second} -- :(literal){lacking}"),
        ]
    );
    assert_eq!(
        refused(held_show(&reader, &Text::from(ids.tag.as_str()), &path)),
        (Kind::Refused, ids.peeled(&ids.tag))
    );
    assert_eq!(logged(&log), [ids.lookup(&ids.tag)]);
    let other_log =
        hit_gate::parse(other, &Text::from("revision log")).expect("the other log parses");
    assert_ne!(other_log, parsed_log());
    for (base, bytes, parsed) in [
        (ids.tag.as_str(), committed_log(), parsed_log()),
        ("tagged", committed_log(), parsed_log()),
        ("side", committed_log(), parsed_log()),
        ("HEAD", other.to_vec(), other_log.clone()),
    ] {
        let name = Text::from(base);
        assert_eq!(git_show(&reader, &name, &path), Ok(Some(bytes)), "{base}");
        assert_eq!(logged(&log).len(), 5, "{base}");
        assert_eq!(prior_log(&reader, &name), Ok(Some(parsed)), "{base}");
        assert_eq!(logged(&log).len(), 5, "{base}");
    }
}

/// `git_show` reads the path of the commit its first lookup resolved. The stand-in answers the
/// lookup of the branch as Git does and then, ahead of the second start, moves the branch to the
/// first commit, which holds no log: `git_show` still reads the second commit's log, and its
/// second start names that commit's id. In a second run the stand-in deletes the branch behind the
/// first lookup, and `prior_log` still reads the log. That rejects a path looked up through the
/// name again, which reads a base with no log in both runs and lets `check --base` skip its
/// comparison.
#[test]
fn git_show_reads_the_path_of_the_commit_it_first_resolved() {
    let ids = Tagged::new("moved-base");
    let root = &ids.scratch.0;
    let path = Text::from("verification/measurement/revisions.json");
    let side = Text::from("side");
    let real = shell_word(real_git());
    let at = shell_word(root);
    let behind = |then: &str| {
        format!(
            "*\"side^{{commit}}\") {real} \"$@\"; status=$?; {real} -C {at} {then}; exit $status;;"
        )
    };
    git(root, &["branch", "side", &ids.second]);
    let bin = Scratch::new("moved-base-bin");
    let moved = behind(&format!("update-ref refs/heads/side {}", ids.first));
    let (reader, log) = ids.watched(&bin, &moved);
    assert_eq!(git_show(&reader, &side, &path), Ok(Some(committed_log())));
    assert_eq!(
        answer(root, &["rev-parse", "side"]),
        ids.first,
        "the stand-in moved the branch behind the first lookup"
    );
    let starts = logged(&log);
    assert_eq!(
        starts[..2],
        [
            ids.lookup("side"),
            format!(
                "{} ls-tree -z --full-tree {} -- :(literal){path}",
                ids.prefix(),
                ids.second
            ),
        ]
    );
    git(root, &["branch", "--force", "side", &ids.second]);
    let bin = Scratch::new("gone-base-bin");
    let gone = behind("update-ref -d refs/heads/side");
    let (reader, _) = ids.watched(&bin, &gone);
    assert_eq!(prior_log(&reader, &side), Ok(Some(parsed_log())));
    let listed = answer(root, &["for-each-ref", "refs/heads/side"]);
    assert_eq!(listed, "", "the stand-in deleted the branch");
}

/// A lookup reads Git's answer and not its failure: exit 0 is an answer, exit 1 the negative
/// answer, and any other end a fault that carries Git's status and its standard error. The
/// listing of a path's entry has one answer, exit 0. At the commit lookup and at the listing in
/// turn, the stand-in ends with 128 and is ended by a signal: `git_show`, `prior_log`,
/// `own_commit` and `held_show` each return that fault. With exit 1 at the commit lookup each
/// read refuses the revision as naming no commit. With exit 1 at the listing the blob reads
/// return the fault, and an empty listing at exit 0 is the path the commit lacks, `Ok(None)`.
/// That rejects a reader that takes every failed end as a commit or a path that is absent, under
/// which a failing Git writes a reason into a receipt and lets `check --base` skip its comparison.
#[test]
fn a_lookup_reads_git_s_answer_and_any_other_end_is_a_fault() {
    let ids = Tagged::new("failed-lookup");
    let path = Text::from("verification/measurement/revisions.json");
    let second = Text::from(ids.second.as_str());
    let named = format!("{second}^{{commit}}");
    let at_path = format!("{second}:{path}");
    let ends = [
        ("echo broken >&2; exit 128", "128: broken"),
        ("kill -KILL $$", "-9: "),
    ];
    for (end, status) in ends {
        let bin = Scratch::new("failed-commit-bin");
        let (reader, _) = ids.watched(&bin, &format!("*\"^{{commit}}\") {end};;"));
        let fault = (
            Kind::Fault,
            format!("git rev-parse of '{named}' exited {status}"),
        );
        assert_eq!(refused(git_show(&reader, &second, &path)), fault, "{end}");
        assert_eq!(refused(prior_log(&reader, &second)), fault, "{end}");
        assert_eq!(refused(own_commit(&reader, &second)), fault, "{end}");
        assert_eq!(refused(held_show(&reader, &second, &path)), fault, "{end}");
        let bin = Scratch::new("failed-path-bin");
        let (reader, _) = ids.watched(&bin, &format!("*\"ls-tree\"*) {end};;"));
        let fault = (
            Kind::Fault,
            format!("git ls-tree of '{at_path}' exited {status}"),
        );
        assert_eq!(refused(git_show(&reader, &second, &path)), fault, "{end}");
        assert_eq!(refused(prior_log(&reader, &second)), fault, "{end}");
        assert_eq!(own_commit(&reader, &second), Ok(()), "{end}");
        assert_eq!(refused(held_show(&reader, &second, &path)), fault, "{end}");
    }
    let unnamed = (
        Kind::Refused,
        format!("revision '{second}' names no commit of this repository"),
    );
    let bin = Scratch::new("negative-commit-bin");
    let (reader, _) = ids.watched(&bin, "*\"^{commit}\") exit 1;;");
    assert_eq!(refused(git_show(&reader, &second, &path)), unnamed);
    assert_eq!(refused(prior_log(&reader, &second)), unnamed);
    assert_eq!(refused(own_commit(&reader, &second)), unnamed);
    assert_eq!(refused(held_show(&reader, &second, &path)), unnamed);
    let bin = Scratch::new("failed-listing-bin");
    let (reader, _) = ids.watched(&bin, "*\"ls-tree\"*) exit 1;;");
    let fault = (
        Kind::Fault,
        format!("git ls-tree of '{at_path}' exited 1: "),
    );
    assert_eq!(refused(git_show(&reader, &second, &path)), fault);
    assert_eq!(refused(prior_log(&reader, &second)), fault);
    assert_eq!(refused(held_show(&reader, &second, &path)), fault);
    let bin = Scratch::new("negative-path-bin");
    let (reader, _) = ids.watched(&bin, "*\"ls-tree\"*) exit 0;;");
    assert_eq!(git_show(&reader, &second, &path), Ok(None));
    assert_eq!(prior_log(&reader, &second), Ok(None));
    assert_eq!(held_show(&reader, &second, &path), Ok(None));
}

/// A base that names a path in a commit names no commit. The commit holds the files `notes` and
/// `notes^{commit}`: behind the colon Git reads `^{commit}` as part of the file's name, so its
/// lookup of `HEAD:notes^{commit}` prints the id of the second file's blob at exit 0, as the
/// fixture's own Git shows. `git_show`, `prior_log` and `own_commit` refuse `HEAD:notes` as naming
/// no commit, behind two starts: that lookup, and the commit of the id Git printed for it,
/// which is a blob's. Two names that hold a colon and name the commit read the log
/// behind those two starts: `HEAD` at a date with a time, and `HEAD` at a commit found by a
/// message that holds a colon. That rejects a reader that
/// takes the id Git prints for `<name>^{commit}` as the commit, under which `check --base` reads
/// a blob as its base and skips its comparison, and one that refuses every name with a colon.
#[test]
fn a_base_that_names_a_path_in_a_commit_names_no_commit() {
    let scratch = repository(
        "path-base",
        &[
            ("notes", b"notes\n"),
            ("notes^{commit}", b"other\n"),
            ("verification/measurement/revisions.json", &committed_log()),
        ],
    );
    let root = &scratch.0;
    let id = commit(root, "Hold: notes and the log");
    let other = fed(root, &["hash-object", "--stdin"], b"other\n");
    assert_eq!(
        answer(root, &["rev-parse", "--verify", "HEAD:notes^{commit}"]),
        other,
        "Git reads the peel behind the colon as part of the file's name"
    );
    let bin = Scratch::new("path-base-bin");
    let log = bin.0.join("git.log");
    let reader = Sources::new(root.clone(), root.clone(), git_stand_in(&bin.0, &log, ""));
    let prefix = format!(
        "--no-replace-objects -c core.useReplaceRefs=false -C {} rev-parse --verify --quiet \
         --end-of-options",
        root.display()
    );
    let path = Text::from("verification/measurement/revisions.json");
    let base = Text::from("HEAD:notes");
    let reads: [&dyn Fn() -> (Kind, String); 3] = [
        &|| refused(git_show(&reader, &base, &path)),
        &|| refused(prior_log(&reader, &base)),
        &|| refused(own_commit(&reader, &base)),
    ];
    for read in reads {
        assert_eq!(
            read(),
            (
                Kind::Refused,
                "revision 'HEAD:notes' names no commit of this repository".to_owned()
            )
        );
        assert_eq!(
            logged(&log),
            [
                format!("{prefix} HEAD:notes^{{commit}}"),
                format!("{prefix} {other}^{{commit}}"),
            ]
        );
    }
    for name in ["HEAD@{2000-01-01 00:00:00}", "HEAD^{/Hold: notes}"] {
        assert_eq!(
            prior_log(&reader, &Text::from(name)),
            Ok(Some(parsed_log())),
            "{name}"
        );
        let starts = logged(&log);
        assert_eq!(starts.len(), 6, "{name}: {starts:?}");
        assert_eq!(
            starts[..2],
            [
                format!("{prefix} {name}^{{commit}}"),
                format!("{prefix} {id}^{{commit}}")
            ],
            "{name}"
        );
    }
}

/// A base of the form `<revision>:<path>` names no commit, whatever stands at
/// `<path>^{commit}`. The first commit holds the log. The second adds the file `notes` and an
/// entry `notes^{commit}` of mode 160000 that names the first commit, which the store holds.
/// Behind a colon Git reads the peel as part of the path's name, so the fixture's own Git prints
/// the first commit for each of three names with `^{commit}` behind it: `HEAD:notes`; `:notes`,
/// which Git reads in the index; and `HEAD^{/Link: notes}:notes`, whose first colon stands
/// inside a brace and whose second stands outside every brace. `git_show`, `prior_log` and
/// `own_commit` refuse each as naming no commit, behind the two lookups: that one, and the
/// commit of the id Git printed. `HEAD^{/Link: notes}`, whose one colon stands inside the
/// brace, reads the log. That rejects a reader that takes the commit of the second lookup for a
/// name with a colon outside every brace, under which `check --base HEAD:notes` compares with
/// the first commit's log.
#[test]
fn a_base_that_names_a_path_names_no_commit_whatever_stands_at_the_path_with_the_peel() {
    let files: [(&str, &[u8]); 1] = [("verification/measurement/revisions.json", &committed_log())];
    let scratch = repository("linked-path-base", &files);
    let root = &scratch.0;
    let first = commit(root, "Hold the log");
    written(root, "notes", b"notes\n");
    git(root, &["add", "notes"]);
    let entry = format!("160000,{first},notes^{{commit}}");
    git(root, &["update-index", "--add", "--cacheinfo", &entry]);
    let identity = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
    let made = ["commit", "--quiet", "--no-verify", "-m", "Link: notes"];
    git(root, &[&identity[..], &made[..]].concat());
    let names = ["HEAD:notes", ":notes", "HEAD^{/Link: notes}:notes"];
    for name in names {
        assert_eq!(
            answer(
                root,
                &["rev-parse", "--verify", &format!("{name}^{{commit}}")]
            ),
            first,
            "Git reads the peel behind the colon as part of the path's name: {name}"
        );
    }
    let bin = Scratch::new("linked-path-base-bin");
    let log = bin.0.join("git.log");
    let reader = Sources::new(root.clone(), root.clone(), git_stand_in(&bin.0, &log, ""));
    let prefix = format!(
        "--no-replace-objects -c core.useReplaceRefs=false -C {} rev-parse --verify --quiet \
         --end-of-options",
        root.display()
    );
    let path = Text::from("verification/measurement/revisions.json");
    for name in names {
        let base = Text::from(name);
        let reads: [&dyn Fn() -> String; 3] = [
            &|| told(git_show(&reader, &base, &path), |_| "a blob".to_owned()),
            &|| told(prior_log(&reader, &base), |_| "a log".to_owned()),
            &|| told(own_commit(&reader, &base), |()| "a pass".to_owned()),
        ];
        for read in reads {
            assert_eq!(
                read(),
                format!("Refused: revision '{name}' names no commit of this repository"),
                "{name}"
            );
            assert_eq!(
                logged(&log),
                [
                    format!("{prefix} {name}^{{commit}}"),
                    format!("{prefix} {first}^{{commit}}"),
                ],
                "{name}"
            );
        }
    }
    assert_eq!(
        prior_log(&reader, &Text::from("HEAD^{/Link: notes}")),
        Ok(Some(parsed_log()))
    );
}

/// A commit that Git finds by its message through `:/<text>`, and the commit that a submodule's
/// entry names, are no commit to a read. The first commit holds the log; the second holds an
/// entry `sub` of mode 160000 that names the first, which the store holds. The fixture's own Git
/// prints the first commit for `:/Hold one`, for `HEAD:sub` and for `:sub`, and ends the lookup
/// of each with `^{commit}` behind it with exit 1 and no word: behind a colon it reads the peel
/// as part of the searched text and of the path's name. `git_show`, `prior_log` and `own_commit`
/// refuse each name as naming no commit, `:/Hold one` with no start of Git and the two names of
/// the entry behind that one lookup. `HEAD^{/Hold one}`, which Git resolves with the peel behind
/// it, reads the log. That rejects a reader that resolves a name with a colon by itself and
/// then takes the commit of the id Git printed, under which each of the three reads the first
/// commit's log, and one that starts Git for a name that opens with `:/`.
#[test]
fn a_commit_found_by_a_message_or_named_by_a_submodule_s_entry_names_no_commit() {
    let files: [(&str, &[u8]); 2] = [
        ("file", b"one\n"),
        ("verification/measurement/revisions.json", &committed_log()),
    ];
    let scratch = repository("unpeeled-name", &files);
    let root = &scratch.0;
    let first = commit(root, "Hold one file and the log");
    let entry = format!("160000,{first},sub");
    git(root, &["update-index", "--add", "--cacheinfo", &entry]);
    let identity = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
    let made = [
        "commit",
        "--quiet",
        "--no-verify",
        "-m",
        "Name a commit by an entry",
    ];
    git(root, &[&identity[..], &made[..]].concat());
    let asked = |name: &str| {
        let lookup = ["rev-parse", "--verify", "--quiet", "--end-of-options", name];
        output(root, &environ(), &lookup)
    };
    for name in [":/Hold one", "HEAD:sub", ":sub"] {
        let alone = asked(name);
        assert!(
            alone.status.code() == Some(0)
                && String::from_utf8_lossy(&alone.stdout).trim() == first
                && alone.stderr.is_empty(),
            "Git resolves {name} to the first commit: {alone:?}"
        );
        let peeled = asked(&format!("{name}^{{commit}}"));
        assert!(
            peeled.status.code() == Some(1) && peeled.stdout.is_empty() && peeled.stderr.is_empty(),
            "Git ends the lookup of {name} with the peel behind it with exit 1: {peeled:?}"
        );
    }
    let bin = Scratch::new("unpeeled-name-bin");
    let log = bin.0.join("git.log");
    let reader = Sources::new(root.clone(), root.clone(), git_stand_in(&bin.0, &log, ""));
    let prefix = format!(
        "--no-replace-objects -c core.useReplaceRefs=false -C {} rev-parse --verify --quiet \
         --end-of-options",
        root.display()
    );
    let path = Text::from("verification/measurement/revisions.json");
    for (name, started) in [(":/Hold one", false), ("HEAD:sub", true), (":sub", true)] {
        let base = Text::from(name);
        let reads: [&dyn Fn() -> String; 3] = [
            &|| told(git_show(&reader, &base, &path), |_| "a blob".to_owned()),
            &|| told(prior_log(&reader, &base), |_| "a log".to_owned()),
            &|| told(own_commit(&reader, &base), |()| "a pass".to_owned()),
        ];
        let lookup = format!("{prefix} {name}^{{commit}}");
        for read in reads {
            assert_eq!(
                read(),
                format!("Refused: revision '{name}' names no commit of this repository"),
                "{name}"
            );
            assert_eq!(
                logged(&log),
                [lookup.as_str()][..usize::from(started)],
                "{name}"
            );
        }
    }
    assert_eq!(
        prior_log(&reader, &Text::from("HEAD^{/Hold one}")),
        Ok(Some(parsed_log()))
    );
    assert_eq!(
        logged(&log)[0],
        format!("{prefix} HEAD^{{/Hold one}}^{{commit}}")
    );
}

/// A tree that Git cannot read on the way to a path is a fault of the read and no absent path.
/// The root tree of the first commit names a tree the store lacks as `verification`, and the
/// second is a commit object whose root tree the store lacks. The fixture's own Git ends its
/// listing of the log's path with a failure at each, and `prior_log`, `git_show` and `held_show`
/// return the fault with that status and those words. In the same repository a path a commit
/// lacks and a path below a file give `Ok(None)`, and the file beside the absent tree reads. That
/// rejects a reader that takes a failed listing as an absent path, as a quiet lookup of
/// `<commit>:<path>` reads it with its exit 1: under it a damaged store reads as a base with no
/// log, and `check --base` skips its comparison.
#[test]
fn a_tree_git_cannot_read_on_the_way_to_a_path_is_a_fault_and_no_absent_path() {
    let scratch = repository("unread-tree", &[("file", b"bytes\n")]);
    let root = &scratch.0;
    let whole = Text::from(commit(root, "Hold one file"));
    let path = Text::from("verification/measurement/revisions.json");
    let reader = sources(root);
    let [below, rootless] = unread(root);
    for id in [&below, &rootless] {
        let spec = format!(":(literal){path}");
        let listing = output(
            root,
            &environ(),
            &["ls-tree", "-z", "--full-tree", id, "--", &spec],
        );
        assert!(
            !listing.status.success() && listing.stdout.is_empty(),
            "Git lists nothing below a tree it cannot read, and fails: {listing:?}"
        );
        let fault = (
            Kind::Fault,
            format!(
                "git ls-tree of '{id}:{path}' exited {}: {}",
                returncode(listing.status),
                String::from_utf8_lossy(&listing.stderr).trim()
            ),
        );
        let id = Text::from(id.as_str());
        assert_eq!(refused(prior_log(&reader, &id)), fault);
        assert_eq!(refused(git_show(&reader, &id, &path)), fault);
        assert_eq!(refused(held_show(&reader, &id, &path)), fault);
    }
    assert_eq!(prior_log(&reader, &whole), Ok(None));
    assert_eq!(held_show(&reader, &whole, &path), Ok(None));
    let under = Text::from("file/below");
    assert_eq!(git_show(&reader, &whole, &under), Ok(None));
    let beside = Text::from(below.as_str());
    assert_eq!(
        held_show(&reader, &beside, &Text::from("kept")),
        Ok(Some(b"kept\n".to_vec()))
    );
}

/// The listing of a path's entry reads Git's answer, and its failure is a fault that names the
/// revision as the caller wrote it. The stand-in ends the listing with 1, with 128 and by a
/// signal, and then runs the real Git for the entry's whole record and ends with 128: `git_show`
/// at `HEAD` returns the fault that names `HEAD` and the path, and the two
/// starts of the lookup and the listing are the read's only ones. An empty listing at exit 0 is
/// the path the commit lacks, behind the same two starts. That rejects a reader that takes exit 1
/// of the listing as the absent path, one that reads a blob behind a listing that failed, and
/// one that takes a record of whole form ahead of the listing's status.
#[test]
fn the_listing_of_an_entry_reads_git_s_answer_and_any_failed_end_is_a_fault() {
    let ids = Tagged::new("listed-entry");
    let path = Text::from("verification/measurement/revisions.json");
    let head = Text::from("HEAD");
    let whole = format!(
        "{} \"$@\"; echo broken >&2; exit 128",
        shell_word(real_git())
    );
    let two_starts = |log: &Path| {
        let starts = logged(log);
        assert_eq!(starts.len(), 2, "{starts:?}");
        assert_eq!(starts[0], ids.lookup("HEAD"));
        assert_eq!(
            starts[1],
            format!(
                "{} ls-tree -z --full-tree {} -- :(literal){path}",
                ids.prefix(),
                ids.second
            )
        );
    };
    for (end, status) in [
        ("exit 1", "1: "),
        ("echo broken >&2; exit 128", "128: broken"),
        ("kill -KILL $$", "-9: "),
        (whole.as_str(), "128: broken"),
    ] {
        let bin = Scratch::new("listed-entry-bin");
        let (reader, log) = ids.watched(&bin, &format!("*\"ls-tree\"*) {end};;"));
        assert_eq!(
            refused(git_show(&reader, &head, &path)),
            (
                Kind::Fault,
                format!("git ls-tree of 'HEAD:{path}' exited {status}")
            ),
            "{end}"
        );
        two_starts(&log);
    }
    let bin = Scratch::new("listed-entry-bin");
    let (reader, log) = ids.watched(&bin, "*\"ls-tree\"*) exit 0;;");
    assert_eq!(git_show(&reader, &head, &path), Ok(None));
    two_starts(&log);
}

/// The entry of a path is listed whatever pathspec mode the caller's environment sets. Under
/// `GIT_LITERAL_PATHSPECS=1` Git reads the magic `:(literal)` as part of the path's name and
/// lists nothing, at exit 0, for a path that stands: the fixture's own Git shows it. With each
/// variable of `PATHSPEC_MODES` set alone in the environment of the `Sources`, `prior_log` reads
/// the log, and the stand-in's record of its own environment at the listing holds none of the
/// four. That rejects a listing started in the caller's pathspec mode, under which a base with a
/// log reads as a base with none.
#[test]
fn the_entry_is_listed_whatever_pathspec_mode_the_caller_set() {
    let ids = Tagged::new("pathspec-mode");
    let root = &ids.scratch.0;
    let second = Text::from(ids.second.as_str());
    let spec = ":(literal)verification/measurement/revisions.json";
    let mut literal = environ();
    crate::environ::set(&mut literal, "GIT_LITERAL_PATHSPECS", "1".into());
    let hidden = output(
        root,
        &literal,
        &["ls-tree", "-z", "--full-tree", &ids.second, "--", spec],
    );
    assert!(
        hidden.status.success() && hidden.stdout.is_empty(),
        "in the literal mode Git lists nothing for the path: {hidden:?}"
    );
    for mode in git::PATHSPEC_MODES {
        let bin = Scratch::new("pathspec-mode-bin");
        let (log, seen) = (bin.0.join("git.log"), bin.0.join("seen"));
        let modes = git::PATHSPEC_MODES.map(|name| format!("\"${{{name}-unset}}\""));
        let answers = format!(
            "*\"ls-tree\"*) printf '%s %s %s %s\\n' {} > {};;",
            modes.join(" "),
            shell_word(&seen)
        );
        let mut environ = git_stand_in(&bin.0, &log, &answers);
        crate::environ::set(&mut environ, mode, "1".into());
        let reader = Sources::new(root.clone(), root.clone(), environ);
        assert_eq!(
            prior_log(&reader, &second),
            Ok(Some(parsed_log())),
            "{mode}"
        );
        assert_eq!(starts(&seen), ["unset unset unset unset"], "{mode}");
    }
}

/// The listing's output is held to one record of the path's entry ahead of any `cat-file`. The
/// stand-in answers the listing at exit 0 with a name in the id's place, with two records, with
/// the record of another path and with a record that no NUL ends: each is the fault that shows
/// the reply, and no `cat-file` starts. So is a record whose id has 64 digits in this repository
/// of SHA-1 ids, for a blob and for a tree, and a record whose mode and kind are no pair that Git
/// prints: a submodule's mode or a tree's with `blob`, a file's mode with `commit` or `tree`, and
/// the mode `100666`, which Git folds to `100644` as it lists. The record of a tree and that of a
/// submodule's commit are the standing refusal, with no `cat-file` start either. That rejects a
/// reader that hands whatever Git printed to `cat-file` as a name, one that asks `cat-file` for
/// the kind of a submodule's commit, which the clone commonly lacks, one that takes an id of
/// either width whatever the width of the commit's, and one that takes any digits as a mode and
/// any word as a kind, which starts `cat-file` for a record that Git does not write.
#[test]
fn a_reply_that_is_no_one_record_of_the_path_s_entry_is_a_fault_ahead_of_any_cat_file() {
    let scratch = repository("entry-record", &[("file", b"bytes\n")]);
    commit(&scratch.0, "Hold one file");
    let id = answer(&scratch.0, &["rev-parse", "HEAD:file"]);
    assert_eq!(id.len(), 40, "the repository's ids are SHA-1 ids: {id}");
    let wide = "a".repeat(64);
    let head = Text::from("HEAD");
    let file = Text::from("file");
    let read = |printed: &str| {
        let bin = Scratch::new("entry-record-bin");
        let log = bin.0.join("git.log");
        let answers = format!("*\"ls-tree\"*) printf '{printed}'; exit 0;;");
        let reader = Sources::new(
            scratch.0.clone(),
            scratch.0.clone(),
            git_stand_in(&bin.0, &log, &answers),
        );
        let found = refused(git_show(&reader, &head, &file));
        let starts = logged(&log);
        assert!(
            !starts.iter().any(|start| start.contains("cat-file")),
            "{printed}: {starts:?}"
        );
        found
    };
    let one = |fields: String| {
        (
            format!("{fields}\\tfile\\000"),
            format!("{fields}\\tfile\\x00"),
        )
    };
    for (printed, shown) in [
        (
            "100644 blob HEAD\\tfile\\000".to_owned(),
            "100644 blob HEAD\\tfile\\x00".to_owned(),
        ),
        (
            format!("100644 blob {id}\\tfile\\000100644 blob {id}\\tfile\\000"),
            format!("100644 blob {id}\\tfile\\x00100644 blob {id}\\tfile\\x00"),
        ),
        (
            format!("100644 blob {id}\\tother\\000"),
            format!("100644 blob {id}\\tother\\x00"),
        ),
        (
            format!("100644 blob {id}\\tfile"),
            format!("100644 blob {id}\\tfile"),
        ),
        one(format!("100644 blob {wide}")),
        one(format!("040000 tree {wide}")),
        one(format!("160000 blob {id}")),
        one(format!("100644 commit {id}")),
        one(format!("040000 blob {id}")),
        one(format!("100644 tree {id}")),
        one(format!("100666 blob {id}")),
    ] {
        assert_eq!(
            read(&printed),
            (
                Kind::Fault,
                format!(
                    "the entry of file at HEAD is no one record of a full object id: '{shown}'"
                )
            )
        );
    }
    for printed in [
        format!("040000 tree {id}\\tfile\\000"),
        format!("160000 commit {id}\\tfile\\000"),
    ] {
        assert_eq!(
            read(&printed),
            (Kind::Refused, "file at HEAD is no readable blob".to_owned())
        );
    }
}

/// Each `cat-file` end is read ahead of its print and of the next start. The stand-in ends the
/// read of the kind, of the size and of the bytes in turn with 128 and by a signal, and then
/// runs the real Git for the start's whole reply and ends with 128: each is the
/// fault with the command, Git's status and its standard error, and the failed start is the
/// read's last. That rejects a reader that takes each failed end as the entry's refusal, which a
/// report writes into a receipt as a reason, one that starts the read of the size before it
/// has read the status of the kind's, and one that takes a reply of whole form ahead of its
/// status.
#[test]
fn each_cat_file_end_is_read_ahead_of_its_print_and_of_the_next_start() {
    let scratch = repository("cat-file-ends", &[("file", b"bytes\n")]);
    commit(&scratch.0, "Hold one file");
    let head = Text::from("HEAD");
    let file = Text::from("file");
    let whole = format!(
        "{} \"$@\"; echo broken >&2; exit 128",
        shell_word(real_git())
    );
    for (at, command) in ["cat-file -t", "cat-file -s", "cat-file blob"]
        .into_iter()
        .enumerate()
    {
        for (end, status) in [
            ("echo broken >&2; exit 128", "128: broken"),
            ("kill -KILL $$", "-9: "),
            (whole.as_str(), "128: broken"),
        ] {
            let bin = Scratch::new("cat-file-ends-bin");
            let log = bin.0.join("git.log");
            let answers = format!("*\"{command}\"*) {end};;");
            let reader = Sources::new(
                scratch.0.clone(),
                scratch.0.clone(),
                git_stand_in(&bin.0, &log, &answers),
            );
            assert_eq!(
                refused(git_show(&reader, &head, &file)),
                (
                    Kind::Fault,
                    format!("git {command} of 'HEAD:file' exited {status}")
                ),
                "{command}: {end}"
            );
            let starts = logged(&log);
            assert_eq!(starts.len(), at + 3, "{command}: {starts:?}");
            assert!(
                starts[at + 2].contains(command),
                "the failed start is the last: {starts:?}"
            );
        }
    }
}

/// The bytes of a blob are held to the id of its entry. The stand-in prints, for the read of the
/// bytes, other bytes of the same count: the read is the fault that names the id those bytes
/// have, which the fixture's own Git gives, and the id of the entry. The tampered read and the
/// honest one run in a repository of SHA-1 ids and in one of SHA-256 ids, whose entry and whose
/// fault name ids of 64 digits. In both a file of no bytes reads as a blob of no bytes. That
/// rejects a reader that holds the bytes to their count alone, one that takes SHA-1 for every
/// id, one that holds the bytes to no id where the entry's has 64 digits, and one that reads a
/// blob of no bytes as a path the commit lacks.
#[test]
fn the_bytes_of_a_blob_are_held_to_the_id_of_its_entry() {
    let head = Text::from("HEAD");
    let file = Text::from("file");
    let files: [(&str, &[u8]); 2] = [("file", b"bytes\n"), ("empty", b"")];
    let mut wide = environ();
    crate::environ::set(&mut wide, "GIT_DEFAULT_HASH", "sha256".into());
    for (label, made, width) in [("blob-id", environ(), 40), ("blob-id-wide", wide, 64)] {
        let scratch = repository_in(label, &files, &made);
        let root = &scratch.0;
        commit(root, "Hold one file and an empty one");
        let entry = answer(root, &["rev-parse", "HEAD:file"]);
        let other = fed(root, &["hash-object", "--stdin"], b"other\n");
        assert_eq!((entry.len(), other.len()), (width, width), "{label}");
        assert_ne!(entry, other);
        let bin = Scratch::new("blob-id-bin");
        let log = bin.0.join("git.log");
        let answers = "*\"cat-file blob\"*) printf 'other\\n'; exit 0;;";
        let reader = Sources::new(
            root.clone(),
            root.clone(),
            git_stand_in(&bin.0, &log, answers),
        );
        assert_eq!(
            refused(git_show(&reader, &head, &file)),
            (
                Kind::Fault,
                format!(
                    "file at HEAD holds the bytes of blob {other} where its entry names {entry}"
                )
            ),
            "{label}"
        );
        assert_eq!(
            git_show(&sources(root), &head, &file),
            Ok(Some(b"bytes\n".to_vec())),
            "{label}"
        );
        assert_eq!(
            git_show(&sources(root), &head, &Text::from("empty")),
            Ok(Some(Vec::new())),
            "{label}"
        );
    }
}

/// Each Git child of the frame reads the repository Git finds from the root of its `Sources`,
/// whatever a variable of `REPOSITORY_VARIABLES` names. Two repositories each hold one commit and
/// one file that the other lacks. The environment of the first's `Sources` names the second's Git
/// directory, index and object store by absolute paths, and the fixture's own Git, started at the
/// first's root in that environment, reads the second's `HEAD`. The frame's reads there pass the
/// first's commit, refuse the second's as naming no commit, read the first's file and list the
/// first's index; and the same holds with the two repositories exchanged. That rejects a reader
/// whose Git children keep the variables, which passes the commit of the repository a variable
/// names and refuses the root's own, and one that drops `GIT_DIR` alone, which reads the root's
/// refs against the other object store.
#[test]
fn the_git_reads_keep_to_the_root_s_repository_under_variables_that_name_another() {
    let one = repository("own-root-one", &[("one.rs", b"one\n")]);
    let other = repository("own-root-other", &[("other.rs", b"other\n")]);
    let roots = [one.0.clone(), other.0.clone()];
    let held = [
        commit(&roots[0], "Hold one file"),
        commit(&roots[1], "Hold another file"),
    ];
    assert_ne!(held[0], held[1]);
    let files: [(&str, &[u8]); 2] = [("one.rs", b"one\n"), ("other.rs", b"other\n")];
    for (here, there) in [(0, 1), (1, 0)] {
        let elsewhere = roots[there].join(".git");
        assert!(elsewhere.is_absolute(), "{}", elsewhere.display());
        let mut environ = environ();
        crate::environ::set(&mut environ, "GIT_DIR", elsewhere.clone().into());
        crate::environ::set(
            &mut environ,
            "GIT_INDEX_FILE",
            elsewhere.join("index").into(),
        );
        crate::environ::set(
            &mut environ,
            "GIT_OBJECT_DIRECTORY",
            elsewhere.join("objects").into(),
        );
        let redirected = output(&roots[here], &environ, &["rev-parse", "HEAD"]);
        assert_eq!(
            String::from_utf8_lossy(&redirected.stdout).trim(),
            held[there],
            "a Git that keeps the variables reads the repository they name"
        );
        let mut reader = Sources::new(roots[here].clone(), roots[here].clone(), environ);
        let own = Text::from(held[here].as_str());
        let foreign = Text::from(held[there].as_str());
        assert_eq!(own_commit(&reader, &own), Ok(()), "{here}");
        assert_eq!(
            refused(own_commit(&reader, &foreign)),
            (
                Kind::Refused,
                format!("revision '{foreign}' names no commit of this repository")
            ),
            "{here}"
        );
        let (kept, bytes) = files[here];
        let lacked = Text::from(files[there].0);
        let head = Text::from("HEAD");
        assert_eq!(
            held_show(&reader, &own, &Text::from(kept)),
            Ok(Some(bytes.to_vec())),
            "{here}"
        );
        assert_eq!(
            git_show(&reader, &head, &Text::from(kept)),
            Ok(Some(bytes.to_vec())),
            "{here}"
        );
        assert_eq!(git_show(&reader, &head, &lacked), Ok(None), "{here}");
        let listed = tracked(&mut reader).expect("the root's index is listed");
        assert_eq!(
            names(&listed, ""),
            BTreeSet::from([Text::from(kept)]),
            "{here}"
        );
    }
}

/// A repository of SHA-256 ids gives the base's log at its full id and at `HEAD`.
/// `GIT_DEFAULT_HASH=sha256` in the fixture's environment makes the repository, whose commit has an
/// id of 64 digits. `own_commit` passes that id, `prior_log` reads the log at it and at `HEAD`, and
/// `held_show` reads the blob there. That rejects a reader that takes a full id of 40 digits alone,
/// under which each read refuses the commit as naming none.
#[test]
fn a_repository_of_sha_256_ids_gives_the_base_s_log_at_its_full_id_and_at_head() {
    let mut wide = environ();
    crate::environ::set(&mut wide, "GIT_DEFAULT_HASH", "sha256".into());
    let path = "verification/measurement/revisions.json";
    let scratch = repository_in("wide-ids", &[(path, &committed_log())], &wide);
    let root = &scratch.0;
    let id = commit(root, "Hold the committed log");
    assert_eq!(id.len(), 64, "{id}");
    let reader = sources(root);
    let id = Text::from(id);
    assert_eq!(own_commit(&reader, &id), Ok(()));
    assert_eq!(prior_log(&reader, &id), Ok(Some(parsed_log())));
    assert_eq!(
        prior_log(&reader, &Text::from("HEAD")),
        Ok(Some(parsed_log()))
    );
    assert_eq!(
        held_show(&reader, &id, &Text::from(path)),
        Ok(Some(committed_log()))
    );
}

/// Each Git child of the frame starts without each variable of `REPOSITORY_VARIABLES`. For each
/// of the five alone, the `Sources` of one repository hold the variable with the matching place
/// of a second repository as its value, and the reads run through a stand-in that records, at
/// every start, whether the variable is set in its own environment, and then runs Git. Each of
/// the six starts, the lookup, the listing, the three `cat-file` starts and `ls-files`, records
/// it unset, and each read answers from the root's repository. The record carries the case where
/// a kept variable changes no answer, as `GIT_WORK_TREE` changes none of a read of an object.
/// That rejects a reader whose Git children keep any one of the five.
#[test]
fn each_repository_variable_alone_is_absent_from_every_git_child_of_the_frame() {
    let one = repository("own-child-one", &[("one.rs", b"one\n")]);
    let other = repository("own-child-other", &[("other.rs", b"other\n")]);
    let own = Text::from(commit(&one.0, "Hold one file"));
    commit(&other.0, "Hold another file");
    let elsewhere = other.0.join(".git");
    let places = [
        ("GIT_DIR", elsewhere.clone()),
        ("GIT_WORK_TREE", other.0.clone()),
        ("GIT_INDEX_FILE", elsewhere.join("index")),
        ("GIT_COMMON_DIR", elsewhere.clone()),
        ("GIT_OBJECT_DIRECTORY", elsewhere.join("objects")),
    ];
    assert_eq!(
        places.each_ref().map(|(name, _)| *name),
        git::REPOSITORY_VARIABLES
    );
    for (name, place) in places {
        let bin = Scratch::new("own-child-bin");
        let (log, seen) = (bin.0.join("git.log"), bin.0.join("seen"));
        let answers = format!(
            "*) printf '%s\\n' \"${{{name}-unset}}\" >> {};;",
            shell_word(&seen)
        );
        let mut environ = git_stand_in(&bin.0, &log, &answers);
        crate::environ::set(&mut environ, name, place.into());
        let mut reader = Sources::new(one.0.clone(), one.0.clone(), environ);
        let read = held_show(&reader, &own, &Text::from("one.rs"));
        let listed = tracked(&mut reader);
        assert_eq!(starts(&seen), ["unset"; 6], "{name}");
        assert_eq!(read, Ok(Some(b"one\n".to_vec())), "{name}");
        assert_eq!(
            names(&listed.expect("the root's index is listed"), ""),
            BTreeSet::from([Text::from("one.rs")]),
            "{name}"
        );
    }
}

/// A commit that only a further object store holds is no commit of the checkout, whatever
/// `GIT_ALTERNATE_OBJECT_DIRECTORIES` names. Two repositories each hold one commit that the other
/// lacks. The fixture's own Git, started at the first's root with the variable naming the
/// second's object store, resolves the second's commit. With the variable in the environment of
/// the first's `Sources`, `own_commit` and `held_show` refuse the second's commit as naming no
/// commit of this repository, as a `Sources` without the variable refuses it, and the root's own
/// commit and file read. The reads run through a stand-in that records the variable as its own
/// environment holds it and then runs Git: each of its eight starts records it unset. That
/// rejects a Git child that keeps the variable, under which a baseline's commit that the
/// checkout lacks passes as the checkout's own and draws no reason.
#[test]
fn a_commit_that_only_a_further_object_store_holds_is_no_commit_of_the_checkout() {
    let one = repository("alternate-one", &[("one.rs", b"one\n")]);
    let other = repository("alternate-other", &[("other.rs", b"other\n")]);
    let own = Text::from(commit(&one.0, "Hold one file"));
    let foreign = Text::from(commit(&other.0, "Hold another file"));
    let store = other.0.join(".git/objects");
    let variable = "GIT_ALTERNATE_OBJECT_DIRECTORIES";
    let mut added = environ();
    crate::environ::set(&mut added, variable, store.clone().into());
    let lookup = format!("{foreign}^{{commit}}");
    let looked = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        lookup.as_str(),
    ];
    let found = output(&one.0, &added, &looked);
    assert_eq!(
        String::from_utf8_lossy(&found.stdout).trim(),
        foreign.to_string(),
        "a Git that keeps the variable resolves the other store's commit: {found:?}"
    );
    let unnamed = (
        Kind::Refused,
        format!("revision '{foreign}' names no commit of this repository"),
    );
    assert_eq!(refused(own_commit(&sources(&one.0), &foreign)), unnamed);
    let bin = Scratch::new("alternate-bin");
    let (log, seen) = (bin.0.join("git.log"), bin.0.join("seen"));
    let answers = format!(
        "*) printf '%s\\n' \"${{{variable}-unset}}\" >> {};;",
        shell_word(&seen)
    );
    let mut environ = git_stand_in(&bin.0, &log, &answers);
    crate::environ::set(&mut environ, variable, store.into());
    let mut reader = Sources::new(one.0.clone(), one.0.clone(), environ);
    assert_eq!(refused(own_commit(&reader, &foreign)), unnamed);
    assert_eq!(
        refused(held_show(&reader, &foreign, &Text::from("other.rs"))),
        unnamed
    );
    assert_eq!(
        held_show(&reader, &own, &Text::from("one.rs")),
        Ok(Some(b"one\n".to_vec()))
    );
    let listed = tracked(&mut reader).expect("the root's index is listed");
    assert_eq!(names(&listed, ""), BTreeSet::from([Text::from("one.rs")]));
    assert_eq!(starts(&seen), ["unset"; 8]);
}

/// The reads of a blob give the stored object where a replace ref stands and the repository's own
/// configuration sets `core.useReplaceRefs=true`. The second commit of the repository is replaced
/// by the first, whose file holds other bytes: a Git that follows the replace ref reads the first's
/// bytes at the second commit, and `own_commit`, `held_show` and `git_show` read the second's own.
/// From Git 2.42 on the flag `--no-replace-objects` already reads the stored object under that
/// setting, so on such a Git this case shows the reads under the setting and does not tell the
/// option `-c core.useReplaceRefs=false` from the flag. The option is what holds the read on an
/// earlier Git, which this case shows only where it runs with one; the cases of the starts assert
/// the option's place in each start.
#[test]
fn a_replace_ref_under_the_repository_s_own_setting_changes_no_read_of_a_blob() {
    let scratch = repository("replaced-blob", &[("kept.rs", b"one\n")]);
    let root = &scratch.0;
    let first = commit(root, "Hold the first bytes");
    written(root, "kept.rs", b"two\n");
    let second = commit(root, "Hold the second bytes");
    git(root, &["replace", &second, &first]);
    git(root, &["config", "core.useReplaceRefs", "true"]);
    let followed = git(root, &["cat-file", "blob", &format!("{second}:kept.rs")]);
    assert_eq!(
        followed.stdout, b"one\n",
        "a Git that follows the replace ref reads the first commit's bytes"
    );
    let reader = sources(root);
    let (id, path) = (Text::from(second.as_str()), Text::from("kept.rs"));
    assert_eq!(own_commit(&reader, &id), Ok(()));
    assert_eq!(held_show(&reader, &id, &path), Ok(Some(b"two\n".to_vec())));
    assert_eq!(git_show(&reader, &id, &path), Ok(Some(b"two\n".to_vec())));
}

/// A trace that the caller set turns no complete listing into a refusal. The checkout's last path
/// component is `line`, a line feed and `error: archive`, below a scratch parent whose path holds
/// no colon. With `GIT_TRACE2=1` and with `GIT_TRACE_PERFORMANCE=1` in turn, the fixture's own
/// Git lists the one file at exit 0 and writes, on its standard error, a line that opens with
/// `error: archive'`, which `reported` gives. With each setting in the environment of the
/// `Sources`, `tracked` gives the listing, and `own_commit` and `git_show` read the commit and
/// the file. That rejects a Git child started with the caller's trace settings, whose trace
/// refuses a complete listing and, where a lookup's standard error is read, a sound lookup.
#[test]
fn a_trace_that_the_caller_set_turns_no_complete_listing_into_a_refusal() {
    let scratch = Scratch::new("traced-listing");
    assert!(
        !scratch.0.as_os_str().as_bytes().contains(&b':'),
        "the scratch parent holds no colon: {}",
        scratch.0.display()
    );
    let root = scratch.0.join("line\nerror: archive");
    fs::create_dir(&root).expect("the checkout's directory is made");
    written(&root, "one.py", b"one\n");
    tracked_tree(&root);
    let id = Text::from(commit(&root, "Hold one file"));
    for setting in ["GIT_TRACE2", "GIT_TRACE_PERFORMANCE"] {
        let mut traced = environ();
        crate::environ::set(&mut traced, setting, "1".into());
        let listing = output(&root, &traced, &["ls-files", "-z"]);
        assert!(
            listing.status.success() && listing.stdout == b"one.py\0",
            "{setting}: {listing:?}"
        );
        let line = reported(&listing.stderr).unwrap_or_else(|| {
            panic!("{setting}: the trace writes a line that reads as an error: {listing:?}")
        });
        assert!(line.starts_with("error: archive'"), "{setting}: {line}");
        let mut reader = Sources::new(root.clone(), root.clone(), traced);
        let listed = tracked(&mut reader).unwrap_or_else(|refusal| panic!("{setting}: {refusal}"));
        assert_eq!(
            names(&listed, ""),
            BTreeSet::from([Text::from("one.py")]),
            "{setting}"
        );
        assert_eq!(own_commit(&reader, &id), Ok(()), "{setting}");
        assert_eq!(
            git_show(&reader, &Text::from("HEAD"), &Text::from("one.py")),
            Ok(Some(b"one\n".to_vec())),
            "{setting}"
        );
    }
}

/// Each Git child of the frame starts without the caller's trace settings. The `Sources` hold
/// `GIT_TRACE=1`, `GIT_TRACE_PERFORMANCE=1`, `GIT_TRACE2=1` and `GIT_TRACE2_EVENT=/dev/stderr`,
/// and the reads run through a stand-in that records, at every start, those four and
/// `GIT_TRACE2_PERF` as its own environment holds them, and then runs Git. Each of the six
/// starts, the lookup, the listing, the three `cat-file` starts and `ls-files`, records the first
/// two unset and the three targets of Git's second tracing as `0`, the value that outranks a
/// target of Git's configuration. That rejects a reader whose Git children keep a trace variable,
/// and one that unsets the three targets, which leaves a configured target in force.
#[test]
fn each_git_child_of_the_frame_starts_without_the_caller_s_trace_settings() {
    let scratch = repository("untraced-child", &[("one.rs", b"one\n")]);
    let own = Text::from(commit(&scratch.0, "Hold one file"));
    let bin = Scratch::new("untraced-child-bin");
    let (log, seen) = (bin.0.join("git.log"), bin.0.join("seen"));
    let settings = [
        "GIT_TRACE",
        "GIT_TRACE_PERFORMANCE",
        "GIT_TRACE2",
        "GIT_TRACE2_EVENT",
        "GIT_TRACE2_PERF",
    ];
    let held = settings.map(|name| format!("\"${{{name}-unset}}\""));
    let answers = format!(
        "*) printf '%s %s %s %s %s\\n' {} >> {};;",
        held.join(" "),
        shell_word(&seen)
    );
    let mut environ = git_stand_in(&bin.0, &log, &answers);
    for (name, value) in [
        ("GIT_TRACE", "1"),
        ("GIT_TRACE_PERFORMANCE", "1"),
        ("GIT_TRACE2", "1"),
        ("GIT_TRACE2_EVENT", "/dev/stderr"),
    ] {
        crate::environ::set(&mut environ, name, value.into());
    }
    let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), environ);
    let read = held_show(&reader, &own, &Text::from("one.rs"));
    let listed = tracked(&mut reader);
    assert_eq!(starts(&seen), ["unset unset 0 0 0"; 6]);
    assert_eq!(read, Ok(Some(b"one\n".to_vec())));
    assert_eq!(
        names(&listed.expect("the root's index is listed"), ""),
        BTreeSet::from([Text::from("one.rs")])
    );
}

/// A commit object that holds another commit's bytes is a fault of each read and no absent commit.
/// Behind the case's last honest read, the second commit's object file in the case's own store
/// takes the first commit's bytes. The fixture's own Git ends the lookup of `<id>^{commit}` with
/// exit 1, prints nothing and reports an error, and `own_commit`, `held_show`, `git_show` and
/// `prior_log` at that id each return the fault with that status and those words. The first
/// commit still passes. That rejects a reader that takes exit 1 as the negative answer whatever
/// Git reported, under which a damaged store writes `names no commit` into a receipt.
#[test]
fn a_commit_object_that_holds_another_commit_s_bytes_is_a_fault_of_each_read() {
    let ids = Tagged::new("damaged-commit");
    let root = &ids.scratch.0;
    let reader = sources(root);
    let path = Text::from("verification/measurement/revisions.json");
    let first = Text::from(ids.first.as_str());
    let second = Text::from(ids.second.as_str());
    assert_eq!(own_commit(&reader, &second), Ok(()));
    damaged(root, &ids.second, &ids.first);
    let lookup = format!("{second}^{{commit}}");
    let looked = output(
        root,
        &environ(),
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            lookup.as_str(),
        ],
    );
    assert!(
        looked.status.code() == Some(1)
            && looked.stdout.is_empty()
            && reported(&looked.stderr).is_some(),
        "Git ends the lookup with exit 1, prints nothing and reports an error: {looked:?}"
    );
    let fault = (
        Kind::Fault,
        format!(
            "git rev-parse of '{lookup}' exited 1: {}",
            String::from_utf8_lossy(&looked.stderr).trim()
        ),
    );
    assert_eq!(refused(own_commit(&reader, &second)), fault);
    assert_eq!(refused(held_show(&reader, &second, &path)), fault);
    assert_eq!(refused(git_show(&reader, &second, &path)), fault);
    assert_eq!(refused(prior_log(&reader, &second)), fault);
    assert_eq!(own_commit(&reader, &first), Ok(()));
}

/// An error that Git reports beside a lookup's exit is a fault, and a line of another kind is
/// none. The stand-in ends the commit lookup with exit 1 behind a line that opens with `error:`
/// and then with `fatal:`: each read returns the fault with exit 1 and the line, and the lookup
/// is its only start. Git's one line for a readable object of another kind, for the lookup that
/// Git was given, is the refusal of a revision that names no commit, also behind a line of
/// another kind; that line beside a second error, and the same words for another lookup, are
/// faults that carry the whole standard error. A `warning:` line beside exit 1 is the refusal.
/// With exit 0, a full id and an `error:` line the read is the fault and the id is not taken,
/// and with exit 0, the id and a `warning:` line the id is taken. That rejects a reader that
/// takes each exit whatever Git reported, one with no exception for an object of another kind,
/// one that refuses any standard error, and one that takes the kind's line for any name.
#[test]
fn an_error_that_git_reports_beside_a_lookup_s_exit_is_a_fault_and_a_warning_is_none() {
    let ids = Tagged::new("reported-lookup");
    let path = Text::from("verification/measurement/revisions.json");
    let second = Text::from(ids.second.as_str());
    let named = format!("{second}^{{commit}}");
    let kind = |lookup: &str| {
        format!("error: {lookup}: expected commit type, but the object dereferences to tree type")
    };
    let (own, other) = (kind(&named), kind("other^{commit}"));
    let (own, other) = (own.as_str(), other.as_str());
    let unnamed = (
        Kind::Refused,
        format!("revision '{second}' names no commit of this repository"),
    );
    let fault = |exit: u8, words: &str| {
        (
            Kind::Fault,
            format!("git rev-parse of '{named}' exited {exit}: {words}"),
        )
    };
    let said = |printed: &str, lines: &[&str], exit: u8| {
        let lines: Vec<String> = lines.iter().map(shell_word).collect();
        format!(
            "*\"^{{commit}}\") {printed} printf '%s\\n' {} >&2; exit {exit};;",
            lines.join(" ")
        )
    };
    let both = format!("{own}\nerror: broken");
    let rows: [(&[&str], (Kind, String)); 7] = [
        (&["error: broken"], fault(1, "error: broken")),
        (&["fatal: broken"], fault(1, "fatal: broken")),
        (&[own], unnamed.clone()),
        (&["hint: a line of another kind", own], unnamed.clone()),
        (&[own, "error: broken"], fault(1, &both)),
        (&[other], fault(1, other)),
        (&["warning: a line that reports no error"], unnamed.clone()),
    ];
    for (lines, expected) in rows {
        let bin = Scratch::new("reported-lookup-bin");
        let (reader, log) = ids.watched(&bin, &said("", lines, 1));
        assert_eq!(refused(own_commit(&reader, &second)), expected, "{lines:?}");
        assert_eq!(
            refused(held_show(&reader, &second, &path)),
            expected,
            "{lines:?}"
        );
        assert_eq!(
            refused(git_show(&reader, &second, &path)),
            expected,
            "{lines:?}"
        );
        assert_eq!(refused(prior_log(&reader, &second)), expected, "{lines:?}");
        assert_eq!(logged(&log), vec![ids.lookup(&ids.second); 4], "{lines:?}");
    }
    let printed = format!("printf '%s\\n' {second};");
    let bin = Scratch::new("reported-lookup-bin");
    let lines = ["error: hash mismatch 1234"];
    let (reader, log) = ids.watched(&bin, &said(&printed, &lines, 0));
    let expected = fault(0, "error: hash mismatch 1234");
    assert_eq!(refused(own_commit(&reader, &second)), expected);
    assert_eq!(refused(held_show(&reader, &second, &path)), expected);
    assert_eq!(refused(git_show(&reader, &second, &path)), expected);
    assert_eq!(refused(prior_log(&reader, &second)), expected);
    assert_eq!(
        logged(&log),
        vec![ids.lookup(&ids.second); 4],
        "the id beside the error is not taken, so no listing starts"
    );
    let bin = Scratch::new("reported-lookup-bin");
    let lines = ["warning: a line that reports no error"];
    let (reader, _) = ids.watched(&bin, &said(&printed, &lines, 0));
    assert_eq!(own_commit(&reader, &second), Ok(()));
    assert_eq!(
        held_show(&reader, &second, &path),
        Ok(Some(committed_log()))
    );
    assert_eq!(prior_log(&reader, &second), Ok(Some(parsed_log())));
}

/// An error that Git reports beside the listing's exit 0, or beside exit 0 or exit 1 of a
/// `cat-file` start, is a fault, and that start is the read's last. At the listing and at each
/// `cat-file` start in turn the stand-in runs the real Git, so the reply has its whole form, and
/// then writes a line that opens with `error:` at exit 0: the read is the fault with the
/// command, exit 0 and the line, and no later start follows. The same reply beside a `warning:`
/// line reads the blob. An empty listing at exit 0 beside a `fatal:` line is the fault and no
/// absent path. Exit 1 of each `cat-file` start beside an `error:` line is the fault, and beside
/// a `warning:` line the entry's standing refusal. That rejects a reader that takes a reply of
/// whole form whatever Git reported beside it, and one that refuses any standard error.
#[test]
fn an_error_that_git_reports_beside_the_listing_or_a_cat_file_end_is_a_fault_and_that_start_the_last()
 {
    let scratch = repository("reported-read", &[("file", b"bytes\n")]);
    commit(&scratch.0, "Hold one file");
    let head = Text::from("HEAD");
    let file = Text::from("file");
    let real = shell_word(real_git());
    let read = |answers: &str| {
        let bin = Scratch::new("reported-read-bin");
        let log = bin.0.join("git.log");
        let reader = Sources::new(
            scratch.0.clone(),
            scratch.0.clone(),
            git_stand_in(&bin.0, &log, answers),
        );
        (git_show(&reader, &head, &file), logged(&log))
    };
    let commands = ["ls-tree", "cat-file -t", "cat-file -s", "cat-file blob"];
    for (at, command) in commands.into_iter().enumerate() {
        let beside =
            |line: &str| format!("*\"{command}\"*) {real} \"$@\"; echo '{line}' >&2; exit 0;;");
        let (found, starts) = read(&beside("error: late"));
        assert_eq!(
            refused(found),
            (
                Kind::Fault,
                format!("git {command} of 'HEAD:file' exited 0: error: late")
            ),
            "{command}"
        );
        assert_eq!(starts.len(), at + 2, "{command}: {starts:?}");
        assert!(
            starts[at + 1].contains(command),
            "the start that reported the error is the last: {starts:?}"
        );
        let (found, starts) = read(&beside("warning: slow"));
        assert_eq!(found, Ok(Some(b"bytes\n".to_vec())), "{command}");
        assert_eq!(starts.len(), 5, "{command}: {starts:?}");
    }
    let (found, starts) = read("*\"ls-tree\"*) echo 'fatal: late' >&2; exit 0;;");
    assert_eq!(
        refused(found),
        (
            Kind::Fault,
            "git ls-tree of 'HEAD:file' exited 0: fatal: late".to_owned()
        )
    );
    assert_eq!(starts.len(), 2, "{starts:?}");
    let tails = [
        " is no readable blob",
        " is no readable blob",
        " cannot be read",
    ];
    for (at, (command, tail)) in commands[1..].iter().zip(tails).enumerate() {
        let ended = |line: &str| format!("*\"{command}\"*) echo '{line}' >&2; exit 1;;");
        let (found, starts) = read(&ended("error: late"));
        assert_eq!(
            refused(found),
            (
                Kind::Fault,
                format!("git {command} of 'HEAD:file' exited 1: error: late")
            ),
            "{command}"
        );
        assert_eq!(starts.len(), at + 3, "{command}: {starts:?}");
        let (found, _) = read(&ended("warning: slow"));
        assert_eq!(
            refused(found),
            (Kind::Refused, format!("file at HEAD{tail}")),
            "{command}"
        );
    }
}

/// Each Git child whose standard error the frame reads starts under the C locale, in which Git
/// writes the words `error:` and `fatal:` in English, but for the lookup of the name that a caller
/// of `git_show` gives. The `Sources` hold `LC_ALL=de_DE.UTF-8`,
/// and the reads run through a stand-in that records its own `LC_ALL` at every start and then
/// runs Git: each of the six starts of a read at a campaign's commit and of the listing, the
/// lookup, the listing, the three `cat-file` starts and
/// `ls-files`, records `C`, and of the five starts of `git_show` the lookup records the caller's
/// locale and the four behind it `C`. That rejects a lookup of a campaign's id, a listing of an
/// entry or a `cat-file` started
/// in the caller's locale, whose translated error would pass as no error.
#[test]
fn each_git_child_whose_standard_error_is_read_starts_under_the_c_locale() {
    let scratch = repository("read-locale", &[("one.rs", b"one\n")]);
    let own = Text::from(commit(&scratch.0, "Hold one file"));
    let bin = Scratch::new("read-locale-bin");
    let (log, seen) = (bin.0.join("git.log"), bin.0.join("seen"));
    let answers = format!(
        "*) printf '%s\\n' \"${{LC_ALL-unset}}\" >> {};;",
        shell_word(&seen)
    );
    let mut environ = git_stand_in(&bin.0, &log, &answers);
    crate::environ::set(&mut environ, "LC_ALL", "de_DE.UTF-8".into());
    let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), environ);
    let read = held_show(&reader, &own, &Text::from("one.rs"));
    let listed = tracked(&mut reader);
    assert_eq!(starts(&seen), ["C"; 6]);
    assert_eq!(read, Ok(Some(b"one\n".to_vec())));
    assert_eq!(
        names(&listed.expect("the root's index is listed"), ""),
        BTreeSet::from([Text::from("one.rs")])
    );
    fs::remove_file(&seen).expect("the record of the starts is emptied");
    let read = git_show(&reader, &Text::from("HEAD"), &Text::from("one.rs"));
    assert_eq!(starts(&seen), ["de_DE.UTF-8", "C", "C", "C", "C"]);
    assert_eq!(read, Ok(Some(b"one\n".to_vec())));
}

/// `git_show` looks a caller's name up under the caller's locale. Both commits hold the log, and
/// the second commit's message is `x`, one letter of two bytes and `y`. The fixture's own Git
/// finds that commit for `HEAD^{/x..y}` under `LC_ALL=C`, where the two dots span the letter's two
/// bytes, and none under `LC_ALL=C.UTF-8`, where they span two characters; so the case fails on a
/// host that lacks the locale `C.UTF-8`. `prior_log` refuses that name as naming no commit where
/// the `Sources` hold `LC_ALL=C.UTF-8`, and where they hold `LANG=C.UTF-8` and no `LC_ALL`, behind
/// one lookup that starts with the caller's `LC_ALL`, or with none. It reads the log at that name
/// where the `Sources` hold `LC_ALL=C`, and at `HEAD^{/x.y}` under `LC_ALL=C.UTF-8`. That rejects
/// a lookup started under `LC_ALL=C` whatever the caller holds, under which
/// `check --base HEAD^{/x..y}` compares with the log of a commit that Git does not find for the
/// caller.
#[test]
fn a_base_is_looked_up_under_the_caller_s_locale() {
    let files: [(&str, &[u8]); 1] = [("verification/measurement/revisions.json", &committed_log())];
    let scratch = repository("base-locale", &files);
    let root = &scratch.0;
    commit(root, "Hold the log");
    let second = commit(root, "x\u{e9}y");
    let asked = |locale: &str| {
        let mut environ = environ();
        crate::environ::set(&mut environ, "LC_ALL", locale.into());
        let lookup = ["rev-parse", "--verify", "--quiet", "HEAD^{/x..y}^{commit}"];
        let found = output(root, &environ, &lookup);
        let printed = String::from_utf8_lossy(&found.stdout).trim().to_owned();
        (found.status.code(), printed)
    };
    assert_eq!(asked("C"), (Some(0), second));
    assert_eq!(asked("C.UTF-8"), (Some(1), String::new()));
    let bin = Scratch::new("base-locale-bin");
    let (log, seen) = (bin.0.join("git.log"), bin.0.join("seen"));
    let answers = format!(
        "*) printf '%s\\n' \"${{LC_ALL-unset}}\" >> {};;",
        shell_word(&seen)
    );
    let under = |held: &[(&str, &str)], dropped: &[&str]| {
        let mut environ = git_stand_in(&bin.0, &log, &answers);
        for name in dropped {
            crate::environ::remove(&mut environ, name);
        }
        for (name, value) in held {
            crate::environ::set(&mut environ, name, OsString::from(*value));
        }
        Sources::new(root.clone(), root.clone(), environ)
    };
    let seen_starts = || {
        let lines = starts(&seen);
        fs::remove_file(&seen).expect("the record of the starts is emptied");
        lines
    };
    let two = Text::from("HEAD^{/x..y}");
    let read = |reader: &Sources| told(prior_log(reader, &two), |_| "a log".to_owned());
    let unnamed = "Refused: revision 'HEAD^{/x..y}' names no commit of this repository";
    let utf8 = under(&[("LC_ALL", "C.UTF-8")], &[]);
    assert_eq!(read(&utf8), unnamed, "under LC_ALL=C.UTF-8");
    assert_eq!(seen_starts(), ["C.UTF-8"]);
    assert_eq!(
        prior_log(&utf8, &Text::from("HEAD^{/x.y}")),
        Ok(Some(parsed_log()))
    );
    assert_eq!(seen_starts(), ["C.UTF-8", "C", "C", "C", "C"]);
    let by_lang = under(
        &[("LANG", "C.UTF-8")],
        &["LC_ALL", "LC_CTYPE", "LC_COLLATE"],
    );
    assert_eq!(read(&by_lang), unnamed, "under LANG=C.UTF-8 and no LC_ALL");
    assert_eq!(seen_starts(), ["unset"]);
    let bytes = under(&[("LC_ALL", "C")], &[]);
    assert_eq!(prior_log(&bytes, &two), Ok(Some(parsed_log())));
    assert_eq!(seen_starts(), ["C"; 5]);
}

/// A path of which a component is empty, `.` or `..` is a fault ahead of the listing. The commit
/// holds `docs/F` and `G`. Git folds such a spelling of a pathspec and lists the entry under its
/// own, so the listing's record names another path than the caller's, and Git's own lookup of
/// `<commit>:<path>` reads some of these spellings as the file, some as an absent path and some
/// as a tree. `git_show` at `HEAD` and `held_show` at the commit's id return, for each, the
/// fault that shows the path as the caller spelled it, and the lookup is the read's only start.
/// The paths as Git prints them read as before: the two files, the directory as no readable
/// blob, and a path the commit lacks and one below a file as `Ok(None)`. That rejects a reader
/// that hands the spelling to the listing, which returns the fault of a listing off its form or
/// an absent path for a file that stands, and one that folds the spelling and reads a file for
/// a path that Git's own lookup calls absent.
#[test]
fn a_path_with_an_empty_a_dot_or_a_dot_dot_component_is_a_fault_ahead_of_the_listing() {
    let scratch = repository("path-spelling", &[("docs/F", b"F\n"), ("G", b"G\n")]);
    let root = &scratch.0;
    let id = Text::from(commit(root, "Hold docs/F and G"));
    let bin = Scratch::new("path-spelling-bin");
    let log = bin.0.join("git.log");
    let reader = Sources::new(root.clone(), root.clone(), git_stand_in(&bin.0, &log, ""));
    let head = Text::from("HEAD");
    let lookup = |name: &Text| {
        format!(
            "--no-replace-objects -c core.useReplaceRefs=false -C {} rev-parse --verify --quiet \
             --end-of-options {name}^{{commit}}",
            root.display()
        )
    };
    for spelled in [
        "./docs/F",
        "./docs//F",
        "./docs/../G",
        "./G",
        "docs//F",
        "docs/./F",
        "docs/../G",
        "/docs/F",
        "docs/F/",
        "docs/",
        "",
        "./",
        ".",
        "/",
        "../G",
    ] {
        let path = Text::from(spelled);
        for (revision, read) in [
            (&head, git_show(&reader, &head, &path)),
            (&id, held_show(&reader, &id, &path)),
        ] {
            assert_eq!(
                refused(read),
                (
                    Kind::Fault,
                    format!(
                        "'{spelled}' at {revision} is no path of a tree's entry: a component of \
                         it is empty, '.' or '..'"
                    )
                ),
                "{spelled}"
            );
        }
        assert_eq!(logged(&log), [lookup(&head), lookup(&id)], "{spelled}");
    }
    assert_eq!(
        git_show(&reader, &head, &Text::from("docs/F")),
        Ok(Some(b"F\n".to_vec()))
    );
    assert_eq!(
        held_show(&reader, &id, &Text::from("G")),
        Ok(Some(b"G\n".to_vec()))
    );
    assert_eq!(
        refused(git_show(&reader, &head, &Text::from("docs"))),
        (Kind::Refused, "docs at HEAD is no readable blob".to_owned())
    );
    for lacked in ["absent", "docs/F/below"] {
        assert_eq!(
            git_show(&reader, &head, &Text::from(lacked)),
            Ok(None),
            "{lacked}"
        );
    }
}

/// A record's id, and an id that Git prints behind a colon, are held to the width of the first id
/// Git printed for the read. In a repository of SHA-256 ids the honest read of a blob passes and
/// a directory is the standing refusal, each from a record of 64 digits, and a stand-in's record
/// of 40 digits is the listing's fault with no `cat-file` start. In a repository of SHA-1 ids the
/// stand-in answers the second lookup of `HEAD` at a date with a time, the lookup of the id Git
/// first printed, with an id of 64 digits: the
/// read is the fault that names the revision and shows that id, and no listing starts. That
/// rejects a width held to 40 digits, under which the reads of the first repository fail, and a
/// reader that takes a full object id of either width at the second start.
#[test]
fn a_record_s_id_and_an_id_behind_a_colon_are_held_to_the_width_of_the_first_id() {
    let head = Text::from("HEAD");
    let file = Text::from("file");
    let mut wide = environ();
    crate::environ::set(&mut wide, "GIT_DEFAULT_HASH", "sha256".into());
    let files: [(&str, &[u8]); 2] = [("file", b"bytes\n"), ("docs/inner", b"inner\n")];
    let scratch = repository_in("width-wide", &files, &wide);
    let root = &scratch.0;
    assert_eq!(commit(root, "Hold a file and a directory").len(), 64);
    assert_eq!(
        git_show(&sources(root), &head, &file),
        Ok(Some(b"bytes\n".to_vec()))
    );
    assert_eq!(
        refused(git_show(&sources(root), &head, &Text::from("docs"))),
        (Kind::Refused, "docs at HEAD is no readable blob".to_owned())
    );
    let narrow = "a".repeat(40);
    let bin = Scratch::new("width-wide-bin");
    let log = bin.0.join("git.log");
    let answers = format!("*\"ls-tree\"*) printf '100644 blob {narrow}\\tfile\\000'; exit 0;;");
    let reader = Sources::new(
        root.clone(),
        root.clone(),
        git_stand_in(&bin.0, &log, &answers),
    );
    assert_eq!(
        refused(git_show(&reader, &head, &file)),
        (
            Kind::Fault,
            format!(
                "the entry of file at HEAD is no one record of a full object id: '100644 blob \
                 {narrow}\\tfile\\x00'"
            )
        )
    );
    let starts = logged(&log);
    assert!(
        !starts.iter().any(|start| start.contains("cat-file")),
        "{starts:?}"
    );
    let scratch = repository("width-colon", &[("file", b"bytes\n")]);
    let root = &scratch.0;
    let id = commit(root, "Hold one file");
    assert_eq!(id.len(), 40);
    let wide = "a".repeat(64);
    let bin = Scratch::new("width-colon-bin");
    let log = bin.0.join("git.log");
    let answers = format!("*\" {id}^{{commit}}\") printf '%s\\n' {wide}; exit 0;;");
    let reader = Sources::new(
        root.clone(),
        root.clone(),
        git_stand_in(&bin.0, &log, &answers),
    );
    let dated = "HEAD@{2000-01-01 00:00:00}";
    assert_eq!(
        refused(git_show(&reader, &Text::from(dated), &file)),
        (
            Kind::Fault,
            format!(
                "revision '{dated}' resolves to an id of another width than the id Git first \
                 printed for it: '{wide}'"
            )
        )
    );
    let starts = logged(&log);
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert!(
        !starts.iter().any(|start| start.contains("ls-tree")),
        "{starts:?}"
    );
}

/// A symbolic link reads as its text and an executable file as its bytes. The commit holds a
/// link and a file with its executable bit set, which the fixture's own Git lists with the modes
/// `120000` and `100755`. `git_show` returns the link's text and the file's bytes. That rejects a
/// reader that takes `100644` alone as the mode of a blob.
#[test]
fn a_symbolic_link_reads_as_its_text_and_an_executable_file_as_its_bytes() {
    let scratch = Scratch::new("entry-modes");
    let root = &scratch.0;
    written(root, "run.sh", b"#!/bin/sh\n");
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755))
        .expect("the file's mode is set");
    std::os::unix::fs::symlink("the/link's text", root.join("link")).expect("the link is made");
    tracked_tree(root);
    commit(root, "Hold a link and an executable file");
    let listed = answer(root, &["ls-tree", "HEAD"]);
    assert!(
        listed.contains("120000 blob") && listed.contains("100755 blob"),
        "{listed}"
    );
    let head = Text::from("HEAD");
    assert_eq!(
        git_show(&sources(root), &head, &Text::from("link")),
        Ok(Some(b"the/link's text".to_vec()))
    );
    assert_eq!(
        git_show(&sources(root), &head, &Text::from("run.sh")),
        Ok(Some(b"#!/bin/sh\n".to_vec()))
    );
}

/// A fault quotes at most 1,024 bytes of a reply and the count of the bytes it leaves out. The
/// commit holds a file under a path of 970 bytes, whose honest record in this repository of
/// SHA-1 ids is 1,024 bytes. The stand-in prints that record and 8,976 bytes behind it: the
/// listing is off its form, and the fault shows the record and `[8976 more bytes]`. A size of
/// 10,000 bytes that is no number, 10,000 bytes of standard error beside a listing that ends
/// with 128, and as many beside an `ls-files` that exits 3 each show their first 1,024 bytes
/// and the same count. A lookup that exits 1 behind 2,000 bytes of standard error, a line feed
/// and a `fatal:` line is the fault, with 1,024 bytes and `[989 more bytes]`: the line stands
/// behind the quoted piece, and what decides the fault reads the whole. An `ls-files` that exits
/// 0 and writes, between two other lines, a line of 10,008 bytes that opens `error:` is refused
/// with that line's first 1,024 bytes, its one byte that is no UTF-8 shown as U+FFFD, and
/// `[8984 more bytes]`, the count of the line's bytes as Git wrote them. That rejects a fault
/// that quotes a reply whole, a refusal that quotes the reported line whole or cuts the standard
/// error in its place, a reader that cuts the listing ahead of reading its record, which
/// takes the honest record and reads the blob, and one that looks for Git's error in the quoted
/// piece alone.
#[test]
fn a_fault_quotes_at_most_1024_bytes_of_a_reply_and_the_count_of_the_bytes_left_out() {
    let long = [
        "a".repeat(240),
        "b".repeat(240),
        "c".repeat(240),
        "d".repeat(247),
    ]
    .join("/");
    let files: [(&str, &[u8]); 2] = [("file", b"bytes\n"), (long.as_str(), b"long\n")];
    let scratch = repository("quoted-reply", &files);
    let root = &scratch.0;
    commit(root, "Hold a file and one under a long path");
    let id = answer(root, &["rev-parse", &format!("HEAD:{long}")]);
    assert_eq!(
        format!("100644 blob {id}\t{long}\0").len(),
        1024,
        "the honest record has the count of bytes that a fault quotes"
    );
    let head = Text::from("HEAD");
    let file = Text::from("file");
    let real = shell_word(real_git());
    let filled = |count: usize, byte: char| {
        format!("/usr/bin/head -c {count} /dev/zero | /usr/bin/tr '\\0' {byte}")
    };
    let bin = Scratch::new("quoted-reply-bin");
    let reading = |answers: &str| {
        let log = bin.0.join("git.log");
        Sources::new(
            root.clone(),
            root.clone(),
            git_stand_in(&bin.0, &log, answers),
        )
    };
    let answers = format!(
        "*\"ls-tree\"*) {real} \"$@\"; {}; exit 0;;",
        filled(8976, 'x')
    );
    assert_eq!(
        refused(git_show(
            &reading(&answers),
            &head,
            &Text::from(long.as_str())
        )),
        (
            Kind::Fault,
            format!(
                "the entry of {long} at HEAD is no one record of a full object id: '100644 blob \
                 {id}\\t{long}\\x00' [8976 more bytes]"
            )
        )
    );
    let answers = format!("*\"cat-file -s\"*) {}; exit 0;;", filled(10_000, 'x'));
    assert_eq!(
        refused(git_show(&reading(&answers), &head, &file)),
        (
            Kind::Fault,
            format!(
                "the size of file at HEAD is no decimal number: '{}' [8976 more bytes]",
                "x".repeat(1024)
            )
        )
    );
    let answers = format!("*\"ls-tree\"*) {} >&2; exit 128;;", filled(10_000, 'e'));
    assert_eq!(
        refused(git_show(&reading(&answers), &head, &file)),
        (
            Kind::Fault,
            format!(
                "git ls-tree of 'HEAD:file' exited 128: {} [8976 more bytes]",
                "e".repeat(1024)
            )
        )
    );
    let answers = format!(
        "*\"^{{commit}}\") {} >&2; echo >&2; echo 'fatal: late' >&2; exit 1;;",
        filled(2000, 'w')
    );
    assert_eq!(
        refused(git_show(&reading(&answers), &head, &file)),
        (
            Kind::Fault,
            format!(
                "git rev-parse of 'HEAD^{{commit}}' exited 1: {} [989 more bytes]",
                "w".repeat(1024)
            )
        )
    );
    let answers = format!("*\"ls-files\"*) {} >&2; exit 3;;", filled(10_000, 'e'));
    assert_eq!(
        refused(tracked(&mut reading(&answers))),
        (
            Kind::Refused,
            format!(
                "the tracked files cannot be listed: git ls-files exited 3: {} [8976 more bytes]",
                "e".repeat(1024)
            )
        )
    );
    let answers = format!(
        "*\"ls-files\"*) echo 'warning: early' >&2; printf 'error: \\377' >&2; {} >&2; echo >&2; \
         echo late >&2; exit 0;;",
        filled(10_000, 'e')
    );
    assert_eq!(
        refused(tracked(&mut reading(&answers))),
        (
            Kind::Refused,
            format!(
                "the tracked files cannot be listed: git ls-files exited 0: error: \u{fffd}{} \
                 [8984 more bytes]",
                "e".repeat(1016)
            )
        )
    );
}

/// A lookup of a tree or of a blob whose line Git cut names no commit. Git writes at most 4,095
/// bytes of its line for an object of another kind than a commit. `HEAD^{tree}` with 1,336 and
/// with 1,400 `^{}` behind it and a blob's id with 1,400 each give a lookup with which that line
/// is longer: the fixture's own Git ends each with exit 1 and 4,095 bytes ahead of the line
/// feed, which behind 1,336 still hold `to tree` behind the lookup and behind 1,400 end inside
/// the lookup, with neither the kind nor a word behind it.
/// `git_show`, `prior_log` and `own_commit` refuse each name as naming no commit. A stand-in that
/// ends the lookup with exit 1 and 4,095 bytes of another error is the fault, with that status,
/// the line's first 1,024 bytes and the count of the rest. That rejects a reader that knows
/// Git's line whole alone, under which each of the three lookups is a fault, and one that takes
/// every cut line beside exit 1 for Git's negative answer.
#[test]
fn a_lookup_whose_line_git_cut_names_no_commit_for_a_tree_or_a_blob_and_no_other_error() {
    let scratch = repository("cut-line", &[("file", b"bytes\n")]);
    let root = &scratch.0;
    commit(root, "Hold one file");
    let blob = answer(root, &["rev-parse", "HEAD:file"]);
    let behind = |name: &str, count: usize| format!("{name}{}", "^{}".repeat(count));
    let path = Text::from("file");
    let names = [
        (behind("HEAD^{tree}", 1336), "dereferences to tree \n"),
        (behind("HEAD^{tree}", 1400), "^{}^{}\n"),
        (behind(&blob, 1400), "^{}^\n"),
    ];
    for (name, end) in &names {
        let lookup = format!("{name}^{{commit}}");
        let asked = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            lookup.as_str(),
        ];
        let cut = output(root, &environ(), &asked);
        assert!(
            cut.status.code() == Some(1)
                && cut.stdout.is_empty()
                && cut.stderr.len() == 4096
                && cut.stderr.starts_with(b"error: ")
                && cut.stderr.ends_with(end.as_bytes()),
            "Git ends the lookup with exit 1 and a line it cut at 4,095 bytes: {cut:?}"
        );
        let unnamed = (
            Kind::Refused,
            format!("revision '{name}' names no commit of this repository"),
        );
        let name = Text::from(name.as_str());
        let reader = sources(root);
        assert_eq!(refused(git_show(&reader, &name, &path)), unnamed);
        assert_eq!(refused(prior_log(&reader, &name)), unnamed);
        assert_eq!(refused(own_commit(&reader, &name)), unnamed);
    }
    let bin = Scratch::new("cut-line-bin");
    let log = bin.0.join("git.log");
    let answers = "*\"^{commit}\") printf 'error: hash mismatch ' >&2; /usr/bin/head -c 4074 \
                   /dev/zero | /usr/bin/tr '\\0' e >&2; echo >&2; exit 1;;";
    let reader = Sources::new(
        root.clone(),
        root.clone(),
        git_stand_in(&bin.0, &log, answers),
    );
    let name = &names[1].0;
    assert_eq!(
        refused(own_commit(&reader, &Text::from(name.as_str()))),
        (
            Kind::Fault,
            format!(
                "git rev-parse of '{name}^{{commit}}' exited 1: error: hash mismatch {} [3072 \
                 more bytes]",
                "e".repeat(1003)
            )
        )
    );
}

/// A root with no Git directory of its own, below another repository's checkout, reads no commit
/// and no index of that repository. The outer checkout tracks a file below `inner/plain`, a plain
/// directory. The fixture's own Git, started there, finds the outer repository: it resolves the
/// outer commit and lists the tracked file. With the directory above the plain one as the ceiling
/// of its search, the same Git ends each start with a failure. Over a `Sources` whose root is
/// the plain directory, `own_commit` and `held_show` at the outer commit's id return the fault
/// with that status and those words, and `tracked` the refusal with those of the listing. A
/// linked worktree of the outer checkout, below the same directory, reads its own commit and
/// lists its files. A checkout below a directory whose name holds a colon cannot be bounded:
/// each read is the fault that `bounded` words, the listing its refusal, and no Git starts.
/// That rejects a Git child that searches above its root, which passes a commit of the outer
/// repository as the root's own, and a bound that keeps a linked worktree from its repository.
#[test]
fn a_root_below_another_repository_s_checkout_reads_no_commit_and_no_index_of_that_repository() {
    let files: [(&str, &[u8]); 2] = [("outer.py", b"outer\n"), ("inner/plain/held.py", b"held\n")];
    let scratch = repository("outer-checkout", &files);
    let outer = &scratch.0;
    let id = Text::from(commit(outer, "Hold the outer files"));
    let plain = outer.join("inner/plain");
    let lookup = format!("{id}^{{commit}}");
    let looked = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        lookup.as_str(),
    ];
    let found = output(&plain, &environ(), &looked);
    assert_eq!(
        String::from_utf8_lossy(&found.stdout).trim(),
        id.to_string(),
        "Git, started in the plain directory, resolves the outer commit: {found:?}"
    );
    let listed = output(&plain, &environ(), &["ls-files", "-z"]);
    assert_eq!(listed.stdout, b"held.py\0", "{listed:?}");
    let above = plain
        .parent()
        .expect("the plain directory has a parent")
        .canonicalize()
        .expect("the parent resolves");
    let mut bounded = environ();
    crate::environ::set(&mut bounded, "GIT_CEILING_DIRECTORIES", above.into());
    let ended = |args: &[&str]| {
        let done = output(&plain, &bounded, args);
        assert!(
            !done.status.success() && reported(&done.stderr).is_some(),
            "Git finds no repository below the ceiling: {done:?}"
        );
        format!(
            "exited {}: {}",
            returncode(done.status),
            String::from_utf8_lossy(&done.stderr).trim()
        )
    };
    let fault = (
        Kind::Fault,
        format!("git rev-parse of '{lookup}' {}", ended(&looked)),
    );
    let held = Text::from("held.py");
    let mut reader = sources(&plain);
    assert_eq!(refused(own_commit(&reader, &id)), fault);
    assert_eq!(refused(held_show(&reader, &id, &held)), fault);
    assert_eq!(
        refused(tracked(&mut reader)),
        (
            Kind::Refused,
            format!(
                "the tracked files cannot be listed: git ls-files {}",
                ended(&["ls-files", "-z"])
            )
        )
    );
    let linked = outer.join("inner/linked");
    let place = linked.to_str().expect("the scratch path is UTF-8");
    git(outer, &["worktree", "add", "--quiet", "--detach", place]);
    let mut reader = sources(&linked);
    assert_eq!(own_commit(&reader, &id), Ok(()));
    assert_eq!(
        held_show(&reader, &id, &Text::from("outer.py")),
        Ok(Some(b"outer\n".to_vec()))
    );
    let listed = tracked(&mut reader).expect("the linked worktree's index is listed");
    assert_eq!(names(&listed, ""), BTreeSet::from([Text::from("outer.py")]));
    assert_eq!(
        names(&listed, "inner/plain"),
        BTreeSet::from([held.clone()])
    );
    let parent = Scratch::new("colon-parent");
    let named = parent.0.join("a:b");
    let root = named.join("checkout");
    written(&root, "one.py", b"one\n");
    tracked_tree(&root);
    let own = Text::from(commit(&root, "Hold one file"));
    let bin = Scratch::new("colon-parent-bin");
    let log = bin.0.join("git.log");
    let mut reader = Sources::new(root.clone(), root.clone(), git_stand_in(&bin.0, &log, ""));
    let reason = format!(
        "{} holds a colon, so GIT_CEILING_DIRECTORIES cannot end Git's search at {}",
        named.canonicalize().expect("the parent resolves").display(),
        root.display()
    );
    assert_eq!(
        refused(own_commit(&reader, &own)),
        (Kind::Fault, reason.clone())
    );
    assert_eq!(
        refused(git_show(
            &reader,
            &Text::from("HEAD"),
            &Text::from("one.py")
        )),
        (Kind::Fault, reason.clone())
    );
    assert_eq!(
        refused(tracked(&mut reader)),
        (
            Kind::Refused,
            format!("the tracked files cannot be listed: {reason}")
        )
    );
    assert_eq!(logged(&log), Vec::<String>::new());
}
