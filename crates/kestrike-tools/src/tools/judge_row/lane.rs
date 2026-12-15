//! The lane a row names: the `cargo test` command of its selection, the toolchain pin and its
//! probe, and the run of both in the copy, each as the leader of a session of its own under a
//! limit.
//!
//! Invariant: a command the judge starts is gone with its whole process group when its run
//! returns, whether it ended by itself, at its limit or at a signal to the judge.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::Duration;

use super::command::Selection;
use super::copy::{Copy, WORKFLOW};
use super::decide::{Capture, LIMIT, pinned};
use crate::environ::{Environ, set};
use crate::process::{self, GroupStop, GroupStopped, INTERRUPT, Leader, POLL};
use crate::test_run::start_leader;

/// The two profile values of the repository's test rule, which `workspace` of
/// `scripts/rust-lane.sh` exports for its suite.
pub(super) const PROFILE: [(&str, &str); 2] = [
    ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
    ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
];

/// The limit of the toolchain's probe.
const PROBE: Duration = Duration::from_secs(120);

/// Each grace of a group's stop and the bound of the reap behind it.
const GRACE: Duration = Duration::from_secs(10);

/// The status of a command that did not start, as a shell gives it.
const UNSTARTED: i32 = 127;

/// The command of a selection, which a receipt's `command` holds word for word:
/// `cargo test --locked -p kestrike --lib -- --exact` and the tests, with `--test` and the target
/// in the place of `--lib` for a target other than the library.
pub(super) fn command(selection: &Selection) -> Vec<String> {
    let target: &[&str] = match selection.target.as_str() {
        "lib" => &["--lib"],
        target => &["--test", target],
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

/// How a started command ended.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ended {
    Status(i32),
    Limit,
    Signal(i32),
}

/// `ended` starts `argv` in `cwd` as the leader of a new session with exactly `environ`, its
/// output in the files `out` and `err`, waits for the leader up to `limit` or a signal recorded
/// for the judge, stops the group the leader led and reaps the leader. A command that cannot
/// start ends as status 127 with the reason in `err`.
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

/// `captured` probes the toolchain with `cargo --version` and, where the probe prints the pin,
/// runs `command`, both in the copy's tree under the pinned toolchain, the two profile values and
/// a build directory in the scratch directory.
///
/// # Errors
///
/// The refusal of [`ended`], or a stream's file that cannot be read.
pub(super) fn captured(
    copy: &Copy<'_>,
    environ: &Environ,
    pin: &str,
    command: &[String],
) -> Result<Capture, String> {
    let (scratch, tree) = (copy.scratch(), copy.tree());
    let mut environ = environ.clone();
    set(&mut environ, "RUSTUP_TOOLCHAIN", pin.into());
    for (name, value) in PROFILE {
        set(&mut environ, name, value.into());
    }
    set(
        &mut environ,
        "CARGO_TARGET_DIR",
        scratch.join("target").into(),
    );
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
        (Ended::Signal(signal), ..) => capture.signal = Some(signal),
        (Ended::Status(0), printed, _) => {
            capture.probe = printed.lines().next().unwrap_or_default().to_owned();
        }
        _ => {}
    }
    if capture.signal.is_some() || !pinned(&capture.probe, pin) {
        return Ok(capture);
    }
    let (ended, stdout, stderr) = run(command, "test", LIMIT)?;
    (capture.stdout, capture.stderr) = (stdout, stderr);
    match ended {
        Ended::Status(status) => capture.status = Some(status),
        Ended::Signal(signal) => capture.signal = Some(signal),
        Ended::Limit => {}
    }
    Ok(capture)
}

#[cfg(test)]
#[path = "lane_tests.rs"]
mod tests;
