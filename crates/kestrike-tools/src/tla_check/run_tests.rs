use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use super::*;
use crate::paths::tests::{Scratch, names_in, private_dir};
use crate::tla_check::recorded_support::{case_of, object_of, rows, text_of};

pub(in crate::tla_check) fn directory(path: &Path) {
    private_dir(path).unwrap();
}

pub(in crate::tla_check) fn java(path: &Path, script: &str) -> Environ {
    java_fixture(path, script).unwrap_or_else(|error| panic!("java fixture: {error}"))
}

fn marked_parent(path: &Path) -> File {
    let directory = File::open(path).unwrap();
    directory
        .set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
        .unwrap();
    directory
}

const FIXTURE_ROLE: &str = "KESTRIKE_TLC_FIXTURE_ROLE";

fn java_fixture(path: &Path, script: &str) -> io::Result<Environ> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "java fixture directory must be absolute",
        ));
    }
    let path_value = std::env::join_paths([path]).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("java fixture directory must be one PATH entry: {error}"),
        )
    })?;
    process::refuse_ignored_sigchld().map_err(io::Error::other)?;
    let stage = Scratch::under(path, "java-writer");
    let staged = stage.0.join("script");
    // The child holds the write descriptor until it exits. A hard link publishes only to a vacant name.
    let program = format!(
        r#"test -z "${{{FIXTURE_ROLE}+x}}" || {{ printf '%s\n' 'fixture writer inherited the role variable' >&2; exit 98; }}
          umask 077; printf '%s' "$2" > "$1""#
    );
    let mut writer = Command::new("/bin/sh");
    writer
        .env_clear()
        .args(["-c", &program, "sh"])
        .arg(&staged)
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = writer.spawn()?;
    let pinned = crate::process_support::Pinned::child(&child);
    let status = match process::exited_within(&mut child, Duration::from_secs(10), None) {
        Ok(Some(status)) => status,
        failure => {
            pinned.signal(libc::SIGKILL)?;
            let _ = process::exited_within(&mut child, Duration::from_secs(2), None);
            return Err(failure.err().unwrap_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "the stand-in's writer timed out")
            }));
        }
    };
    pinned.released();
    let output = child.wait_with_output()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "the stand-in's writer ended with {}: {:?}",
            status,
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o700))?;
    fs::hard_link(&staged, path.join("java"))?;
    Ok(vec![("PATH".into(), path_value)])
}

#[test]
fn the_java_fixture_refuses_invalid_path_entries_before_writing() {
    const SCRIPT: &str = "#!/bin/sh\nexit 99\n";
    if crate::restart::started_again(FIXTURE_ROLE).is_some() {
        let cwd = std::env::current_dir().unwrap();
        for (label, path, expected) in [
            (
                "colon in leaf",
                cwd.join("prefix:suffix"),
                "java fixture directory must be one PATH entry:",
            ),
            (
                "colon in ancestor",
                cwd.join("prefix:suffix/bin"),
                "java fixture directory must be one PATH entry:",
            ),
            (
                "relative entry",
                Path::new("relative").into(),
                "java fixture directory must be absolute",
            ),
            (
                "empty entry",
                Path::new("").into(),
                "java fixture directory must be absolute",
            ),
        ] {
            let parent = cwd.join(&path);
            let before = names_in(&parent);
            let marked = marked_parent(&parent);
            let result = java_fixture(&path, SCRIPT);
            assert_eq!(
                marked.metadata().unwrap().modified().unwrap(),
                std::time::UNIX_EPOCH,
                "{label}: fixture wrote before validation"
            );
            assert_eq!(
                names_in(&parent),
                before,
                "{label}: fixture changed the directory"
            );
            let error = result.expect_err(label);
            assert_eq!(
                error.kind(),
                io::ErrorKind::InvalidInput,
                "{label}: {error}"
            );
            assert!(error.to_string().starts_with(expected), "{label}: {error}");
        }
        let bin = cwd.join("isolated");
        directory(&bin);
        assert!(
            std::env::var_os(FIXTURE_ROLE).is_some(),
            "the role carries the writer sentinel"
        );
        java(&bin, SCRIPT);
        assert_eq!(fs::read(bin.join("java")).unwrap(), SCRIPT.as_bytes());
        return;
    }
    let scratch = Scratch::new("tlc-java-path");
    directory(&scratch.0.join("prefix:suffix"));
    directory(&scratch.0.join("prefix:suffix/bin"));
    directory(&scratch.0.join("relative"));
    let mut role = Command::new(std::env::current_exe().unwrap());
    role.env_clear().current_dir(&scratch.0);
    crate::restart::rerun(
        role,
        module_path!(),
        "the_java_fixture_refuses_invalid_path_entries_before_writing",
        FIXTURE_ROLE,
    );
}

#[test]
fn a_bare_java_fixture_role_runs_the_parent_checks() {
    crate::restart::runs_its_own_rows(
        module_path!(),
        "the_java_fixture_refuses_invalid_path_entries_before_writing",
        FIXTURE_ROLE,
        &[],
        1,
    );
}

#[test]
fn java_fixture_refuses_automatic_reaping_before_staging() {
    const ROLE: &str = "KESTRIKE_TLC_FIXTURE_REAP_ROLE";
    if crate::restart::started_again(ROLE).is_some() {
        let cwd = std::env::current_dir().unwrap();
        let marked = marked_parent(&cwd);
        let error = java_fixture(&cwd, "#!/bin/sh\nexit 99\n").unwrap_err();
        assert_eq!(
            marked.metadata().unwrap().modified().unwrap(),
            std::time::UNIX_EPOCH,
            "automatic reaping: fixture started setup"
        );
        assert_eq!(error.to_string(), process::SIGCHLD_IGNORED);
        return;
    }
    let scratch = Scratch::new("tlc-java-reap");
    let mut role = Command::new("/usr/bin/env");
    role.env_clear()
        .current_dir(&scratch.0)
        .args(["--ignore-signal=CHLD", "--"])
        .arg(std::env::current_exe().unwrap());
    crate::restart::rerun(
        role,
        module_path!(),
        "java_fixture_refuses_automatic_reaping_before_staging",
        ROLE,
    );
}

#[test]
fn java_fixture_preserves_occupied_leaves_in_private_children() {
    let root = Scratch::new("tlc-java-leaves");
    let first = Scratch::under(&root.0, "bin");
    let second = Scratch::under(&root.0, "bin");
    assert_ne!(first.0, second.0, "each fixture owns a separate child");
    new_file(&first.0.join("java"), b"first").unwrap();
    assert_eq!(
        private_dir(&first.0).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    let placeholder = first.0.join("java");
    fs::set_permissions(&placeholder, fs::Permissions::from_mode(0o600)).unwrap();
    let mode = fs::metadata(&placeholder).unwrap().permissions().mode();
    let symlink = second.0.join("java");
    std::os::unix::fs::symlink(&placeholder, &symlink).unwrap();
    let third = Scratch::under(&root.0, "bin");
    let dangling = third.0.join("java");
    let absent = third.0.join("absent");
    std::os::unix::fs::symlink(&absent, &dangling).unwrap();
    for (label, child) in [
        ("regular leaf", &first.0),
        ("symlink leaf", &second.0),
        ("dangling leaf", &third.0),
    ] {
        assert_eq!(
            fs::metadata(child).unwrap().permissions().mode() & 0o777,
            0o700,
            "{label}: private child"
        );
        let result = java_fixture(child, "#!/bin/sh\nexit 99\n");
        assert_eq!(
            fs::read(first.0.join("java")).unwrap(),
            b"first",
            "{label}: occupied leaf contents"
        );
        assert_eq!(
            result.expect_err(label).kind(),
            io::ErrorKind::AlreadyExists,
            "{label}"
        );
        assert_eq!(
            fs::metadata(&placeholder).unwrap().permissions().mode(),
            mode,
            "{label}: occupied leaf mode"
        );
        assert_eq!(names_in(child), ["java"], "{label}: staging is cleaned");
    }
    assert_eq!(fs::read_link(&symlink).unwrap(), placeholder);
    assert_eq!(fs::read_link(&dangling).unwrap(), absent);
    assert_eq!(
        fs::symlink_metadata(absent).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

pub(in crate::tla_check) fn printed_line(line: &str) -> String {
    let Some((name, time)) = line
        .rsplit_once(" (")
        .filter(|(name, _)| name.starts_with("PASS "))
    else {
        return line.to_owned();
    };
    assert_ne!(
        time.trim_end_matches(['\r', '\n']),
        "<seconds>s)",
        "{name}: literal PASS duration placeholder"
    );
    if time
        .strip_suffix("s)\n")
        .and_then(|value| value.split_once('.'))
        .is_some_and(|(whole, fraction)| {
            !whole.is_empty()
                && (1..=2).contains(&fraction.len())
                && whole
                    .bytes()
                    .chain(fraction.bytes())
                    .all(|byte| byte.is_ascii_digit())
        })
    {
        format!("{name} (<seconds>s)\n")
    } else {
        line.to_owned()
    }
}

pub(in crate::tla_check) fn java_pid(path: &Path) -> Option<libc::pid_t> {
    let bytes = crate::process_support::marker(path).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?.strip_suffix('\n')?;
    let pid = text.parse::<libc::pid_t>().ok()?;
    (pid > 0 && pid.to_string() == text).then_some(pid)
}

pub(in crate::tla_check) fn plant_sources(root: &Path, files: &Object) {
    assert!(files.iter().all(|(name, _)| {
        name.to_str()
            .is_some_and(|name| crate::paths::single(OsStr::new(name)))
    }));
    for (file, data) in files.iter() {
        new_file(&root.join(file.to_str().unwrap()), text_of(data).as_bytes()).unwrap();
    }
}

fn failure(error: &RunFailure, output: &Path) -> Object {
    let sentence = error
        .to_string()
        .replace(output.to_str().unwrap(), "<output>");
    let sentence = match sentence.split_once("tlc.log is not UTF-8 (") {
        Some((before, behind)) => {
            let (_, rest) = behind.split_once("); see").unwrap();
            format!("{before}tlc.log is not UTF-8 (<decoder>); see{rest}")
        }
        None => sentence,
    };
    let mut result = Object::new();
    result.insert("class", string(error.class()));
    result.insert("sentence", string(sentence));
    result
}

#[test]
fn each_recorded_run_matches_its_result_progress_and_retained_files() {
    let recording = rows("run_recorded.json", include_str!("run_recorded.json"));
    assert_eq!(recording.len(), 8);
    for row in recording {
        assert_eq!(row.function, "run_case");
        let [Value::Null, fields, script, Value::Integer(workers), files] = &row.arguments[..]
        else {
            panic!("a case run holds a made case, stand-in, workers and source files");
        };
        let scratch = Scratch::new("tlc-run");
        let output = scratch.0.join("output");
        directory(&output);
        let source = scratch.0.join("source");
        directory(&source);
        plant_sources(&source, object_of(files));
        let case = case_of(object_of(fields));
        let mut out = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("recording.jar"),
            workers,
            &java(&scratch.0, text_of(script)),
            &mut out,
        );
        let result = match result {
            Ok(mut result) => {
                result.insert("seconds", Value::Null);
                result
            }
            Err(error) => failure(&error, &output),
        };
        let kept = fs::read_dir(output.join(&case.name))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let file = entry.file_name().into_string().unwrap();
                let bytes = fs::read(entry.path()).unwrap();
                let text = if file.ends_with(".tla") {
                    python::hexdigest(&bytes)
                } else {
                    python::hex(&bytes)
                };
                (file, text)
            })
            .collect::<BTreeMap<_, _>>();
        let mut files = Object::new();
        for (file, text) in kept {
            files.insert(file, string(text));
        }
        let mut found = Object::new();
        found.insert("result", Value::Object(result));
        found.insert(
            "stdout",
            string(
                String::from_utf8(out)
                    .unwrap()
                    .split_inclusive('\n')
                    .map(printed_line)
                    .collect::<String>(),
            ),
        );
        found.insert("files", Value::Object(files));
        assert_eq!(
            Ok(Value::Object(found)),
            row.result,
            "{}: {script:?}",
            case.name
        );
    }
}

#[test]
fn named_violation_runs_match_the_recorded_progress_and_logs() {
    let trace = "Error: The behavior up to this point is:\nState 1: <Initial predicate>\n";
    let lose = "State 2: <Lose(2) line 1, col 1 to line 1, col 2 of module Device>";
    let decide = "State 3: <Decide(2) line 1, col 1 to line 1, col 2 of module Device>\n";
    const LIFECYCLE: &str = concat!(
        "---- MODULE Lifecycle ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\n",
        "OData == x' = 1\nNext == OData\nPublishedComplete == x \\in {0, 1}\n",
        "Spec == Init /\\ [][Next]_vars\n====\n"
    );
    const EDITED_LIFECYCLE: &str = concat!(
        "---- MODULE Lifecycle ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\n",
        "OData == x' = 2\nNext == OData\nPublishedComplete == x \\in {0, 1}\n",
        "Spec == Init /\\ [][Next]_vars\n====\n"
    );
    const LIFECYCLE_FILES: &[(&str, &str)] = &[
        ("Lifecycle.tla", LIFECYCLE),
        (
            "LifecycleMC.tla",
            "---- MODULE LifecycleMC ----\nEXTENDS Lifecycle\n====\n",
        ),
        ("Trace.cfg", "SPECIFICATION Spec\n"),
    ];
    #[derive(Clone, Copy)]
    struct ExpectedEdit {
        file: &'static str,
        bytes: &'static str,
        sha256: &'static str,
    }
    const EDIT: ExpectedEdit = ExpectedEdit {
        file: "Lifecycle.tla",
        bytes: EDITED_LIFECYCLE,
        sha256: "8e8d162340f4a67a4489294ee5b27b4e86ac51aadc97546e211aefb29129b804",
    };
    enum Ending<'a> {
        Pass(&'a str),
        WrongEnd(&'a str),
        MissingEdit,
    }
    const EDIT_MISMATCH: &str = "Java fixture read a model without the expected edit";
    struct Row<'a> {
        label: &'static str,
        case: Case,
        files: &'static [(&'static str, &'static str)],
        edit: Option<ExpectedEdit>,
        status: u64,
        steps: &'a str,
        progress: &'a str,
        result: Ending<'a>,
    }
    let mut lifecycle = Case::new(
        "duplicate-credit",
        "Trace.cfg",
        "LifecycleMC",
        "Lifecycle.tla",
        &["OData"],
    );
    lifecycle.expected = "Error: Invariant PublishedComplete is violated.".into();
    lifecycle.mutation = Some(("x' = 1".into(), "x' = 2".into()));
    let mut device = Case::new(
        "DevNoRaceLoss",
        "Trace.cfg",
        "DeviceMC",
        "DeviceMC.tla",
        &[],
    );
    device.expected = "Error: Action property DevNoRaceLoss is violated.".into();
    device.ends = vec!["Lose".into()];
    for Row {
        label,
        case,
        files,
        edit,
        status,
        steps,
        progress,
        result: expected,
    } in [
        Row {
            label: "mutated invariant",
            case: lifecycle.clone(),
            files: LIFECYCLE_FILES,
            edit: Some(EDIT),
            status: 12,
            steps: "State 2: <OData line 1, col 1 to line 1, col 2 of module Lifecycle>\n",
            progress: "RUN  duplicate-credit\nPASS duplicate-credit (<seconds>s)\n",
            result: Ending::Pass(
                "fc6ebdbe28f903945dc85e2060eb5652caad0b3f52fb165eb6f5c9f5278f89e0",
            ),
        },
        Row {
            label: "no edit at Java start",
            case: Case {
                mutation: None,
                ..lifecycle
            },
            files: LIFECYCLE_FILES,
            edit: Some(EDIT),
            status: 12,
            steps: "State 2: <OData line 1, col 1 to line 1, col 2 of module Lifecycle>\n",
            progress: "",
            result: Ending::MissingEdit,
        },
        Row {
            label: "finite action-property violation",
            case: device.clone(),
            files: &[
                (
                    "DeviceMC.tla",
                    "---- MODULE DeviceMC ----\nSpec == TRUE\n====\n",
                ),
                ("Trace.cfg", "SPECIFICATION Spec\n"),
            ],
            edit: None,
            status: 13,
            steps: &format!("{lose}\r\n"),
            progress: "RUN  DevNoRaceLoss\nPASS DevNoRaceLoss (<seconds>s)\n",
            result: Ending::Pass(
                "830bee7c92f42acc4c1a8d40e346dee9ee050c1f2b4e3146ee5996a7f91ba1e6",
            ),
        },
        Row {
            label: "action-property violation ending in the wrong step",
            case: device,
            files: &[
                (
                    "DeviceMC.tla",
                    "---- MODULE DeviceMC ----\nSpec == 1 = 1\n====\n",
                ),
                ("Trace.cfg", "SPECIFICATION Spec\n"),
            ],
            edit: None,
            status: 13,
            steps: &format!("{lose}\n{decide}"),
            progress: "RUN  DevNoRaceLoss\n",
            result: Ending::WrongEnd(
                "DevNoRaceLoss: the counterexample does not end with a step of ['Lose']",
            ),
        },
    ] {
        use std::os::unix::ffi::OsStrExt;

        let scratch = Scratch::new("tlc-run-named-trace");
        let fixture = scratch.0.join(OsStr::from_bytes(b"fixture-\xff"));
        directory(&fixture);
        let source = fixture.join("source");
        let output = fixture.join("output");
        directory(&source);
        directory(&output);
        let (name, root, property) = (&case.name, &case.module, &case.expected);
        for (file, data) in files {
            new_file(&source.join(file), data.as_bytes()).unwrap();
        }
        let log = format!("{property}\n{trace}{steps}");
        let compare = edit.map_or_else(String::new, |edit| {
            new_file(&fixture.join("expected-edit"), edit.bytes.as_bytes()).unwrap();
            format!("if ! /usr/bin/cmp -s '{}' ../../expected-edit; then printf '%s\\n' '{EDIT_MISMATCH}'; exit 97; fi\n", edit.file)
        });
        let program = format!(
            "#!/bin/sh\n{compare}case $5 in\n  tla2sany.SANY) printf 'SANY args: %s\\n' \"$*\"; printf 'Semantic processing of module {root}\\r\\n' ;;\n  tlc2.TLC) printf '%s' '{log}'; exit {status} ;;\n  *) exit 99 ;;\nesac\n"
        );
        let mut out = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("recording.jar"),
            &Integer::from(1_u64),
            &java(&fixture, &program),
            &mut out,
        );
        let retained = output.join(name);
        let tlc_path = retained.join("tlc.log");
        let missing_edit = matches!(expected, Ending::MissingEdit);
        match expected {
            Ending::Pass(tlc_log_sha256) => {
                let record = result.unwrap_or_else(|error| {
                    let sany = fs::read_to_string(retained.join("sany.log"));
                    panic!("{label}: unexpected refusal: {error}; SANY: {sany:?}")
                });
                assert_eq!(record.get("case"), Some(&string(name.as_str())));
                assert_eq!(record.get("expected"), Some(&string(property.as_str())));
                assert_eq!(
                    record.get("returncode"),
                    Some(&Value::Integer(Integer::from(status)))
                );
                let logs = object_of(record.get("logs").unwrap());
                assert_eq!(
                    logs.get("tlc.log"),
                    Some(&string(tlc_log_sha256)),
                    "{label}: recorded TLC digest"
                );
                if let Some(edit) = edit {
                    let inputs = object_of(record.get("inputs").unwrap());
                    assert_eq!(
                        inputs.get(edit.file),
                        Some(&string(edit.sha256)),
                        "{label}: recorded mutation digest"
                    );
                }
            }
            Ending::WrongEnd(reason) => {
                let Err(RunFailure::Runtime(sentence)) = result else {
                    panic!("{label}: expected a runtime refusal, got {result:?}");
                };
                let root = scratch
                    .0
                    .to_str()
                    .expect("the scratch directory's path is UTF-8");
                assert_eq!(
                    sentence,
                    format!(r"{reason}; see {root}/fixture-\udcff/output/{name}/tlc.log"),
                    "{label}: native byte escape in the retained log path"
                );
            }
            Ending::MissingEdit => {
                assert!(
                    matches!(result, Err(RunFailure::Runtime(ref text)) if text.starts_with("duplicate-credit: SANY failed; see ")),
                    "{label}: {result:?}"
                );
            }
        }
        for &(file, original) in files.iter().filter(|(file, _)| file.ends_with(".tla")) {
            let wanted = edit
                .filter(|edit| edit.file == file && !missing_edit)
                .map_or(original, |edit| edit.bytes);
            for (directory, bytes) in [(&source, original), (&retained, wanted)] {
                let found = fs::read_to_string(directory.join(file)).unwrap_or_else(|error| {
                    panic!("{label}: {file} in {}: {error}", directory.display())
                });
                assert_eq!(found, bytes, "{label}: {file} in {}", directory.display());
            }
        }
        let sany = if missing_edit {
            assert_eq!(
                fs::symlink_metadata(&tlc_path).unwrap_err().kind(),
                io::ErrorKind::NotFound,
                "{label}: TLC did not start"
            );
            format!("{EDIT_MISMATCH}\n")
        } else {
            assert_eq!(
                fs::read(&tlc_path).unwrap(),
                log.as_bytes(),
                "{label}: retained TLC log"
            );
            format!(
                "SANY args: -Xmx4g -XX:+UseParallelGC -cp recording.jar tla2sany.SANY {root}.tla\nSemantic processing of module {root}\n"
            )
        };
        assert_eq!(
            fs::read(retained.join("sany.log")).unwrap(),
            sany.as_bytes(),
            "{label}: retained SANY log"
        );
        let out: String = std::str::from_utf8(&out)
            .unwrap()
            .split_inclusive('\n')
            .map(printed_line)
            .collect();
        assert_eq!(out, progress, "{label}: progress");
    }
}

#[test]
fn a_violation_trace_must_take_the_mutated_action_and_end_as_declared() {
    for (mode, actions, status, trailer, bad_byte, refusal) in [
        ("both", &["Act"][..], 12_u64, "", false, None),
        (
            "both",
            &["Other"],
            12,
            "",
            false,
            Some("the counterexample takes no step of ['Act']"),
        ),
        (
            "both",
            &["Act", "Other"],
            12,
            "",
            false,
            Some("the counterexample does not end with a step of ['Act']"),
        ),
        (
            "both",
            &["Act"],
            1,
            "",
            false,
            Some("unexpected TLC outcome or exit 1"),
        ),
        (
            "both",
            &["Act"],
            12,
            "Error: a second outcome\n",
            false,
            Some("unexpected TLC outcome or exit 12"),
        ),
        ("both", &["Act"], 12, "", true, Some("tlc.log is not UTF-8")),
        ("mutation", &["Later"], 12, "", false, None),
        (
            "mutation",
            &["Other"],
            12,
            "",
            false,
            Some("the counterexample takes no step of ['Act', 'Later']"),
        ),
        ("ends", &["Other", "Act"], 13, "", false, None),
        (
            "ends",
            &["Act", "Other"],
            13,
            "",
            false,
            Some("the counterexample does not end with a step of ['Act']"),
        ),
    ] {
        let scratch = Scratch::new("tlc-run-trace");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(
            &source.join("Small.cfg"),
            b"SPECIFICATION Spec\nINVARIANT Safe\n",
        )
        .unwrap();
        let model = "---- MODULE Small ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\nAct == x' = 1\nNext == Act\nSpec == Init /\\ [][Next]_vars\nSafe == x <= 1\n====\n";
        let model = if mode == "mutation" {
            model.replace("Next == Act", "Later == Act\nNext == Act \\/ Later")
        } else {
            model.to_owned()
        };
        new_file(&source.join("Small.tla"), model.as_bytes()).unwrap();
        let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &[]);
        case.expected = if mode == "ends" {
            "Error: Action property Safe is violated.".into()
        } else {
            super::super::violation("Safe")
        };
        if mode != "ends" {
            case.mutation = Some(("x' = 1".into(), "x' = 2".into()));
        }
        if mode != "mutation" {
            case.ends = vec!["Act".into()];
        }
        let mut log = format!(
            "{}\nError: The behavior up to this point is:\nState 1: <Initial predicate>\n",
            case.expected
        );
        for (at, action) in actions.iter().enumerate() {
            use std::fmt::Write;
            writeln!(
                log,
                "State {}: <{action} line 1, col 1 to line 1, col 2 of module Small>",
                at + 2
            )
            .unwrap();
        }
        log.push_str(trailer);
        let extra = if bad_byte { "printf '\\377'" } else { ":" };
        let program = format!(
            "#!/bin/sh\ncase $5 in\n  tla2sany.SANY) printf '%s\\n' 'Semantic processing of module Small' ;;\n  tlc2.TLC) /usr/bin/cat <<'LOG'\n{log}LOG\n  {extra}; exit {status} ;;\nesac\n"
        );
        let mut progress = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &java(&scratch.0, &program),
            &mut progress,
        );
        let retained = output.join("made/tlc.log");
        let mut expected_bytes = log.into_bytes();
        let reason = refusal.map(|reason| {
            if bad_byte {
                let at = expected_bytes.len();
                expected_bytes.push(0xff);
                format!("{reason} (invalid utf-8 sequence of 1 bytes from index {at})")
            } else {
                reason.to_owned()
            }
        });
        assert_eq!(fs::read(&retained).unwrap(), expected_bytes);
        if let Some(reason) = reason {
            assert_eq!(
                result.unwrap_err().to_string(),
                format!("made: {reason}; see {}", retained.display())
            );
            assert_eq!(progress, b"RUN  made\n");
        } else {
            let record = result.unwrap();
            assert_eq!(
                record.get("returncode"),
                Some(&Value::Integer(Integer::from(status)))
            );
            assert_eq!(
                record.get("expected"),
                Some(&string(case.expected.as_str()))
            );
            assert!(
                std::str::from_utf8(&progress)
                    .unwrap()
                    .starts_with("RUN  made\nPASS made")
            );
        }
    }
}

#[test]
fn an_invalid_kill_outcome_or_empty_action_set_stops_before_java() {
    let model = "---- MODULE Small ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\nAct == x' = 1\nIdle == x = x\nNext == Act\nSpec == Init /\\ [][Next]_vars\nSafe == x <= 1\n====\n";
    let bad = "Error: Invariant Safe is violated by the initial state:";
    for (expected, next, refusal) in [
        (
            bad.to_owned(),
            "Act",
            Some(format!(
                "made: the kill rules read no violated property in the outcome '{bad}'"
            )),
        ),
        (
            super::super::violation("Safe"),
            "Idle",
            Some("made: no action of Next reaches the definition the mutation edits".to_owned()),
        ),
        (super::super::violation("Safe"), "Act", None),
    ] {
        let scratch = Scratch::new("tlc-kill-input");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(
            &source.join("Small.cfg"),
            b"SPECIFICATION Spec\nINVARIANT Safe\n",
        )
        .unwrap();
        new_file(
            &source.join("Small.tla"),
            model
                .replace("Next == Act", &format!("Next == {next}"))
                .as_bytes(),
        )
        .unwrap();
        let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &[]);
        case.expected = expected;
        case.mutation = Some(("x' = 1".into(), "x' = 2".into()));
        let mut progress = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &java(&scratch.0, "#!/bin/sh\n: > java-started\nexit 9\n"),
            &mut progress,
        );
        let made = output.join("made");
        if let Some(reason) = refusal {
            assert_eq!(result.unwrap_err().to_string(), reason);
            assert!(!made.join("model.cfg").exists());
            assert!(!made.join("java-started").exists());
        } else {
            assert!(result.unwrap_err().to_string().contains("SANY"));
            assert!(made.join("model.cfg").is_file());
            assert!(made.join("java-started").is_file());
        }
    }
}

#[test]
fn a_java_deadline_retains_only_the_files_reached_before_it() {
    for stalled in [None, Some("tla2sany.SANY"), Some("tlc2.TLC")] {
        let scratch = Scratch::new("tlc-deadline");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.tla"), b"---- MODULE M ----\n====\n").unwrap();
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let program = format!(
            "#!/bin/sh\nif [ \"$5\" = '{}' ]; then printf '%s\\n' \"$$\" > java.pid; exec /usr/bin/sleep 5; fi\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}';; *) exit 98;; esac\n",
            stalled.unwrap_or("control"),
            super::super::COMPLETED
        );
        let short = Duration::from_millis(500);
        let limits = Limits {
            sany: if stalled == Some("tla2sany.SANY") {
                short
            } else {
                LIMITS.sany
            },
            tlc: if stalled == Some("tlc2.TLC") {
                short
            } else {
                LIMITS.tlc
            },
            ..LIMITS
        };
        let mut out = Vec::new();
        let began = Instant::now();
        let result = run_with(
            &case,
            Paths {
                source: &source,
                output: &output,
                jar: Path::new("made.jar"),
            },
            &Integer::from(1_u64),
            &java(&scratch.0, &program),
            &mut out,
            limits,
            None,
        );
        let case_dir = output.join("bounded");
        assert!(began.elapsed() < Duration::from_secs(4));
        assert!(case_dir.join("model.cfg").is_file());
        match stalled {
            None => {
                result.unwrap();
                assert!(case_dir.join("tlc.log").is_file());
            }
            Some(name) => {
                assert!(
                    matches!(result, Err(RunFailure::Limit(ref text)) if text.contains(name)),
                    "{result:?}"
                );
                let pid = java_pid(&case_dir.join("java.pid"))
                    .expect("the Java stand-in records its PID");
                assert!(
                    matches!(fs::metadata(format!("/proc/{pid}")), Err(error) if error.kind() == io::ErrorKind::NotFound)
                );
                let reached_tlc = name == "tlc2.TLC";
                let expected = format!(
                    "bounded: {name} did not end within 0.5 seconds{}",
                    if reached_tlc {
                        format!("; see {}", case_dir.join("tlc.log").display())
                    } else {
                        String::new()
                    }
                );
                assert_eq!(result.unwrap_err().to_string(), expected);
                assert_eq!(case_dir.join("sany.log").is_file(), reached_tlc);
                assert_eq!(case_dir.join("tlc.log").is_file(), reached_tlc);
                assert_eq!(
                    out,
                    if reached_tlc {
                        b"RUN  bounded\n".as_slice()
                    } else {
                        b""
                    }
                );
            }
        }
    }
}

#[test]
fn a_recorded_signal_ends_the_run_after_reaping_the_java_child() {
    for stalled in [None, Some("tla2sany.SANY"), Some("tlc2.TLC")] {
        let scratch = Scratch::new("tlc-interrupt");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.tla"), b"---- MODULE M ----\n====\n").unwrap();
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let program = format!(
            "#!/bin/sh\nif [ \"$5\" = '{}' ]; then printf '%s\\n' \"$$\" > java.pid; exec /usr/bin/sleep 30; fi\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}';; *) exit 98;; esac\n",
            stalled.unwrap_or("control"),
            super::super::COMPLETED
        );
        let case_dir = output.join("bounded");
        let marker = case_dir.join("java.pid");
        let interrupt = process::Interrupt::new();
        let signal = if stalled.is_some() {
            libc::SIGTERM
        } else {
            interrupt.record(libc::SIGINT);
            libc::SIGINT
        };
        let mut out = Vec::new();
        let began = Instant::now();
        let result = thread::scope(|scope| {
            if stalled.is_some() {
                scope.spawn(|| {
                    while java_pid(&marker).is_none() && began.elapsed() < Duration::from_secs(10) {
                        thread::sleep(Duration::from_millis(5));
                    }
                    interrupt.record(signal);
                });
            }
            run_with(
                &case,
                Paths {
                    source: &source,
                    output: &output,
                    jar: Path::new("made.jar"),
                },
                &Integer::from(1_u64),
                &java(&scratch.0, &program),
                &mut out,
                LIMITS,
                Some(&interrupt),
            )
        });
        assert!(began.elapsed() < Duration::from_secs(20));
        assert!(
            matches!(result, Err(RunFailure::Interrupted(found)) if found == signal),
            "{result:?}"
        );
        let reached_tlc = stalled == Some("tlc2.TLC");
        assert_eq!(case_dir.join("model.cfg").is_file(), stalled.is_some());
        assert_eq!(case_dir.join("sany.log").is_file(), reached_tlc);
        assert_eq!(case_dir.join("tlc.log").is_file(), reached_tlc);
        assert_eq!(
            out,
            if reached_tlc {
                b"RUN  bounded\n".as_slice()
            } else {
                b""
            }
        );
        if stalled.is_some() {
            let pid = java_pid(&marker).expect("the Java stand-in records its PID");
            assert!(
                matches!(fs::metadata(format!("/proc/{pid}")), Err(error) if error.kind() == io::ErrorKind::NotFound)
            );
        } else {
            assert!(!case_dir.exists());
        }
    }
}

#[test]
fn copying_refuses_a_link_and_an_over_bound_model_before_configuration() {
    for changed in [None, Some("link"), Some("length")] {
        let scratch = Scratch::new("tlc-model");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let model = source.join("M.tla");
        if changed == Some("link") {
            new_file(&scratch.0.join("target"), b"---- MODULE M ----\n====\n").unwrap();
            std::os::unix::fs::symlink(scratch.0.join("target"), model).unwrap();
        } else {
            new_file(&model, b"---- MODULE M ----\n====\n").unwrap();
        }
        let limit = if changed == Some("length") {
            4
        } else {
            LIMITS.model
        };
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let result = run_with(
            &case,
            Paths {
                source: &source,
                output: &output,
                jar: Path::new("made.jar"),
            },
            &Integer::from(1_u64),
            &java(
                &scratch.0,
                "#!/bin/sh\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' 'Model checking completed. No error has been found.';; *) exit 98;; esac\n",
            ),
            &mut Vec::new(),
            Limits {
                model: limit,
                ..LIMITS
            },
            None,
        );
        match changed {
            None => {
                result.unwrap();
            }
            Some("link") => assert!(
                matches!(result, Err(RunFailure::IoAt { ref path, ref error }) if path == &source.join("M.tla") && error.raw_os_error() == Some(libc::ELOOP))
            ),
            Some("length") => assert!(
                matches!(result, Err(RunFailure::Limit(ref text)) if text == "M.tla is larger than 4 bytes")
            ),
            _ => unreachable!(),
        }
        assert_eq!(
            output.join("bounded/model.cfg").is_file(),
            changed.is_none()
        );
    }
}

#[test]
fn a_log_over_its_bound_cannot_supply_a_case_result() {
    for (log, refusal, kept) in [
        (16, Some("SANY output"), false),
        (32, Some("tlc.log"), true),
        (64, Some("tlc.log"), true),
        (512, None, true),
    ] {
        let scratch = Scratch::new("tlc-log-bound");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.tla"), b"---- MODULE M ----\n====\n").unwrap();
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let script = format!(
            "#!/bin/sh\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}' '{}';; *) exit 98;; esac\n",
            super::super::COMPLETED,
            "x".repeat(96)
        );
        let result = run_with(
            &case,
            Paths {
                source: &source,
                output: &output,
                jar: Path::new("made.jar"),
            },
            &Integer::from(1_u64),
            &java(&scratch.0, &script),
            &mut Vec::new(),
            Limits { log, ..LIMITS },
            None,
        );
        if let Some(name) = refusal {
            assert_eq!(
                result.unwrap_err().to_string(),
                format!("{name} is larger than {log} bytes")
            );
        } else {
            result.unwrap();
        }
        assert_eq!(output.join("bounded/sany.log").is_file(), kept);
        assert_eq!(output.join("bounded/tlc.log").is_file(), kept);
    }
}

#[test]
fn a_mutation_writes_only_the_inode_created_for_the_copy() {
    for replaced in [false, true] {
        let scratch = Scratch::new("tlc-copy-identity");
        let target = scratch.0.join("model.tla");
        let moved = scratch.0.join("original.tla");
        let mut copy = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&target)
            .unwrap();
        copy.write_all(b"initial contents").unwrap();
        let original = copy.metadata().unwrap().ino();
        if replaced {
            fs::rename(&target, &moved).unwrap();
            new_file(&target, b"second file").unwrap();
        }
        let result = rewrite_copy(&target, &copy, b"edited");
        if replaced {
            assert!(
                matches!(result, Err(RunFailure::Invalid(ref text)) if text.ends_with("is not the copied mutation target"))
            );
            assert_eq!(fs::read(&target).unwrap(), b"second file");
            assert_eq!(fs::read(&moved).unwrap(), b"initial contents");
            assert_eq!(fs::metadata(&moved).unwrap().ino(), original);
        } else {
            result.unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"edited");
            assert_eq!(fs::metadata(&target).unwrap().ino(), original);
        }
    }
}

#[test]
fn a_mutation_does_not_wait_for_a_fifo_at_the_target_name() {
    let scratch = Scratch::new("tlc-copy-fifo");
    let target = scratch.0.join("target.tla");
    let original = scratch.0.join("original.tla");
    let mut copy = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&original)
        .unwrap();
    copy.write_all(b"initial contents").unwrap();
    crate::red_green::evidence::tests::mkfifo(&target);
    let named = target.clone();
    let (send, receive) = mpsc::sync_channel(1);
    let worker = thread::spawn(move || send.send(rewrite_copy(&named, &copy, b"edited")));
    let result = receive.recv_timeout(Duration::from_secs(5));
    if matches!(result, Err(mpsc::RecvTimeoutError::Timeout)) {
        let _reader = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&target)
            .unwrap();
        let _ = receive.recv_timeout(Duration::from_secs(5));
    }
    assert!(
        matches!(result, Ok(Err(RunFailure::IoAt { path, error })) if path == target && error.raw_os_error() == Some(libc::ENXIO))
    );
    worker.join().unwrap().unwrap();
    assert_eq!(fs::read(original).unwrap(), b"initial contents");
}

#[test]
fn a_changed_case_is_validated_before_creating_evidence() {
    let scratch = Scratch::new("tlc-unchecked-case");
    let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[])
        .checked()
        .unwrap();
    for bad in [false, true] {
        let output = scratch.0.join(if bad { "bad" } else { "control" });
        directory(&output);
        let mut case = case.clone();
        case.liveness = true;
        if bad {
            case.ends.push("Done".to_owned());
        }
        let error = run_case(
            &case,
            &scratch.0,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &Vec::new(),
            &mut Vec::new(),
        )
        .unwrap_err();
        if bad {
            assert_eq!(error.class(), "ValueError");
            assert_eq!(
                error.to_string(),
                "bounded: ends names a last step, and a temporal counterexample is a lasso"
            );
        }
        assert_eq!(output.join("bounded").is_dir(), !bad);
    }
}

#[test]
fn the_retained_tlc_log_decides_the_verdict_and_digest() {
    for replaced in [false, true] {
        let scratch = Scratch::new("tlc-retained-log");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("kept", "M.cfg", "M", "M.tla", &[]);
        let content = super::super::COMPLETED;
        let replace = if replaced {
            " && /usr/bin/mv tlc.log original.log && /usr/bin/cp original.log tlc.log"
        } else {
            ""
        };
        let script = format!(
            "#!/bin/sh\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{content}'{replace};; *) exit 98;; esac\n"
        );
        let mut written = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &java(&scratch.0, &script),
            &mut written,
        );
        let path = output.join("kept/tlc.log");
        let kept = format!("{content}\n");
        assert_eq!(fs::read(&path).unwrap(), kept.as_bytes());
        if replaced {
            assert_eq!(
                fs::read(output.join("kept/original.log")).unwrap(),
                kept.as_bytes()
            );
            let expected = format!("{} is not the created TLC log", path.display());
            assert!(
                matches!(&result, Err(RunFailure::Invalid(reason)) if *reason == expected),
                "{result:?}"
            );
            assert_eq!(written, b"RUN  kept\n");
        } else {
            let result = result.unwrap();
            let logs = object_of(result.get("logs").unwrap());
            assert_eq!(
                logs.get("tlc.log"),
                Some(&string(python::hexdigest(kept.as_bytes())))
            );
            assert!(String::from_utf8(written).unwrap().contains("PASS kept ("));
        }
    }
}

#[test]
fn a_traced_tlc_stop_is_not_a_terminal_status() {
    use std::os::unix::process::CommandExt;

    let mut command = std::process::Command::new("/usr/bin/sleep");
    command.arg("30").env_clear();
    // SAFETY: try_trace_me must use only async-signal-safe operations between fork and exec, including on error paths.
    unsafe { command.pre_exec(crate::restart::try_trace_me) };
    let mut child = command.spawn().unwrap();
    let pin = crate::process_support::Pinned::child(&child);
    let pid = pin.pid;
    let id = child.id();
    process::polled(Duration::from_secs(5), process::POLL, &|| false, || {
        // SAFETY: info provides writable storage for the signal record throughout the waitid call.
        let (found, code) = unsafe {
            let mut info = std::mem::zeroed::<libc::siginfo_t>();
            let found = libc::waitid(
                libc::P_PID,
                id,
                &mut info,
                libc::WSTOPPED | libc::WNOWAIT | libc::WNOHANG,
            );
            (found, info.si_code)
        };
        if found == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok((code == libc::CLD_TRAPPED).then_some(()))
    })
    .unwrap()
    .expect("exec traps the stand-in before the Java wait");

    let job = Java {
        args: &[],
        directory: None,
        environ: &Vec::new(),
        limit: Duration::from_millis(250),
        interrupt: None,
        expiry: "TLC deadline",
    };
    let result = job.supervise(&mut child, || Ok(()));
    let reaped = pin.reaped();
    if !reaped {
        pin.signal(libc::SIGKILL).unwrap();
        process::polled(Duration::from_secs(5), process::POLL, &|| false, || {
            let mut status = 0;
            // SAFETY: status is live writable storage for the wait status.
            let found = unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) };
            if found < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(
                (found == pid && (libc::WIFEXITED(status) || libc::WIFSIGNALED(status)))
                    .then_some(()),
            )
        })
        .unwrap()
        .expect("the test reaps its stand-in during cleanup");
    }
    pin.released();
    assert!(
        matches!(&result, Err(RunFailure::Limit(reason)) if reason == "TLC deadline"),
        "{result:?}"
    );
    assert!(reaped, "the Java wait reaps the stopped child");
}

#[test]
fn exclusive_log_creation_keeps_a_regular_placeholder() {
    for occupied in [None, Some("sany.log"), Some("tlc.log")] {
        let scratch = Scratch::new("tlc-occupied-log");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("kept", "M.cfg", "M", "M.tla", &[]);
        let standin = format!(
            "#!/bin/sh\ncase $5 in tla2sany.SANY) {} printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}';; *) exit 98;; esac\n",
            occupied.map_or(String::new(), |file| format!("printf old > {file};")),
            super::super::COMPLETED
        );
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &java(&scratch.0, &standin),
            &mut Vec::new(),
        );
        if let Some(file) = occupied {
            let path = output.join("kept").join(file);
            assert!(
                matches!(result, Err(RunFailure::IoAt { path: failed, error }) if failed == path && error.kind() == io::ErrorKind::AlreadyExists)
            );
            assert_eq!(fs::read(path).unwrap(), b"old");
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn the_post_start_cutoff_accepts_only_timely_observations() {
    let start = Instant::now();
    let limit = Duration::from_secs(1);
    let job = Java {
        args: &[],
        directory: None,
        environ: &Vec::new(),
        limit,
        interrupt: None,
        expiry: "deadline",
    };
    assert!(job.completed_by(start, start + limit).is_ok());
    assert!(
        matches!(job.completed_by(start, start + limit + Duration::from_nanos(1)), Err(RunFailure::Limit(text)) if text == "deadline")
    );
}

#[test]
fn replay_masks_only_a_valid_seconds_token_and_preserves_line_endings() {
    assert_eq!(
        printed_line("PASS case (0.01s)\n"),
        printed_line("PASS case (12.3s)\n")
    );
    for changed in [
        "PASS case (0.01s)",
        "PASS case (0.01s)\r\n",
        "PASS case (0.111s)\n",
    ] {
        assert_eq!(printed_line(changed), changed);
        assert_ne!(printed_line(changed), printed_line("PASS case (0.01s)\n"));
    }
}

#[test]
#[should_panic(expected = "PASS case: literal PASS duration placeholder")]
fn replay_refuses_a_literal_duration_placeholder() {
    printed_line("PASS case (<seconds>s)\n");
}

#[test]
fn a_non_leaf_recorded_name_refuses_the_entire_file_map() {
    let scratch = Scratch::new("tlc-plant-name");
    let source = scratch.0.join("source");
    directory(&source);
    for bad in [scratch.0.join("outside").to_str().unwrap(), "../outside"] {
        let mut files = Object::new();
        files.insert("valid.tla", string("would be written"));
        files.insert(bad, string("outside"));
        assert!(std::panic::catch_unwind(|| plant_sources(&source, &files)).is_err());
        assert!(!source.join("valid.tla").exists());
        assert!(!scratch.0.join("outside").exists());
    }
    let mut valid = Object::new();
    valid.insert("valid.tla", string("would be written"));
    plant_sources(&source, &valid);
    assert_eq!(
        fs::read(source.join("valid.tla")).unwrap(),
        b"would be written"
    );
}

#[test]
fn the_writer_reports_a_close_error_after_writing_the_bytes() {
    let scratch = Scratch::new("tlc-close");
    let path = scratch.0.join("witness");
    assert!(matches!(write_with_close(&path, b"kept", |file| {
        close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    }), Err(RunFailure::IoAt { path: failed, error }) if failed == path && error.raw_os_error() == Some(libc::EIO)));
    assert_eq!(fs::read(&path).unwrap(), b"kept");
}

#[test]
fn an_overflowing_capture_does_not_wait_for_java_to_exit() {
    let scratch = Scratch::new("tlc-pipe-overrun");
    let env = java(
        &scratch.0,
        "#!/bin/sh\nprintf 'abcde'; exec /usr/bin/sleep 5\n",
    );
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_secs(10),
        interrupt: None,
        expiry: "deadline",
    };
    let began = Instant::now();
    let error = job.captured(4, "made output").unwrap_err();
    assert_eq!(error.to_string(), "made output is larger than 4 bytes");
    assert!(began.elapsed() < Duration::from_secs(4));
}
