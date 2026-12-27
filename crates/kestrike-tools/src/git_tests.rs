use std::process::Command;

use crate::environ::Environ;
use crate::git::{
    Bodyless, GitError, batch_bytes, batch_texts, blob_bytes, blob_texts, caller_environ, git,
    label, merge_base, prepared, replies, settled, without_pathspec_modes,
};
use crate::text::strip_str;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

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
fn a_command_that_keeps_the_environment_sets_each_changed_or_repeated_name_and_removes_each_absent_one()
 {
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

/// A command that holds the removal of `==` keeps the process's environment; any other is cleared and holds
/// the first value of each given name and nothing else.
#[test]
fn a_command_is_cleared_where_the_child_s_path_differs_from_the_process_s_or_repeats() {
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
        let kept = changes(&command);
        assert!(kept.contains(&mark), "{named:?}");
        let set = ("PATH".to_owned(), Some("/two".to_owned()));
        assert!(kept.contains(&set), "{named:?}: {kept:?}");
        let command = prepared(&vec![], OsStr::new(named), &vec![path("/one")]);
        let removed = ("PATH".to_owned(), None);
        assert!(changes(&command).contains(&removed), "{named:?}");
    }
}

/// A set and a removal of `PATH` in the settings are refused on a command that keeps the
/// process's environment and names its program without a `/`, and a name with `=` behind its
/// first byte is refused on every command. The controls pass: the same settings on a cleared
/// command and on a program named by a path, and a name that opens with `=`. The sentence for a
/// changed `PATH` is the one `process::spawned` gives on Linux.
#[test]
fn the_settings_of_a_command_for_another_target_are_refused_behind_the_settings() {
    let own = pairs(&[("PATH", "/one"), ("KEPT", "1")]);
    let kept = || prepared(&own, OsStr::new("tool"), &own);
    let refused = |command: &Command, words: &str| {
        let error = settled(command).expect_err("the settings are refused");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(error.to_string(), words);
    };
    let changed = "the command's PATH was changed in the start's settings";
    refused(kept().env("PATH", "/two"), changed);
    refused(kept().env_remove("PATH"), changed);
    refused(kept().env("A=B", "x"), "illegal environment variable name");
    settled(&kept()).expect("an unchanged command passes");
    settled(kept().env("=A", "B").env("OTHER", "2")).expect("other variables pass");
    let mut cleared = prepared(&pairs(&[("PATH", "/two")]), OsStr::new("tool"), &own);
    refused(cleared.env("A=B", "x"), "illegal environment variable name");
    let mut cleared = prepared(&pairs(&[("PATH", "/two")]), OsStr::new("tool"), &own);
    settled(cleared.env("PATH", "/three")).expect("a cleared command may set PATH");
    let mut named = prepared(&own, OsStr::new("/bin/tool"), &own);
    settled(named.env("PATH", "/two")).expect("a program named by a path may set PATH");
}

/// The cases that start a child through [`spawned`]. Each case gives its child a `PATH` of the
/// case's own.
#[cfg(target_os = "linux")]
mod starts {
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, DirBuilder};
    use std::io::{self, Read};
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Command, Output, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::pairs;
    use crate::environ::Environ;
    use crate::fixtures::tests::script;
    use crate::git::spawned;
    use crate::paths::tests::Scratch;
    use crate::process::{Held, Interrupt, captured_within, exited_within, held};
    use crate::restart::{Start, started_again};

    const REFUSED: &str = "echo ran > \"${0%/*}/ran\"\n";

    const LATER: &str = "#!/bin/sh\necho later\n";

    /// `captured` returns the output of a started child that exits within a minute; it kills and
    /// reaps a child that exceeds the minute.
    fn captured(child: std::process::Child) -> io::Result<Output> {
        captured_within(child, Duration::from_secs(60), &Interrupt::new())
            .expect("the case records no signal")?
            .ok_or_else(|| io::Error::other("the child outlived its minute"))
    }

    /// `ran` starts `program` in `environ` through [`spawned`] with the null device as its
    /// standard input and pipes for its two output streams. `ran` calls `set` after it has set the
    /// three streams.
    fn ran(
        environ: &Environ,
        program: &str,
        mut set: impl FnMut(&mut Command),
    ) -> io::Result<Output> {
        let child = spawned(environ, program, |command| {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            set(command);
            Ok(())
        })?;
        captured(child)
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

    /// Each row plants one candidate that cannot start in the first entry of the child's `PATH`.
    /// With a program that starts in the second entry, that program runs behind a missing
    /// interpreter, a file without the execute bit and a directory, and the start fails with
    /// `ENOEXEC` behind a file the kernel refuses; with the second entry empty, the start fails
    /// with the first candidate's error. The refused file's text never runs.
    #[test]
    fn a_start_tries_each_candidate_of_the_child_s_path() {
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
                let done = ran(&searched(&[&one, &two]), "tool", |_| {});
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

    /// The control arm starts the same program in an empty directory the case made, and the start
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
            let done = ran(&environ, "tool", |tool| {
                tool.current_dir(&work);
            });
            let done = done.expect("it starts");
            assert_eq!(String::from_utf8_lossy(&done.stdout), printed, "{path:?}");
            let elsewhere = ran(&environ, "tool", |tool| {
                tool.current_dir(&empty);
            });
            let missing = elsewhere.expect_err("the empty directory holds no tool");
            assert_eq!(missing.raw_os_error(), Some(libc::ENOENT), "{path:?}");
        }
    }

    /// `hooked` starts `program` in `environ` and the directory `work` behind the hook of
    /// `exec_last` and returns its output.
    fn hooked(environ: &Environ, program: &str, work: &Path) -> io::Result<Output> {
        let mut command = Command::new(program);
        command
            .env_clear()
            .current_dir(work)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::environ::give(&mut command, environ);
        crate::process::exec_last(&mut command, crate::process::Environment::Cleared)?;
        captured(command.spawn()?)
    }

    /// A script prints the path it was started by. Behind an entry that ends in a slash the path
    /// holds one slash, and behind an empty entry it is `./` and the name, at a start behind the
    /// hook and at a start through [`spawned`] alike. The path `host_stop::find` selects for the
    /// absolute entry is the same text.
    #[test]
    fn a_start_behind_the_hook_and_a_start_through_spawned_spell_a_candidate_alike() {
        let scratch = Scratch::new("git-spelling");
        let work = scratch.0.join("work");
        private_dir(&work);
        script(&work.join("tool"), "#!/bin/sh\nprintf '%s' \"$0\"\n");
        let slashed = format!("{}/", work.display());
        let absolute = format!("{}/tool", work.display());
        for (path, spelled) in [
            (slashed.as_str(), absolute.as_str()),
            ("", "./tool"),
            ("/nonexistent:", "./tool"),
            ("./", "./tool"),
            (".", "./tool"),
        ] {
            let environ = pairs(&[("PATH", path)]);
            let by_hook = hooked(&environ, "tool", &work).expect("the hook's start runs");
            let by_start = ran(&environ, "tool", |tool| {
                tool.current_dir(&work);
            });
            let by_start = by_start.expect("the start runs");
            assert_eq!(
                String::from_utf8_lossy(&by_hook.stdout),
                spelled,
                "{path:?}"
            );
            assert_eq!(by_start.stdout, by_hook.stdout, "{path:?}");
        }
        let found = crate::host_stop::find(&pairs(&[("PATH", &slashed)]), "tool");
        let found = found.map(std::path::PathBuf::into_os_string);
        assert_eq!(found, Some(OsString::from(&absolute)));
    }

    /// The entry and the name total `PATH_MAX - 1` bytes, so joined with no second slash they are
    /// a path the kernel accepts, and the program starts by that path. The control's entry is one
    /// slash longer: its candidate is `PATH_MAX` bytes long and the start fails with
    /// `ENAMETOOLONG`.
    #[test]
    fn a_candidate_at_the_kernel_s_bound_on_a_path_starts_behind_an_entry_that_ends_in_a_slash() {
        let scratch = Scratch::new("git-bound");
        let name = "tool-of-the-shared-search";
        script(&scratch.0.join(name), "#!/bin/sh\nprintf '%s' \"$0\"\n");
        let bound = libc::PATH_MAX as usize - 1;
        let entry = "./".repeat((bound - name.len()) / 2);
        assert_eq!(entry.len() + name.len(), bound);
        let start = |entry: &str| {
            ran(&pairs(&[("PATH", entry)]), name, |tool| {
                tool.current_dir(&scratch.0);
            })
        };
        let done = start(&entry).expect("a candidate of PATH_MAX - 1 bytes starts");
        assert!(done.status.success(), "{:?}", done.status);
        let spelled = format!("{entry}{name}");
        assert_eq!(String::from_utf8_lossy(&done.stdout), spelled);
        let past = start(&format!("{entry}/")).expect_err("a candidate of PATH_MAX bytes");
        assert_eq!(past.raw_os_error(), Some(libc::ENAMETOOLONG));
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

    /// `env` named by its path and `env` searched each print the first value of each given name
    /// and nothing else, and a variable `set` adds stands beside them.
    #[test]
    fn a_child_holds_the_first_value_of_each_given_name_and_no_other_variable() {
        let Some(program) = ["/usr/bin/env", "/bin/env"]
            .into_iter()
            .find(|program| Path::new(program).exists())
        else {
            panic!("this host holds no env");
        };
        let environ = pairs(&[("A", "1"), ("B", "2"), ("A", "3"), ("PATH", "/nowhere")]);
        let done = ran(&environ, program, |_| {}).expect("env starts");
        assert_eq!(entries(&done), ["A=1", "B=2", "PATH=/nowhere"]);
        let path = "/nowhere:/usr/bin:/bin";
        let environ = pairs(&[("A", "1"), ("B", "2"), ("A", "3"), ("PATH", path)]);
        let done = ran(&environ, "env", |env| {
            env.env("C", "4").env_remove("B");
        });
        let done = done.expect("env starts");
        assert_eq!(entries(&done), ["A=1", "C=4", &format!("PATH={path}")]);
    }

    /// The stand-in is a link to the shell in a directory of the case's own, the one entry of the
    /// child's `PATH`, which no `PATH` of the test process holds. The shell prints its first
    /// argument: the name the caller gave, where the start named the file by the candidate's
    /// path.
    #[test]
    fn a_searched_program_keeps_its_name_as_the_child_s_first_argument() {
        let scratch = Scratch::new("git-named");
        let shell = ["/bin/sh", "/usr/bin/sh"]
            .into_iter()
            .find(|shell| Path::new(shell).exists())
            .expect("this host holds a shell");
        std::os::unix::fs::symlink(shell, scratch.0.join("stand-in")).expect("the link is made");
        for entry in [scratch.0.clone(), scratch.0.join("")] {
            let output = ran(&searched(&[&entry]), "stand-in", |shell| {
                shell.args(["-c", r#"printf '%s' "$0""#]);
            });
            let output = output.expect("the stand-in starts");
            let printed = String::from_utf8_lossy(&output.stdout);
            assert_eq!(printed, "stand-in", "{output:?}");
        }
    }

    /// A `PATH` that the settings set or remove would leave the child another `PATH` than the one
    /// the search read, so the start refuses both for a searched program and the planted file
    /// never runs. The first control leaves `PATH` as it is and the planted file runs. The second
    /// names its program by a path, where the start tries that one file whatever `PATH` holds.
    #[test]
    fn a_path_changed_in_the_settings_of_a_searched_program_is_refused() {
        let scratch = Scratch::new("git-path-behind");
        script(
            &scratch.0.join("tool"),
            "#!/bin/sh\necho ran > \"${0%/*}/ran\"\n",
        );
        let environ = searched(&[&scratch.0]);
        let marker = || scratch.0.join("ran").try_exists().expect("the entry reads");
        for removed in [false, true] {
            let refused = ran(&environ, "tool", |tool| {
                if removed {
                    tool.env_remove("PATH");
                } else {
                    tool.env("PATH", "/bin:/usr/bin");
                }
            });
            let refused = refused.expect_err("the start refuses the command");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{removed}");
            let words = "the command's PATH was changed in the start's settings";
            assert_eq!(refused.to_string(), words, "{removed}");
            assert!(!marker(), "the planted file ran");
        }
        let done = ran(&environ, "tool", |_| {}).expect("the planted file starts");
        assert!(done.status.success(), "{done:?}");
        assert!(marker(), "the control ran the planted file");
        let done = ran(&environ, "/bin/sh", |shell| {
            shell.env("PATH", "/elsewhere").args(["-c", "echo $PATH"]);
        });
        assert_eq!(done.expect("the shell starts").stdout, b"/elsewhere\n");
    }

    /// An error of the settings ends the search at its candidate, whatever its number: the
    /// settings fail once with `ENOENT`, which a candidate's start passes on, and the start
    /// returns that error with the settings called once and no program of the two entries run.
    #[test]
    fn an_error_of_the_settings_ends_the_search_and_starts_no_candidate() {
        let scratch = Scratch::new("git-settings");
        let (one, two) = (scratch.0.join("one"), scratch.0.join("two"));
        for entry in [&one, &two] {
            private_dir(entry);
            script(
                &entry.join("tool"),
                "#!/bin/sh\necho ran > \"${0%/*}/ran\"\n",
            );
        }
        let mut calls = 0;
        let failed = spawned(&searched(&[&one, &two]), "tool", |_| {
            calls += 1;
            Err(io::Error::from_raw_os_error(libc::ENOENT))
        });
        let failed = unstarted(failed, "the settings fail the start");
        assert_eq!(failed.raw_os_error(), Some(libc::ENOENT));
        assert_eq!(calls, 1);
        let ran = [&one, &two].map(|entry| entry.join("ran").exists());
        assert_eq!(ran, [false, false]);
    }

    /// A variable whose name holds `=` behind its first byte is refused for a searched program and
    /// for one named by a path, from the environment handed in and from the settings. The control
    /// gives a name that opens with `=`, which an environment entry can carry.
    #[test]
    fn a_variable_name_with_an_equals_sign_behind_its_first_byte_is_refused() {
        let path = ("PATH", "/bin:/usr/bin");
        let echo = |shell: &mut Command| {
            shell.args(["-c", "echo started"]);
        };
        for name in ["==", "PATH=/elsewhere", "A=B"] {
            let given = ran(&pairs(&[path, (name, "x")]), "sh", echo);
            let named = ran(&pairs(&[path, (name, "x")]), "/bin/sh", echo);
            let set = ran(&pairs(&[path]), "sh", |shell| {
                echo(shell.env(name, "x"));
            });
            for refused in [given, named, set] {
                let refused = refused.expect_err("the start refuses the name");
                assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{name}");
                assert_eq!(refused.to_string(), "illegal environment variable name");
            }
        }
        let done = ran(&pairs(&[path, ("=A", "B")]), "sh", echo).expect("the shell starts");
        assert_eq!(done.stdout, b"started\n");
    }

    /// An entry of `PATH_MAX` bytes or more ahead of the last is refused for a searched program.
    /// The first control holds the long entry last, where the search leaves it out. The second
    /// names its program by a path with the refused `PATH`, which the start does not search.
    #[test]
    fn an_overlong_path_entry_ahead_of_the_last_is_refused_for_a_searched_program() {
        let long = "x".repeat(libc::PATH_MAX as usize);
        let ahead = pairs(&[("PATH", &format!("{long}:/bin:/usr/bin"))]);
        let echo = |shell: &mut Command| {
            shell.args(["-c", "echo started"]);
        };
        let error = ran(&ahead, "sh", echo).expect_err("the start refuses the entry");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let words = "the child's PATH holds an entry of PATH_MAX bytes or more ahead of its last";
        assert_eq!(error.to_string(), words);
        let last = pairs(&[("PATH", &format!("/bin:/usr/bin:{long}"))]);
        let done = ran(&last, "sh", echo).expect("the shell starts");
        assert_eq!(done.stdout, b"started\n");
        let done = ran(&ahead, "/bin/sh", echo).expect("a program named by a path starts");
        assert_eq!(done.stdout, b"started\n");
        let behind = pairs(&[("PATH", &format!("/bin:/usr/bin:{long}:/nonexistent"))]);
        let error = ran(&behind, "sh", echo).expect_err("an entry ahead holds the shell");
        assert_eq!(error.to_string(), words);
    }

    /// A search path whose one entry is overlong gives no candidate. The settings still run once
    /// and their checks hold: a name with `=` behind its first byte is refused, and a request
    /// with no fault fails with `ENOENT`.
    #[test]
    fn a_sole_overlong_entry_runs_the_settings_and_their_checks_and_starts_nothing() {
        let long = "x".repeat(libc::PATH_MAX as usize);
        let sole = pairs(&[("PATH", &long)]);
        let mut calls = 0;
        let missing = spawned(&sole, "sh", |_| {
            calls += 1;
            Ok(())
        });
        let missing = unstarted(missing, "the list holds no candidate");
        assert_eq!(missing.raw_os_error(), Some(libc::ENOENT));
        assert_eq!(calls, 1);
        let named = spawned(&sole, "sh", |shell| {
            shell.env("A=B", "x");
            Ok(())
        });
        let named = unstarted(named, "the name is refused");
        assert_eq!(named.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(named.to_string(), "illegal environment variable name");
    }

    /// The settings see each candidate's command in the order of the search. The first entry is
    /// missing, the second holds the program and the third holds it too: the settings run for
    /// the first two paths, once each, and the second entry's program runs. The case reads the
    /// calls of the settings, which stand ahead of each start, and the one program that ran.
    #[test]
    fn the_settings_see_each_candidate_once_in_order_and_the_first_that_starts_ends_the_search() {
        let scratch = Scratch::new("git-order");
        let (none, one, two) = (
            scratch.0.join("none"),
            scratch.0.join("one"),
            scratch.0.join("two"),
        );
        for (entry, printed) in [(&one, "one"), (&two, "two")] {
            private_dir(entry);
            script(&entry.join("tool"), &format!("#!/bin/sh\necho {printed}\n"));
        }
        let mut tried = Vec::new();
        let done = ran(&searched(&[&none, &one, &two]), "tool", |tool| {
            tried.push(tool.get_program().to_owned());
        });
        assert_eq!(
            done.expect("the second entry's program starts").stdout,
            b"one\n"
        );
        let expected =
            [none.join("tool"), one.join("tool")].map(std::path::PathBuf::into_os_string);
        assert_eq!(tried, expected);
    }

    /// The start of a target other than Linux, run here through [`crate::git::started`] with the
    /// process's environment handed in. A program named by a path keeps the process's
    /// environment and a bare name under another `PATH` gets a cleared command: each child
    /// prints exactly the given names, each with its first value. A name with `=` behind its
    /// first byte, from the environment handed in and from the settings, a `PATH` the settings
    /// set or remove on a bare name that keeps the environment, and an error of the settings
    /// each come back with no start: the program, which writes a marker, leaves none. The same
    /// program with no fault writes it. The case holds the order of the settings, the checks and
    /// the start on Linux; it runs no other target's C library.
    ///
    /// The cleared command records only the assignments to `FIRST`, `ONLY` and `PATH`. The failing
    /// settings add the marker argument first, so starting the child after the settings fail would
    /// create the marker. `started` returns the settings error even with a refused name handed in.
    /// Both `PATH` mutation cases pass the same `PATH`-only environment as `environ` and `own`.
    #[test]
    fn the_start_for_another_target_runs_the_settings_then_its_checks_then_the_command() {
        use crate::git::started;
        let scratch = Scratch::new("git-other-target");
        let marker = scratch.0.join("marker");
        let tool = scratch.0.join("tool");
        script(&tool, "#!/bin/sh\n: > \"$1\"\n");
        let own: Environ = std::env::vars_os().collect();
        let piped = |command: &mut Command| {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        };
        let printed = |environ: &Environ, program: &str, own: &Environ| {
            let mut recorded = Vec::new();
            let child = started(environ, OsStr::new(program), own, &mut |command| {
                piped(command);
                recorded = super::changes(command);
                Ok(())
            });
            let done = captured(child.expect("the program starts")).expect("it ends");
            let mut lines: Vec<String> = String::from_utf8(done.stdout)
                .expect("the names and values are UTF-8")
                .lines()
                .map(str::to_owned)
                .collect();
            lines.sort();
            (lines, recorded)
        };
        let given = pairs(&[("FIRST", "1"), ("FIRST", "2"), ("ONLY", "x")]);
        let (lines, _) = printed(&given, "/usr/bin/env", &own);
        assert_eq!(lines, ["FIRST=1", "ONLY=x"]);
        let mut searched = given.clone();
        searched.push((OsString::from("PATH"), OsString::from("/usr/bin:/bin")));
        let other = pairs(&[("PATH", "/other"), ("LEFT", "1")]);
        let (lines, recorded) = printed(&searched, "env", &other);
        assert_eq!(lines, ["FIRST=1", "ONLY=x", "PATH=/usr/bin:/bin"]);
        let set = |name: &str, value: &str| (name.to_owned(), Some(value.to_owned()));
        assert_eq!(
            recorded,
            [
                set("FIRST", "1"),
                set("ONLY", "x"),
                set("PATH", "/usr/bin:/bin")
            ],
            "the cleared command records its three names and no removal"
        );
        let illegal = "illegal environment variable name";
        let changed = "the command's PATH was changed in the start's settings";
        let named = pairs(&[("A=B", "x")]);
        let pathed = pairs(&[("PATH", "/usr/bin:/bin")]);
        let sh = OsStr::new("sh");
        let written = ["-c", ": > \"$1\"", "sh"];
        let refused = |words: &str,
                       environ: &Environ,
                       own: &Environ,
                       program: &OsStr,
                       set: &dyn Fn(&mut Command) -> io::Result<()>| {
            let refused = started(environ, program, own, &mut |command| {
                piped(command);
                set(command)?;
                command.arg(&marker);
                Ok(())
            });
            let refused = unstarted(refused, words);
            assert_eq!(refused.to_string(), words);
            let invalid = refused.kind() == io::ErrorKind::InvalidInput;
            assert_eq!(invalid, words != "the settings failed", "{words}");
            assert!(!marker.exists(), "{words}: the program ran");
        };
        refused(illegal, &named, &own, tool.as_os_str(), &|_| Ok(()));
        refused(illegal, &given, &own, tool.as_os_str(), &|command| {
            command.env("A=B", "x");
            Ok(())
        });
        refused(changed, &pathed, &pathed, sh, &|command| {
            command.args(written).env("PATH", "/two");
            Ok(())
        });
        refused(changed, &pathed, &pathed, sh, &|command| {
            command.args(written).env_remove("PATH");
            Ok(())
        });
        for environ in [&given, &named] {
            refused(
                "the settings failed",
                environ,
                &own,
                tool.as_os_str(),
                &|command| {
                    command.arg(&marker);
                    Err(io::Error::other("the settings failed"))
                },
            );
        }
        let ran = started(&given, tool.as_os_str(), &own, &mut |command| {
            piped(command.arg(&marker));
            Ok(())
        });
        let done = captured(ran.expect("the program starts")).expect("it ends");
        assert!(done.status.success(), "{done:?}");
        assert!(
            marker.exists(),
            "the program with no fault writes its marker"
        );
    }

    const PROBE: &str = "KESTRIKE_GIT_START_PROBE";

    const ARM: &str = "KESTRIKE_GIT_START_ARM";

    fn probe_id() -> String {
        crate::restart::case_id(module_path!(), "start_probe")
    }

    /// The count of calls of the C library's `fork` that the probe's process has made since
    /// [`counted`] registered, which is the call the standard library makes where it leaves
    /// `posix_spawn`.
    static FORKS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn counted() {
        FORKS.fetch_add(1, Ordering::SeqCst);
    }

    /// The three SIGCHLD actions the probe installs.
    #[derive(Clone, Copy)]
    enum Action {
        Default,
        Ignored,
        NoChildWait,
    }

    impl Action {
        fn parts(self) -> (libc::sighandler_t, libc::c_int) {
            match self {
                Self::Default => (libc::SIG_DFL, 0),
                Self::Ignored => (libc::SIG_IGN, 0),
                Self::NoChildWait => (libc::SIG_DFL, libc::SA_NOCLDWAIT),
            }
        }
    }

    /// `directs` holds where the shared start spawns a command with a working directory: under
    /// a glibc that is not linked statically, where [`crate::process::spawns`] holds for the
    /// version the library reports, and under musl, where the start reads no version.
    fn directs() -> bool {
        #[cfg(target_env = "gnu")]
        {
            // SAFETY: `gnu_get_libc_version` returns a NUL-terminated text that lives as long
            // as the process.
            let version = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
            let linked = crate::process::CRT_STATIC;
            !linked
                && version
                    .to_str()
                    .is_ok_and(|version| crate::process::spawns(version, true))
        }
        #[cfg(not(target_env = "gnu"))]
        true
    }

    /// The most bytes [`ended`] reads of a child's output, above the two lines a shell of the
    /// probe prints.
    const PRINTED: u64 = 8192;

    /// `ended` describes a started child: what it printed and what the wait for it returned. It
    /// reads the child's output up to [`PRINTED`] bytes or the pipe's end and then waits for the
    /// child. It sends no signal: the read and the wait last while a process holds the pipe or
    /// the child runs, and the companion, which holds the probe's group, ends both at its bound.
    fn ended(mut child: std::process::Child, said: impl Fn(io::Error) -> String) -> String {
        let stdout = child.stdout.take().expect("standard output is piped");
        let mut printed = Vec::new();
        stdout
            .take(PRINTED)
            .read_to_end(&mut printed)
            .expect("the child's output is read");
        let waited = child.wait().map_or_else(said, |status| status.to_string());
        let printed = String::from_utf8_lossy(&printed);
        format!("{printed:?}, wait: {waited}")
    }

    /// `supervised` starts `probe` as the leader of a process group of its own, with its two
    /// output streams in new files of `place`, and looks for its end every ten milliseconds for
    /// up to a minute, leaving it unreaped. It then sends SIGKILL to the probe's group, whose
    /// number the unreaped leader holds, so a member that still runs ends with the probe, and
    /// reaps the leader within ten seconds. It returns what the last look read: the leader's end,
    /// [`Held::Running`] for a probe that ran past the minute, or [`Held::Gone`], behind which it
    /// sends no signal. It starts no probe under a SIGCHLD action that lets the kernel reap one,
    /// since the group's number could then pass to other processes ahead of the signal.
    ///
    /// A `held` error ends the polling at once: `supervised` kills the group and reaps the leader,
    /// and then panics with that error.
    fn supervised(mut probe: Command, place: &Path) -> Held {
        crate::process::refuse_ignored_sigchld().expect("the case needs a waitable SIGCHLD");
        let stream = |name: &str| {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            options.open(place.join(name)).expect("the file is new")
        };
        probe
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(stream("stdout"))
            .stderr(stream("stderr"));
        let mut child = probe.spawn().expect("the probe starts");
        let bound = std::time::Instant::now() + Duration::from_secs(60);
        let read = loop {
            match held(child.id()) {
                Ok(Held::Running) if std::time::Instant::now() < bound => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                read => break read,
            }
        };
        if matches!(read, Ok(Held::Gone)) {
            // Another wait took the probe's end, so its id names nothing this case holds.
            drop(child);
        } else {
            let group = libc::pid_t::try_from(child.id()).expect("a process id fits");
            // SAFETY: `killpg` takes two integers and touches no memory of the caller. The last
            // `held` call returned `Held::Running`, `Held::Ended(_)` or an error, and this case
            // has not reaped the leader, so its id still names its group.
            unsafe { libc::killpg(group, libc::SIGKILL) };
            let reaped = exited_within(&mut child, Duration::from_secs(10), None);
            assert!(
                matches!(reaped, Ok(Some(_))),
                "the probe is reaped: {reaped:?}"
            );
        }
        read.expect("the probe is looked for")
    }

    /// `unstarted` is the error of a start that must fail. Where the start returned a child, it
    /// kills and reaps that child and fails the case with `why`.
    fn unstarted(started: io::Result<std::process::Child>, why: &str) -> io::Error {
        match started {
            Err(error) => error,
            Ok(mut child) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{why}");
            }
        }
    }

    /// The probe claims the [`Start`] of its companion and writes its outcome into that start's
    /// directory. It registers a `fork` handler that counts each `fork` of its process, installs
    /// the SIGCHLD action `ARM` selects and checks the action it holds. Each command it starts
    /// joins the probe's own process group, which the companion holds. The first line holds the
    /// error of a start through [`spawned`] of a program no entry holds. The second holds the
    /// output and the wait of a searched shell started through [`spawned`], which prints a word
    /// and its working directory; the settings give it a working directory where [`directs`]
    /// holds. The third holds the error of a start of the empty program in an environment that
    /// holds a refused name, and the count of calls of its settings, which return an error. The
    /// fourth holds the count of forks behind those three starts, and the count behind a
    /// control: the same shell with a cleared environment, started by the standard library under
    /// its bare name. The fifth holds the control's output and wait.
    #[test]
    fn start_probe() {
        let Some(place) = crate::restart::started_alone(PROBE, &probe_id()) else {
            return;
        };
        // SAFETY: `counted` adds to an atomic and calls nothing; the handler stays registered for
        // the life of this process, which runs this one case.
        let registered = unsafe { libc::pthread_atfork(Some(counted), None, None) };
        assert_eq!(registered, 0, "the fork handler registers");
        let arm = std::env::var(ARM).expect("the companion names an arm");
        let action = match arm.as_str() {
            "default" => Action::Default,
            "ignored" => Action::Ignored,
            "nocldwait" => Action::NoChildWait,
            other => panic!("{other} names no arm"),
        };
        let (handler, flags) = action.parts();
        let held = crate::restart::sigchld_set(handler, flags).expect("the action is set");
        assert_eq!(held, (handler, flags != 0), "{arm}");
        let empty = place.join("empty");
        private_dir(&empty);
        let said = |error: io::Error| format!("{:?} {:?}", error.raw_os_error(), error.kind());
        let group = i32::try_from(std::process::id()).expect("a process id fits");
        let directed = directs();
        let streams = |command: &mut Command| {
            command
                .args(["-c", "echo started; pwd -P"])
                .process_group(group)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if directed {
                command.current_dir(&empty);
            }
        };
        let missing = spawned(&searched(&[&empty]), "tool", |tool| {
            streams(tool);
            Ok(())
        });
        let missing = missing.map_or_else(said, |child| format!("started: {}", ended(child, said)));
        let path = searched(&[&empty, Path::new("/bin"), Path::new("/usr/bin")]);
        let shell = spawned(&path, "sh", |shell| {
            streams(shell);
            Ok(())
        });
        let shell = shell.map_or_else(said, |child| ended(child, said));
        let mut refused = path.clone();
        refused.push((OsString::from("A=B"), OsString::from("x")));
        let mut calls = 0;
        let unnamed = spawned(&refused, "", |_| {
            calls += 1;
            Err(io::Error::other("the settings ran"))
        });
        let unnamed = unnamed.map_or_else(said, |child| format!("started: {}", ended(child, said)));
        let forks = FORKS.load(Ordering::SeqCst);
        let mut control = Command::new("sh");
        control.env_clear();
        crate::environ::give(&mut control, &path);
        streams(&mut control);
        let control = ended(control.spawn().expect("the control starts"), said);
        let counted = FORKS.load(Ordering::SeqCst);
        let outcome = format!(
            "missing {missing}\nshell {shell}\nunnamed {unnamed} settings {calls}\n\
             forks {forks} control {counted}\ncontrol {control}\n"
        );
        fs::write(place.join("outcome"), outcome).expect("the outcome is written");
    }

    /// Each arm starts the test executable again by its path, with a [`Start`] of its own, and the
    /// probe installs the arm's SIGCHLD action itself. [`supervised`] holds the probe and the
    /// group its children join, for up to a minute. In every arm three calls of the start stand
    /// behind the count of forks: a program no entry holds fails with `ENOENT`; a searched shell
    /// with a process group starts and prints, in the working directory its settings name where
    /// [`directs`] holds and in the probe's own otherwise; and the empty program fails with
    /// `ENOENT` with its settings not called, in an environment whose refused name the start's
    /// checks would report. The three make no `fork`, where the control's start by the standard
    /// library makes one. Under the default action the wait returns the shell's exit; with
    /// SIGCHLD ignored and under `SA_NOCLDWAIT` the kernel reaps the shell and the wait fails
    /// with `ECHILD`. The case needs a C library under which the shared start spawns a command
    /// with no working directory.
    #[test]
    fn a_start_makes_no_fork_and_reports_a_failed_start_under_each_sigchld_action() {
        let executable = std::env::current_exe().expect("the test executable is named");
        let numbered = |number: i32| {
            let kind = io::Error::from_raw_os_error(number).kind();
            format!("{:?} {kind:?}", Some(number))
        };
        let exited = "exit status: 0".to_owned();
        for (arm, waited) in [
            ("default", exited),
            ("ignored", numbered(libc::ECHILD)),
            ("nocldwait", numbered(libc::ECHILD)),
        ] {
            let mut probe = Command::new(&executable);
            probe.args(crate::restart::words(&probe_id())).env(ARM, arm);
            let start = Start::of(&mut probe, PROBE);
            let place = start.place();
            let read = supervised(probe, place);
            let stderr = fs::read_to_string(place.join("stderr")).expect("the stream is a file");
            assert_eq!(read, Held::Ended(0), "{arm}: {stderr}");
            start.expect_taken();
            let outcome = fs::read_to_string(place.join("outcome")).expect("the probe ran");
            let directory = if directs() {
                fs::canonicalize(place.join("empty"))
            } else {
                std::env::current_dir().and_then(fs::canonicalize)
            };
            let directory = directory.expect("the directory is named");
            let printed = format!("started\n{}\n", directory.display());
            let missing = numbered(libc::ENOENT);
            let expected = format!(
                "missing {missing}\nshell {printed:?}, wait: {waited}\n\
                 unnamed {missing} settings 0\nforks 0 control 1\n\
                 control {printed:?}, wait: {waited}\n"
            );
            assert_eq!(outcome, expected, "{arm}");
        }
    }

    /// The role relies on the selected probe running first in its libtest process. Libtest runs
    /// the selected cases in ascending ID order.
    #[test]
    fn the_probe_beside_another_case_fails_with_its_start_unclaimed_and_sigchld_waitable() {
        const NAME: &str =
            "the_probe_beside_another_case_fails_with_its_start_unclaimed_and_sigchld_waitable";
        const ROLE: &str = "KESTRIKE_GIT_START_BESIDE_ROLE";
        if started_again(ROLE).is_some() {
            let held = crate::restart::sigchld_held().expect("the action of SIGCHLD reads");
            assert_eq!(
                held,
                (libc::SIG_DFL, false),
                "the probe changed the action of SIGCHLD"
            );
            return;
        }
        let probe = probe_id();
        let witness = crate::restart::case_id(module_path!(), NAME);
        assert!(
            probe < witness,
            "the ID of the role, {witness}, sorts behind the probe"
        );
        let [exact, single, alone] = crate::restart::words(&probe);
        let lists = [
            (vec![exact, single, alone, witness.as_str()], true),
            (vec![exact, alone, single], false),
        ];
        for (list, witnessed) in &lists {
            for arm in ["ignored", "nocldwait"] {
                let mut beside =
                    Command::new(std::env::current_exe().expect("the test executable is named"));
                beside
                    .args(list)
                    .env(ARM, arm)
                    .env_remove("RUST_TEST_NOCAPTURE");
                let row = format!("{arm} with {list:?}");
                let start = Start::of(&mut beside, PROBE);
                let role = Start::of(&mut beside, ROLE);
                let output = crate::restart::bounded(beside, Duration::from_secs(120));
                let stdout = crate::restart::decoded(&output.stdout);
                let stderr = crate::restart::decoded(&output.stderr);
                let report = crate::restart::reported(&witness, &stdout, &stderr);
                assert_eq!(output.status.code(), Some(101), "{row}\n{report}");
                let passed = usize::from(*witnessed);
                let summary = format!("test result: FAILED. {passed} passed; 1 failed;");
                assert!(stdout.contains(&summary), "{row}: {summary}\n{report}");
                let failed = format!("test {probe} ... FAILED\n");
                assert!(stdout.contains(&failed), "{row}: {failed}{report}");
                assert!(
                    start.unclaimed(),
                    "{row}: the probe's start lost its token\n{report}"
                );
                assert!(
                    !start.place().join("outcome").exists(),
                    "{row}: the probe wrote an outcome\n{report}"
                );
                if *witnessed {
                    role.expect_taken();
                } else {
                    assert!(role.unclaimed(), "{row}: the role ran\n{report}");
                }
            }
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

mod communicate {
    use std::io;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    #[cfg(target_os = "linux")]
    use crate::git::{Identity, awaited, ended, identified, named, stopped};
    use crate::git::{Uncommunicated, communicated, communicated_by, unkept};
    use crate::heap::limited;
    #[cfg(target_os = "linux")]
    use crate::process::Held;

    /// An `IGNORED` claim tells the stop case to expect `SIG_IGN` for SIGCHLD from its starter.
    const IGNORED: &str = "KESTRIKE_GIT_STOP_IGNORED";
    /// A `FLAGGED` claim makes the stop case set `SA_NOCLDWAIT` for its process.
    const FLAGGED: &str = "KESTRIKE_GIT_STOP_NOCLDWAIT";

    #[cfg(target_os = "linux")]
    const BESIDE: &str =
        "a_stop_case_beside_other_cases_fails_with_its_start_unclaimed_and_sigchld_waitable";
    #[cfg(target_os = "linux")]
    const UNCAPTURED: &str = "KESTRIKE_GIT_STOP_BESIDE_UNCAPTURED";
    #[cfg(target_os = "linux")]
    const NOCAPTURE: &str = "the_beside_case_passes_where_rust_test_nocapture_is_set";
    #[cfg(target_os = "linux")]
    const EQUALS: &str = "KESTRIKE_GIT_STOP_BESIDE_EQUALS";

    const STOPS: [&str; 2] = [
        "a_refused_reservation_kills_and_reaps_the_child",
        "a_stop_by_id_kills_and_reaps_a_child_under_each_action_of_sigchld",
    ];

    /// A stand-in that ignores SIGPIPE and SIGTERM and sleeps 30 seconds, so pipe closure leaves
    /// it running and SIGKILL can end it early.
    #[cfg(target_os = "linux")]
    const SLEEPER: &str = "trap '' PIPE TERM; exec sleep 30";

    /// `kernel_reaps` returns whether it claims a start: the one [`FLAGGED`] names, or else the
    /// one [`IGNORED`] names. After claiming the [`FLAGGED`] start it sets SIGCHLD to `SIG_DFL`
    /// with `SA_NOCLDWAIT` for the whole process. The returned value equals what [`unkept`] reads:
    /// whether the kernel reaps the children of this process when they exit.
    /// [`unkept`] returns `true` for `SIG_IGN` and for `SA_NOCLDWAIT`, so `kernel_reaps` compares
    /// the `SIGCHLD` handler and `SA_NOCLDWAIT` flag with the claimed start.
    ///
    /// # Panics
    ///
    /// `kernel_reaps` panics before claiming either start if [`FLAGGED`] or [`IGNORED`] is set
    /// and the arguments after `argv[0]` differ from [`crate::restart::words`] for case `name`.
    fn kernel_reaps(name: &str) -> bool {
        let test = crate::restart::case_id(module_path!(), name);
        let flagged = crate::restart::started_alone(FLAGGED, &test).is_some();
        let ignored = !flagged && crate::restart::started_alone(IGNORED, &test).is_some();
        let held = if flagged {
            crate::restart::sigchld_set(libc::SIG_DFL, libc::SA_NOCLDWAIT)
        } else {
            crate::restart::sigchld_held()
        };
        let held = held.expect("the action of SIGCHLD is set and read");
        if flagged {
            assert_eq!(held, (libc::SIG_DFL, true), "the action this case set");
        } else if ignored {
            assert_eq!(held, (libc::SIG_IGN, false), "the action its starter set");
        } else {
            assert!(held.0 != libc::SIG_IGN && !held.1, "no claim: {held:?}");
        }
        let reaps = flagged || ignored;
        assert_eq!(unkept().expect("the action of SIGCHLD reads"), reaps);
        reaps
    }

    fn shell(script: &str) -> Child {
        Command::new("/bin/sh")
            .args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shell starts")
    }

    fn waited(pid: libc::pid_t) -> Option<i32> {
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live, writable `c_int` for the whole `waitpid` call.
        let found = unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) };
        (found == -1).then(|| io::Error::last_os_error().raw_os_error().expect("an errno"))
    }

    #[test]
    fn both_streams_are_read_to_their_end_with_the_exit() {
        let read = communicated(shell("printf out; printf err >&2; exit 3")).expect("the output");
        assert_eq!(read.status.and_then(|status| status.code()), Some(3));
        assert_eq!(
            (read.stdout.as_slice(), read.stderr.as_slice()),
            (&b"out"[..], &b"err"[..])
        );
        let wide = communicated(shell(
            "head -c 300000 /dev/zero; head -c 70000 /dev/zero >&2",
        ))
        .expect("the output");
        assert_eq!((wide.stdout.len(), wide.stderr.len()), (300_000, 70_000));
        assert!(wide.status.is_some_and(|status| status.success()));
    }

    /// The stand-in ignores SIGPIPE and SIGTERM and writes a line each 0.01 seconds, 3,000 times,
    /// so pipe closure leaves the loop running and SIGKILL can end it early.
    #[test]
    fn a_refused_reservation_kills_and_reaps_the_child() {
        kernel_reaps(STOPS[0]);
        let script = "trap '' PIPE TERM; i=0; while [ $i -lt 3000 ]; do echo line; sleep 0.01; \
                      i=$((i+1)); done 2>/dev/null";
        let began = Instant::now();
        let child = shell(script);
        let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        let mut asked = 0;
        let refused = communicated_by(child, &mut |_| {
            asked += 1;
            false
        });
        assert!(
            matches!(refused, Err(Uncommunicated::Memory)),
            "{refused:?}"
        );
        assert_eq!(asked, 1);
        assert_eq!(waited(pid), Some(libc::ECHILD), "the child is reaped");
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    /// A child that prints `out` and `err` and exits 3 takes six reservations: for each of the
    /// two reads its buffer and its place in the stream's list, then the joined copy of each
    /// stream. At each reservation the case asks the kernel by `process::held`, which leaves
    /// the child unreaped, whether it still holds the child: `communicated_by` requests the
    /// first four while it does and the last two once the wait has reaped the child.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_refusal_at_each_reservation_in_turn_is_the_memory_failure_with_the_child_reaped() {
        const SCRIPT: &str = "printf out; printf err >&2; exit 3";
        for refused in 1..=7 {
            let child = shell(SCRIPT);
            let id = child.id();
            let pid = libc::pid_t::try_from(id).expect("a process id fits pid_t");
            let mut kept = Vec::new();
            let read = communicated_by(child, &mut |reservation| {
                kept.push(crate::process::held(id).expect("the kernel answers") != Held::Gone);
                kept.len() != refused && reservation().is_ok()
            });
            let expected: Vec<bool> = (1..=refused.min(6)).map(|turn| turn <= 4).collect();
            assert_eq!(kept, expected, "{refused}");
            assert_eq!(waited(pid), Some(libc::ECHILD), "{refused}: reaped");
            if refused <= 6 {
                assert!(
                    matches!(read, Err(Uncommunicated::Memory)),
                    "{refused}: {read:?}"
                );
                continue;
            }
            let read = read.expect("the output");
            assert_eq!(read.status.and_then(|status| status.code()), Some(3));
            assert_eq!(
                (read.stdout.as_slice(), read.stderr.as_slice()),
                (&b"out"[..], &b"err"[..])
            );
        }
    }

    /// Under the thread's limit of 64 bytes the test executable's allocator refuses the buffer
    /// of the first read, which takes the 4,096 bytes the stand-in writes by one `write` call.
    /// Ignoring SIGPIPE and SIGTERM prevents either signal from ending the 30-second sleeper
    /// within the test's 10-second bound.
    #[test]
    fn the_allocator_s_refusal_of_a_read_s_buffer_kills_and_reaps_the_child() {
        let began = Instant::now();
        let child = shell("trap '' PIPE TERM; head -c 4096 /dev/zero; exec sleep 30");
        let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        let refused = limited(64, || communicated(child));
        assert!(
            matches!(refused, Err(Uncommunicated::Memory)),
            "{refused:?}"
        );
        assert_eq!(waited(pid), Some(libc::ECHILD), "the child is reaped");
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    /// Under the thread's limit of 40,000 bytes the allocator grants the buffer of each read, at
    /// most 32,768 bytes, and refuses the joined copy of 300,000 bytes, which `communicated`
    /// asks for behind its wait for the child.
    #[test]
    fn the_allocator_s_refusal_of_the_joined_copy_comes_behind_the_wait() {
        let child = shell("head -c 300000 /dev/zero; exit 3");
        let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        let refused = limited(40_000, || communicated(child));
        assert!(
            matches!(refused, Err(Uncommunicated::Memory)),
            "{refused:?}"
        );
        assert_eq!(waited(pid), Some(libc::ECHILD), "the child is reaped");
    }

    /// The case reaps the third child itself, so the open of `identified` finds no such process.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_child_that_runs_or_has_ended_is_held_and_one_the_case_reaped_is_gone() {
        let began = Instant::now();
        let mut running = shell(SLEEPER);
        let pid = libc::pid_t::try_from(running.id()).expect("a process id fits pid_t");
        let held = identified(&running);
        assert!(matches!(held, Identity::Held(_)));
        stopped(&mut running, &held).expect("the stop through the descriptor");
        assert_eq!(waited(pid), Some(libc::ECHILD), "the child is reaped");
        assert!(began.elapsed() < Duration::from_secs(10));

        let mut over = shell("exit 3");
        let ended_as = loop {
            match crate::process::answered(libc::P_PID, over.id(), 0) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                answer => break answer.expect("the kernel answers"),
            }
        };
        assert_eq!(
            ended_as,
            Held::Ended(3),
            "the child has ended and is unreaped"
        );
        let held = identified(&over);
        assert!(matches!(held, Identity::Held(_)));
        let status = ended(&mut over, &held).expect("the wait");
        assert_eq!(status.and_then(|status| status.code()), Some(3));

        let mut reaped = shell("exit 3");
        let pid = libc::pid_t::try_from(reaped.id()).expect("a process id fits pid_t");
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live, writable `c_int` for the whole `waitpid` call.
        assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
        let gone = identified(&reaped);
        assert!(matches!(gone, Identity::Gone));
        assert_eq!(ended(&mut reaped, &gone).expect("no wait"), None);
        stopped(&mut reaped, &gone).expect("no signal");
        let by_id = ended(&mut reaped, &Identity::Unheld).expect("the wait by id");
        assert_eq!(by_id, None, "a wait that fails with ECHILD gives no status");
    }

    /// The process's own id opens and is no child of the process, so the check answers
    /// `ECHILD`. The second open fails with `EMFILE`. The third returns descriptor 0, which the
    /// case then finds open.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_descriptor_that_names_no_child_is_gone_and_a_refused_or_zero_open_is_unheld() {
        use std::os::fd::{FromRawFd as _, OwnedFd};
        let own = named(std::process::id(), crate::process::pidfd);
        assert!(matches!(own, Identity::Gone));
        let full = named(std::process::id(), |_| {
            Err(io::Error::from_raw_os_error(libc::EMFILE))
        });
        assert!(matches!(full, Identity::Unheld));
        // SAFETY: `named` releases a descriptor numbered 0 unclosed, so the `OwnedFd` made here
        // closes nothing; the check below fails where `named` closed it.
        let zero = named(std::process::id(), |_| {
            Ok(unsafe { OwnedFd::from_raw_fd(0) })
        });
        assert!(matches!(zero, Identity::Unheld));
        // SAFETY: `fcntl` with `F_GETFD` takes a descriptor number and reads no memory.
        assert_ne!(
            unsafe { libc::fcntl(0, libc::F_GETFD) },
            -1,
            "descriptor 0 stays open"
        );
    }

    /// The case holds a process descriptor of its own on the stand-in and asks `waitid` through
    /// it whether the stand-in is still a child of this process. The stop by id leaves the
    /// action of SIGCHLD as it found it.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_stop_by_id_kills_and_reaps_a_child_under_each_action_of_sigchld() {
        let reaps = kernel_reaps(STOPS[1]);
        let found = crate::restart::sigchld_held().expect("the action of SIGCHLD reads");
        let began = Instant::now();
        let mut child = shell(SLEEPER);
        let held = identified(&child);
        let Identity::Held(descriptor) = &held else {
            panic!("the stand-in has a process descriptor");
        };
        stopped(&mut child, &Identity::Unheld).expect("the stop by id returns");
        let left = awaited(descriptor, libc::WNOHANG).expect("the kernel answers");
        assert_eq!(left, Held::Gone, "the stand-in is reaped");
        assert_eq!(unkept().expect("the action of SIGCHLD reads"), reaps);
        if reaps {
            let restored = crate::restart::sigchld_held().expect("the action of SIGCHLD reads");
            assert_eq!(restored, found, "the handler and the flag behind the stop");
        }
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_stop_cases_pass_where_sigchld_is_ignored() {
        let own = || std::env::current_exe().expect("the test executable");
        for name in STOPS {
            let mut ignoring = Command::new("/usr/bin/env");
            ignoring.args(["--ignore-signal=CHLD", "--"]).arg(own());
            crate::restart::rerun(ignoring, module_path!(), name, IGNORED);
            crate::restart::rerun(Command::new(own()), module_path!(), name, FLAGGED);
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_start_variable_that_names_no_token_leaves_the_action_of_sigchld_as_it_stood() {
        const NAME: &str =
            "a_start_variable_that_names_no_token_leaves_the_action_of_sigchld_as_it_stood";
        const ROLE: &str = "KESTRIKE_GIT_STOP_TOKENLESS_ROLE";
        const GIVEN: &str = "KESTRIKE_GIT_STOP_TOKENLESS_GIVEN";
        if crate::restart::started_again(ROLE).is_some() {
            let given = std::env::var(GIVEN).expect("the starter names its row");
            let reached = format!("{:?}", [IGNORED, FLAGGED].map(std::env::var_os));
            assert_eq!(
                reached, given,
                "{IGNORED} and {FLAGGED} as the starter set them"
            );
            let stood = crate::restart::sigchld_held().expect("the action of SIGCHLD reads");
            let reaps = kernel_reaps(NAME);
            let left = crate::restart::sigchld_held().expect("the action of SIGCHLD reads");
            assert_eq!((reaps, left), (false, stood), "under {given}");
            return;
        }
        let empty = crate::paths::tests::Scratch::new("tokenless");
        let place = empty.0.as_os_str();
        for (ignored, flagged) in [
            (place, Some(place)),
            ("ignored".as_ref(), None),
            ("nocldwait".as_ref(), None),
        ] {
            let row = format!("{:?}", [Some(ignored), flagged]);
            println!("the row of {IGNORED} and {FLAGGED}: {row}");
            let mut role = Command::new(std::env::current_exe().expect("the test executable"));
            role.env(IGNORED, ignored).env(GIVEN, row);
            match flagged {
                Some(place) => role.env(FLAGGED, place),
                None => role.env_remove(FLAGGED),
            };
            crate::restart::rerun(role, module_path!(), NAME, ROLE);
        }
    }

    /// The role relies on the selected [`STOPS`] cases running first in its libtest process.
    /// Libtest runs the selected cases in ascending ID order.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_stop_case_beside_other_cases_fails_with_its_start_unclaimed_and_sigchld_waitable() {
        const ROLE: &str = "KESTRIKE_GIT_STOP_BESIDE_ROLE";
        if crate::restart::started_again(ROLE).is_some() {
            let held = crate::restart::sigchld_held().expect("the action of SIGCHLD reads");
            assert_eq!(
                held,
                (libc::SIG_DFL, false),
                "a stop case changed the action of SIGCHLD"
            );
            return;
        }
        let id = |name| crate::restart::case_id(module_path!(), name);
        let [first, second] = STOPS.map(id);
        let witness = id(BESIDE);
        if crate::restart::started_alone(UNCAPTURED, &witness).is_some() {
            assert_eq!(
                std::env::var("RUST_TEST_NOCAPTURE").as_deref(),
                Ok("1"),
                "the variable of the rerun that names {UNCAPTURED}"
            );
        }
        assert!(
            first < witness && second < witness,
            "the ID of the role, {witness}, sorts behind the stop cases"
        );
        let [exact, single, stop] = crate::restart::words(&first);
        let lists = [
            (
                vec![exact, single, stop, second.as_str(), witness.as_str()],
                vec![&first, &second],
                true,
            ),
            (
                vec![witness.as_str(), exact, single, stop],
                vec![&first],
                true,
            ),
            (vec![single, exact, stop], vec![&first], false),
        ];
        for (list, stops, witnessed) in &lists {
            for modes in [&[FLAGGED][..], &[IGNORED], &[FLAGGED, IGNORED]] {
                let mut beside =
                    Command::new(std::env::current_exe().expect("the test executable"));
                beside
                    .args(list)
                    .env_remove(FLAGGED)
                    .env_remove(IGNORED)
                    .env_remove(UNCAPTURED)
                    .env_remove("RUST_TEST_NOCAPTURE");
                let given = format!("{:?}", beside.get_args().collect::<Vec<_>>());
                let row = format!("{modes:?} with {given}");
                let starts: Vec<_> = modes
                    .iter()
                    .map(|mode| crate::restart::Start::of(&mut beside, mode))
                    .collect();
                let role = crate::restart::Start::of(&mut beside, ROLE);
                let output = crate::restart::bounded(beside, Duration::from_secs(120));
                let stdout = crate::restart::decoded(&output.stdout);
                let stderr = crate::restart::decoded(&output.stderr);
                let report = crate::restart::reported(&witness, &stdout, &stderr);
                assert_eq!(output.status.code(), Some(101), "{row}\n{report}");
                let passed = usize::from(*witnessed);
                let failed = stops.len();
                let summary = format!("test result: FAILED. {passed} passed; {failed} failed;");
                assert!(stdout.contains(&summary), "{row}: {summary}\n{report}");
                let count =
                    |text: &str| stdout.matches(text).count() + stderr.matches(text).count();
                assert_eq!(count(&given), failed, "{row}\n{report}");
                let at = |line: String| {
                    stdout
                        .find(&line)
                        .unwrap_or_else(|| panic!("{row}: {line}\n{report}"))
                };
                for stop in stops {
                    let failed = at(format!("test {stop} ... FAILED\n"));
                    if *witnessed {
                        let passed = at(format!("test {witness} ... ok\n"));
                        assert!(
                            failed < passed,
                            "{row}: the role runs behind {stop}\n{report}"
                        );
                    }
                    let words = format!("{:?}", crate::restart::words(stop));
                    let lines = stdout
                        .lines()
                        .filter(|line| line.contains(&given) && line.contains(&words));
                    assert_eq!(lines.count(), 1, "{row}: a line with {words}\n{report}");
                }
                for start in &starts {
                    assert!(start.unclaimed(), "{row}: a start lost its token\n{report}");
                }
                if *witnessed {
                    role.expect_taken();
                } else {
                    assert!(role.unclaimed(), "{row}: the role ran\n{report}");
                }
            }
        }
    }

    /// With `RUST_TEST_NOCAPTURE=1`, libtest leaves panic output on standard error.
    #[test]
    #[cfg(target_os = "linux")]
    fn the_beside_case_passes_where_rust_test_nocapture_is_set() {
        let own = std::env::current_exe().expect("the test executable");
        if crate::restart::started_again(EQUALS).is_some() {
            let named = own.to_string_lossy();
            assert!(named.contains('='), "{named} holds an equals sign");
        }
        let mut uncaptured = Command::new(own);
        uncaptured.env("RUST_TEST_NOCAPTURE", "1");
        crate::restart::rerun(uncaptured, module_path!(), BESIDE, UNCAPTURED);
    }

    /// `Scratch` puts its label into the directory's name, so the path of the linked test
    /// executable holds `=`.
    #[test]
    #[cfg(target_os = "linux")]
    fn the_nocapture_case_passes_from_an_executable_whose_path_holds_an_equals_sign() {
        let scratch = crate::paths::tests::Scratch::new("a=b");
        let linked = scratch.0.join("tests");
        let own = std::env::current_exe().expect("the test executable");
        if std::fs::hard_link(&own, &linked).is_err() {
            // The kernel refuses to execute a file that a process holds open for writing, and a
            // child another case forks during a write by this process inherits that descriptor.
            // Only `/bin/cp` holds the writable descriptor. `bounded` reaps that child before
            // `rerun` executes `linked`.
            let mut copy = Command::new("/bin/cp");
            copy.arg("--").arg(&own).arg(&linked);
            let copied = crate::restart::bounded(copy, Duration::from_secs(300));
            assert!(
                copied.status.success(),
                "the test executable is copied: {copied:?}"
            );
        }
        crate::restart::rerun(Command::new(&linked), module_path!(), NOCAPTURE, EQUALS);
    }

    /// The case reaps the child itself first. On Linux the open of `identified` then finds no
    /// such process; elsewhere the wait of `communicated` fails with `ECHILD`, the error of a
    /// wait where SIGCHLD is ignored.
    #[test]
    fn a_wait_that_finds_no_child_gives_the_output_and_no_status() {
        let child = shell("printf out; exit 3");
        let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live, writable `c_int` for the whole `waitpid` call.
        assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
        let read = communicated(child).expect("the output");
        assert_eq!(read.status, None);
        assert_eq!(read.stdout, b"out");
    }
}

#[test]
fn collected_reads_both_streams_past_a_pipe_s_capacity_and_reaps_the_child() {
    let child = Command::new("/bin/sh")
        .args([
            "-c",
            "head -c 200000 /dev/zero; head -c 200000 /dev/zero >&2; exit 3",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let output = crate::git::collected(child).unwrap();
    assert_eq!(
        (
            output.status.code(),
            output.stdout.len(),
            output.stderr.len()
        ),
        (Some(3), 200_000, 200_000)
    );
}

#[test]
fn collected_drops_a_piped_standard_input_so_a_reader_of_it_ends() {
    let child = Command::new("/bin/cat")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let output = crate::git::collected(child).unwrap();
    assert_eq!(
        (
            output.status.code(),
            output.stdout.len(),
            output.stderr.len()
        ),
        (Some(0), 0, 0)
    );
}

#[test]
fn collected_refuses_a_child_whose_standard_error_is_not_piped() {
    let child = Command::new("/bin/true")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let refused = crate::git::collected(child).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
}

#[test]
#[cfg(target_os = "linux")]
fn a_failed_pipe_read_kills_the_child_and_returns_the_read_s_error() {
    let mut child = Command::new("/bin/sleep")
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let directory = std::fs::File::open("/").unwrap();
    let started = std::time::Instant::now();
    let read = crate::git::drained_pipes([directory.try_clone().unwrap(), directory]);
    assert_eq!(
        read.unwrap_err().raw_os_error(),
        Some(libc::EISDIR),
        "a directory's read fails with EISDIR"
    );
    child.kill().unwrap();
    assert!(std::os::unix::process::ExitStatusExt::signal(&child.wait().unwrap()).is_some());
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}
