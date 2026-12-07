#![cfg(target_os = "linux")]
//! Each case starts the tools binary Cargo built with the checkout's top and `judge-genmc` through
//! [`bounded`], which watches the child through its pidfd and stops it past [`WITHIN`]. The file
//! size case runs the binary under `sh`, which opens standard output for append on a file of
//! [`SIZE`] bytes and then execs the binary. [`started`] leaves SIGXFSZ unblocked at its default
//! action in `sh` and at the exec, ahead of the root's own handler.

use std::fs::{self, File, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use kestrike_tools::json::{Value, parse_unique};

use crate::genmc_declaration::{ROOT, Scratch};
use crate::pre_push_checks::file_size::started;
use crate::restart::bounded;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
const WITHIN: Duration = Duration::from_secs(120);
/// `SIZE` is the length of the file size case's output file and the limited arm's soft file size
/// limit, in bytes.
const SIZE: u64 = 1 << 20;
/// `ROOM` is the headroom above `SIZE`, in bytes, that the file size case requires of the test
/// process's soft file size limit before either arm runs.
const ROOM: u64 = 1 << 16;

fn ran(args: &[&str]) -> Output {
    let mut command = Command::new(BINARY);
    command.arg(ROOT.as_path()).arg("judge-genmc").args(args);
    started(&mut command, libc::SIG_DFL, None);
    bounded(command, WITHIN)
}

/// `declared` returns the `options` of `verification/genmc/expected.json`, each ending in a line
/// feed.
fn declared() -> String {
    let path = ROOT.join("verification/genmc/expected.json");
    let text = fs::read_to_string(&path).expect("the declaration reads");
    let Value::Object(declaration) = parse_unique(&text).expect("the declaration is JSON") else {
        panic!("the declaration is an object");
    };
    let Some(Value::Array(options)) = declaration.get("options") else {
        panic!("the declaration's options are a list");
    };
    let lines: Vec<String> = options
        .iter()
        .map(|option| match option {
            Value::String(text) => format!("{text}\n"),
            other => panic!("an option is a string, not {other:?}"),
        })
        .collect();
    assert!(!lines.is_empty(), "the declaration names an option");
    lines.concat()
}

#[test]
fn options_prints_the_declared_options_and_exits_0() {
    let out = ran(&["options"]);
    assert_eq!(out.status.signal(), None, "a signal ended the run");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned()
        ),
        (Some(0), declared(), String::new())
    );
}

/// A word outside the five commands is the parser's usage fault; the same run with `cases` and the
/// profile `pr` is the control arm, which exits 0.
#[test]
fn a_word_outside_the_five_commands_exits_2() {
    let out = ran(&["nonesuch", "--profile", "pr"]);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(
        (out.status.code(), out.stdout.len()),
        (Some(2), 0),
        "{stderr}"
    );
    assert!(stderr.starts_with("usage: judge-genmc [-h] "), "{stderr}");
    let fault = "\njudge-genmc: error: argument command: invalid choice: 'nonesuch' (choose from ";
    let choices = stderr
        .split_once(fault)
        .map(|(_, choices)| choices)
        .unwrap_or_else(|| panic!("{stderr}"));
    for word in ["options", "cases", "identity", "config", "judge"] {
        assert!(choices.contains(&format!("'{word}'")), "{stderr}");
    }
    let control = ran(&["cases", "--profile", "pr"]);
    assert_eq!(
        (control.status.code(), control.stderr.len()),
        (Some(0), 0),
        "{}",
        String::from_utf8_lossy(&control.stderr)
    );
    assert!(!control.stdout.is_empty(), "the pr profile lists its cases");
}

/// `appended` runs `judge-genmc -h` under `sh`, which opens `out` for append as standard output, and
/// sets the soft file size limit `limit` in the child where one is given.
fn appended(out: &Path, limit: Option<u64>) -> Output {
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "exec \"$0\" \"$1\" judge-genmc -h >> \"$2\"", BINARY])
        .arg(ROOT.as_path())
        .arg(out);
    started(&mut command, libc::SIG_DFL, limit);
    bounded(command, WITHIN)
}

/// Each arm makes a file of `SIZE` zero bytes of mode 0600 and hands it to [`appended`]. Under a
/// soft file size limit of `SIZE` the help's write returns `EFBIG` where the root has caught SIGXFSZ,
/// and the binary exits 120 with the failed write's line; under the test process's own limit the
/// binary exits 0 and the help follows the zero bytes. A soft limit below `SIZE + ROOM` fails the
/// case before the first file is made.
#[test]
fn help_past_the_file_size_limit_exits_120_and_within_it_exits_0() {
    let mut bounds = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the process's file size limits into the local `bounds`.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut bounds) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    assert!(
        bounds.rlim_cur == libc::RLIM_INFINITY || bounds.rlim_cur >= SIZE + ROOM,
        "the soft file size limit of {} bytes is below the {} bytes of the control arm",
        bounds.rlim_cur,
        SIZE + ROOM
    );
    let scratch = Scratch::new("judge");
    for (name, limit) in [("limited", Some(SIZE)), ("control", None)] {
        let path = scratch.path().join(name);
        File::create_new(&path)
            .and_then(|file| {
                file.set_permissions(Permissions::from_mode(0o600))?;
                file.set_len(SIZE)
            })
            .expect("the output file is made");
        let out = appended(&path, limit);
        assert_eq!(out.status.signal(), None, "{name}: a signal ended the run");
        let written = fs::read(&path).expect("the output file reads");
        let at = usize::try_from(SIZE).expect("SIZE fits a usize");
        let (zeros, help) = written.split_at(at.min(written.len()));
        assert!(
            zeros.len() == at && zeros.iter().all(|&byte| byte == 0),
            "{name}"
        );
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if limit.is_some() {
            assert_eq!(
                (out.status.code(), stderr, help.len()),
                (
                    Some(120),
                    "judge-genmc: standard output: File too large (os error 27)\n".to_owned(),
                    0
                )
            );
        } else {
            assert_eq!((out.status.code(), stderr), (Some(0), String::new()));
            let help = std::str::from_utf8(help).expect("the help is UTF-8");
            assert!(help.starts_with("usage: judge-genmc [-h] "), "{help}");
        }
    }
}
