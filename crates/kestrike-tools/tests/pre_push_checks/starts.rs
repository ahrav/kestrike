//! These cases use `execve` to supply two `PATH` entries. Both a standalone scan and a push run Git
//! from the first entry.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io;
use std::os::raw::c_char;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::git::{caller_environ, push_environ};

use super::push::{BINARY, Fixture, Run, executable, finished, spawn_with_input, which};

struct Block {
    _strings: Vec<CString>,
    addresses: Vec<*const c_char>,
}

// SAFETY: each address points into the heap buffer of a `CString` that `_strings` owns. That buffer
// keeps its place when the block moves to another thread, and every use of an address is a read.
unsafe impl Send for Block {}
// SAFETY: threads sharing a `Block` only read its pointer array and the buffers it owns.
unsafe impl Sync for Block {}

impl Block {
    fn new(strings: Vec<CString>) -> Self {
        let mut addresses: Vec<*const c_char> = strings.iter().map(|text| text.as_ptr()).collect();
        addresses.push(std::ptr::null());
        Self {
            _strings: strings,
            addresses,
        }
    }

    fn as_ptr(&self) -> *const *const c_char {
        self.addresses.as_ptr()
    }
}

fn c_string(bytes: &[u8]) -> CString {
    CString::new(bytes).expect("the text holds no NUL")
}

pub fn raw(
    program: &Path,
    args: &[&OsStr],
    environ: &[(OsString, OsString)],
    dir: &Path,
) -> Command {
    let path = c_string(program.as_os_str().as_bytes());
    let argv = Block::new(
        std::iter::once(program.as_os_str())
            .chain(args.iter().copied())
            .map(|arg| c_string(arg.as_bytes()))
            .collect(),
    );
    let envp = Block::new(
        environ
            .iter()
            .map(|(name, value)| {
                let mut entry = name.as_bytes().to_vec();
                entry.push(b'=');
                entry.extend_from_slice(value.as_bytes());
                c_string(&entry)
            })
            .collect(),
    );
    let mut command = Command::new(program);
    command.current_dir(dir);
    // SAFETY: the hook calls `execve` and reads `errno`, both async-signal-safe, on a path and two
    // null-terminated arrays built before the fork, which the closure owns.
    unsafe {
        command.pre_exec(move || {
            libc::execve(path.as_ptr(), argv.as_ptr(), envp.as_ptr());
            Err(io::Error::last_os_error())
        });
    }
    command
}

fn directory(fx: &Fixture, name: &str) -> PathBuf {
    let path = fx.temp.join(name);
    DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .expect("the directory is made");
    path
}

fn logging(dir: &Path, program: &str, name: &str, real: &Path) {
    executable(
        &dir.join(program),
        &format!(
            "#!/bin/sh\nprintf '%s %s %s\\n' {program} {name} \"$PATH\" >> \"$STUB_LOG.which\"\n\
             exec \"{}\" \"$@\"\n",
            real.display()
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
    let head = fx.commit(&[("scripts/test-inventory.json", r#"{"rows": []}"#)]);
    let (a, b) = (directory(&fx, "a"), directory(&fx, "b"));
    let git = which("git");
    let python = fx.bin.join("python3");
    for (dir, name) in [(&a, "a"), (&b, "b")] {
        logging(dir, "git", name, &git);
        logging(dir, "python3", name, &python);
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
            ["test-select-tests.py", "verify-receipts.py admit"]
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
    logging(&b, "git", "b", &git);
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
    let checked = fx.commit(&[("scripts/test-inventory.json", r#"{"rows": []}"#)]);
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
