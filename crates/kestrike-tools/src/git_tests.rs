use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

use crate::environ::Environ;
use crate::git::{
    Bodyless, GitError, batch_bytes, batch_texts, blob_bytes, blob_texts, caller_environ, git,
    label, merge_base, prepared, replies, without_pathspec_modes,
};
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
fn a_command_the_library_starts_sets_each_changed_or_repeated_name_and_removes_each_absent_one() {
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
    let command = prepared(&environ, OsStr::new("git"), &own);
    let set = |name: &str, value: &str| (name.to_owned(), Some(value.to_owned()));
    let removed = |name: &str| (name.to_owned(), None);
    assert_eq!(
        changes(&command),
        [
            removed("=="),
            set("CHANGED", "new"),
            removed("GONE"),
            set("NEW", "n"),
            set("TWICE", "1"),
            removed("TWICE_GONE"),
        ]
    );
    assert_eq!(command.get_program(), "git");
    let unchanged = prepared(&own[..2].to_vec(), OsStr::new("git"), &own[..2].to_vec());
    assert_eq!(changes(&unchanged), [removed("==")]);
}

/// A command that holds the removal of `==` is the standard library's to start; any other holds
/// the first value of each given name and nothing else, for the hook of `ready`.
#[test]
fn a_searched_command_is_the_hook_s_where_the_child_s_path_differs_from_the_process_s_or_repeats() {
    let path = |value: &str| (OsString::from("PATH"), OsString::from(value));
    let mark = ("==".to_owned(), None);
    let rows = [
        (
            "once and unchanged",
            vec![path("/one")],
            vec![path("/one")],
            true,
        ),
        (
            "once and changed",
            vec![path("/two")],
            vec![path("/one")],
            false,
        ),
        (
            "twice and equal",
            vec![path("/one")],
            vec![path("/one"), path("/one")],
            false,
        ),
        (
            "twice and different, the process's own",
            vec![path("/one"), path("/two")],
            vec![path("/one"), path("/two")],
            false,
        ),
        (
            "twice, the second wanted",
            vec![path("/two")],
            vec![path("/one"), path("/two")],
            false,
        ),
        ("absent", vec![], vec![], true),
        ("added", vec![path("/two")], vec![], false),
        ("removed", vec![], vec![path("/one")], false),
    ];
    for (state, environ, own, library) in rows {
        let command = prepared(&environ, OsStr::new("tool"), &own);
        assert_eq!(command.get_program(), "tool", "{state}");
        let changes = changes(&command);
        assert_eq!(changes.contains(&mark), library, "{state}: {changes:?}");
        if !library {
            let first = environ
                .first()
                .map(|(_, value)| value.to_string_lossy().into_owned());
            let given: Vec<_> = first
                .map(|value| ("PATH".to_owned(), Some(value)))
                .into_iter()
                .collect();
            assert_eq!(changes, given, "{state}");
        }
    }
    for named in ["./tool", "dir/tool", "/abs/tool", ""] {
        let command = prepared(&vec![path("/two")], OsStr::new(named), &vec![path("/one")]);
        assert_eq!(command.get_program(), named);
        assert!(changes(&command).contains(&mark), "{named:?}");
    }
}

/// The cases that start a child through [`ready`]. Each takes its branch from a modelled process
/// environment handed to [`prepared`], or from a program named by a path, so the runner's own
/// `PATH` decides none of them.
#[cfg(target_os = "linux")]
mod starts {
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, DirBuilder};
    use std::io::{self, Read};
    use std::os::unix::fs::DirBuilderExt;
    use std::path::Path;
    use std::process::{Command, Output, Stdio};
    use std::time::Duration;

    use super::{changes, pairs};
    use crate::environ::Environ;
    use crate::fixtures::tests::script;
    use crate::git::{command, prepared, ready};
    use crate::paths::tests::Scratch;
    use crate::process::{Interrupt, captured_within};
    use crate::restart::{Start, started_again};

    const REFUSED: &str = "echo ran > \"${0%/*}/ran\"\n";

    const LATER: &str = "#!/bin/sh\necho later\n";

    /// `differing` prepares `program` for a process modelled to hold one `PATH` that no case gives
    /// a child, so the command is cleared whatever `PATH` the runner holds.
    fn differing(environ: &Environ, program: &str) -> Command {
        let own = pairs(&[("PATH", "/kestrike-git-cases-own")]);
        let command = prepared(environ, OsStr::new(program), &own);
        let mark = ("==".to_owned(), None);
        assert!(!changes(&command).contains(&mark), "the command is cleared");
        command
    }

    /// `captured` returns the output of a started child that exits within a minute; it kills and
    /// reaps a child that exceeds the minute.
    fn captured(child: std::process::Child) -> io::Result<Output> {
        captured_within(child, Duration::from_secs(60), &Interrupt::new())
            .expect("the case records no signal")?
            .ok_or_else(|| io::Error::other("the child outlived its minute"))
    }

    /// `ran` passes `command` to [`ready`], starts it with its output captured and returns the
    /// output.
    fn ran(command: &mut Command) -> io::Result<Output> {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        captured(ready(command)?.spawn()?)
    }

    fn private_dir(path: &Path) {
        DirBuilder::new()
            .mode(0o700)
            .create(path)
            .expect("the directory is new");
    }

    fn searched(entries: &[&Path]) -> Environ {
        let path = std::env::join_paths(entries).expect("the entries hold no colon");
        vec![(OsString::from("PATH"), path)]
    }

    #[derive(Clone, Copy, Debug)]
    enum Ahead {
        NoInterpreter,
        Refused,
        Plain,
        Directory,
    }

    /// Each row plants one candidate that cannot start in the first entry of the child's `PATH`,
    /// on a cleared command. With a program that starts in the second entry, that program runs
    /// behind a missing interpreter, a file without the execute bit and a directory, and the start
    /// fails with `ENOEXEC` behind a file the kernel refuses; with the second entry empty, the
    /// start fails with the first candidate's error. The refused file's text never runs.
    #[test]
    fn a_start_tries_each_candidate_of_the_child_s_path_in_the_child() {
        let rows = [
            (Ahead::NoInterpreter, libc::ENOENT, true),
            (Ahead::Refused, libc::ENOEXEC, false),
            (Ahead::Plain, libc::EACCES, true),
            (Ahead::Directory, libc::EACCES, true),
        ];
        for (ahead, alone, passed) in rows {
            for later in [true, false] {
                let scratch = Scratch::new("git-candidates");
                let (one, two) = (scratch.0.join("one"), scratch.0.join("two"));
                private_dir(&one);
                private_dir(&two);
                match ahead {
                    Ahead::NoInterpreter => {
                        script(&one.join("tool"), "#!/nonexistent/interpreter\n");
                    }
                    Ahead::Refused => script(&one.join("tool"), REFUSED),
                    Ahead::Plain => fs::write(one.join("tool"), LATER).expect("written"),
                    Ahead::Directory => private_dir(&one.join("tool")),
                }
                if later {
                    script(&two.join("tool"), LATER);
                }
                let done = ran(&mut differing(&searched(&[&one, &two]), "tool"));
                let row = format!("{ahead:?}, a later program {later}: {done:?}");
                match done {
                    Ok(output) => {
                        assert!(later && passed, "{row}");
                        assert!(output.status.success(), "{row}");
                        assert_eq!(output.stdout, b"later\n", "{row}");
                    }
                    Err(error) => {
                        assert!(!(later && passed), "{row}");
                        assert_eq!(error.raw_os_error(), Some(alone), "{row}");
                    }
                }
                let marker = one.join("ran").try_exists().expect("the entry reads");
                assert!(!marker, "{row}");
            }
        }
    }

    /// The control arm starts the same command in an empty directory the case made, and the start
    /// fails: the working directory is the one input that differs between the arms.
    #[test]
    fn a_relative_and_an_empty_path_entry_are_read_against_the_child_s_working_directory() {
        let scratch = Scratch::new("git-relative");
        let (work, empty) = (scratch.0.join("work"), scratch.0.join("empty"));
        private_dir(&work);
        private_dir(&empty);
        private_dir(&work.join("bin"));
        script(&work.join("bin/tool"), "#!/bin/sh\necho relative\n");
        script(&work.join("tool"), "#!/bin/sh\necho empty\n");
        for (path, printed) in [
            ("bin", "relative\n"),
            ("", "empty\n"),
            ("none::bin", "empty\n"),
        ] {
            let environ = pairs(&[("PATH", path)]);
            let done = ran(differing(&environ, "tool").current_dir(&work)).expect("it starts");
            assert_eq!(String::from_utf8_lossy(&done.stdout), printed, "{path:?}");
            let elsewhere = ran(differing(&environ, "tool").current_dir(&empty));
            let missing = elsewhere.expect_err("the empty directory holds no tool");
            assert_eq!(missing.raw_os_error(), Some(libc::ENOENT), "{path:?}");
        }
    }

    /// `entries` are the sorted lines `env` printed.
    fn entries(done: &Output) -> Vec<String> {
        let mut entries: Vec<String> = String::from_utf8_lossy(&done.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        entries.sort_unstable();
        entries
    }

    /// `env` named by its path is the standard library's to start, and `env` searched on a
    /// cleared command is the hook's: each prints the first value of each given name and nothing
    /// else.
    #[test]
    fn a_child_holds_the_first_value_of_each_given_name_and_no_other_variable() {
        let Some(program) = ["/usr/bin/env", "/bin/env"]
            .into_iter()
            .find(|program| Path::new(program).exists())
        else {
            panic!("this host holds no env");
        };
        let environ = pairs(&[("A", "1"), ("B", "2"), ("A", "3"), ("PATH", "/nowhere")]);
        let done = ran(&mut command(&environ, program)).expect("env starts");
        assert_eq!(entries(&done), ["A=1", "B=2", "PATH=/nowhere"]);
        let path = "/nowhere:/usr/bin:/bin";
        let environ = pairs(&[("A", "1"), ("B", "2"), ("A", "3"), ("PATH", path)]);
        let done = ran(&mut differing(&environ, "env")).expect("env starts");
        assert_eq!(entries(&done), ["A=1", "B=2", &format!("PATH={path}")]);
    }

    #[test]
    fn a_searched_program_keeps_its_name_as_the_child_s_first_argument() {
        let environ = pairs(&[("PATH", "/nowhere:/bin:/usr/bin")]);
        let mut shell = differing(&environ, "sh");
        shell.args(["-c", r#"printf '%s' "$0""#]);
        let output = ran(&mut shell).expect("the shell starts");
        assert_eq!(String::from_utf8_lossy(&output.stdout), "sh", "{output:?}");
    }

    #[cfg(not(target_env = "musl"))]
    fn failing(command: &mut Command) {
        use std::os::unix::process::CommandExt;
        // SAFETY: the hook builds an error from a constant and calls nothing.
        unsafe {
            command.pre_exec(|| Err(io::Error::from_raw_os_error(libc::EDOM)));
        }
    }

    /// `started_behind` passes a shell command to [`ready`], registers behind the call a hook that
    /// fails with `EDOM`, starts the command and returns what the shell printed.
    #[cfg(not(target_env = "musl"))]
    fn started_behind(command: &mut Command) -> io::Result<String> {
        command
            .args(["-c", "echo started ${KESTRIKE_GIT_CASE-unset}"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        ready(command)?;
        failing(command);
        let done = captured(command.spawn()?)?;
        Ok(String::from_utf8_lossy(&done.stdout).into_owned())
    }

    /// `ready` reads a command with a cleared environment as the hook's and a command that holds
    /// the removal of `==` as the standard library's. The hook replaces the child's image or fails
    /// the start, so the hook's command starts whatever hook stands behind `ready`: a child whose
    /// `PATH` differs from the modelled process's, with and without a caller's removal of another
    /// name, and a child of a process modelled to hold the child's `PATH` twice. On the library's
    /// command, a child with the process's own `PATH`, `ready` registers nothing, so the hook
    /// behind it runs and fails the start. The control arm registers the failing hook ahead of
    /// `ready` on the hook's command. Under musl `exec_last` registers no hook.
    #[cfg(not(target_env = "musl"))]
    #[test]
    fn ready_registers_its_hook_last_on_a_cleared_command_and_nothing_on_the_library_s() {
        let path = ("PATH", "/bin:/usr/bin");
        let environ = pairs(&[path, ("KESTRIKE_GIT_CASE", "given")]);
        let printed = started_behind(&mut differing(&environ, "sh")).expect("the shell starts");
        assert_eq!(printed, "started given\n");
        let mut removing = differing(&environ, "sh");
        removing.env_remove("KESTRIKE_GIT_CASE");
        let printed = started_behind(&mut removing).expect("the shell starts");
        assert_eq!(printed, "started unset\n");
        let twice = prepared(&pairs(&[path]), OsStr::new("sh"), &pairs(&[path, path]));
        let mark = ("==".to_owned(), None);
        assert!(!changes(&twice).contains(&mark), "a repeated PATH clears");
        let mut twice = twice;
        let printed = started_behind(&mut twice).expect("the shell starts");
        assert_eq!(printed, "started unset\n");
        let mut own = crate::environ::first_of_each(std::env::vars_os().collect());
        crate::environ::remove(&mut own, "KESTRIKE_GIT_CASE");
        let mut library = prepared(&own, OsStr::new("sh"), &own);
        assert!(
            changes(&library).contains(&mark),
            "an equal PATH is the library's"
        );
        let refused = started_behind(&mut library).expect_err("the hook behind ready runs");
        assert_eq!(refused.raw_os_error(), Some(libc::EDOM));
        let mut ahead = differing(&environ, "sh");
        ahead.args(["-c", "echo started"]);
        failing(&mut ahead);
        let refused = ran(&mut ahead).expect_err("the caller's hook fails the start");
        assert_eq!(refused.raw_os_error(), Some(libc::EDOM));
    }

    /// A set or a removal of `PATH` behind `command` on a searched command of the library's would
    /// move the library's start to `execvp`, which hands a refused file to a shell. `ready`
    /// refuses both and the refused file's text never runs. The control names its program by a
    /// path, where the library starts that one file whatever `PATH` holds.
    #[test]
    fn ready_refuses_a_path_changed_behind_command_on_a_searched_command_of_the_library_s() {
        let scratch = Scratch::new("git-path-behind");
        script(&scratch.0.join("tool"), REFUSED);
        let own = crate::environ::first_of_each(std::env::vars_os().collect());
        let words = "the command's PATH was changed behind git::command";
        for removed in [false, true] {
            let mut library = prepared(&own, OsStr::new("tool"), &own);
            if removed {
                library.env_remove("PATH");
            } else {
                library.env("PATH", &scratch.0);
            }
            let refused = ran(&mut library).expect_err("ready refuses the command");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{removed}");
            assert!(
                refused.to_string().starts_with(words),
                "{removed}: {refused}"
            );
        }
        let marker = scratch.0.join("ran").try_exists().expect("the entry reads");
        assert!(!marker, "the refused text ran");
        let mut named = prepared(&own, OsStr::new("/bin/sh"), &own);
        named.env("PATH", &scratch.0).args(["-c", "echo named"]);
        let done = ran(&mut named).expect("a program named by a path starts");
        assert_eq!(done.stdout, b"named\n");
    }

    /// A variable whose name holds `=` behind its first byte is refused on a command of either
    /// branch, the name `==` among them, which would stand in the mark's place. The control gives
    /// a name that opens with `=`, which an environment entry can carry.
    #[test]
    fn ready_refuses_a_variable_name_with_an_equals_sign_behind_its_first_byte() {
        let path = ("PATH", "/bin:/usr/bin");
        for name in ["==", "PATH=/elsewhere", "A=B"] {
            let environ = pairs(&[path, (name, "x")]);
            let library = prepared(&environ, OsStr::new("sh"), &pairs(&[path]));
            for mut command in [library, differing(&environ, "sh")] {
                command.args(["-c", "echo started"]);
                let refused = ran(&mut command).expect_err("ready refuses the name");
                assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{name}");
                assert_eq!(refused.to_string(), "illegal environment variable name");
            }
        }
        let mut leading = differing(&pairs(&[path, ("=A", "B")]), "sh");
        leading.args(["-c", "echo started"]);
        let done = ran(&mut leading).expect("the shell starts");
        assert_eq!(done.stdout, b"started\n");
    }

    /// The hook's search reads an entry of `PATH_MAX` bytes or more as the program's bare name
    /// where another entry follows it, so `ready` refuses such a `PATH` on a cleared command on
    /// the targets where it registers the hook (`cfg(not(target_env = "musl"))`). The first
    /// control holds the long entry last, where the search skips it. The second names its program
    /// by a path with the refused `PATH`: the command is marked, `ready` passes it and the
    /// library starts that one file.
    #[test]
    fn ready_refuses_an_overlong_path_entry_ahead_of_the_last_on_a_cleared_command() {
        let long = "x".repeat(libc::PATH_MAX as usize);
        let ahead = pairs(&[("PATH", &format!("{long}:/bin:/usr/bin"))]);
        #[cfg(not(target_env = "musl"))]
        {
            let mut refused = differing(&ahead, "sh");
            refused.args(["-c", "echo started"]);
            let error = ran(&mut refused).expect_err("ready refuses the entry");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            let words =
                "the child's PATH holds an entry of PATH_MAX bytes or more ahead of its last";
            assert_eq!(error.to_string(), words);
        }
        let last = pairs(&[("PATH", &format!("/bin:/usr/bin:{long}"))]);
        let mut started = differing(&last, "sh");
        started.args(["-c", "echo started"]);
        let done = ran(&mut started).expect("the shell starts");
        assert_eq!(done.stdout, b"started\n");
        let own = pairs(&[("PATH", "/kestrike-git-cases-own")]);
        let mut named = prepared(&ahead, OsStr::new("/bin/sh"), &own);
        let mark = ("==".to_owned(), None);
        assert!(changes(&named).contains(&mark), "the command is marked");
        named.args(["-c", "echo named"]);
        let done = ran(&mut named).expect("a program named by a path starts");
        assert_eq!(done.stdout, b"named\n");
    }

    const PROBE: &str = "KESTRIKE_GIT_SIGCHLD_PROBE";

    const ARM: &str = "KESTRIKE_GIT_SIGCHLD_ARM";

    /// `sigchld` installs `set` as this process's SIGCHLD action, a handler and its flags with an
    /// empty mask, where one is given. It returns the handler of the action the process then
    /// holds and whether that action carries `SA_NOCLDWAIT`.
    fn sigchld(
        set: Option<(libc::sighandler_t, libc::c_int)>,
    ) -> io::Result<(libc::sighandler_t, bool)> {
        // SAFETY: all-zero bytes are a valid `sigaction`, and `new` and `held` are live locals.
        // `sigemptyset` writes the mask of `new`. The first `sigaction` reads `new`, whose handler
        // is `SIG_DFL` or `SIG_IGN` at every caller, so the kernel calls no function of this
        // process. The second, with a null new action, writes the installed action into `held`.
        unsafe {
            if let Some((handler, flags)) = set {
                let mut new: libc::sigaction = std::mem::zeroed();
                new.sa_sigaction = handler;
                new.sa_flags = flags;
                if libc::sigemptyset(&raw mut new.sa_mask) != 0
                    || libc::sigaction(libc::SIGCHLD, &raw const new, std::ptr::null_mut()) != 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            let mut held: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &raw mut held) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok((held.sa_sigaction, held.sa_flags & libc::SA_NOCLDWAIT != 0))
        }
    }

    /// The probe claims the [`Start`] of its companion and writes its outcome into that start's
    /// directory. The first line holds the SIGCHLD action the process began with. The probe then
    /// installs the action `ARM` selects, in its own process, and checks the action it holds.
    /// The second line records the outcome of `ready` followed by `spawn` for a cleared command:
    /// an error from either call, or the child's standard output and the `wait` result. The
    /// third line holds what `ready` returns for a marked command, which the probe leaves
    /// unstarted.
    #[test]
    fn sigchld_probe() {
        let Some(place) = started_again(PROBE) else {
            return;
        };
        let began = sigchld(None).expect("the action reads");
        let arm = std::env::var(ARM).expect("the companion names an arm");
        let (handler, flags, program) = match arm.as_str() {
            "default" | "inherited" => (libc::SIG_DFL, 0, "tool"),
            "ignored" => (libc::SIG_IGN, 0, "tool"),
            "nocldwait" => (libc::SIG_DFL, libc::SA_NOCLDWAIT, "sh"),
            other => panic!("{other} names no arm"),
        };
        let held = sigchld(Some((handler, flags))).expect("the action is set");
        assert_eq!(held, (handler, flags != 0), "{arm}");
        let empty = place.join("empty");
        private_dir(&empty);
        let environ = match program {
            "sh" => searched(&[&empty, Path::new("/bin"), Path::new("/usr/bin")]),
            _ => searched(&[&empty]),
        };
        let said = |error: io::Error| format!("{:?} {:?}", error.raw_os_error(), error.kind());
        let mut cleared = differing(&environ, program);
        cleared
            .args(["-c", "echo started"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let cleared = match ready(&mut cleared).and_then(|command| command.spawn()) {
            Err(error) if error.raw_os_error().is_none() => format!("refused: {error}"),
            Err(error) => format!("failed: {}", said(error)),
            Ok(mut child) => {
                let mut printed = String::new();
                let mut stdout = child.stdout.take().expect("standard output is piped");
                stdout.read_to_string(&mut printed).expect("it reads");
                let waited = child.wait().map_or_else(said, |status| status.to_string());
                format!("started: {printed:?}, wait: {waited}")
            }
        };
        let mut marked = prepared(&environ, OsStr::new(program), &environ);
        let mark = ("==".to_owned(), None);
        assert!(changes(&marked).contains(&mark), "the command is marked");
        let marked = match ready(&mut marked) {
            Ok(_) => "passed".to_owned(),
            Err(error) => format!("refused: {error}"),
        };
        let outcome = format!("began {began:?}\ncleared {cleared}\nmarked {marked}\n");
        fs::write(place.join("outcome"), outcome).expect("the outcome is written");
    }

    /// With SIGCHLD ignored, the standard library's start behind a hook cannot read the child of
    /// a failed start, so `ready` refuses the cleared command ahead of the start and passes the
    /// marked command unchanged. With SIGCHLD at its default, `ready` passes both commands and
    /// the cleared command's start fails with `ENOENT`. Under the default handler with
    /// `SA_NOCLDWAIT`, `ready` passes the cleared command, its start succeeds, and the wait for
    /// the child that the kernel reaped fails with `ECHILD`. In the last arm a hook sets
    /// `SA_NOCLDWAIT` in the forked child that then executes the probe, and the probe begins
    /// with the flag clear, as in every arm: `execve` resets the flags of each action. Each arm
    /// starts the test executable again by its path, with a [`Start`] of its own, and the probe
    /// installs the arm's action itself.
    #[test]
    fn a_cleared_command_is_refused_where_sigchld_is_ignored_and_fails_its_start_otherwise() {
        use std::os::unix::process::CommandExt;
        let executable = std::env::current_exe().expect("the test executable is named");
        let numbered = |number: i32| {
            let kind = io::Error::from_raw_os_error(number).kind();
            format!("{:?} {kind:?}", Some(number))
        };
        let missing = format!("failed: {}", numbered(libc::ENOENT));
        let ignored = format!("refused: {}", crate::process::SIGCHLD_IGNORED);
        let reaped = format!("started: \"started\\n\", wait: {}", numbered(libc::ECHILD));
        for (arm, cleared) in [
            ("default", missing.clone()),
            ("ignored", ignored),
            ("nocldwait", reaped),
            ("inherited", missing),
        ] {
            let mut probe = Command::new(&executable);
            probe
                .args(["--exact", "git::tests::starts::sigchld_probe"])
                .arg("--test-threads=1")
                .env(ARM, arm)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if arm == "inherited" {
                // SAFETY: between `fork` and `exec` the hook calls `sigemptyset` and `sigaction`,
                // which are async-signal-safe, and builds its error from a number.
                unsafe {
                    probe.pre_exec(
                        || match sigchld(Some((libc::SIG_DFL, libc::SA_NOCLDWAIT)))? {
                            (libc::SIG_DFL, true) => Ok(()),
                            _ => Err(io::Error::from_raw_os_error(libc::EDOM)),
                        },
                    );
                }
            }
            let start = Start::of(&mut probe, PROBE);
            let done = captured(probe.spawn().expect("the probe starts")).expect("it ends");
            assert!(done.status.success(), "{arm}: {done:?}");
            start.expect_taken();
            let outcome = fs::read_to_string(start.place().join("outcome")).expect("the probe ran");
            let default = (libc::SIG_DFL, false);
            let expected = format!("began {default:?}\ncleared {cleared}\nmarked passed\n");
            assert_eq!(outcome, expected, "{arm}");
        }
    }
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
