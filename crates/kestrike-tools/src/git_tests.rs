use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::environ::Environ;
#[cfg(target_os = "linux")]
use crate::git::located;
use crate::git::{
    Bodyless, GitError, batch_bytes, batch_texts, blob_bytes, blob_texts, caller_environ,
    executable, git, label, merge_base, prepared, replies, resolved, without_pathspec_modes,
};
use crate::paths::tests::Scratch;
use crate::text::strip_str;

fn specs(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn a_batch_reply_reads_each_blob_and_an_absent_name_as_empty_text() {
    let reply = b"1111 blob 3\nabc\nHEAD:gone missing\nHEAD:a b.rs missing\n3333 tree 4\n\x01\x02\x03\x04\n4444 blob 0\n\n";
    let names = specs(&[
        "HEAD:x",
        "HEAD:gone",
        "HEAD:a b.rs",
        "HEAD:dir",
        "HEAD:empty",
    ]);
    let texts = batch_texts(reply, &names).expect("the reply reads");
    assert_eq!(texts, ["abc", "", "", "", ""]);
}

#[test]
fn a_blob_that_is_not_utf8_names_the_blob() {
    let error = batch_texts(b"1111 blob 2\n\xff\xfe\n", &specs(&["abc:src/model.rs"]))
        .expect_err("the blob is not UTF-8");
    assert!(matches!(error, GitError::NotUtf8(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        "abc:src/model.rs: invalid utf-8 sequence of 1 bytes from index 0"
    );
}

#[test]
fn a_reply_that_ends_before_an_answer_is_truncated() {
    let error = batch_texts(b"1111 blob 1\na\n", &specs(&["HEAD:a", "HEAD:b"]))
        .expect_err("the second answer is missing");
    assert!(matches!(error, GitError::Truncated(_)), "{error:?}");
}

/// A reply is `<id> <type> <size>`, a line feed, `size` bytes and a line feed, or `<name> missing` for its own
/// request's name. A body cut before its size or its line feed, a header of another form and a `missing` line
/// for another name are each the reader's truncation error, which names the request as it is, a carriage
/// return included; bytes after the last reply are a truncation error that names the count of answers.
#[test]
fn a_reply_of_another_form_is_truncated() {
    for (reply, name) in [
        (&b"1111 blob 2\nab"[..], "HEAD:a"),
        (b"1111 blob 2\nabc\n", "HEAD:a"),
        (b"1111 blob\nab\n", "HEAD:a"),
        (b"1111\x0bblob\x0c2\nhi\n", "HEAD:a"),
        (b"1111  blob 2\nhi\n", "HEAD:a"),
        (b"1111  2\nhi\n", "HEAD:a"),
        (b" blob 2\nhi\n", "HEAD:a"),
        (b"1111 blob -2\nhi\n", "HEAD:a"),
        (b"HEAD:b missing\n", "HEAD:a"),
        (b"HEAD:a  missing\n", "HEAD:a"),
    ] {
        let error = batch_texts(reply, &specs(&[name])).expect_err("the reply is refused");
        assert!(
            matches!(error, GitError::Truncated(_)),
            "{reply:?}: {error:?}"
        );
        assert!(error.to_string().contains(name), "{error}");
    }
    let error = batch_texts(b"HEAD:a missing\n1111 blob 1\nx\n", &specs(&["HEAD:a"]))
        .expect_err("the reply goes on");
    assert_eq!(
        error.to_string(),
        "git cat-file --batch: the reply goes on after its 1 answers"
    );
    let error =
        batch_texts(b"1111 blob 99\nab", &specs(&["HEAD:a"])).expect_err("the body is short");
    assert_eq!(
        error.to_string(),
        "git cat-file --batch: the reply ends before its answer for HEAD:a"
    );
    let error =
        batch_texts(b"1111 blob 2\nab", &specs(&["HEAD:a\r::b"])).expect_err("the body is cut");
    assert_eq!(
        error.to_string(),
        "git cat-file --batch: the reply ends before its answer for HEAD:a\r::b"
    );
}

/// Git reads a line feed in a batch name as a request separator, reads a name up to a NUL and strips a final
/// carriage return, so `blob_texts` refuses each such name as a name, wherever it stands in the batch.
#[test]
fn a_name_that_git_would_read_as_another_is_refused_as_a_name() {
    for (name, said) in [
        ("HEAD:a\nb", "'HEAD:a\\nb' holds a line feed"),
        ("HEAD:a\0b", "'HEAD:a\\x00b' holds a NUL"),
        ("HEAD:a\r\r", "'HEAD:a\\r\\r' ends in a carriage return"),
    ] {
        let error = blob_texts(&caller_environ(), &specs(&["HEAD:a", name]))
            .expect_err("the name is refused");
        assert!(matches!(error, GitError::Name(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!("git cat-file --batch: the name {said}")
        );
    }
    assert!(!matches!(
        blob_texts(&caller_environ(), &specs(&["HEAD:a\rb"])),
        Err(GitError::Name(_))
    ));
}

#[test]
fn strip_removes_python_white_space_at_both_ends() {
    assert_eq!(strip_str("\u{1c}\u{3000} a b\t\u{85}\n"), "a b");
    assert_eq!(strip_str("\u{200b}x"), "\u{200b}x");
}

#[test]
fn a_label_writes_a_byte_outside_utf8_as_its_surrogate_escape() {
    let args = [
        OsStr::new("diff"),
        OsStr::from_bytes(b":(top,literal)caf\xe9.rs"),
    ];
    assert_eq!(label(&args), "git diff :(top,literal)caf\\udce9.rs");
}

#[test]
fn a_failed_command_names_itself_and_its_stripped_standard_error() {
    let error = git(
        &caller_environ(),
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            "no-such-rev-365^{commit}",
        ],
    )
    .expect_err("the revision does not exist");
    let GitError::Failed(text) = error else {
        panic!("the command fails: {error:?}");
    };
    assert!(
        text.starts_with(
            "git rev-parse --verify --end-of-options no-such-rev-365^{commit}: fatal: "
        ),
        "{text}"
    );
    assert!(!text.ends_with('\n'), "{text:?}");
}

#[test]
fn an_unknown_commit_has_no_merge_base_but_fails() {
    let error = merge_base(&caller_environ(), "HEAD", "f".repeat(40).as_str())
        .expect_err("the commit does not exist");
    assert!(matches!(error, GitError::Failed(_)), "{error:?}");
}

/// The names are Git's repository, work tree, index, common directory and object store variables, in the
/// order a refusal lists them.
#[test]
fn the_repository_variables_are_the_five_in_order() {
    assert_eq!(
        crate::git::REPOSITORY_VARIABLES,
        [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
        ]
    );
}

/// The bytes reader answers a missing name and a tree with `None` and an empty blob with its empty bytes.
#[test]
fn a_batch_reply_of_bytes_tells_an_absent_name_and_a_tree_from_an_empty_blob() {
    let reply =
        b"1111 blob 3\nabc\nHEAD:gone missing\n3333 tree 4\n\x01\x02\x03\x04\n4444 blob 0\n\n";
    let names = specs(&["HEAD:a", "HEAD:gone", "HEAD:dir", "HEAD:empty"]);
    assert_eq!(
        batch_bytes(reply, &names).expect("the reply reads"),
        [Some(b"abc".to_vec()), None, None, Some(Vec::new())]
    );
}

/// The bytes reader reads an ambiguous name and a submodule's answer, which carry no body, as absent and
/// pairs the next reply with the next name; the text reader refuses both, and the bytes reader refuses an
/// ambiguous reply for another name and a submodule answer whose id is no full object id.
#[test]
fn a_batch_reply_of_bytes_reads_an_ambiguous_name_and_a_submodule_as_absent() {
    let module = "c".repeat(40);
    let reply = format!("HEAD:x ambiguous\n{module} submodule\n1111 blob 2\nab\n");
    let names = specs(&["HEAD:x", "HEAD:m", "HEAD:a"]);
    assert_eq!(
        batch_bytes(reply.as_bytes(), &names).expect("the reply reads"),
        [None, None, Some(b"ab".to_vec())]
    );
    for (bodyless, name) in [
        ("HEAD:x ambiguous\n".to_owned(), "HEAD:x"),
        (format!("{module} submodule\n"), "HEAD:m"),
    ] {
        let error = batch_texts(bodyless.as_bytes(), &specs(&[name]))
            .expect_err("the text reader takes no bodyless reply");
        assert!(matches!(error, GitError::Truncated(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!("git cat-file --batch: the answer for {name} has another form")
        );
    }
    for refused in ["HEAD:y ambiguous\n", "cccc submodule\n"] {
        let error = batch_bytes(refused.as_bytes(), &specs(&["HEAD:x"])).expect_err("another form");
        assert_eq!(
            error.to_string(),
            "git cat-file --batch: the answer for HEAD:x has another form"
        );
    }
    let asked = "a".repeat(40);
    let other = format!("{module} submodule\n");
    assert!(matches!(
        batch_bytes(other.as_bytes(), &specs(&[&asked])),
        Err(GitError::Truncated(_))
    ));
}

/// A reply that answers a full object id with another id is refused, and a name that is no object id may be
/// answered with any id.
#[test]
fn a_reply_for_another_object_id_is_refused() {
    let asked = "a".repeat(40);
    let reply = format!("{} blob 1\nx\n", "b".repeat(40));
    let error = replies(
        reply.as_bytes(),
        &specs(&[&asked]),
        Bodyless::Refused,
        |_, _, _| Ok(()),
    )
    .expect_err("the id differs");
    assert!(matches!(error, GitError::Truncated(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        format!("git cat-file --batch: the answer for {asked} has another form")
    );
    assert!(
        replies(
            reply.as_bytes(),
            &specs(&["HEAD:a"]),
            Bodyless::Refused,
            |_, _, _| Ok(())
        )
        .is_ok()
    );
    let same = format!("{asked} blob 1\nx\n");
    assert!(
        replies(
            same.as_bytes(),
            &specs(&[&asked]),
            Bodyless::Refused,
            |_, _, _| Ok(())
        )
        .is_ok()
    );
}

/// The bytes reader refuses a name Git would split, cut or read without its final carriage return, and
/// keeps a carriage return inside a name.
#[test]
fn the_bytes_reader_refuses_a_line_feed_a_nul_or_a_final_carriage_return_in_a_name() {
    for (name, said) in [
        ("HEAD:a\nb", "'HEAD:a\\nb' holds a line feed"),
        ("HEAD:a\0b", "'HEAD:a\\x00b' holds a NUL"),
        ("HEAD:a\r", "'HEAD:a\\r' ends in a carriage return"),
    ] {
        let error = blob_bytes(&caller_environ(), &specs(&["HEAD:a", name])).expect_err("refused");
        assert!(matches!(error, GitError::Name(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!("git cat-file --batch: the name {said}")
        );
    }
    assert!(!matches!(
        blob_bytes(&caller_environ(), &specs(&["HEAD:a\rb"])),
        Err(GitError::Name(_))
    ));
}

fn pairs(entries: &[(&str, &str)]) -> Environ {
    entries
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

fn changes(command: &Command) -> Vec<(String, Option<String>)> {
    let mut changes: Vec<(String, Option<String>)> = command
        .get_envs()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect();
    changes.sort();
    changes
}

#[test]
fn the_pathspec_modes_are_removed_and_the_other_variables_keep_their_order() {
    let given = pairs(&[
        ("A", "1"),
        ("GIT_LITERAL_PATHSPECS", "1"),
        ("GIT_GLOB_PATHSPECS", "1"),
        ("B", "2"),
        ("GIT_NOGLOB_PATHSPECS", "1"),
        ("A", "3"),
        ("GIT_ICASE_PATHSPECS", "1"),
        ("GIT_GLOB_PATHSPECS", "0"),
    ]);
    assert_eq!(
        without_pathspec_modes(given),
        pairs(&[("A", "1"), ("B", "2"), ("A", "3")])
    );
}

#[test]
fn a_command_sets_each_changed_or_repeated_name_and_removes_each_absent_one() {
    let own = pairs(&[
        ("PATH", "/own"),
        ("SAME", "1"),
        ("CHANGED", "old"),
        ("GONE", "x"),
        ("TWICE", "1"),
        ("TWICE", "2"),
        ("TWICE_GONE", "1"),
        ("TWICE_GONE", "2"),
    ]);
    let environ = pairs(&[
        ("PATH", "/own"),
        ("SAME", "1"),
        ("CHANGED", "new"),
        ("CHANGED", "later"),
        ("TWICE", "1"),
        ("NEW", "n"),
    ]);
    let command = prepared(&environ, OsStr::new("git"), &own, || None);
    let set = |name: &str, value: &str| (name.to_owned(), Some(value.to_owned()));
    let removed = |name: &str| (name.to_owned(), None);
    assert_eq!(
        changes(&command),
        [
            set("CHANGED", "new"),
            removed("GONE"),
            set("NEW", "n"),
            set("TWICE", "1"),
            removed("TWICE_GONE"),
        ]
    );
    assert_eq!(command.get_program(), "git");
}

fn tool(dir: &Path, mode: u32) -> PathBuf {
    fs::create_dir_all(dir).expect("the directory is made");
    let path = dir.join("tool");
    fs::write(&path, "#!/bin/sh\n").expect("the file is written");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
    path
}

#[test]
fn a_program_is_found_along_the_child_s_path_where_the_process_s_differs_or_repeats() {
    let scratch = Scratch::new("git-path");
    let (one, two) = (scratch.0.join("one"), scratch.0.join("two"));
    let (first, second) = (tool(&one, 0o755), tool(&two, 0o755));
    let (one, two) = (one.to_str().expect("UTF-8"), two.to_str().expect("UTF-8"));
    let path = |value: &str| (OsString::from("PATH"), OsString::from(value));
    let started = |environ: &[(OsString, OsString)], own: &[(OsString, OsString)]| {
        let unsearched = environ == own && own.len() < 2;
        let command = prepared(&environ.to_vec(), OsStr::new("tool"), &own.to_vec(), || {
            assert!(!unsearched, "the working directory is read for no search");
            None
        });
        let set = changes(&command)
            .into_iter()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value);
        (PathBuf::from(command.get_program()), set)
    };
    let bare = PathBuf::from("tool");
    let set = |value: &str| Some(Some(value.to_owned()));
    for (state, environ, own, program, change) in [
        (
            "once and unchanged",
            vec![path(one)],
            vec![path(one)],
            &bare,
            None,
        ),
        (
            "once and changed",
            vec![path(two)],
            vec![path(one)],
            &second,
            set(two),
        ),
        (
            "twice and equal",
            vec![path(one)],
            vec![path(one), path(one)],
            &first,
            set(one),
        ),
        (
            "twice and different, the process's own",
            vec![path(one), path(two)],
            vec![path(one), path(two)],
            &first,
            set(one),
        ),
        (
            "twice and different, the second wanted",
            vec![path(two)],
            vec![path(one), path(two)],
            &second,
            set(two),
        ),
        ("absent", vec![], vec![], &bare, None),
        ("added", vec![path(two)], vec![], &second, set(two)),
    ] {
        assert_eq!(
            started(&environ, &own),
            (program.clone(), change),
            "{state}"
        );
    }
    let under = prepared(
        &vec![path("two")],
        OsStr::new("tool"),
        &vec![path(one)],
        || Some(scratch.0.clone()),
    );
    assert_eq!(under.get_program(), second.as_os_str());
    let removed = prepared(&Vec::new(), OsStr::new("sh"), &vec![path(one)], || None);
    assert_eq!(removed.get_program(), "/bin/sh");
    assert_eq!(changes(&removed), [("PATH".to_owned(), None)]);
    for named in ["./tool", "dir/tool", "/abs/tool", ""] {
        let command = prepared(
            &vec![path(two)],
            OsStr::new(named),
            &vec![path(one)],
            || None,
        );
        assert_eq!(command.get_program(), named);
    }
}

#[test]
fn a_resolved_program_keeps_its_name_as_the_child_s_first_argument() {
    let own = pairs(&[("PATH", "/nowhere")]);
    let environ = pairs(&[("PATH", "/bin:/usr/bin")]);
    let mut command = prepared(&environ, OsStr::new("sh"), &own, || None);
    assert_eq!(command.get_program(), "/bin/sh");
    let output = command
        .args(["-c", r#"printf '%s' "$0""#])
        .output()
        .expect("the shell starts");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "sh", "{output:?}");
}

#[test]
fn a_search_selects_the_first_executable_file_then_a_denied_entry_then_the_first() {
    let scratch = Scratch::new("git-resolved");
    let top = &scratch.0;
    let runs = tool(&top.join("runs"), 0o755);
    let plain = tool(&top.join("plain"), 0o644);
    fs::create_dir_all(top.join("holds/tool")).expect("the directory is made");
    let joined = |entries: &[&str]| {
        let entries: Vec<String> = entries
            .iter()
            .map(|entry| top.join(entry).to_string_lossy().into_owned())
            .collect();
        OsString::from(entries.join(":"))
    };
    let found = |path: &OsStr, here: Option<&Path>| resolved(OsStr::new("tool"), path, here);
    assert_eq!(
        found(&joined(&["none", "plain", "holds", "runs"]), None),
        runs
    );
    assert_eq!(found(&joined(&["none", "plain", "holds"]), None), plain);
    assert_eq!(
        found(&joined(&["none", "holds", "plain"]), None),
        top.join("holds/tool")
    );
    assert_eq!(
        found(&joined(&["none", "gone"]), None),
        top.join("none/tool")
    );
    assert_eq!(found(OsStr::new("runs"), Some(top)), runs);
    assert_eq!(found(OsStr::new(""), Some(&top.join("runs"))), runs);
    assert_eq!(found(OsStr::new(":runs"), Some(top)), runs);
    assert_eq!(found(OsStr::new(""), None), Path::new("./tool"));
    assert_eq!(
        found(OsStr::new("no-such-entry"), None),
        Path::new("no-such-entry/tool")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_is_located_along_the_first_path_of_the_environment_or_along_the_default_path() {
    let scratch = Scratch::new("git-located");
    let runs = tool(&scratch.0.join("runs"), 0o755);
    let other = tool(&scratch.0.join("other"), 0o755);
    let directory = |path: &Path| {
        let directory = path.parent().expect("a tool stands in a directory");
        directory.to_str().expect("UTF-8").to_owned()
    };
    let environ = pairs(&[
        ("HOME", "/nowhere"),
        ("PATH", &directory(&runs)),
        ("PATH", &directory(&other)),
    ]);
    assert_eq!(located(&environ, OsStr::new("tool")), runs);
    assert_eq!(
        located(&pairs(&[("HOME", "/nowhere")]), OsStr::new("sh")),
        Path::new("/bin/sh")
    );
}

#[test]
fn a_file_is_executable_by_its_probe_and_by_an_execute_bit_where_the_host_refuses_the_probe() {
    let scratch = Scratch::new("git-executable");
    let top = &scratch.0;
    let status = |path: &Path| fs::metadata(path).expect("the status is read");
    let runs = status(&tool(&top.join("runs"), 0o755));
    let other = status(&tool(&top.join("other"), 0o001));
    let plain = status(&tool(&top.join("plain"), 0o644));
    let folder = status(top);
    let judged = |status: &fs::Metadata, probe: Option<i32>| {
        executable(status, || {
            probe.map_or(Ok(()), |errno| Err(io::Error::from_raw_os_error(errno)))
        })
    };
    assert!(judged(&runs, None), "a probe that succeeds");
    assert!(!judged(&folder, None), "a directory whose probe succeeds");
    for unknown in [libc::ENOSYS, libc::EPERM] {
        assert!(judged(&runs, Some(unknown)), "{unknown}: an execute bit");
        assert!(
            judged(&other, Some(unknown)),
            "{unknown}: an execute bit of another class"
        );
        assert!(!judged(&plain, Some(unknown)), "{unknown}: no execute bit");
        assert!(!judged(&folder, Some(unknown)), "{unknown}: a directory");
    }
    for denial in [libc::EACCES, libc::ENOENT, libc::ELOOP, libc::EIO] {
        assert!(!judged(&runs, Some(denial)), "{denial}: every other error");
    }
}
