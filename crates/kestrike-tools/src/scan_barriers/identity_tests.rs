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
use crate::text::Text;

fn in_working_directory(run: impl FnOnce()) {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    let args = ["--exact", name];
    if std::env::args_os().skip(1).eq(args.map(OsStr::new)) {
        let scratch = Scratch::new("barrier-replay");
        let original = std::env::current_dir().unwrap();
        std::env::set_current_dir(&scratch.0).unwrap();
        run();
        std::env::set_current_dir(original).unwrap();
    } else {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("1 passed;"),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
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
        let statement = string(fields.get("rust").unwrap_or_else(|| get(row, "statement")));
        match (raised, result.unwrap_err()) {
            ("TypeError" | "RecursionError" | "AttributeError", End::Fault(f)) => {
                assert_eq!(f.class().name(), raised, "{name}");
                assert_eq!(*f.statement(), statement, "{name}");
            }
            (
                "Refusal" | "UnicodeDecodeError" | "PermissionError" | "FileNotFoundError",
                End::Refused(r),
            ) => assert_eq!(*r.sentence(), statement, "{name}"),
            pair => panic!("{name}: {pair:?}"),
        }
    }
}

fn lines(row: &Value) -> Vec<&str> {
    array(get(row, "lines")).iter().map(string).collect()
}

#[test]
fn selection_needs_exactly_one_library_test_executable() {
    in_working_directory(|| {
        fs::write("kestrike-0", []).unwrap();
        symlink("loop", "loop").unwrap();
        symlink("kestrike-0", "link").unwrap();
        DirBuilder::new().mode(0o700).create("denied").unwrap();
        fs::write("denied/file", []).unwrap();
        fs::set_permissions("denied", fs::Permissions::from_mode(0o000)).unwrap();
        let mut selections = Vec::new();
        for row in array(get(&recorded(), "rows")) {
            let lines = lines(row);
            let answer = match string(get(row, "op")) {
                "artifact" => artifact(&lines).map(Value::Object),
                "select" => {
                    selections.push(string(get(row, "name")).to_owned());
                    select(&lines).map(|p| Value::String(Text::from_os(p.as_os_str())))
                }
                "identity" => continue,
                op => panic!("unknown operation {op}"),
            };
            compare(row, answer);
        }
        fs::set_permissions("denied", fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            selections.starts_with(&["one library", "none", "two", "test only"].map(str::to_owned))
        );
    });
}

fn os(value: &Value) -> std::ffi::OsString {
    let Value::String(text) = value else {
        panic!("not a text: {value:?}")
    };
    text.to_os().unwrap()
}

fn octal_stream(row: &Value, key: &str) -> String {
    let hex = string(get(row, key));
    (0..hex.len())
        .step_by(2)
        .map(|at| {
            let byte = u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
            format!("\\{byte:03o}")
        })
        .collect()
}

#[test]
fn the_identity_binds_the_selected_artifact_profile_revision_and_run() {
    in_working_directory(|| {
        fs::write("kestrike-1", []).unwrap();
        fs::write("large", vec![b'x'; (1 << 20) + 1]).unwrap();
        DirBuilder::new().mode(0o700).create("bin").unwrap();
        let mut count = 0;
        for row in array(get(&recorded(), "rows")) {
            if string(get(row, "op")) != "identity" {
                continue;
            }
            count += 1;
            let git = get(row, "git");
            let stub = format!(
                "#!/bin/sh\nprintf '{}'\nprintf '{}' >&2\nexit {}\n",
                octal_stream(git, "stdout"),
                octal_stream(git, "stderr"),
                json::text(get(git, "exit"))
            );
            script(Path::new("bin/git"), &stub);
            let env = object(get(row, "env"))
                .iter()
                .map(|(k, v)| (k.to_os().unwrap(), os(v)))
                .collect();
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
        }
        assert!(count >= 13);
    });
}

#[cfg(target_os = "linux")]
#[test]
fn revision_passes_the_git_arguments_and_only_the_supplied_environment_with_replacements_off() {
    let scratch = Scratch::new("barrier-child");
    script(
        &scratch.0.join("git"),
        "#!/bin/sh\n/bin/cat /proc/$$/environ > \"$2/env\"\nprintf '%s\\0' \"$@\" > \"$2/argv\"\n/usr/bin/readlink /proc/$$/fd/0 > \"$2/stdin\"\nprintf %040d 1\n",
    );
    let env: Environ = vec![
        ("PATH".into(), scratch.0.as_os_str().into()),
        ("GIT_NO_REPLACE_OBJECTS".into(), "0".into()),
        ("EXTRA".into(), OsStr::from_bytes(b"b\xff").into()),
    ];
    let revision = git_revision(&scratch.0, &env).unwrap();
    assert_eq!(revision, Some(format!("{:040}", 1)));
    let data = fs::read(scratch.0.join("env")).unwrap();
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
            b"EXTRA=b\xff".as_slice(),
            b"GIT_NO_REPLACE_OBJECTS=1",
            &path
        ]
    );
    assert_eq!(fs::read(scratch.0.join("stdin")).unwrap(), b"/dev/null\n");
    let args = [
        b"-C\0".as_slice(),
        scratch.0.as_os_str().as_bytes(),
        b"\0rev-parse\0--verify\0--quiet\0HEAD^{commit}\0",
    ]
    .concat();
    assert_eq!(fs::read(scratch.0.join("argv")).unwrap(), args);
}

#[test]
fn revision_reads_the_commit_of_the_named_repository() {
    let scratch = Scratch::new("barrier-revision");
    let env: Environ = [
        ("PATH", "/usr/bin:/bin"),
        ("HOME", "."),
        ("GIT_CONFIG_NOSYSTEM", "1"),
    ]
    .map(|(k, v)| (k.into(), v.into()))
    .into();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .env_clear()
            .envs(env.iter().cloned())
            .current_dir(&scratch.0)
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
