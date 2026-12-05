use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::{build, named};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::heap::limited;
use crate::json::{self, Value};
use crate::measurement_frame::test_support::shell_word;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::test_run::{Host, Request, Run, Stop};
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
    let fitting = limited(limit, || named(&small));
    let refused = limited(limit, || named(&padded));
    let whole = named(&padded);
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
        uname: Text::from("uname"),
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
