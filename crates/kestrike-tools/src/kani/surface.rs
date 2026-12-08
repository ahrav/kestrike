//! The Kani judge's listing of what a build of `kestrike` compiles: the workspace's manifest, the
//! manifests of the two local packages and every file Git tracks under those packages.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Output, Stdio};
use std::time::Duration;

use crate::environ::Environ;
use crate::genmc::refusal::{Error, tool_failure};
use crate::git::git_spawned;
use crate::process::{self, INTERRUPT, Interrupt, Interrupted};
use crate::python::returncode;
use crate::text::strip_str;

/// The manifests that configure a build of `kestrike`: the workspace's and those of the two
/// packages it compiles.
pub const MANIFESTS: [&str; 3] = [
    "Cargo.toml",
    "crates/kestrike/Cargo.toml",
    "crates/spdk-sys/Cargo.toml",
];
/// The local packages a build of `kestrike` compiles: the package and its path dependency.
pub const COMPILED: [&str; 2] = ["crates/kestrike", "crates/spdk-sys"];
/// The bound on the run of `git ls-files`, counted on the monotonic clock from the capture's start.
pub const GIT_SECONDS: u64 = 60;

/// `compiled_sources` returns [`MANIFESTS`], then each name that `git -C <top> ls-files -z --` lists
/// for the pathspecs `<top>/crates/kestrike`, `<top>/crates/spdk-sys` and `top.join(root)` for each
/// `root` in `extra`, sorted component by component; every
/// path is relative to `top`. For a nonempty relative `top`, `listed` first joins `top` to the
/// working directory, so Git resolves the package paths under the directory named by `-C`. Git
/// starts in `environ`, with this process's standard input and both output streams captured under
/// [`GIT_SECONDS`]; when polling detects a timeout, the capture kills and reaps the child if it is
/// still running. The capture reads the process-wide [`INTERRUPT`], which retains the signal
/// recorded by the crate's signal handlers for the rest of the process. A recorded signal ends the
/// listing.
///
/// The capture polls and kills Git by its process id, which names that child while this process is
/// its one waiter and SIGCHLD stays waitable until the call returns; the check ahead of the start
/// reads the disposition once.
///
/// # Errors
///
/// `compiled_sources` returns the tool failure `git ls-files cannot list the compiled packages:
/// <words>` for a SIGCHLD disposition that [`process::refuse_ignored_sigchld`] refuses, a working
/// directory that cannot be read for a nonempty relative `top`, a Git that cannot start, exits
/// other than 0, is killed by a signal, runs past the bound or whose capture fails, and a signal
/// recorded in [`INTERRUPT`]; and `git ls-files lists a compiled path that is not UTF-8: <words>`
/// for a listing that is no UTF-8.
pub fn compiled_sources(
    top: &Path,
    environ: &Environ,
    extra: &[&str],
) -> Result<Vec<PathBuf>, Error> {
    let limit = Duration::from_secs(GIT_SECONDS);
    let listed = listed(top, environ, extra, limit, &INTERRUPT).map_err(|words| {
        tool_failure(format!(
            "git ls-files cannot list the compiled packages: {words}"
        ))
    })?;
    let names = std::str::from_utf8(&listed).map_err(|error| {
        tool_failure(format!(
            "git ls-files lists a compiled path that is not UTF-8: {error}"
        ))
    })?;
    let mut tracked: Vec<PathBuf> = names
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(PathBuf::from)
        .collect();
    tracked.sort();
    Ok(MANIFESTS.iter().map(PathBuf::from).chain(tracked).collect())
}

/// `listed` returns Git's standard output when Git exits 0 and capture of both streams succeeds
/// within `limit` while `interrupt` holds no signal, or the words of its failure.
pub(super) fn listed(
    top: &Path,
    environ: &Environ,
    extra: &[&str],
    limit: Duration,
    interrupt: &Interrupt,
) -> Result<Vec<u8>, String> {
    process::refuse_ignored_sigchld()?;
    let top = if top.is_relative() && !top.as_os_str().is_empty() {
        std::env::current_dir()
            .map_err(|error| format!("the working directory cannot be read: {error}"))?
            .join(top)
    } else {
        top.to_path_buf()
    };
    let mut child = git_spawned(environ, |git| {
        git.arg("-C")
            .arg(&top)
            .args(["ls-files", "-z", "--"])
            .args(COMPILED.iter().chain(extra).map(|root| top.join(root)))
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(|error| format!("git cannot start: {error}"))?;
    let output = match process::captured_from(&mut child, limit, interrupt) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            return Err(format!(
                "git ls-files did not end within {} seconds",
                limit.as_secs_f64()
            ));
        }
        Ok(Err(error)) if lost(&error) => return Err(format!("its capture failed: {error}")),
        Ok(Err(error)) => return Err(ended(child, format!("its capture failed: {error}"))),
        Err(Interrupted(signal)) => return Err(format!("signal {signal} interrupted it")),
    };
    exited(output)
}

/// `lost` holds for a capture error that says the child's id names no child of this process; for
/// such an error `listed` returns the capture error immediately.
fn lost(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ECHILD | libc::ESRCH))
}

/// `exited` returns the standard output of `output` where its status is 0, and else the status and
/// Git's standard error with white space stripped at both ends.
pub(super) fn exited(output: Output) -> Result<Vec<u8>, String> {
    if output.status.success() {
        return Ok(output.stdout);
    }
    let code = returncode(output.status);
    let said = String::from_utf8_lossy(&output.stderr);
    let words = strip_str(&said);
    if code < 0 {
        Err(format!(
            "git died with signal {}: {words}",
            code.unsigned_abs()
        ))
    } else {
        Err(format!("git exited {code}: {words}"))
    }
}

/// A capture that ends without the child's status leaves `child` unreaped or reaped by it. `ended`
/// polls it, kills and reaps a child still running, and adds a failed poll, kill or wait to `cause`.
pub(super) fn ended(mut child: Child, cause: String) -> String {
    let stopped = match child.try_wait() {
        Ok(Some(_)) => Ok(()),
        Ok(None) => child.kill().and_then(|()| child.wait()).map(drop),
        Err(error) => Err(error),
    };
    match stopped {
        Ok(()) => cause,
        Err(error) => format!("{cause}, and its end failed: {error}"),
    }
}
