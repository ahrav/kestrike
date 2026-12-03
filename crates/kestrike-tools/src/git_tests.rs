use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::environ::Environ;
use crate::git::{
    Bodyless, GitError, batch_bytes, batch_texts, blob_bytes, blob_texts, caller_environ, git,
    label, merge_base, prepared, prepared_in, replies, resolved, without_pathspec_modes,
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

/// The test keeps the directory open, renames it, and reuses its original name so the path through
/// the descriptor's `/proc/self/fd` entry and the directory's first name lead to different directories.
/// Only the held directory contains `rel/tool`, so launching `tool` checks the lookup and its output
/// identifies the child's working directory. The stand-in is a script, which its interpreter opens by
/// `./rel/tool` after `exec` closes the held directory descriptor in the child.
#[cfg(target_os = "linux")]
#[test]
fn a_command_in_a_directory_starts_there_and_reads_a_relative_path_entry_against_it() {
    use std::os::fd::AsRawFd;
    let scratch = Scratch::new("git-command-in");
    let (first, moved) = (scratch.0.join("first"), scratch.0.join("moved"));
    fs::create_dir_all(first.join("rel")).expect("the directories are made");
    crate::fixtures::tests::script(&first.join("rel/tool"), "#!/bin/sh\n/bin/pwd -P\n");
    let held = fs::File::open(&first).expect("the directory opens");
    fs::rename(&first, &moved).expect("the directory is renamed");
    fs::create_dir(&first).expect("another directory takes the name");
    let here = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let own = pairs(&[("PATH", "/own")]);
    let searched = prepared_in(&own, OsStr::new("tool"), &own, &here);
    assert_eq!(searched.get_program(), "tool");
    assert_eq!(searched.get_current_dir(), Some(here.as_path()));
    let mut command = prepared_in(&pairs(&[("PATH", "rel")]), OsStr::new("tool"), &own, &here);
    assert_eq!(command.get_program(), "./rel/tool");
    assert_eq!(command.get_current_dir(), Some(here.as_path()));
    let output = command.output().expect("the program starts");
    let place = fs::canonicalize(&moved).expect("the renamed directory resolves");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("{}\n", place.display()),
        "{output:?}"
    );
    let named = prepared_in(
        &pairs(&[("PATH", "rel")]),
        OsStr::new("/bin/sh"),
        &own,
        &here,
    );
    assert_eq!(named.get_program(), "/bin/sh");
}

#[cfg(target_os = "linux")]
#[test]
fn a_command_in_a_held_directory_starts_there_whatever_name_the_directory_has() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("git-command-held");
    let plain = scratch.0.join("plain");
    fs::create_dir(&plain).expect("the directory is made");
    let held = fs::File::open(&plain).expect("the directory opens");
    let status = held.metadata().expect("the held directory's status reads");
    let expected = format!("{} {}\n", status.dev(), status.ino());
    let here = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let own = pairs(&[("PATH", "/own")]);
    let found = || {
        let output = prepared_in(&own, OsStr::new("/usr/bin/stat"), &own, &here)
            .args(["-c", "%d %i", "."])
            .output()
            .expect("stat starts");
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let odd = scratch.0.join(OsStr::from_bytes(b"odd\xff\n (deleted)"));
    fs::rename(&plain, &odd).expect("the directory is renamed");
    assert_eq!(found(), expected, "a name outside UTF-8");
    fs::remove_dir(&odd).expect("the directory is removed");
    assert_eq!(found(), expected, "a removed directory");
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
mod drain {
    use std::fs;
    use std::io::{self, Read, Write};
    use std::os::fd::AsFd;
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    use crate::git::{drained, nonblocking};
    use crate::paths::tests::Scratch;
    use crate::process_support::Stat;

    fn shell(script: &str) -> Child {
        shell_with(script, Stdio::null())
    }

    fn shell_with(script: &str, input: Stdio) -> Child {
        Command::new("/bin/sh")
            .args(["-c", script])
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shell starts")
    }

    fn runs(pid: u32) -> bool {
        let pid = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
        matches!(Stat::read(pid), Ok(Some(stat)) if stat.state != b'Z')
    }

    fn drained_by(child: &mut Child) -> (Option<ExitStatus>, Vec<u8>, Vec<u8>) {
        drained(child, &mut Child::try_wait).expect("the child's outputs are read")
    }

    #[test]
    fn the_bytes_the_pipes_hold_at_the_exit_are_read_whole() {
        let mut child =
            shell("/usr/bin/head -c 4000 /dev/zero; /usr/bin/head -c 3000 /dev/zero >&2");
        let (status, stdout, stderr) =
            drained(&mut child, &mut |child: &mut Child| child.wait().map(Some))
                .expect("the child's outputs are read");
        assert_eq!(status.map(|status| status.success()), Some(true));
        assert_eq!((stdout, stderr), (vec![0; 4000], vec![0; 3000]));
    }

    /// A child that fills one pipe past its capacity runs on while that pipe is read, whichever of the
    /// two it is. In the third arm the shell writes 8 MiB to standard output and then 8 MiB to standard
    /// error while its standard output stays open, so the shell reaches `printf tail` and closes
    /// standard output only once the reader has taken enough of standard error for the second `head`
    /// to finish.
    #[test]
    fn a_full_pipe_is_read_while_the_other_stays_open() {
        let full = vec![0; 8 << 20];
        let tailed = [full.clone(), b"tail".to_vec()].concat();
        for (script, stdout, stderr) in [
            (
                "/usr/bin/head -c 8388608 /dev/zero >&2; printf out",
                b"out".to_vec(),
                full.clone(),
            ),
            (
                "/usr/bin/head -c 8388608 /dev/zero; printf err >&2",
                full.clone(),
                b"err".to_vec(),
            ),
            (
                "/usr/bin/head -c 8388608 /dev/zero; /usr/bin/head -c 8388608 /dev/zero >&2; printf tail",
                tailed,
                full.clone(),
            ),
        ] {
            let mut child = shell(script);
            let read = drained_by(&mut child);
            assert_eq!(
                read.0.map(|status| status.success()),
                Some(true),
                "{script}"
            );
            assert!(read.1 == stdout, "{script}: standard output");
            assert!(read.2 == stderr, "{script}: standard error");
        }
    }

    #[test]
    fn a_look_that_finds_no_child_loses_the_status_and_keeps_the_bytes() {
        let script = "printf out; printf err >&2";
        let mut looks = 0;
        let mut child = shell(script);
        let read = drained(&mut child, &mut |child: &mut Child| {
            looks += 1;
            child.wait()?;
            Err(io::Error::from_raw_os_error(libc::ECHILD))
        })
        .expect("the child's outputs are read");
        assert_eq!(read, (None, b"out".to_vec(), b"err".to_vec()));
        assert_eq!(looks, 1);
        let mut looks = 0;
        let read = drained(&mut shell(script), &mut |child: &mut Child| {
            looks += 1;
            child.wait()?;
            Ok(None)
        })
        .expect("the child's outputs are read");
        assert_eq!(read.0.map(|status| status.success()), Some(true));
        assert!(looks >= 2, "{looks}");
        let (status, stdout, stderr) = drained_by(&mut shell(script));
        assert_eq!(status.map(|status| status.success()), Some(true));
        assert_eq!((stdout, stderr), (b"out".to_vec(), b"err".to_vec()));
    }

    #[test]
    fn a_failed_look_ends_the_read_with_its_error() {
        let mut child = shell("/usr/bin/sleep 30");
        let error = drained(&mut child, &mut |_: &mut Child| {
            Err(io::Error::other("the look fails"))
        })
        .expect_err("the look's error ends the read");
        assert_eq!(error.to_string(), "the look fails");
        assert_eq!(child.try_wait().expect("the child is looked at"), None);
        child.kill().expect("the child is killed");
        assert_eq!(
            child.wait().expect("the child is reaped").signal(),
            Some(libc::SIGKILL)
        );
    }

    /// In the closed arm the shell closes both outputs and blocks on standard input, which
    /// [`Child::wait`] closes, so the status comes from that wait and no look reports an exit. In the
    /// open arm `cat` holds standard error until the case drops `child.stdin` after the read, so a look
    /// reports the shell's exit.
    #[test]
    fn both_pipes_closed_ahead_of_the_exit_end_in_one_wait() {
        for (script, closed) in [
            ("exec >&- 2>&-; read gate; exit 7", true),
            (
                "exec 3<&0; /usr/bin/cat <&3 >/dev/null 3<&- & exit 7",
                false,
            ),
        ] {
            let mut seen = Vec::new();
            let mut child = shell_with(script, Stdio::piped());
            let (status, ..) = drained(&mut child, &mut |child: &mut Child| {
                let found = child.try_wait();
                if let Ok(found) = &found {
                    seen.push(found.is_some());
                }
                found
            })
            .expect("the child's outputs are read");
            drop(child.stdin.take());
            assert_eq!(status.and_then(|status| status.code()), Some(7), "{script}");
            assert_eq!(seen.contains(&true), !closed, "{script}: {seen:?}");
        }
    }

    /// `held` starts a shell whose background loop holds both pipes while the file `live` stands, for
    /// at most 300 sleeps of 0.1 seconds. The shell writes the background loop's PID to `started` and
    /// prints `done`. Both paths reach the shell as its positional parameters.
    fn held(live: &Path, started: &Path) -> Child {
        Command::new("/bin/sh")
            .arg("-c")
            .arg(
                "n=0; while [ -e \"$1\" ] && [ $n -lt 300 ]; do /usr/bin/sleep 0.1; n=$((n + 1)); done &\necho $! > \"$2\"\nprintf done",
            )
            .arg("sh")
            .arg(live)
            .arg(started)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shell starts")
    }

    fn holder(started: &Path) -> u32 {
        let holder = fs::read_to_string(started).expect("the holder's id is recorded");
        holder.trim().parse().expect("the holder's id is a number")
    }

    /// When `Child::try_wait` reports an exit or the look reaps the child and returns `ECHILD`,
    /// `drained` returns while the holder still holds both pipes. In the control the look reports no
    /// exit, and `drained` returns only after the control thread sleeps for 1.5 seconds and removes
    /// `live`.
    #[test]
    fn a_process_that_holds_the_pipes_behind_the_exit_is_not_waited_for() {
        let scratch = Scratch::new("git-drained-holder");
        let started = scratch.0.join("started");
        let [first_live, second_live, live] =
            [1, 2, 3].map(|arm| scratch.0.join(format!("live-{arm}")));
        fs::write(&first_live, "").expect("the holder's file is made");
        let began = Instant::now();
        let (status, stdout, _) = drained_by(&mut held(&first_live, &started));
        assert!(began.elapsed() < Duration::from_secs(10));
        assert_eq!(status.map(|status| status.success()), Some(true));
        assert_eq!(stdout, b"done");
        let first = holder(&started);
        assert!(runs(first), "the holder {first} still runs");
        fs::remove_file(&first_live).expect("the first holder is ended");

        fs::write(&second_live, "").expect("the holder's file is made");
        let mut looks = 0;
        let began = Instant::now();
        let read = drained(
            &mut held(&second_live, &started),
            &mut |child: &mut Child| {
                looks += 1;
                child.wait()?;
                Err(io::Error::from_raw_os_error(libc::ECHILD))
            },
        )
        .expect("the child's outputs are read");
        assert!(began.elapsed() < Duration::from_secs(10));
        assert_eq!((read.0, read.1, looks), (None, b"done".to_vec(), 1));
        let second = holder(&started);
        assert!(runs(second), "the holder {second} still runs");
        fs::remove_file(&second_live).expect("the second holder is ended");

        fs::write(&live, "").expect("the holder's file is made");
        let mut child = held(&live, &started);
        let ended = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(1500));
                fs::remove_file(&live).expect("the third holder is ended");
            });
            let ended = drained(&mut child, &mut |_: &mut Child| Ok(None));
            assert!(!live.exists(), "the read returned behind the release");
            ended
        });
        let (status, stdout, _) = ended.expect("the child's outputs are read");
        assert_eq!(status.map(|status| status.success()), Some(true));
        assert_eq!(stdout, b"done");
    }

    /// When stderr uses `Stdio::null()`, `drained` returns `InvalidInput` before calling the look; for
    /// a shell with both outputs piped, `drained` captures `out` on stdout.
    #[test]
    fn a_child_without_both_pipes_is_refused() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "printf out"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the shell starts");
        let mut looks = 0;
        let error = drained(&mut child, &mut |child: &mut Child| {
            looks += 1;
            child.try_wait()
        })
        .expect_err("a child without both pipes is refused");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(looks, 0);
        assert!(
            child.stdout.is_some(),
            "the piped output stays with the child"
        );
        child.wait().expect("the child is reaped");
        let mut looks = 0;
        let (_, stdout, _) = drained(&mut shell("printf out"), &mut |child: &mut Child| {
            looks += 1;
            child.try_wait()
        })
        .expect("the child's outputs are read");
        assert_eq!(stdout, b"out");
        assert!(looks >= 1, "{looks}");
    }

    #[test]
    fn nonblocking_makes_a_read_of_an_empty_pipe_return_at_once() {
        let (mut reader, mut writer) = io::pipe().expect("a pipe is made");
        nonblocking(reader.as_fd()).expect("the flag is set");
        let mut byte = [0; 1];
        assert_eq!(
            reader.read(&mut byte).map_err(|error| error.kind()),
            Err(io::ErrorKind::WouldBlock)
        );
        writer.write_all(b"x").expect("the byte is written");
        assert_eq!(reader.read(&mut byte).expect("the byte is read"), 1);
        assert_eq!(&byte, b"x");
    }
}
