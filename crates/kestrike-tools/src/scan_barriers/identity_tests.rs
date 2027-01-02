//! Recorded rows use relative executable names. Each replay gets a private working directory in
//! a test process running just that case.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

use sha1::Sha1;

use super::test_support::{array, get, object, string};
use super::{End, artifact, git_revision, identity, select};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::restart::{Start, started_again};
use crate::text::Text;

fn in_working_directory(run: impl FnOnce()) {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    let role = format!("BARRIER_CASE_{name}");
    if let Some(place) = started_again(&role) {
        assert!(
            std::env::args_os()
                .skip(1)
                .eq(["--exact", name].map(OsStr::new))
        );
        assert_eq!(std::env::current_dir().unwrap(), place);
        let work = Scratch::under(&place, "barrier-replay");
        std::env::set_current_dir(&work.0).unwrap();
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

/// The Git blob ID of the record, as
/// `git hash-object crates/kestrike-tools/src/scan_barriers/identity_recorded.json` prints it from the
/// repository's top. A row whose refusal the tool words otherwise holds the replaced program's sentence in
/// `statement` beside the tool's in `rust`, and the comparison reads the latter alone, so this ID is what tells
/// that an old sentence is gone.
const RECORD_BLOB: &str = "a781e811818a42ef416f47c485fb7ecb848fc218";

fn recorded() -> Value {
    let embedded = include_str!("identity_recorded.json");
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scan_barriers/identity_recorded.json");
    assert_eq!(fs::read_to_string(path).unwrap(), embedded);
    assert_eq!(
        blob_id::<Sha1>(embedded.as_bytes()).to_string(),
        RECORD_BLOB,
        "the record's bytes"
    );
    json::parse(embedded).unwrap()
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
    array(get(row, "lines"))
        .iter()
        .map(string)
        .inspect(|line| {
            if let Ok(Value::Object(msg)) = json::parse(line)
                && let Some(Value::String(path)) = msg.get("executable")
            {
                let bytes = path.as_bytes();
                assert!(
                    !bytes.starts_with(b"/") && !bytes.split(|&b| b == b'/').any(|p| p == b".."),
                    "{}: executable leaves the fixture directory",
                    string(get(row, "name"))
                );
            }
        })
        .collect()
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

fn cargo_message(name: &Text) -> String {
    let quoted = json::text(&Value::String(name.clone()));
    format!(
        r#"{{"reason":"compiler-artifact","executable":{quoted},"profile":{{"test":true}},"target":{{"name":"kestrike","kind":["lib"]}}}}"#
    )
}

#[test]
fn select_returns_the_absolute_executable_name() {
    let scratch = Scratch::new("barrier-select");
    let path = scratch.0.join("kestrike-0");
    fs::write(&path, []).unwrap();
    assert!(path.is_absolute());
    let name = Text::from_os(path.as_os_str());
    assert_eq!(select(&[&cargo_message(&name)]).unwrap(), name);

    fs::create_dir_all(scratch.0.join("real/child")).unwrap();
    symlink("real/child", scratch.0.join("link")).unwrap();
    fs::write(scratch.0.join("real/target"), []).unwrap();
    for (extra, kept) in [("", ""), ("/", "/"), ("//", "")] {
        let input = crate::text::text!(extra, scratch.0.as_os_str(), "//./link/../target");
        let want = crate::text::text!(kept, scratch.0.as_os_str(), "/link/../target");
        assert_eq!(select(&[&cargo_message(&input)]).unwrap(), want);
    }
}

#[test]
fn a_lookup_error_names_the_normalized_filesystem_path() {
    let mut spelling = Text::from_code_points([0xdcc3, 0xdca9]).unwrap();
    let tail = "x".repeat(libc::PATH_MAX as usize);
    spelling.push_str(&tail);
    let line = cargo_message(&crate::text::text!("./", &spelling));
    let want = Text::from(format!(
        "é{tail}: {}",
        std::io::Error::from_raw_os_error(libc::ENAMETOOLONG)
    ));
    for end in [
        select(&[&line]).unwrap_err(),
        artifact(&[&line]).unwrap_err(),
    ] {
        let End::Refused(refusal) = end else {
            panic!("a failed lookup refuses selection")
        };
        assert_eq!(refusal.sentence(), &want);
    }
}

fn os(value: &Value) -> std::ffi::OsString {
    let Value::String(text) = value else {
        panic!("not a text: {value:?}")
    };
    text.to_os().unwrap()
}

fn octal_stream(row: &Value, key: &str) -> String {
    let hex = match object(row).get("git") {
        Some(Value::Object(git)) => match git.get(key) {
            Some(Value::String(text)) => text.to_str(),
            _ => None,
        },
        _ => None,
    }
    .filter(|hex| hex.len().is_multiple_of(2) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
    .unwrap_or_else(|| panic!("{}: invalid git.{key}", string(get(row, "name"))));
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
                "#!/bin/sh\nprintf x >> called\nprintf '{}'\nprintf '{}' >&2\nexit {}\n",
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
            match (get(row, "called"), fs::read("called")) {
                (Value::Bool(true), Ok(bytes)) => {
                    assert_eq!(bytes, b"x", "{}", string(get(row, "name")))
                }
                (Value::Bool(false), Err(e)) if e.kind() == std::io::ErrorKind::NotFound => (),
                pair => panic!("{}: Git calls: {pair:?}", string(get(row, "name"))),
            }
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
        DirBuilder::new().mode(0o700).create("bin").unwrap();
        DirBuilder::new().mode(0o700).create("checkout").unwrap();
        fs::write("selected", b"first").unwrap();
        fs::write("replacement", b"second").unwrap();
        script(
            Path::new("bin/git"),
            "#!/bin/sh\n[ \"$2\" = checkout ] || exit 1\n/bin/cat /proc/$$/environ > env\nprintf '%s\\0' \"$@\" > argv\n/usr/bin/readlink /proc/$$/fd/0 > stdin\n/bin/mv replacement selected || exit 2\nprintf %040d 1\n",
        );
        let env: Environ = vec![
            ("PATH".into(), "bin".into()),
            ("CARGO_HOME".into(), "home".into()),
            ("CARGO_PROFILE".into(), "no".into()),
            (
                OsStr::from_bytes(b"CARGO_PROFILE_\xff").into(),
                "yes".into(),
            ),
            ("GITHUB_RUN_ID".into(), "7".into()),
            ("GITHUB_RUN_ATTEMPT".into(), "1".into()),
            ("GITHUB_JOB".into(), "barriers".into()),
            ("RUSTFLAGS".into(), "flags".into()),
            ("GIT_NO_REPLACE_OBJECTS".into(), "0".into()),
            ("EXTRA".into(), OsStr::from_bytes(b"b\xff").into()),
            ("CARGO_PROFILE_DEV_LTO".into(), "thin".into()),
            ("CARGO_PROFILE_DEV_LTO".into(), "off".into()),
        ];
        let line = r#"{"reason":"compiler-artifact","profile":{"test":true},"target":{"name":"kestrike","kind":["lib"]},"executable":"selected"}"#;
        let record = identity(
            &[line],
            OsStr::new("neon"),
            &[],
            Path::new("checkout"),
            &env,
        )
        .unwrap();
        assert_eq!(string(get(&record, "revision")), format!("{:040}", 1));
        assert_eq!(string(get(&record, "lto")), "thin");
        assert_eq!(
            get(&record, "profile_env"),
            &json::parse(r#"{"CARGO_PROFILE_DEV_LTO":"thin","CARGO_PROFILE_\udcff":"yes"}"#)
                .unwrap()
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
        let here = std::env::current_dir().unwrap();
        let ceiling = [
            b"GIT_CEILING_DIRECTORIES=".as_slice(),
            here.as_os_str().as_bytes(),
        ]
        .concat();
        assert_eq!(
            actual,
            [
                b"CARGO_HOME=home".as_slice(),
                b"CARGO_PROFILE=no",
                b"CARGO_PROFILE_DEV_LTO=thin",
                b"CARGO_PROFILE_\xff=yes",
                b"EXTRA=b\xff",
                b"GITHUB_JOB=barriers",
                b"GITHUB_RUN_ATTEMPT=1",
                b"GITHUB_RUN_ID=7",
                &ceiling,
                b"GIT_NO_REPLACE_OBJECTS=1",
                b"PATH=bin",
                b"RUSTFLAGS=flags"
            ]
        );
        assert_eq!(fs::read("stdin").unwrap(), b"/dev/null\n");
        assert_eq!(
            fs::read("argv").unwrap(),
            b"-C\0checkout\0rev-parse\0--verify\0--quiet\0HEAD^{commit}\0"
        );
    });
}

#[test]
fn an_empty_path_selects_the_local_git_and_an_absent_path_uses_the_default() {
    in_working_directory(|| {
        script(
            Path::new("git"),
            "#!/bin/sh\nprintf x >> calls\nprintf %040d 1\n",
        );
        let mut env: Environ = vec![("GIT_DIR".into(), "no-such-repository".into())];
        env.push(("PATH".into(), "".into()));
        assert_eq!(
            git_revision(Path::new("."), &env).unwrap(),
            Some(format!("{:040}", 1))
        );
        env.pop();
        match git_revision(Path::new("."), &env) {
            Ok(revision) => assert_eq!(revision, None),
            Err(refusal) => assert_eq!(
                refusal.sentence(),
                &Text::from(format!(
                    "git: {}",
                    std::io::Error::from_raw_os_error(libc::ENOENT)
                ))
            ),
        }
        assert_eq!(fs::read("calls").unwrap(), b"x");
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
        let mut words = vec![OsStr::new("-C"), scratch.0.as_os_str()];
        words.extend(args.iter().map(OsStr::new));
        let output = crate::git::output(&env, &words).unwrap();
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
fn a_copy_below_another_repository_has_no_revision() {
    let repository = Scratch::new("barrier-copy");
    let copy = crate::kani::top::tests::copy_below_a_repository(&repository);
    let env = crate::measurement_frame::tracked_tree::environ();
    assert_eq!(git_revision(&copy, &env).unwrap(), None);
    assert!(git_revision(&repository.0, &env).unwrap().is_some());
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
    assert_eq!(
        super::sha256_of(&p).unwrap(),
        crate::python::hexdigest(b"data")
    );
    assert_eq!(
        super::sha256_of(Path::new("a\0b")).unwrap_err().sentence(),
        &Text::from("embedded null byte")
    );
    for path in [&p, &scratch.0] {
        let error = super::identity::digested(path, &Text::from_os(path.as_os_str()), |file| {
            crate::fixtures::close(file)?;
            Err(std::io::Error::from_raw_os_error(libc::EIO))
        })
        .unwrap_err();
        assert_eq!(*error.sentence(), sentence(path, libc::EIO));
    }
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
