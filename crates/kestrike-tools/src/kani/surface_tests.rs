use std::ffi::OsString;
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use super::surface::{ended, exited, listed};
use super::{COMPILED, GIT_SECONDS, MANIFESTS, compiled_sources};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::refusal::{Code, Error};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;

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
    let extra = ["crates/more", "tool.sh"];
    let sources = compiled_sources(&top, &environ, &extra).expect("the stand-in lists");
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
    let roots: Vec<String> = COMPILED
        .iter()
        .chain(&extra)
        .map(|root| format!("{top}/{root}\n"))
        .collect();
    assert_eq!(
        argv,
        format!("-C\n{top}\nls-files\n-z\n--\n{}", roots.concat())
    );
}

#[test]
fn a_relative_top_names_one_directory_for_the_start_and_the_packages() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, r#"printf '%s\n' "$@" > "${0%/*}/../argv""#);
    let sources =
        compiled_sources(Path::new("rel/top"), &environ, &[]).expect("the stand-in lists");
    assert_eq!(sources, MANIFESTS.map(PathBuf::from).to_vec());
    let argv = fs::read_to_string(scratch.0.join("argv")).expect("the stand-in wrote its argv");
    let top = std::env::current_dir()
        .expect("the working directory is read")
        .join("rel/top");
    let top = top.to_str().expect("a UTF-8 working directory");
    let roots = COMPILED.map(|root| format!("{top}/{root}"));
    assert_eq!(
        argv,
        format!("-C\n{top}\nls-files\n-z\n--\n{}\n{}\n", roots[0], roots[1])
    );
}

#[test]
fn a_relative_top_lists_what_its_absolute_spelling_lists() {
    let scratch = Scratch::new("surface");
    let top = scratch.0.join("top");
    for package in COMPILED {
        fs::create_dir_all(top.join(package).join("src")).expect("the package is made");
        fs::write(top.join(package).join("src/lib.rs"), "\n").expect("the source is written");
    }
    let environ: Environ = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let git = |args: &[&str]| {
        let status = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(&top)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CEILING_DIRECTORIES", &scratch.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git starts");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "--", "crates"]);
    let here = std::env::current_dir().expect("the working directory is read");
    let mut relative = PathBuf::new();
    for _ in here.components().skip(1) {
        relative.push("..");
    }
    relative.push(top.strip_prefix("/").expect("an absolute scratch path"));
    let absolute = compiled_sources(&top, &environ, &[]).expect("the absolute top lists");
    let named = compiled_sources(&relative, &environ, &[]).expect("the relative top lists");
    assert_eq!(named, absolute);
    for package in COMPILED {
        let source = Path::new(package).join("src/lib.rs");
        assert!(named.contains(&source), "{}", source.display());
    }
}

#[test]
fn a_git_that_exits_other_than_zero_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, "echo ' fatal: not a repository ' >&2\nexit 3");
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ, &[]));
    assert_eq!(code, Code::ToolFailure);
    assert_eq!(
        reason,
        "git ls-files cannot list the compiled packages: git exited 3: fatal: not a repository"
    );
}

/// The stand-in writes its process id ahead of the sleep, so the case reads which child the capture
/// had to end.
#[test]
fn a_git_past_its_bound_is_killed_and_refused() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(
        &scratch,
        r#"echo $$ > "${0%/*}/../pid"
exec /usr/bin/sleep 30"#,
    );
    let started = Instant::now();
    let ended = listed(
        Path::new(&scratch.0),
        &environ,
        &[],
        Duration::from_secs(1),
        &Interrupt::new(),
    );
    assert_eq!(
        ended,
        Err("git ls-files did not end within 1 seconds".to_owned())
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    if let Ok(pid) = fs::read_to_string(scratch.0.join("pid")) {
        assert!(
            !Path::new("/proc").join(pid.trim()).exists(),
            "the stand-in {pid} is reaped"
        );
    }
}

#[test]
fn a_recorded_signal_ends_the_listing_with_its_number() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, "exec /usr/bin/sleep 30");
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let started = Instant::now();
    let ended = listed(
        Path::new(&scratch.0),
        &environ,
        &[],
        Duration::from_secs(30),
        &interrupt,
    );
    assert_eq!(ended, Err("signal 15 interrupted it".to_owned()));
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_git_killed_by_a_signal_is_named_by_its_number() {
    let output = Output {
        status: ExitStatus::from_raw(libc::SIGKILL),
        stdout: b"crates/kestrike/src/lib.rs\0".to_vec(),
        stderr: b" killed \n".to_vec(),
    };
    assert_eq!(
        exited(output),
        Err("git died with signal 9: killed".to_owned())
    );
}

#[test]
fn a_child_the_capture_left_running_is_killed_and_reaped() {
    let child = Command::new("/usr/bin/sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the sleeper starts");
    let proc = Path::new("/proc").join(child.id().to_string());
    assert!(proc.exists(), "the sleeper runs");
    assert_eq!(
        ended(child, "its capture failed".to_owned()),
        "its capture failed"
    );
    assert!(!proc.exists(), "the sleeper is reaped");
}

#[test]
fn a_git_that_cannot_start_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = vec![(OsString::from("PATH"), scratch.0.clone().into_os_string())];
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ, &[]));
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
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ, &[]));
    assert_eq!(code, Code::ToolFailure);
    assert!(
        reason.starts_with("git ls-files lists a compiled path that is not UTF-8: "),
        "{reason}"
    );
}
