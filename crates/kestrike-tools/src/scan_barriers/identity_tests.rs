//! Recorded rows use relative executable names. Each replay gets a private working directory in
//! a test process running just that case.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

use super::test_support::{array, get, object, string};
use super::{End, artifact, git_revision, identity, select};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::restart::{Start, started_again};
use crate::text::Text;

fn in_working_directory(run: impl FnOnce()) {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    let role = format!("BARRIER_CASE_{name}");
    if started_again(&role).is_some() {
        run();
        return;
    }
    let executable = std::env::current_exe().unwrap();
    let mut command = Command::new(&executable);
    let start = Start::of(&mut command, &role);
    let output = command
        .current_dir(start.place())
        .args(["--exact", name])
        .stdin(fs::File::open(executable).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(start.taken(), "{name} claimed its private directory");
}

fn recorded() -> Value {
    json::parse(include_str!("identity_recorded.json")).unwrap()
}

fn compare(row: &Value, result: Result<Value, End>) {
    let fields = object(row);
    let name = string(get(row, "name"));
    if let Some(want) = fields.get("value") {
        let value = result.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(&value, want, "{name}");
        if string(get(row, "op")) == "identity" {
            assert_eq!(
                json::indented_in_order(&value),
                string(get(row, "text")),
                "{name}"
            );
        }
    } else {
        let raised = string(get(row, "raised"));
        let Value::String(statement) = fields.get("rust").unwrap_or_else(|| get(row, "statement"))
        else {
            panic!("{name}: missing error text")
        };
        match (raised, result.unwrap_err()) {
            ("TypeError" | "RecursionError" | "AttributeError", End::Fault(f)) => {
                assert_eq!(f.class().name(), raised, "{name}");
                assert_eq!(f.statement(), statement, "{name}");
            }
            (
                "Refusal" | "UnicodeDecodeError" | "PermissionError" | "FileNotFoundError",
                End::Refused(r),
            ) => assert_eq!(r.sentence(), statement, "{name}"),
            pair => panic!("{name}: {pair:?}"),
        }
    }
}

fn lines(row: &Value) -> Vec<&str> {
    array(get(row, "lines")).iter().map(string).collect()
}

struct RestoreSearch;

impl Drop for RestoreSearch {
    fn drop(&mut self) {
        fs::set_permissions("denied", fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn selection_needs_exactly_one_library_test_executable() {
    in_working_directory(|| {
        fs::write("kestrike-0", []).unwrap();
        fs::write("é", []).unwrap();
        symlink("loop", "loop").unwrap();
        symlink("kestrike-0", "link").unwrap();
        DirBuilder::new().mode(0o700).create("denied").unwrap();
        fs::write("denied/file", []).unwrap();
        let mut selections = Vec::new();
        for row in array(get(&recorded(), "rows")) {
            let lines = lines(row);
            let denied = string(get(row, "name")) == "denied";
            let restore = denied.then(|| {
                fs::set_permissions("denied", fs::Permissions::from_mode(0o000)).unwrap();
                RestoreSearch
            });
            let access = denied.then(|| fs::metadata("denied/file"));
            let op = string(get(row, "op"));
            let answer = match op {
                "artifact" => artifact(&lines).map(Value::Object),
                "select" => {
                    selections.push(string(get(row, "name")).to_owned());
                    select(&lines).map(Value::String)
                }
                "identity" => continue,
                op => panic!("unknown operation {op}"),
            };
            drop(restore);
            if let Some(access) = access {
                match access {
                    Ok(_) => {
                        let value = if op == "select" {
                            Value::String("denied/file".into())
                        } else {
                            json::parse(lines[0]).unwrap()
                        };
                        assert_eq!(answer, Ok(value));
                        continue;
                    }
                    Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied),
                }
            }
            compare(row, answer);
        }
        assert!(
            selections.starts_with(&["one library", "none", "two", "test only"].map(str::to_owned))
        );
    });
}

#[test]
fn select_returns_the_absolute_executable_name() {
    let scratch = Scratch::new("barrier-select");
    let path = scratch.0.join("kestrike-0");
    fs::write(&path, []).unwrap();
    assert!(path.is_absolute());
    let name = Text::from_os(path.as_os_str());
    let quoted = json::text(&Value::String(name.clone()));
    let line = format!(
        r#"{{"reason":"compiler-artifact","executable":{quoted},"profile":{{"test":true}},"target":{{"name":"kestrike","kind":["lib"]}}}}"#
    );
    assert_eq!(select(&[&line]).unwrap(), name);
}

fn os(value: &Value) -> std::ffi::OsString {
    let Value::String(text) = value else {
        panic!("not a text: {value:?}")
    };
    text.to_os().unwrap()
}

fn octal_stream(row: &Value, key: &str) -> String {
    let hex = string(get(get(row, "git"), key));
    assert!(
        hex.len().is_multiple_of(2) && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "{}: invalid git.{key}",
        string(get(row, "name"))
    );
    (0..hex.len())
        .step_by(2)
        .map(|at| {
            let byte = u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
            format!("\\{byte:03o}")
        })
        .collect()
}

#[test]
fn each_identity_row_returns_the_recorded_value_or_error() {
    in_working_directory(|| {
        fs::write("kestrike-1", []).unwrap();
        fs::write("é", []).unwrap();
        fs::write("large", vec![b'x'; (1 << 20) + 1]).unwrap();
        DirBuilder::new().mode(0o700).create("bin").unwrap();
        let mut count = 0;
        for row in array(get(&recorded(), "rows")) {
            if string(get(row, "op")) != "identity" {
                continue;
            }
            count += 1;
            let git = get(row, "git");
            fs::remove_file("called")
                .or_else(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        Ok(())
                    } else {
                        Err(e)
                    }
                })
                .unwrap();
            let stub = format!(
                "#!/bin/sh\n: > called\nprintf '{}'\nprintf '{}' >&2\nexit {}\n",
                octal_stream(row, "stdout"),
                octal_stream(row, "stderr"),
                exit_status(get(git, "exit")).expect("a recorded exit byte")
            );
            script(Path::new("bin/git"), &stub);
            let env = object(get(row, "env"))
                .iter()
                .map(|(k, v)| (k.to_os().unwrap(), os(v)))
                .collect();
            assert!(matches!(
                crate::environ::get(&env, "PATH").and_then(|p| p.to_str()),
                Some("bin" | "missing")
            ));
            assert!(
                env.iter()
                    .all(|(k, _)| k.as_bytes().starts_with(b"CARGO_PROFILE_")
                        || matches!(
                            k.to_str(),
                            Some(
                                "PATH"
                                    | "RUSTFLAGS"
                                    | "GITHUB_RUN_ID"
                                    | "GITHUB_RUN_ATTEMPT"
                                    | "GITHUB_JOB"
                            )
                        ))
            );
            let pins: Vec<_> = array(get(row, "pins"))
                .iter()
                .map(|s| Text::from(string(s)))
                .collect();
            compare(
                row,
                identity(
                    &lines(row),
                    &os(get(row, "features")),
                    &pins,
                    Path::new("."),
                    &env,
                ),
            );
            assert_eq!(
                Value::Bool(Path::new("called").try_exists().unwrap()),
                *get(row, "called"),
                "{}",
                string(get(row, "name"))
            );
        }
        assert!(count >= 19);
    });
}

fn exit_status(value: &Value) -> Option<u8> {
    let Value::Integer(n) = value else {
        return None;
    };
    n.to_string().parse().ok()
}

#[test]
fn recorded_exits_are_bytes() {
    for (text, want) in [
        ("0", Some(0)),
        ("255", Some(255)),
        ("256", None),
        ("-1", None),
        ("\"1\"", None),
    ] {
        assert_eq!(exit_status(&json::parse(text).unwrap()), want);
    }
}

#[test]
fn revision_passes_the_git_arguments_and_only_the_supplied_environment_with_replacements_off() {
    in_working_directory(|| {
        assert_eq!(
            fs::read_link("/proc/self/fd/0").unwrap(),
            std::env::current_exe().unwrap()
        );
        let scratch = Scratch::new("barrier-child");
        fs::write("selected", b"first").unwrap();
        fs::write("replacement", b"second").unwrap();
        script(
            &scratch.0.join("git"),
            "#!/bin/sh\n[ \"$2\" = \"$PATH\" ] || exit 1\n/bin/cat /proc/$$/environ > env\nprintf '%s\\0' \"$@\" > argv\n/usr/bin/readlink /proc/$$/fd/0 > stdin\n/bin/mv replacement selected || exit 2\nprintf %040d 1\n",
        );
        let env: Environ = vec![
            ("PATH".into(), scratch.0.as_os_str().into()),
            ("GIT_NO_REPLACE_OBJECTS".into(), "0".into()),
            ("EXTRA".into(), OsStr::from_bytes(b"b\xff").into()),
            ("CARGO_PROFILE_DEV_LTO".into(), "thin".into()),
            ("CARGO_PROFILE_DEV_LTO".into(), "off".into()),
        ];
        let line = r#"{"reason":"compiler-artifact","profile":{"test":true},"target":{"name":"kestrike","kind":["lib"]},"executable":"selected"}"#;
        let record = identity(&[line], OsStr::new("neon"), &[], &scratch.0, &env).unwrap();
        assert_eq!(string(get(&record, "revision")), format!("{:040}", 1));
        assert_eq!(string(get(&record, "lto")), "thin");
        assert_eq!(
            string(get(get(&record, "profile_env"), "CARGO_PROFILE_DEV_LTO")),
            "thin"
        );
        assert_eq!(
            string(get(&record, "sha256")),
            crate::python::hexdigest(b"second")
        );
        let data = fs::read("env").unwrap();
        let mut actual: Vec<_> = data
            .strip_suffix(&[0])
            .unwrap()
            .split(|&b| b == 0)
            .collect();
        actual.sort();
        let path = [b"PATH=".as_slice(), scratch.0.as_os_str().as_bytes()].concat();
        assert_eq!(
            actual,
            [
                b"CARGO_PROFILE_DEV_LTO=thin".as_slice(),
                b"EXTRA=b\xff",
                b"GIT_NO_REPLACE_OBJECTS=1",
                &path
            ]
        );
        assert_eq!(fs::read("stdin").unwrap(), b"/dev/null\n");
        let args = [
            b"-C\0".as_slice(),
            scratch.0.as_os_str().as_bytes(),
            b"\0rev-parse\0--verify\0--quiet\0HEAD^{commit}\0",
        ]
        .concat();
        assert_eq!(fs::read("argv").unwrap(), args);
    });
}

#[test]
fn revision_reads_the_commit_of_the_named_repository() {
    let scratch = Scratch::new("barrier-revision");
    let mut env: Environ = vec![
        ("HOME".into(), scratch.0.as_os_str().into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ];
    if let Some(path) = std::env::var_os("PATH") {
        env.push(("PATH".into(), path));
    }
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .env_clear()
            .envs(env.iter().cloned())
            .arg("-C")
            .arg(&scratch.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    assert_eq!(git_revision(&scratch.0, &env).unwrap(), None);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.org",
        "commit",
        "-qm",
        "root",
        "--allow-empty",
    ]);
    assert_eq!(
        git_revision(&scratch.0, &env).unwrap(),
        Some(git(&["rev-parse", "HEAD"]))
    );
}

#[test]
fn digest_refuses_a_failed_read_or_close_of_the_open_file() {
    let scratch = Scratch::new("barrier-digest");
    let error = super::sha256_of(&scratch.0).unwrap_err();
    let sentence = |p: &Path, errno| {
        crate::text::text!(
            "unreadable executable ",
            Text::from_os(p.as_os_str()),
            ": ",
            std::io::Error::from_raw_os_error(errno).to_string()
        )
    };
    assert_eq!(*error.sentence(), sentence(&scratch.0, libc::EISDIR));
    let p = scratch.0.join("regular");
    fs::write(&p, b"data").unwrap();
    let error = super::identity::digested(&p, &Text::from_os(p.as_os_str()), |file| {
        crate::fixtures::close(file)?;
        Err(std::io::Error::from_raw_os_error(libc::EIO))
    })
    .unwrap_err();
    assert_eq!(*error.sentence(), sentence(&p, libc::EIO));
}

#[test]
fn revision_requires_a_waitable_child_status_before_start() {
    in_working_directory(|| {
        let env: Environ = vec![("PATH".into(), ".".into())];
        script(Path::new("git"), "#!/bin/sh\n: > called\nprintf %040d 1\n");
        assert!(git_revision(Path::new("."), &env).unwrap().is_some());
        fs::remove_file("called").unwrap();
        for (handler, flags, want) in [
            (
                libc::SIG_DFL,
                libc::SA_NOCLDWAIT,
                crate::process::SIGCHLD_NOCLDWAIT,
            ),
            (libc::SIG_IGN, 0, crate::process::SIGCHLD_IGNORED),
        ] {
            // SAFETY: the single-case child owns its SIGCHLD action. The zeroed mask and handler
            // fields are valid, and the action outlives the call.
            let rc = unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handler;
                action.sa_flags = flags;
                libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
            };
            assert_eq!(rc, 0);
            assert_eq!(crate::process::refuse_ignored_sigchld().unwrap_err(), want);
            for path in [".", "missing"] {
                let env = vec![("PATH".into(), path.into())];
                assert_eq!(
                    *git_revision(Path::new("."), &env).unwrap_err().sentence(),
                    want
                );
                assert!(!Path::new("called").try_exists().unwrap());
            }
        }
    });
}
