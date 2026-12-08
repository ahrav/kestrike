//! These cases use `execve` to supply two `PATH` entries. Both a standalone scan and a push run Git
//! from the first entry.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use kestrike_tools::git::{caller_environ, push_environ};

use super::push::{BINARY, Fixture, Run, executable, finished, spawn_with_input, which};
use crate::exec_support::raw;

fn directory(fx: &Fixture, name: &str) -> PathBuf {
    let path = fx.temp.join(name);
    DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .expect("the directory is made");
    path
}

/// `logging` plants in `dir` a wrapper named `program` and, beside it, a link to `real`. The
/// wrapper appends `program name` to the log, followed by its `PATH` where `path` holds, and
/// executes the link, which it finds by its own path.
fn logging(dir: &Path, program: &str, name: &str, real: &Path, path: bool) {
    let link = format!("{program}.real");
    std::os::unix::fs::symlink(real, dir.join(&link)).expect("the link is made");
    let line = if path {
        format!("{program} {name} $PATH")
    } else {
        format!("{program} {name}")
    };
    executable(
        &dir.join(program),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"{line}\" >> \"$STUB_LOG.which\"\n\
             exec \"${{0%/*}}/{link}\" \"$@\"\n"
        ),
    );
}

fn searched(fx: &Fixture, firsts: &[&Path]) -> Vec<(OsString, OsString)> {
    let rest = fx
        .env
        .iter()
        .find(|(name, _)| name == "PATH")
        .map(|(_, value)| value.clone())
        .expect("the fixture sets PATH");
    let mut environ: Vec<(OsString, OsString)> = fx
        .env
        .iter()
        .filter(|(name, _)| name != "PATH")
        .cloned()
        .collect();
    for first in firsts {
        let mut value = first.as_os_str().to_owned();
        value.push(":");
        value.push(&rest);
        environ.push((OsString::from("PATH"), value));
    }
    environ
}

fn which_log(fx: &Fixture) -> Vec<String> {
    match fs::read_to_string(fx.logged(".which")) {
        Ok(text) => text.lines().map(str::to_owned).collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("the log reads: {error}"),
    }
}

fn scan(fx: &Fixture, environ: &[(OsString, OsString)], base: &str, head: &str) -> Run {
    let args: [&OsStr; 6] = [
        fx.top.as_os_str(),
        "scan-weakened-tests".as_ref(),
        "--base".as_ref(),
        base.as_ref(),
        "--head".as_ref(),
        head.as_ref(),
    ];
    let mut command = raw(Path::new(BINARY), &args, environ, &fx.repo);
    finished(spawn_with_input(&mut command, ""))
}

fn push(fx: &Fixture, environ: &[(OsString, OsString)], head: &str, base: &str) -> Run {
    let args: [&OsStr; 4] = [
        fx.top.as_os_str(),
        "pre-push-checks".as_ref(),
        "origin".as_ref(),
        "url".as_ref(),
    ];
    let mut command = raw(Path::new(BINARY), &args, environ, &fx.repo);
    finished(spawn_with_input(
        &mut command,
        Fixture::input(&[(head, base)]),
    ))
}

/// When `PATH` occurs twice, its first value governs both program lookup and the child's `PATH`.
#[test]
fn a_repeated_path_starts_git_and_each_check_from_its_first_entry() {
    let fx = Fixture::new();
    let head = fx.commit(&[
        ("scripts/test-registry.json", r#"{"rows": []}"#),
        ("crates/v.rs", "edited\n"),
    ]);
    let (a, b) = (directory(&fx, "a"), directory(&fx, "b"));
    let git = which("git");
    let python = fx.bin.join("python3");
    for (dir, name) in [(&a, "a"), (&b, "b")] {
        logging(dir, "git", name, &git, true);
        logging(dir, "python3", name, &python, true);
    }
    for environ in [searched(&fx, &[&a, &b]), searched(&fx, &[&a])] {
        let first = environ
            .iter()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value.to_string_lossy().into_owned())
            .expect("the environment holds PATH");
        let line = |program: &str| format!("{program} a {first}");
        let run = scan(&fx, &environ, &fx.base, &head);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        let ran = which_log(&fx);
        assert!(
            !ran.is_empty() && ran.iter().all(|logged| *logged == line("git")),
            "{ran:?}"
        );
        fs::remove_file(fx.logged(".which")).expect("the log is removed");
        let run = push(&fx, &environ, &head, &fx.base);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        let ran = which_log(&fx);
        let (gits, checks): (Vec<&String>, Vec<&String>) =
            ran.iter().partition(|logged| **logged == line("git"));
        assert!(!gits.is_empty(), "{ran:?}");
        assert_eq!(checks, [&line("python3"), &line("python3")], "{ran:?}");
        assert_eq!(
            fx.ran(),
            ["verify-receipts.py admit", "judge-verus.py reconcile"]
        );
        fs::remove_file(fx.logged(".which")).expect("the log is removed");
        fx.clear();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_git_without_an_interpreter_line_in_the_first_path_entry_fails_the_start() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let (bare, b) = (directory(&fx, "bare"), directory(&fx, "b"));
    let git = which("git");
    executable(
        &bare.join("git"),
        &format!(
            "printf 'shell\\n' >> \"$STUB_LOG.which\"\nexec \"{}\" \"$@\"\n",
            git.display()
        ),
    );
    logging(&b, "git", "b", &git, false);
    for environ in [searched(&fx, &[&bare, &b]), searched(&fx, &[&bare])] {
        let run = scan(&fx, &environ, &fx.base, &head);
        assert_eq!(run.code, Some(2), "{}", run.stderr);
        assert!(
            run.stderr
                .starts_with("scan-weakened-tests: git: Exec format error"),
            "{}",
            run.stderr
        );
        let run = push(&fx, &environ, &head, &fx.base);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(
            run.stderr,
            "pre-push-checks: git: Exec format error (os error 8)\n"
        );
        assert_eq!(which_log(&fx), Vec::<String>::new());
    }
    let checked = fx.commit(&[("scripts/test-registry.json", r#"{"rows": []}"#)]);
    let unread = directory(&fx, "unread");
    executable(
        &unread.join("python3"),
        "printf 'shell\\n' >> \"$STUB_LOG.which\"\n",
    );
    for environ in [searched(&fx, &[&unread, &b]), searched(&fx, &[&unread])] {
        let run = push(&fx, &environ, &checked, &head);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(
            run.stderr
                .ends_with("pre-push-checks: python3: Exec format error (os error 8)\n"),
            "{}",
            run.stderr
        );
        assert_eq!(which_log(&fx), Vec::<String>::new());
        assert!(fx.ran().is_empty(), "{:?}", fx.ran());
        assert_eq!(fx.worktrees(), 1);
    }
    let shell = fx
        .command("/bin/sh")
        .arg(bare.join("git"))
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("the shell starts");
    assert!(
        shell.status.success(),
        "{}",
        String::from_utf8_lossy(&shell.stderr)
    );
    assert_eq!(which_log(&fx), ["shell"]);
}

/// A check that holds the build lock is found along the first `PATH` of the tool's environment, with
/// a relative entry read against the check's own directory, and it holds no pathspec mode of that
/// environment. Where the check's directory lacks the program, the next entry's program runs. A
/// program file with no interpreter line fails the check's start with the kernel's `ENOEXEC`, and its
/// text never runs.
#[cfg(target_os = "linux")]
#[test]
fn a_locked_check_starts_from_the_first_path_read_against_its_own_directory() {
    use super::chaos_checks::HOST_STOP_CASES;
    let fixture = ("scripts/host-stop-fixtures/operator.json", "{}\n");
    let own = "#!/bin/sh\nprintf 'own %s %s\\n' \"$0\" \"${GIT_NOGLOB_PATHSPECS-unset}\" \
               >> \"$STUB_LOG.which\"\n";
    let fx = Fixture::new();
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    fx.commit(&[fixture, ("own/cargo", own)]);
    fs::set_permissions(
        fx.repo.join("own/cargo"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("the mode is set");
    fx.git(&["update-index", "--chmod=+x", "own/cargo"]);
    fx.git(&["commit", "-q", "-m", "mode"]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    fx.git(&["checkout", "-q", "--detach", &held]);
    let plain = fx.commit(&[fixture]);
    fx.git(&["checkout", "-q", "--detach", &held]);
    let b = directory(&fx, "b");
    let cargo_ran = |fx: &Fixture| fx.ran().iter().any(|line| line.starts_with("cargo"));
    for mut environ in [
        searched(&fx, &[Path::new("own")]),
        searched(&fx, &[Path::new("own"), &b]),
    ] {
        environ.push(("GIT_NOGLOB_PATHSPECS".into(), "1".into()));
        let run = push(&fx, &environ, &head, &held);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(which_log(&fx), ["own own/cargo unset"], "{}", run.stderr);
        assert!(!cargo_ran(&fx), "{:?}", fx.ran());
        fs::remove_file(fx.logged(".which")).expect("the log is removed");
        fx.clear();
        let run = push(&fx, &environ, &plain, &held);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(which_log(&fx), Vec::<String>::new());
        assert!(cargo_ran(&fx), "{:?}", fx.ran());
        fx.clear();
    }
    let bare = directory(&fx, "bare");
    executable(
        &bare.join("cargo"),
        "printf 'shell\\n' >> \"$STUB_LOG.which\"\n",
    );
    for environ in [searched(&fx, &[&bare, &b]), searched(&fx, &[&bare])] {
        let run = push(&fx, &environ, &plain, &held);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(
            run.stderr.lines().last(),
            Some("pre-push-checks: cargo: Exec format error (os error 8)"),
            "{}",
            run.stderr
        );
        assert!(run.stderr.ends_with('\n'), "{}", run.stderr);
        assert_eq!(which_log(&fx), Vec::<String>::new());
        assert!(!cargo_ran(&fx), "{:?}", fx.ran());
    }
}

/// On drop, `Reopened` sets its directory's mode to 0700, so the fixture's removal reaches the
/// directory's entries on every way out of a case.
struct Reopened(PathBuf);

impl Drop for Reopened {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    }
}

/// A script whose interpreter is missing, a file without the execute bit and a directory that
/// denies the lookup, each ahead of Git in the first `PATH` of the tool's environment, are passed
/// over. For both the scan and the push, every logged start of Git ran the wrapper in the next
/// directory of that `PATH`. The case exercises the directory of mode 0000 only where a lookup in
/// it fails for this process.
#[test]
fn a_git_that_is_missing_its_interpreter_or_denied_in_the_first_path_entry_is_passed_over() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let (b, later) = (directory(&fx, "b"), directory(&fx, "later"));
    let git = which("git");
    logging(&b, "git", "b", &git, false);
    logging(&later, "git", "later", &git, false);
    let missing = directory(&fx, "missing");
    let (plain, closed) = (directory(&fx, "plain"), directory(&fx, "closed"));
    executable(&missing.join("git"), "#!/nonexistent/interpreter\n");
    fs::write(plain.join("git"), "#!/bin/sh\nexit 9\n").expect("the file is written");
    executable(&closed.join("git"), "#!/bin/sh\nexit 9\n");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let _reopened = Reopened(closed.clone());
    let denied = fs::metadata(closed.join("git")).is_err();
    if !denied {
        println!("left out: this process looks up an entry of a directory of mode 0000");
    }
    let aheads = [(&missing, true), (&plain, true), (&closed, denied)];
    for (ahead, held) in aheads {
        if !held {
            continue;
        }
        let first = PathBuf::from(format!("{}:{}", ahead.display(), later.display()));
        for environ in [searched(&fx, &[&first, &b]), searched(&fx, &[&first])] {
            let run = scan(&fx, &environ, &fx.base, &head);
            assert_eq!(run.code, Some(0), "{}: {}", ahead.display(), run.stderr);
            let started = |fx: &Fixture| {
                let ran = which_log(fx);
                let all = ran.iter().all(|line| line == "git later");
                assert!(!ran.is_empty() && all, "{}: {ran:?}", ahead.display());
                fs::remove_file(fx.logged(".which")).expect("the log is removed");
            };
            started(&fx);
            let run = push(&fx, &environ, &head, &fx.base);
            assert_eq!(run.code, Some(0), "{}: {}", ahead.display(), run.stderr);
            started(&fx);
        }
    }
}

/// A check that holds no lock is found along the first `PATH` of the tool's environment, with a
/// relative entry read against the check's own directory, the tip's worktree. The control arm
/// pushes a tip whose tree lacks the program, and the next entry's program runs.
#[test]
fn an_unlocked_check_reads_a_relative_path_entry_against_its_own_directory() {
    let selected = [
        ("scripts/test-registry.json", r#"{"rows": []}"#),
        ("crates/v.rs", "edited\n"),
    ];
    let own = "#!/bin/sh\nprintf 'own %s\\n' \"$0\" >> \"$STUB_LOG.which\"\n";
    let fx = Fixture::new();
    let held = fx.commit(&[("crates/plain.rs", "held\n")]);
    fx.commit(&[selected[0], selected[1], ("own/python3", own)]);
    fs::set_permissions(
        fx.repo.join("own/python3"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("the mode is set");
    fx.git(&["update-index", "--chmod=+x", "own/python3"]);
    fx.git(&["commit", "-q", "-m", "mode"]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    fx.git(&["checkout", "-q", "--detach", &held]);
    let plain = fx.commit(&selected);
    fx.git(&["checkout", "-q", "--detach", &held]);
    let b = directory(&fx, "b");
    for environ in [
        searched(&fx, &[Path::new("own")]),
        searched(&fx, &[Path::new("own"), &b]),
    ] {
        let run = push(&fx, &environ, &head, &held);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(
            which_log(&fx),
            ["own own/python3", "own own/python3"],
            "{}",
            run.stderr
        );
        assert!(fx.ran().is_empty(), "{:?}", fx.ran());
        fs::remove_file(fx.logged(".which")).expect("the log is removed");
        let run = push(&fx, &environ, &plain, &held);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(which_log(&fx), Vec::<String>::new());
        assert_eq!(
            fx.ran(),
            ["verify-receipts.py admit", "judge-verus.py reconcile"]
        );
        fx.clear();
    }
}

/// `last_of_each` keeps the last entry of each name of `environ` and every entry of `PATH`, so the
/// block repeats no name a start would have to set for another reason than `PATH`.
fn last_of_each(environ: &[(OsString, OsString)]) -> Vec<(OsString, OsString)> {
    let mut kept = Vec::new();
    for (at, (name, value)) in environ.iter().enumerate() {
        let later = environ[at + 1..].iter().any(|(other, _)| other == name);
        if name == "PATH" || !later {
            kept.push((name.clone(), value.clone()));
        }
    }
    kept
}

/// The tool's own environment block holds an entry with an empty name, `=NAMELESS`, and otherwise
/// exactly the variables the tool gives a check, each name once, with `PATH` once and then twice.
/// Each check's block holds no such entry. The stand-in counts the whole records of its own block
/// that equal the entry, with a line feed inside a record read as another byte, and logs an
/// empty count where the block cannot be read. The control arm starts the same stand-in by the raw
/// start with the same block, and it counts one.
#[cfg(target_os = "linux")]
#[test]
fn a_check_s_environment_holds_no_entry_without_a_name() {
    let fx = Fixture::new();
    let head = fx.commit(&[
        ("scripts/test-registry.json", r#"{"rows": []}"#),
        ("crates/v.rs", "edited\n"),
    ]);
    let counts = directory(&fx, "counts");
    executable(
        &counts.join("python3"),
        r#"#!/bin/sh
if records=$(tr '\n\000' '\001\n' < "/proc/$$/environ"); then
  count=$(printf '%s\n' "$records" | grep -cxF -e '=NAMELESS')
fi
printf 'nameless %s\n' "${count-}" >> "$STUB_LOG.which"
"#,
    );
    let b = directory(&fx, "b");
    let stand_in = counts.join("python3");
    for mut environ in [searched(&fx, &[&counts]), searched(&fx, &[&counts, &b])] {
        environ.push(("GIT_NO_REPLACE_OBJECTS".into(), "1".into()));
        environ.push((OsString::new(), "NAMELESS".into()));
        let environ = last_of_each(&environ);
        let control = finished(spawn_with_input(
            &mut raw(&stand_in, &[], &environ, &fx.repo),
            "",
        ));
        assert_eq!(control.code, Some(0), "{}", control.stderr);
        assert_eq!(which_log(&fx), ["nameless 1"]);
        fs::remove_file(fx.logged(".which")).expect("the log is removed");
        let run = push(&fx, &environ, &head, &fx.base);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(
            which_log(&fx),
            ["nameless 0", "nameless 0"],
            "{}",
            run.stderr
        );
        fs::remove_file(fx.logged(".which")).expect("the log is removed");
        fx.clear();
    }
}

const ROLE: &str = "KESTRIKE_PRE_PUSH_STARTS";

#[test]
fn the_push_environment_holds_the_first_of_each_name_and_no_pathspec_mode() {
    let pair = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
    if std::env::var_os(ROLE).is_some() {
        let replaced = pair("GIT_NO_REPLACE_OBJECTS", "1");
        assert_eq!(
            caller_environ(),
            [
                pair(ROLE, "1"),
                pair("A", "1"),
                pair("GIT_LITERAL_PATHSPECS", "1"),
                pair("GIT_GLOB_PATHSPECS", "1"),
                pair("B", "2"),
                pair("GIT_NOGLOB_PATHSPECS", "1"),
                pair("A", "3"),
                pair("GIT_ICASE_PATHSPECS", "1"),
                pair("GIT_GLOB_PATHSPECS", "0"),
                replaced.clone(),
            ]
        );
        assert_eq!(
            push_environ(),
            [pair(ROLE, "1"), pair("A", "1"), pair("B", "2"), replaced]
        );
        return;
    }
    let root = crate::scratch_support::scratch_root();
    let environ = [
        pair(ROLE, "1"),
        pair("A", "1"),
        pair("GIT_LITERAL_PATHSPECS", "1"),
        pair("GIT_NO_REPLACE_OBJECTS", "0"),
        pair("GIT_GLOB_PATHSPECS", "1"),
        pair("B", "2"),
        pair("GIT_NOGLOB_PATHSPECS", "1"),
        pair("A", "3"),
        pair("GIT_ICASE_PATHSPECS", "1"),
        pair("GIT_NO_REPLACE_OBJECTS", "2"),
        pair("GIT_GLOB_PATHSPECS", "0"),
    ];
    let test = super::repository::id(
        module_path!(),
        "the_push_environment_holds_the_first_of_each_name_and_no_pathspec_mode",
    );
    let args: [&OsStr; 5] = [
        "--exact".as_ref(),
        test.as_ref(),
        "--nocapture".as_ref(),
        "--test-threads".as_ref(),
        "1".as_ref(),
    ];
    let executable = std::env::current_exe().expect("the test executable is known");
    let run = finished(spawn_with_input(
        &mut raw(&executable, &args, &environ, root),
        "",
    ));
    assert_eq!(run.code, Some(0), "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("1 passed"),
        "{}{}",
        run.stdout,
        run.stderr
    );
}

/// A check that holds the build lock starts behind a hook and every other check through the shared
/// start. Wrappers named `cargo` and `python3` stand in the first `PATH` entry, which ends in a
/// slash, and log the path each was started by: the locked Cargo check and the two unlocked
/// Python checks each read the entry, one slash and the name.
#[cfg(target_os = "linux")]
#[test]
fn a_locked_check_and_an_unlocked_check_read_one_spelling_of_a_path_entry() {
    use super::chaos_checks::HOST_STOP_CASES;
    let fx = Fixture::new();
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    let head = fx.commit(&[
        ("scripts/host-stop-fixtures/operator.json", "{}\n"),
        ("scripts/test-registry.json", r#"{"rows": []}"#),
        ("crates/v.rs", "edited\n"),
    ]);
    fx.git(&["checkout", "-q", "--detach", &held]);
    let a = directory(&fx, "a");
    logging(&a, "cargo", "$0", &fx.bin.join("cargo"), false);
    logging(&a, "python3", "$0", &fx.bin.join("python3"), false);
    let mut slashed = a.clone().into_os_string();
    slashed.push("/");
    let environ = searched(&fx, &[Path::new(&slashed)]);
    let run = push(&fx, &environ, &head, &held);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let spelled = |program: &str| format!("{program} {}", a.join(program).display());
    let mut ran = which_log(&fx);
    ran.sort();
    assert_eq!(
        ran,
        [spelled("cargo"), spelled("python3"), spelled("python3")],
        "{}",
        run.stderr
    );
}
