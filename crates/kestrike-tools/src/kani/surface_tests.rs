use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::surface::listed;
use super::{COMPILED, GIT_SECONDS, MANIFESTS, compiled_sources};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::refusal::{Code, Error};
use crate::paths::tests::Scratch;

/// The returned `PATH` confines command lookup to the case's stand-in directory.
fn stand_in(scratch: &Scratch, body: &str) -> Environ {
    let directory = scratch.0.join("bin");
    fs::create_dir(&directory).expect("the directory is made");
    script(&directory.join("git"), &format!("#!/bin/sh\n{body}\n"));
    vec![(OsString::from("PATH"), directory.into_os_string())]
}

fn refused(result: Result<Vec<PathBuf>, Error>) -> (Code, String) {
    match result {
        Err(Error::Refusal(refusal)) => (refusal.code(), refusal.reason().to_owned()),
        other => panic!("{other:?} is no refusal"),
    }
}

#[test]
fn the_bound_on_the_listing_is_sixty_seconds() {
    assert_eq!(GIT_SECONDS, 60);
}

/// The paths `a/b` and `a-b/c` tell an order by components from an order by bytes.
#[test]
fn the_listing_starts_git_on_the_two_packages_and_sorts_what_it_lists() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(
        &scratch,
        r#"printf '%s\n' "$@" > "${0%/*}/../argv"
printf 'crates/spdk-sys/a-b/c\0crates/kestrike/src/z.rs\0crates/spdk-sys/a/b\0crates/kestrike/Cargo.toml\0'"#,
    );
    let top = scratch.0.join("top");
    let sources = compiled_sources(&top, &environ).expect("the stand-in lists");
    let mut wanted: Vec<PathBuf> = MANIFESTS.iter().map(PathBuf::from).collect();
    wanted.extend(
        [
            "crates/kestrike/Cargo.toml",
            "crates/kestrike/src/z.rs",
            "crates/spdk-sys/a/b",
            "crates/spdk-sys/a-b/c",
        ]
        .map(PathBuf::from),
    );
    assert_eq!(sources, wanted);
    let argv = fs::read_to_string(scratch.0.join("argv")).expect("the stand-in wrote its argv");
    let top = top.to_str().expect("a UTF-8 scratch path");
    let roots = COMPILED.map(|root| format!("{top}/{root}"));
    assert_eq!(
        argv,
        format!("-C\n{top}\nls-files\n-z\n--\n{}\n{}\n", roots[0], roots[1])
    );
}

#[test]
fn a_git_that_exits_other_than_zero_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, "echo ' fatal: not a repository ' >&2\nexit 3");
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ));
    assert_eq!(code, Code::ToolFailure);
    assert_eq!(
        reason,
        "git ls-files cannot list the compiled packages: git exited 3: fatal: not a repository"
    );
}

#[test]
fn a_git_past_its_bound_is_killed_and_refused() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, "exec /usr/bin/sleep 30");
    let started = Instant::now();
    let ended = listed(Path::new(&scratch.0), &environ, Duration::from_millis(200));
    assert_eq!(
        ended,
        Err("git ls-files did not end within 0.2 seconds".to_owned())
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_git_that_cannot_start_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = vec![(OsString::from("PATH"), scratch.0.clone().into_os_string())];
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ));
    assert_eq!(code, Code::ToolFailure);
    assert!(
        reason.starts_with("git ls-files cannot list the compiled packages: git cannot start: "),
        "{reason}"
    );
}

#[test]
fn a_listing_that_is_no_utf8_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, r"printf 'crates/kestrike/\377.rs\0'");
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ));
    assert_eq!(code, Code::ToolFailure);
    assert!(
        reason.starts_with("git ls-files lists a compiled path that is not UTF-8: "),
        "{reason}"
    );
}
