//! The Git call: its argument vector, the environment it is given, input bytes, the exit code, both
//! streams with their line ends, a checked failure, and the hooks it never runs.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;

use kestrike_tools::environ::{Environ, set};
use kestrike_tools::plants::git::{self, CallError, FIXED};

use super::repository::{Repository, executable, private_dir};

/// `recorder` puts a `git` first on `PATH` that writes each argument on a line of `args` and its whole
/// environment to `env`. Called with `apply` it copies its input to its output and writes `err\r\n` to
/// standard error; with `lines` it writes `a\r\nb\rc` and `err\r\n\r`; with `term` a SIGTERM ends it.
/// It exits 3. Text calls read the test's standard input, which the recorder leaves unread.
fn recorder(repository: &Repository) -> Environ {
    let dir = repository.scratch.join("recorder");
    private_dir(&dir);
    let (args, env) = (dir.join("args"), dir.join("env"));
    executable(
        &dir.join("git"),
        &format!(
            "#!/bin/sh\nfor arg; do printf '%s\\n' \"$arg\"; done > '{}'\nenv -0 > '{}'\n\
             for arg; do case \"$arg\" in\n  apply) cat; printf 'err\\r\\n' >&2;;\n  \
             lines) printf 'a\\r\\nb\\rc'; printf 'err\\r\\n\\r' >&2;;\n  term) kill -TERM $$;;\n\
             esac; done\nexit 3\n",
            args.display(),
            env.display()
        ),
    );
    let mut env = repository.env();
    let mut path = dir.into_os_string();
    path.push(":/usr/bin:/bin");
    set(&mut env, "PATH", path);
    env
}

fn recorded(repository: &Repository, file: &str) -> Vec<u8> {
    fs::read(repository.scratch.join("recorder").join(file)).expect("recorded")
}

/// `seen` is the environment the recorder saw, without the variables `sh` sets itself.
fn seen(repository: &Repository) -> Environ {
    let mut found: Environ = recorded(repository, "env")
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let at = entry
                .iter()
                .position(|&byte| byte == b'=')
                .expect("NAME=VALUE");
            let (name, value) = (&entry[..at], &entry[at + 1..]);
            (
                OsStr::from_bytes(name).to_owned(),
                OsStr::from_bytes(value).to_owned(),
            )
        })
        .filter(|(name, _)| !["PWD", "SHLVL", "_"].map(OsString::from).contains(name))
        .collect();
    found.sort();
    found
}

/// A text call passes the fixed options, `-C DIR` and its arguments, and gives Git exactly the environment
/// it is given, none of the test process's own variables.
#[test]
fn a_text_call_passes_its_vector_and_environment() {
    let repository = Repository::new();
    let mut env = recorder(&repository);
    set(&mut env, "PROBE", "passed".into());
    let args = ["status", "a b", "--", ""].map(OsStr::new);
    let done = git::text(&env, &repository.top, &args).expect("the call runs");
    let mut expected: Vec<String> = FIXED.iter().map(|arg| (*arg).to_owned()).collect();
    expected.push("-C".to_owned());
    expected.push(repository.top.display().to_string());
    expected.extend(["status", "a b", "--", ""].map(str::to_owned));
    assert_eq!(
        String::from_utf8(recorded(&repository, "args")).expect("UTF-8"),
        format!("{}\n", expected.join("\n"))
    );
    let mut given = env.clone();
    given.sort();
    assert_eq!(seen(&repository), given);
    let names: Vec<OsString> = given.iter().map(|(name, _)| name.clone()).collect();
    assert!(
        std::env::vars_os().any(|(name, _)| !names.contains(&name)),
        "the test process holds a variable the given environment lacks"
    );
    assert_eq!(
        (done.code, done.stdout.as_str(), done.stderr.as_str()),
        (3, "", "")
    );
    assert_eq!(done.step.to_string(), "status");
    assert_eq!(
        FIXED,
        [
            "--no-optional-locks",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "i18n.commitEncoding=UTF-8",
            "-c",
            "apply.whitespace=nowarn",
            "-c",
            "apply.ignoreWhitespace=no",
        ]
    );
}

/// A text call reads `\r\n` and `\r` as `\n` on both streams.
#[test]
fn a_text_call_reads_each_line_end_as_a_newline() {
    let repository = Repository::new();
    let env = recorder(&repository);
    let done = git::text(&env, &repository.top, &[OsStr::new("lines")]).expect("the call runs");
    assert_eq!(
        (done.stdout.as_str(), done.stderr.as_str()),
        ("a\nb\nc", "err\n\n")
    );
}

/// A bytes call writes its input to Git and returns both streams as bytes, line ends unchanged.
#[test]
fn a_bytes_call_writes_its_input() {
    let repository = Repository::new();
    let env = recorder(&repository);
    let input = b"\xff\r\n\0patch\r".repeat(50_000);
    let done = git::bytes(&env, &repository.top, &[OsStr::new("apply")], &input).expect("runs");
    assert_eq!(
        (done.code, done.stdout, done.stderr),
        (3, input, b"err\r\n".to_vec())
    );
}

/// A checked call that exits nonzero is `` `git STEP` exited CODE `` with its error output kept; a call a
/// signal ends returns the negated signal; a Git that cannot start fails the call.
#[test]
fn failures_of_the_call() {
    let repository = Repository::new();
    let env = recorder(&repository);
    let failed = git::text(&env, &repository.top, &[OsStr::new("lines")])
        .expect("runs")
        .checked();
    let Err(CallError::Failed { step, code, stderr }) = &failed else {
        panic!("{failed:?} fails");
    };
    assert_eq!(
        (step.to_string(), *code, stderr.to_string()),
        ("lines".to_owned(), 3, "err\n\n".to_owned())
    );
    assert_eq!(
        failed.expect_err("fails").to_string(),
        "`git lines` exited 3"
    );
    let ended = git::text(&env, &repository.top, &[OsStr::new("term")]).expect("runs");
    assert_eq!(ended.code, -libc::SIGTERM);
    let mut none = repository.env();
    set(&mut none, "PATH", repository.bin.clone().into_os_string());
    let start = git::text(&none, &repository.top, &[OsStr::new("status")]).expect_err("no git");
    assert!(matches!(start, CallError::Start(_)), "{start:?}");
    assert_eq!(
        start.to_string(),
        "git cannot be started: No such file or directory (os error 2)"
    );
}

/// Output that is no UTF-8, on either stream, fails a text call with its step; a bytes call returns the
/// bytes.
#[test]
fn text_output_must_be_utf8() {
    let repository = Repository::new();
    let dir = repository.scratch.join("odd");
    private_dir(&dir);
    executable(&dir.join("git"), "#!/bin/sh\nprintf '\\377'\n");
    let mut env = repository.env();
    set(&mut env, "PATH", dir.into_os_string());
    let error = git::text(&env, &repository.top, &[OsStr::new("rev-parse")]).expect_err("fails");
    assert_eq!(
        error.to_string(),
        "`git rev-parse` wrote output that is no UTF-8"
    );
    let done = git::bytes(&env, &repository.top, &[OsStr::new("x")], b"").expect("runs");
    assert_eq!(done.stdout, b"\xff");
    let dir = repository.scratch.join("odd-error");
    private_dir(&dir);
    executable(&dir.join("git"), "#!/bin/sh\nprintf '\\377' >&2\n");
    set(&mut env, "PATH", dir.into_os_string());
    let error = git::text(&env, &repository.top, &[OsStr::new("status")]).expect_err("fails");
    assert_eq!(
        error.to_string(),
        "`git status` wrote output that is no UTF-8"
    );
}

/// The repository's hooks run for the host's Git and never for the call, which a commit through it
/// shows.
#[test]
fn the_call_runs_no_hook() {
    let repository = Repository::new();
    let mut env = repository.env();
    for (name, value) in [("GIT_AUTHOR_NAME", "a"), ("GIT_COMMITTER_NAME", "c")] {
        set(&mut env, name, value.into());
    }
    let args = [
        "commit",
        "--allow-empty",
        "--quiet",
        "-m",
        "through the call",
    ]
    .map(OsStr::new);
    let done = git::text(&env, &repository.top, &args)
        .expect("runs")
        .checked()
        .expect("commits");
    assert_eq!(done.code, 0);
    assert_eq!(repository.hooks_ran(), "");
    repository.hooked_git(&["commit", "--allow-empty", "--quiet", "-m", "with hooks"]);
    assert!(
        repository.hooks_ran().contains("pre-commit"),
        "{}",
        repository.hooks_ran()
    );
}

/// A name the environment gives twice reaches Git once, with its first value, the value
/// `environ::get` reads, in both forms of the call.
#[test]
fn a_repeated_name_reaches_git_with_its_first_value() {
    let repository = Repository::new();
    let mut env = recorder(&repository);
    env.push((OsString::from("PROBE"), OsString::from("first")));
    env.push((OsString::from("PROBE"), OsString::from("second")));
    for bytes in [false, true] {
        let args = [OsStr::new("status")];
        if bytes {
            let _ = git::bytes(&env, &repository.top, &args, b"").expect("the call runs");
        } else {
            let _ = git::text(&env, &repository.top, &args).expect("the call runs");
        }
        let probes: Vec<OsString> = seen(&repository)
            .into_iter()
            .filter(|(name, _)| name == "PROBE")
            .map(|(_, value)| value)
            .collect();
        assert_eq!(probes, [OsString::from("first")], "bytes: {bytes}");
    }
}

/// A variable whose name holds `=` after its first byte stops either form of the call before Git starts;
/// a name whose one `=` is its first byte, as `std::env::vars_os` reads an entry `=A=B`, starts Git.
#[test]
fn a_name_holding_an_equals_sign_stops_the_call() {
    let repository = Repository::new();
    let mut env = recorder(&repository);
    env.push((
        OsString::from("GIT_INDEX_FILE=/elsewhere"),
        OsString::from("x"),
    ));
    let args = [OsStr::new("status")];
    for result in [
        git::text(&env, &repository.top, &args).map(|_| ()),
        git::bytes(&env, &repository.top, &args, b"").map(|_| ()),
    ] {
        let Err(CallError::Start(error)) = result else {
            panic!("the call stops before Git starts");
        };
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }
    assert!(
        !repository.scratch.join("recorder/args").exists(),
        "no Git ran"
    );
    let mut env = recorder(&repository);
    env.push((OsString::from("=A"), OsString::from("B")));
    let done = git::text(&env, &repository.top, &args).expect("the call runs");
    assert_eq!(done.code, 3, "the recorder ran");
}

/// The given `PATH` differs from the test process's, so the call names the file it selected along
/// that `PATH`. A selected script without an interpreter line fails the start of the text call, the
/// interruptible text call and the bytes call with `ENOEXEC` and never runs; the same script with
/// `#!/bin/sh` writes one marker line for each call and exits 5.
#[test]
fn a_git_without_an_interpreter_line_fails_each_call_s_start_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let repository = Repository::new();
        let dir = repository.scratch.join("first");
        private_dir(&dir);
        let marker = dir.join("ran");
        let line = if interpreter { "#!/bin/sh\n" } else { "" };
        executable(
            &dir.join("git"),
            &format!("{line}echo ran >> \"${{0%/*}}/ran\"\nexit 5\n"),
        );
        let mut env = repository.env();
        let mut path = dir.into_os_string();
        path.push(":/usr/bin:/bin");
        set(&mut env, "PATH", path);
        let args = [OsStr::new("status")];
        let unrecorded = kestrike_tools::process::Interrupt::new();
        let calls = [
            git::text(&env, &repository.top, &args).map(|done| done.code),
            git::text_until(&env, &repository.top, &args, &unrecorded).map(|done| done.code),
            git::bytes(&env, &repository.top, &args, b"").map(|done| done.code),
        ];
        for call in calls {
            if interpreter {
                assert_eq!(call.expect("the call runs"), 5);
            } else {
                let Err(CallError::Start(error)) = call else {
                    panic!("the start fails: {call:?}");
                };
                assert_eq!(error.raw_os_error(), Some(libc::ENOEXEC));
            }
        }
        let ran = match fs::read_to_string(&marker) {
            Ok(ran) => ran,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("the marker reads: {error}"),
        };
        assert_eq!(ran, if interpreter { "ran\nran\nran\n" } else { "" });
    }
}
