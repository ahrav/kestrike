use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::{build, command, named, unchanged};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::heap::limited;
use crate::json::{self, Value};
use crate::measurement_frame::test_support::shell_word;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::test_run::{Host, Reproduction, Request, Run, Stop};
use crate::text::Text;

fn artifact(executable: &str) -> String {
    let quoted = json::text(&Value::String(Text::from(executable)));
    format!(
        r#"{{"reason": "compiler-artifact", "executable": {quoted}, "profile": {{"test": true}}, "target": {{"kind": ["lib"]}}}}"#
    )
}

fn long_line() -> String {
    format!("{{\"pad\": [{}]}}", vec!["0"; 100_000].join(","))
}

const UNFIT: &str = "build: line 3 of build.stdout does not fit in memory";

#[test]
fn a_build_line_that_finds_no_room_is_a_fault_and_a_line_that_is_no_json_is_skipped() {
    let (artifact, long) = (artifact("/t/lib"), long_line());
    let limit = 1 << 20;
    assert!(long.len() < limit, "the line itself fits");
    let small = Text::from(format!("no JSON\n{artifact}\n"));
    let padded = Text::from(format!("no JSON\n{artifact}\n{long}\n"));
    let fitting = limited(limit, || named(&small, &lib(), false, None));
    let refused = limited(limit, || named(&padded, &lib(), false, None));
    let whole = named(&padded, &lib(), false, None);
    let executables = Ok(vec![Value::String(Text::from("/t/lib"))]);
    assert_eq!(fitting, executables);
    assert_eq!(refused, Err(Stop::Fault(Text::from(UNFIT))));
    assert_eq!(whole, executables);
}

/// `opened` returns a run under `scratch` with a Cargo stand-in that prints `output` and exits 0.
/// `opened` passes `environ` to `Run::new`. When the caller sets `PATH` to an empty directory,
/// the probe lookups of `open` fail.
fn opened<'a>(
    scratch: &Path,
    name: &str,
    output: &str,
    interrupt: &'a Interrupt,
    environ: &'a Environ,
) -> Run<'a> {
    let printed = scratch.join(format!("{name}.out"));
    if let Err(error) = crate::fixtures::fits(output.len()) {
        panic!(
            "{}: an output of {} bytes needs a higher soft file size limit: {error}",
            printed.display(),
            output.len()
        );
    }
    fs::write(&printed, output).expect("the stand-in's output is written");
    let cargo = scratch.join(format!("{name}-cargo"));
    script(
        &cargo,
        &format!("#!/bin/sh\nexec /bin/cat {}\n", shell_word(&printed)),
    );
    let request = Request {
        test: Text::from("a::b"),
        package: Text::from("p"),
        cargo: cargo.into_os_string(),
        artifacts: scratch.join("artifacts"),
        run_id: Some(Text::from(name)),
        lane: "lane".to_owned(),
    };
    let mut run = Run::new(request, interrupt, environ);
    let host = Host {
        kernel: Text::from("kernel"),
        architecture: Text::from("architecture"),
        processors: Some(2),
        cpu: Text::from("cpu"),
    };
    run.open(&Text::from("fallback"), host)
        .expect("the run opens");
    run
}

fn saved(run: &Run<'_>) -> Vec<u8> {
    let dir = run.dir().expect("an opened run has its directory");
    fs::read(dir.join("artifact.json")).expect("the record reads")
}

/// The limit admits the block of 1 MiB through which `build` digests the executable.
#[test]
fn a_build_whose_line_finds_no_room_returns_the_fault_with_the_record_unsaved() {
    let scratch = Scratch::new("test-run-build-unfit");
    let empty = scratch.0.join("empty");
    fs::create_dir(&empty).expect("the directory is made");
    let environ: Environ = vec![(OsString::from("PATH"), empty.into_os_string())];
    let interrupt = Interrupt::new();
    let executable = scratch.0.join("lib-test");
    fs::write(&executable, b"test executable").expect("the executable is written");
    let artifact = artifact(executable.to_str().expect("a scratch path is UTF-8"));
    let small = format!("no JSON\n{artifact}\n");
    let padded = format!("no JSON\n{artifact}\n{}\n", long_line());
    let mut fitting = opened(&scratch.0, "small", &small, &interrupt, &environ);
    let mut refusing = opened(&scratch.0, "padded", &padded, &interrupt, &environ);
    let limit = 3 << 19;
    let (unbuilt, before) = (saved(&fitting), saved(&refusing));
    let built = limited(limit, || build(&mut fitting));
    let refused = limited(limit, || build(&mut refusing));
    let after = saved(&refusing);
    let entry = refusing.record().get("build").cloned();
    let unnamed = refusing.record().get("executable").is_none();
    let whole = build(&mut refusing);
    assert_eq!(built, Ok(PathBuf::from(&executable)));
    assert!(fitting.record().get("executable").is_some());
    assert_ne!(
        saved(&fitting),
        unbuilt,
        "the build of the small output saves"
    );
    assert_eq!(refused, Err(Stop::Fault(Text::from(UNFIT))));
    let Some(Value::Object(entry)) = entry else {
        panic!("the record holds the build: {entry:?}");
    };
    assert_eq!(entry.get("exit"), Some(&Value::Integer(0_u64.into())));
    assert!(matches!(entry.get("command"), Some(Value::Array(words)) if words.len() == 7));
    assert!(unnamed, "the record names no executable");
    assert_eq!(after, before, "the refused build saves nothing");
    assert_eq!(whole, Ok(executable));
    assert_ne!(
        saved(&refusing),
        before,
        "the build with the limit lifted saves"
    );
}

fn lib() -> Text {
    Text::from("lib")
}

fn reproducing<'a>(
    target: Text,
    release: bool,
    interrupt: &'a Interrupt,
    environ: &'a Environ,
) -> Run<'a> {
    let request = Request {
        test: Text::from("a::b"),
        package: Text::from("p"),
        cargo: OsString::from("/c/cargo"),
        artifacts: PathBuf::from("/nonexistent"),
        run_id: None,
        lane: "lane".to_owned(),
    };
    let reproduction = Reproduction {
        target,
        attempts: 1u64.into(),
        watchdog: 30.0,
        release,
    };
    Run::reproducing(request, reproduction, interrupt, environ)
}

fn words(argv: &[OsString]) -> Vec<&str> {
    argv.iter()
        .map(|word| word.to_str().expect("a word is UTF-8"))
        .collect()
}

#[test]
fn the_command_selects_the_target_and_then_the_profile() {
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let head = ["/c/cargo", "test", "-p", "p"];
    let tail = ["--no-run", "--message-format=json"];
    let lane = Run::new(
        reproducing(lib(), false, &interrupt, &environ)
            .request()
            .clone(),
        &interrupt,
        &environ,
    );
    for (run, middle) in [
        (lane, &["--lib"][..]),
        (reproducing(lib(), false, &interrupt, &environ), &["--lib"]),
        (
            reproducing(lib(), true, &interrupt, &environ),
            &["--lib", "--release"],
        ),
        (
            reproducing(Text::from("store_history"), false, &interrupt, &environ),
            &["--test", "store_history"],
        ),
        (
            reproducing(Text::from("store_history"), true, &interrupt, &environ),
            &["--test", "store_history", "--release"],
        ),
    ] {
        let argv = command(&run).expect("the names encode");
        let wanted: Vec<&str> = [&head[..], middle, &tail].concat();
        assert_eq!(words(&argv), wanted);
    }
}

/// U+D800 is a surrogate outside the range U+DC80 to U+DCFF that encodes one byte each.
#[test]
fn a_target_name_that_holds_a_surrogate_is_a_fault() {
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let target = Text::from_code_points([0x61, 0xd800]).expect("a surrogate is a code point");
    let run = reproducing(target, false, &interrupt, &environ);
    let escaped = Text::from_code_points([0x61, 0xdc80]).expect("a surrogate is a code point");
    let encoded = reproducing(escaped, false, &interrupt, &environ);
    assert_eq!(
        command(&run),
        Err(Stop::Fault(Text::from(
            "build: the target name holds a surrogate"
        )))
    );
    assert_eq!(
        command(&encoded).map(|argv| argv[5].as_encoded_bytes().to_vec()),
        Ok(b"a\x80".to_vec())
    );
}

fn line(name: &str, kind: &str) -> String {
    format!(
        r#"{{"reason": "compiler-artifact", "executable": "/t/{name}", "profile": {{"test": true}}, "target": {{"name": {name:?}, "kind": {kind}}}}}"#
    )
}

/// For a target other than `lib`, a line counts where `target.name` equals the target and
/// `target.kind` holds `test` as Python's `in` reads a list, a text and an object. A kind of another
/// type is a fault on a line whose name matches, since `named` checks `target.name` before it reads
/// `target.kind`.
#[test]
fn an_integration_target_counts_by_its_name_and_the_kind_test() {
    let target = Text::from("store_history");
    let counted = |kind: &str| {
        named(
            &Text::from(line("store_history", kind)),
            &target,
            false,
            None,
        )
    };
    let one = Ok(vec![Value::String(Text::from("/t/store_history"))]);
    assert_eq!(counted(r#"["test"]"#), one);
    assert_eq!(counted(r#""integration-test""#), one);
    assert_eq!(counted(r#"{"test": 0}"#), one);
    for kind in [r#"["lib"]"#, r#"["bench", "tests"]"#, "[]", r#""lib""#] {
        assert_eq!(counted(kind), Ok(vec![]), "{kind}");
    }
    assert_eq!(
        counted("5"),
        Err(Stop::Fault(Text::from(
            "build: line 1 of build.stdout names a kind that is no list, text or object"
        )))
    );
    for near in [
        "store",
        "store_history_2",
        "a_store_history",
        "store-history",
        "Store_History",
    ] {
        let missed = named(&Text::from(line(near, r#"["test"]"#)), &target, false, None);
        assert_eq!(missed, Ok(vec![]), "{near}");
    }
    let other = |kind: &str| named(&Text::from(line("other_suite", kind)), &target, false, None);
    assert_eq!(other(r#"["test"]"#), Ok(vec![]));
    assert_eq!(other("5"), Ok(vec![]));
    let numbered = Text::from(
        line("store_history", r#"["test"]"#).replace(r#""name": "store_history""#, r#""name": 1"#),
    );
    assert_eq!(named(&numbered, &target, false, None), Ok(vec![]));
}

#[test]
fn the_library_target_counts_by_the_kind_alone() {
    let counted =
        |name: &str, kind: &str| named(&Text::from(line(name, kind)), &lib(), false, None);
    assert_eq!(
        counted("kestrike", r#"["lib"]"#),
        Ok(vec![Value::String(Text::from("/t/kestrike"))])
    );
    assert_eq!(counted("lib", r#"["test"]"#), Ok(vec![]));
    assert!(counted("other", "5").is_err(), "the kind is read for lib");
}

#[test]
fn an_integration_target_line_with_no_kind_does_not_count() {
    let unkinded = r#"{"reason": "compiler-artifact", "executable": "/t/store_history", "profile": {"test": true}, "target": {"name": "store_history"}}"#;
    assert_eq!(
        named(
            &Text::from(unkinded),
            &Text::from("store_history"),
            false,
            None
        ),
        Ok(vec![])
    );
}

/// `command` encodes the package name before the target name, so a run with U+D800 in both names
/// gives the package's fault.
#[test]
fn a_package_name_that_holds_a_surrogate_is_a_fault_ahead_of_the_target() {
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let surrogate = Text::from_code_points([0x61, 0xd800]).expect("a surrogate is a code point");
    for target in [lib(), surrogate.clone()] {
        let request = Request {
            test: Text::from("a::b"),
            package: surrogate.clone(),
            cargo: OsString::from("/c/cargo"),
            artifacts: PathBuf::from("/nonexistent"),
            run_id: None,
            lane: "lane".to_owned(),
        };
        let reproduction = Reproduction {
            target,
            attempts: 1u64.into(),
            watchdog: 30.0,
            release: false,
        };
        let run = Run::reproducing(request, reproduction, &interrupt, &environ);
        assert_eq!(
            command(&run),
            Err(Stop::Fault(Text::from(
                "build: the package name holds a surrogate"
            )))
        );
    }
}

#[test]
fn the_recorded_command_holds_the_names_texts_where_their_bytes_spell_a_utf_8_sequence() {
    let scratch = Scratch::new("test-run-build-command");
    let empty = scratch.0.join("empty");
    fs::create_dir(&empty).expect("the directory is made");
    let environ: Environ = vec![(OsString::from("PATH"), empty.into_os_string())];
    let interrupt = Interrupt::new();
    let cargo = scratch.0.join("cargo");
    script(&cargo, "#!/bin/sh\nexit 0\n");
    let name = Text::from_code_points([0xdcc3, 0xdca9]).expect("surrogates are code points");
    let request = Request {
        test: Text::from("a::b"),
        package: name.clone(),
        cargo: cargo.into_os_string(),
        artifacts: scratch.0.join("artifacts"),
        run_id: Some(Text::from("command")),
        lane: "lane".to_owned(),
    };
    let reproduction = Reproduction {
        target: name.clone(),
        attempts: 1u64.into(),
        watchdog: 30.0,
        release: false,
    };
    let mut run = Run::reproducing(request, reproduction, &interrupt, &environ);
    let host = Host {
        kernel: Text::from("kernel"),
        architecture: Text::from("architecture"),
        processors: Some(2),
        cpu: Text::from("cpu"),
    };
    run.open(&Text::from("fallback"), host)
        .expect("the run opens");
    let argv = command(&run).expect("the names encode");
    assert_eq!(argv[3].as_encoded_bytes(), b"\xc3\xa9");
    assert_eq!(argv[5].as_encoded_bytes(), b"\xc3\xa9");
    assert!(matches!(
        build(&mut run),
        Err(Stop::Refused { code: 2, .. })
    ));
    let Some(Value::Object(entry)) = run.record().get("build") else {
        panic!("the record holds the build");
    };
    let Some(Value::Array(words)) = entry.get("command") else {
        panic!("the build holds its command");
    };
    assert_eq!(words[3], Value::String(name.clone()));
    assert_eq!(words[5], Value::String(name));
    assert_eq!(words.len(), 8);
}

/// A line of a build over the workspace's packages: the test executable of the target `name` of
/// the kind `kind`, of the package that Cargo names `package`, or of no stated package, at a
/// path that names the package's directory, or `none`, ahead of the target.
fn member(package: Option<&str>, name: &str, kind: &str) -> String {
    let stated = package.map_or_else(String::new, |id| format!(r#""package_id": {id:?}, "#));
    let directory = package.and_then(|id| id.split('#').next()?.rsplit('/').next());
    let directory = directory.unwrap_or("none");
    let rest = line(name, kind);
    let rest = rest.strip_prefix('{').expect("a line is an object");
    format!("{{{stated}{rest}").replace("/t/", &format!("/t/{directory}-"))
}

/// In a build over the workspace's packages, the target's executable is the one whose line names
/// the run's package by its identity: a sibling's library that the build names first is passed
/// over, and so is a line that states no package. Two lines of the package's own target name two
/// executables, which `build` refuses, and a build that names the sibling's alone names none.
#[test]
fn a_workspace_build_names_the_executable_of_the_run_s_package_alone() {
    let (own, sibling) = (
        "path+file:///w/crates/p#0.0.0",
        "path+file:///w/crates/q#0.0.0",
    );
    let id = Text::from(own);
    let library = r#"["lib"]"#;
    let lines = |members: &[Option<&str>], name: &str, kind: &str| {
        let lines = members.iter().map(|package| member(*package, name, kind));
        Text::from(lines.collect::<Vec<_>>().join("\n"))
    };
    let taken = |output: &Text, target: &str| named(output, &Text::from(target), false, Some(&id));
    let both = lines(&[Some(sibling), None, Some(own)], "p", library);
    let executable = |name: &str| Value::String(Text::from(name));
    assert_eq!(taken(&both, "lib"), Ok(vec![executable("/t/p-p")]));
    assert_eq!(
        named(&both, &lib(), false, None).map(|executables| executables.len()),
        Ok(3),
        "a build of the one package counts each line of the kind"
    );
    let twice = lines(&[Some(own), Some(sibling), Some(own)], "p", library);
    assert_eq!(
        taken(&twice, "lib"),
        Ok(vec![executable("/t/p-p"), executable("/t/p-p")])
    );
    let elsewhere = lines(&[Some(sibling), None], "p", library);
    assert_eq!(taken(&elsewhere, "lib"), Ok(vec![]));
    let tests = lines(&[Some(sibling), Some(own)], "store_history", r#"["test"]"#);
    assert_eq!(
        taken(&tests, "store_history"),
        Ok(vec![executable("/t/p-store_history")])
    );
    let numbered = Text::from(member(Some(own), "p", library).replace(&format!("{own:?}"), "7"));
    assert_eq!(taken(&numbered, "lib"), Ok(vec![]));
}

/// A run of the workspace's selection names `--workspace` in the place of the package, ahead of
/// the target and the profile, and the same run without it names the package as before.
#[test]
fn the_command_of_a_workspace_run_names_the_workspace_and_no_package() {
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let tail = ["--no-run", "--message-format=json"];
    for (target, release, middle) in [
        (lib(), false, &["--lib"][..]),
        (lib(), true, &["--lib", "--release"]),
        (
            Text::from("store_history"),
            false,
            &["--test", "store_history"],
        ),
    ] {
        let run = reproducing(target.clone(), release, &interrupt, &environ).workspace();
        let argv = command(&run).expect("the names encode");
        let head = ["/c/cargo", "test", "--workspace"];
        assert_eq!(words(&argv), [&head[..], middle, &tail].concat());
        let run = reproducing(target, release, &interrupt, &environ);
        let argv = command(&run).expect("the names encode");
        let head = ["/c/cargo", "test", "-p", "p"];
        assert_eq!(words(&argv), [&head[..], middle, &tail].concat());
    }
}

/// A run of the workspace's selection whose package holds no identity, as one that `resolve` has
/// not read, is refused ahead of the build: no executable of a workspace's build is then shown
/// to be the package's own.
#[test]
fn a_workspace_run_with_no_identity_of_its_package_is_refused_ahead_of_the_build() {
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let mut run = reproducing(lib(), false, &interrupt, &environ).workspace();
    let refused = Stop::Refused {
        code: crate::test_run::REJECTED,
        reason: Text::from(
            "cargo metadata states no id of the package 'p', by which a build of the workspace's packages names its test executable",
        ),
    };
    assert_eq!(build(&mut run), Err(refused));
    assert!(run.record().get("build").is_none(), "no build is recorded");
}

#[test]
fn a_path_that_holds_no_regular_file_behind_the_build_is_refused_with_the_build_s_digest() {
    let scratch = Scratch::new("test-run-build-unchanged");
    let empty = scratch.0.join("empty");
    fs::create_dir(&empty).expect("the directory is made");
    let environ: Environ = vec![(OsString::from("PATH"), empty.into_os_string())];
    let interrupt = Interrupt::new();
    let executable = scratch.0.join("lib-test");
    fs::write(&executable, b"test executable").expect("the executable is written");
    let path = executable.to_str().expect("a scratch path is UTF-8");
    let output = format!("{}\n", artifact(path));
    let mut run = opened(&scratch.0, "gone", &output, &interrupt, &environ);
    let built = build(&mut run).expect("the build names the executable");
    assert_eq!(
        unchanged(&run, &built),
        Ok(()),
        "the bytes the build hashed"
    );
    fs::remove_file(&executable).expect("the executable is removed");
    fs::create_dir(&executable).expect("a directory takes its path");
    let refused = Stop::Refused {
        code: crate::test_run::REJECTED,
        reason: Text::from(format!(
            "another build wrote the test executable {path} during the run: its SHA-256 was \
             ff8715f0270731bbdb0bb3586a77d032f5e883b8909dcafbf3e8909cb8c71201 behind the build, and \
             no regular file stands at the path behind the last start"
        )),
    };
    assert_eq!(unchanged(&run, &built), Err(refused));
}
