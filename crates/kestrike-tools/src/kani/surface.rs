//! The Kani judge's listing of what a build of `kestrike` compiles: the workspace's manifest, the
//! manifests of the two local packages and every file Git tracks under those packages.

use std::path::{Path, PathBuf};
use std::process::{Child, Output, Stdio};
use std::time::Duration;

use crate::environ::Environ;
use crate::genmc::refusal::{Error, tool_failure};
use crate::git::git_spawned;
use crate::process::{self, INTERRUPT, Interrupted};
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
/// under `<top>/crates/kestrike` and `<top>/crates/spdk-sys`, sorted component by component; every
/// path is below `top`, as Git lists it. Git starts in `environ`, with this process's standard
/// input and both output streams captured under [`GIT_SECONDS`]; at the bound the capture kills and
/// reaps the child.
///
/// # Errors
///
/// `compiled_sources` returns the tool failure `git ls-files cannot list the compiled packages:
/// <words>` for a Git that cannot start, exits other than 0, is killed by a signal, runs past the
/// bound or whose capture fails, and `git ls-files lists a compiled path that is not UTF-8:
/// <words>` for a listing that is no UTF-8.
pub fn compiled_sources(top: &Path, environ: &Environ) -> Result<Vec<PathBuf>, Error> {
    let listed = listed(top, environ, Duration::from_secs(GIT_SECONDS)).map_err(|words| {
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

/// `listed` returns the standard output of a `git ls-files` that exits 0 within `limit`, or the
/// words of its failure.
pub(super) fn listed(top: &Path, environ: &Environ, limit: Duration) -> Result<Vec<u8>, String> {
    let mut child = git_spawned(environ, |git| {
        git.arg("-C")
            .arg(top)
            .args(["ls-files", "-z", "--"])
            .args(COMPILED.map(|root| top.join(root)))
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(|error| format!("git cannot start: {error}"))?;
    let output = match process::captured_from(&mut child, limit, &INTERRUPT) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            return Err(format!(
                "git ls-files did not end within {} seconds",
                limit.as_secs_f64()
            ));
        }
        Ok(Err(error)) => return Err(ended(child, format!("its capture failed: {error}"))),
        Err(Interrupted(signal)) => {
            return Err(ended(child, format!("signal {signal} interrupted it")));
        }
    };
    exited(output)
}

/// `exited` returns the standard output of `output` where its status is 0, and else the status and
/// Git's standard error with white space stripped at both ends.
fn exited(output: Output) -> Result<Vec<u8>, String> {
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
fn ended(mut child: Child, cause: String) -> String {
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
