//! The lane a row names: the `cargo test` command of its selection, the toolchain pin and its
//! probe, and the run of both in the copy, each as the leader of a session of its own under a
//! limit.
//!
//! Invariant: a command the judge starts is gone with its whole process group when its run
//! returns, whether it ended by itself, at its limit or at a signal to the judge.

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use super::command::Selection;
use super::copy::{TreeCopy, WORKFLOW};
use super::decide::{Capture, Ended, LIMIT, pinned};
use crate::environ::{Environ, get, set};
use crate::process::{self, GroupStop, GroupStopped, INTERRUPT, Leader, POLL};
use crate::test_run::start_leader;

/// The two profile values of the repository's test rule, which `workspace` of
/// `scripts/rust-lane.sh` exports for its suite.
pub(super) const PROFILE: [(&str, &str); 2] = [
    ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
    ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
];

/// The variables of a caller that change what Cargo builds, where it builds or what a run
/// prints, by the start of their names. `CARGO_BUILD_JOBS` stays: it changes a build's speed
/// alone.
const CLEARED_FAMILIES: [&str; 5] = [
    "CARGO_BUILD_",
    "CARGO_PROFILE_",
    "CARGO_TARGET_",
    "CARGO_TERM_",
    "RUST_TEST_",
];

/// The variables of a caller that name the compiler, its flags or the toolchain.
const CLEARED: [&str; 9] = [
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTC",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTC_WRAPPER",
    "RUSTDOC",
    "RUSTDOCFLAGS",
    "RUSTFLAGS",
    "RUSTUP_TOOLCHAIN",
];

/// The limit of the toolchain's probe.
const PROBE: Duration = Duration::from_secs(120);

/// Each grace of a group's stop and the bound of the reap behind it.
const GRACE: Duration = Duration::from_secs(10);

/// The status of a command that did not start, as a shell gives it.
const UNSTARTED: i32 = 127;

/// The names under which Cargo reads a configuration file in a `.cargo` directory and in its
/// home.
const CONFIGURATIONS: [&str; 2] = ["config", "config.toml"];

/// The command of a selection, which a receipt's `command` holds word for word:
/// `cargo test --locked -p kestrike --lib -- --exact` and the tests, with `--test` and the target
/// in the place of `--lib` for a target other than the library.
pub(super) fn command(selection: &Selection) -> Vec<String> {
    let target: &[&str] = match selection.library() {
        true => &["--lib"],
        false => &["--test", &selection.target],
    };
    let words = ["cargo", "test", "--locked", "-p", "kestrike"].iter();
    let words = words.chain(target).chain(&["--", "--exact"]);
    let words = words.map(|&word| word.to_owned());
    words.chain(selection.tests.iter().cloned()).collect()
}

/// `pin` is the one `STABLE` toolchain the workflow's text pins.
///
/// # Errors
///
/// The text holds no pin line or several.
pub(super) fn pin(workflow: &str) -> Result<String, String> {
    match crate::tools::mutants_diff::stables(workflow)[..] {
        [pin] => Ok(pin.to_owned()),
        _ => Err(format!("{WORKFLOW} pins no single STABLE toolchain")),
    }
}

/// `ended` starts `argv` in `cwd` as the leader of a new session with exactly `environ`, its
/// output in the files `out` and `err`, waits for the leader up to `limit` or a signal recorded
/// for the judge, stops the group the leader led and reaps the leader. A command that cannot
/// start ends as status 127 with the reason in `err`.
///
/// The wait and the stop follow `timed` of `crate::test_run`, which that module exports without a
/// limit alone. Two ends differ here: a signal recorded for the judge comes ahead of a failed
/// read of the leader's state, and a leader that outlives the stop is an error whatever was
/// recorded, since the copy cannot be removed under a command that still runs.
///
/// # Errors
///
/// A stream's file cannot be opened, SIGCHLD is ignored, the leader's state cannot be read, or
/// the stop fails or leaves the leader unreaped.
pub(super) fn ended(
    argv: &[OsString],
    cwd: &Path,
    [out, err]: [&Path; 2],
    environ: &Environ,
    limit: Duration,
) -> Result<Ended, String> {
    let program = argv.first().map(|program| program.to_string_lossy());
    let program = program.unwrap_or_default();
    let unstopped =
        |why: &dyn std::fmt::Display| format!("the group of {program} cannot be stopped: {why}");
    let started = start_leader(argv, out, err, Some(cwd), environ);
    let mut child = match started.map_err(|stop| stop.to_string())? {
        Ok(child) => child,
        Err(error) => {
            let reason = format!("{program} is not started: {error}\n");
            fs::write(err, reason).map_err(|error| format!("{}: {error}", err.display()))?;
            return Ok(Ended::Status(UNSTARTED));
        }
    };
    let signalled = || INTERRUPT.recorded().is_some();
    let mut waited = process::leader_left_within(child.id(), limit, POLL, &signalled);
    // The wait's last read can come ahead of the limit, so the limit counts as passed only where
    // a read behind the wait still finds the leader running.
    if matches!(waited, Ok(Leader::Running)) && !signalled() {
        waited = process::leader(child.id());
    }
    let stop = GroupStop::new(GRACE, None, Some(GRACE), POLL)
        .with_second_grace()
        .with_leader_kill();
    let status = match process::stop_group(&mut child, &stop) {
        Ok(GroupStopped::Reaped(status)) => process::exit_code(status),
        Ok(GroupStopped::Running) => return Err(unstopped(&"its leader outlived the stop")),
        Ok(GroupStopped::ReapedElsewhere) => {
            return Err(unstopped(&"another waiter reaped its leader"));
        }
        Err(error) => return Err(unstopped(&error)),
    };
    if let Some(signal) = INTERRUPT.recorded() {
        return Ok(Ended::Signal(signal));
    }
    let unread = |error| format!("the state of {program} cannot be read: {error}");
    Ok(match waited.map_err(unread)? {
        Leader::Running => Ended::Limit,
        _ if status < 0 => Ended::Status(128 - status),
        _ => Ended::Status(status),
    })
}

/// `lane_environ` is the environment of the probe and of the row's tests: the caller's without
/// the variables of [`CLEARED_FAMILIES`] and [`CLEARED`], so the build's flags come from the
/// copy's own files, and with the pinned toolchain, the two profile values, `build` as Cargo's
/// target directory and build directory alike, and Cargo's color off, so a `Running` line reads
/// as the decision takes it.
pub(super) fn lane_environ(caller: &Environ, pin: &str, build: &Path) -> Environ {
    let cleared = |name: &OsString| {
        let name = name.to_string_lossy();
        let kept = name == "CARGO_BUILD_JOBS";
        !kept
            && (CLEARED.contains(&&*name)
                || CLEARED_FAMILIES
                    .iter()
                    .any(|family| name.starts_with(family)))
    };
    let mut environ: Environ = caller
        .iter()
        .filter(|(name, _)| !cleared(name))
        .cloned()
        .collect();
    set(&mut environ, "RUSTUP_TOOLCHAIN", pin.into());
    for (name, value) in PROFILE {
        set(&mut environ, name, value.into());
    }
    for name in ["CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"] {
        set(&mut environ, name, build.into());
    }
    set(&mut environ, "CARGO_TERM_COLOR", "never".into());
    environ
}

/// `unconfigured` holds where Cargo, started in `tree` under `environ`, reads no configuration
/// file but the copy's `.cargo/config.toml`: the copy holds no `.cargo/config`, which Cargo
/// reads in the place of that file, and no entry `config` or `config.toml` stands in the Cargo
/// home, which is `CARGO_HOME` read from `tree` or else `.cargo` of `HOME`, or in the `.cargo`
/// directory of a directory above `tree`. Cargo merges each such file into the build's
/// configuration, and a receipt binds the copy's `.cargo/config.toml` alone.
///
/// # Errors
///
/// The first such entry by its path, an entry whose place cannot be read, and an environment
/// that names no Cargo home.
pub(super) fn unconfigured(tree: &Path, environ: &Environ) -> Result<(), String> {
    let named = |name: &str| get(environ, name).filter(|value| !value.is_empty());
    let home = match (named("CARGO_HOME"), named("HOME")) {
        (Some(home), _) => tree.join(home),
        (None, Some(home)) => Path::new(home).join(".cargo"),
        (None, None) => return Err("neither CARGO_HOME nor HOME names a Cargo home".to_owned()),
    };
    if fs::symlink_metadata(tree.join(".cargo").join(CONFIGURATIONS[0])).is_ok() {
        let reason = "the commit holds .cargo/config, which Cargo reads in the place of \
                      .cargo/config.toml, the file a receipt binds";
        return Err(reason.to_owned());
    }
    let above = tree.ancestors().skip(1).map(|above| above.join(".cargo"));
    for directory in std::iter::once(home).chain(above) {
        for name in CONFIGURATIONS {
            let file = directory.join(name);
            let refused = match fs::symlink_metadata(&file) {
                Ok(_) => {
                    "stands outside the copy, and a receipt binds the copy's own alone".to_owned()
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
                {
                    continue;
                }
                Err(error) => format!("cannot be looked for: {error}"),
            };
            let file = file.display();
            return Err(format!("the Cargo configuration {file} {refused}"));
        }
    }
    Ok(())
}

/// `captured` holds the run to the copy's own Cargo configuration as [`unconfigured`] reads it,
/// probes the toolchain with `cargo --version` and, where the probe prints the pin, runs
/// `command`, both in the copy's tree under [`lane_environ`] with a build directory in the
/// scratch directory.
///
/// # Errors
///
/// The refusal of [`unconfigured`] or of [`ended`], or a stream's file that cannot be read.
pub(super) fn captured(
    copy: &TreeCopy<'_>,
    environ: &Environ,
    pin: &str,
    command: &[String],
) -> Result<Capture, String> {
    let (scratch, tree) = (copy.scratch(), copy.tree());
    let environ = lane_environ(environ, pin, &scratch.join("target"));
    unconfigured(&tree, &environ)?;
    let run = |words: &[String], name: &str, limit| {
        let argv: Vec<OsString> = words.iter().map(OsString::from).collect();
        let files = ["stdout", "stderr"].map(|stream| scratch.join(format!("{name}.{stream}")));
        let ended = ended(&argv, &tree, [&files[0], &files[1]], &environ, limit)?;
        let read = |file: &Path| match fs::read(file) {
            Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            Err(error) => Err(format!("{}: {error}", file.display())),
        };
        Ok::<_, String>((ended, read(&files[0])?, read(&files[1])?))
    };
    let mut capture = Capture::default();
    let probe = ["cargo", "--version"].map(str::to_owned);
    match run(&probe, "probe", PROBE)? {
        (signal @ Ended::Signal(_), ..) => capture.ended = Some(signal),
        (Ended::Status(0), printed, _) => {
            capture.probe = printed.lines().next().unwrap_or_default().to_owned();
        }
        _ => {}
    }
    if capture.ended.is_some() || !pinned(&capture.probe, pin) {
        return Ok(capture);
    }
    let (ended, stdout, stderr) = run(command, "test", LIMIT)?;
    (capture.stdout, capture.stderr) = (stdout, stderr);
    capture.ended = Some(ended);
    Ok(capture)
}

#[cfg(test)]
#[path = "lane_tests.rs"]
mod tests;
