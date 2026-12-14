//! [`sources`] checks that HEAD names the commit a Quint lane read and that every file under
//! [`BUILT`] matches that commit.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use super::models::MODELS;
use crate::environ::{self, Environ};
use crate::genmc::refusal::{Error, tool_failure};
use crate::git::{REPOSITORY_VARIABLES, git_spawned, is_object_id};
use crate::kani::top::{CEILING, LEVEL, below, ceiling};
use crate::process::{Interrupt, captured_within, refuse_ignored_sigchld};
use crate::python::returncode;
use crate::text::{Text, strip_str};

/// [`sources`] uses these checkout-relative pathspecs to check the tools' build inputs, the replay's
/// library-test inputs, and the models under [`MODELS`] against the expected commit.
pub const BUILT: [&str; 10] = [
    "Cargo.toml",
    "crates/kestrike",
    "crates/spdk-sys",
    "crates/kestrike-tools",
    "crates/kept-threads",
    "crates/unit-test-attribute",
    "scripts/tool.sh",
    ".cargo/config.toml",
    ".github/workflows/agent-checks.yml",
    MODELS,
];

/// The path below the checkout's top that Cargo reads in place of `.cargo/config.toml`.
const UNBOUND_CONFIG: &str = ".cargo/config";

/// Each Git child of [`sources`] has 60 seconds to exit and close both streams.
const GIT_LIMIT: Duration = Duration::from_secs(60);

const NAMED: &str = "the sources the Quint lane builds";

pub fn sources(top: &Path, revision: &OsStr, environ: &Environ) -> Result<(), Error> {
    sources_within(top, revision, environ, GIT_LIMIT)
}

pub(super) fn sources_within(
    top: &Path,
    revision: &OsStr,
    environ: &Environ,
    limit: Duration,
) -> Result<(), Error> {
    let read = revision
        .to_str()
        .filter(|read| read.is_empty() || is_object_id(read))
        .ok_or_else(|| {
            tool_failure(format!(
                "--revision names no commit ID: {}",
                Text::from_os(revision).repr()
            ))
        })?;
    let mut own = environ.clone();
    for name in REPOSITORY_VARIABLES {
        environ::remove(&mut own, name);
    }
    let git = Git {
        top,
        environ: &own,
        ceiling: ceiling(top, &own).map_err(tool_failure)?,
        limit,
    };
    let found = git.head()?;
    if found != read {
        let commit = |id: &str| if id.is_empty() { "none" } else { id }.to_owned();
        return Err(tool_failure(format!(
            "the checkout moved from the commit {} to the commit {} while the Quint lane ran",
            commit(read),
            commit(&found)
        )));
    }
    match std::fs::symlink_metadata(top.join(UNBOUND_CONFIG)) {
        Ok(_) => {
            return Err(tool_failure(format!(
                "the tools' build would read {UNBOUND_CONFIG}, which the Quint identity leaves unbound"
            )));
        }
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => {}
        Err(error) => {
            return Err(tool_failure(format!(
                "{UNBOUND_CONFIG} could not be looked up: {error}"
            )));
        }
    }
    let status = [
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        "--ignored=matching",
    ];
    let changed = git.listed(&status)?;
    if let Some(entry) = changed
        .split(|byte| *byte == 0)
        .find(|entry| !entry.is_empty())
    {
        return Err(tool_failure(format!(
            "{NAMED} differ from the commit: {}",
            shown(entry)
        )));
    }
    let tagged = git.listed(&["ls-files", "-v", "-z"])?;
    let skipped = tagged
        .split(|byte| *byte == 0)
        .find(|entry| !entry.is_empty() && !entry.starts_with(b"H "));
    if let Some(entry) = skipped {
        return Err(tool_failure(format!(
            "{NAMED} hold an index entry marked to be skipped: {}",
            shown(entry)
        )));
    }
    Ok(())
}

/// A refusal that quotes an entry stays one line: the entry ends at its first line feed or
/// carriage return.
fn shown(entry: &[u8]) -> String {
    let line = entry
        .split(|byte| matches!(byte, b'\n' | b'\r'))
        .next()
        .unwrap_or_default();
    String::from_utf8_lossy(line).into_owned()
}

fn ended(output: &Output) -> String {
    let code = returncode(output.status);
    let said = String::from_utf8_lossy(&output.stderr);
    let words = strip_str(&said);
    if code < 0 {
        format!("git died with signal {}: {words}", code.unsigned_abs())
    } else {
        format!("git exited {code}: {words}")
    }
}

struct Git<'a> {
    top: &'a Path,
    environ: &'a Environ,
    /// The value of [`CEILING`] that ends each read's search for the repository at `top`.
    ceiling: Option<OsString>,
    limit: Duration,
}

impl Git<'_> {
    /// Git exits 1 with both streams empty for an unborn HEAD, which `head` returns as the empty
    /// text.
    fn head(&self) -> Result<String, Error> {
        let refused = |words: String| {
            tool_failure(format!(
                "git rev-parse could not read the checkout's commit: {words}"
            ))
        };
        let output = self
            .ran(&[], &["rev-parse", "--verify", "--quiet", "HEAD"], &[])
            .map_err(refused)?;
        if output.status.code() == Some(1) && output.stdout.is_empty() && output.stderr.is_empty() {
            return Ok(String::new());
        }
        if !output.status.success() {
            return Err(refused(self.above().unwrap_or_else(|| ended(&output))));
        }
        let printed = String::from_utf8_lossy(&output.stdout);
        match printed.strip_suffix('\n') {
            Some(id) if is_object_id(id) => Ok(id.to_owned()),
            _ => Err(refused(format!("git printed {printed:?}"))),
        }
    }

    fn listed(&self, words: &[&str]) -> Result<Vec<u8>, Error> {
        let refused =
            |said: String| tool_failure(format!("git {} could not list {NAMED}: {said}", words[0]));
        let mut paths = vec!["--"];
        paths.extend(BUILT);
        let output = self
            .ran(&["-c", "core.fsmonitor=false"], words, &paths)
            .map_err(refused)?;
        if output.status.success() && !output.stderr.is_empty() {
            Err(refused(format!(
                "git exited 0 and said: {}",
                shown(strip_str(&String::from_utf8_lossy(&output.stderr)).as_bytes())
            )))
        } else if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(refused(ended(&output)))
        }
    }

    /// `-C top --work-tree=.` pins Git's work tree to `top`, overriding `core.worktree`, and the
    /// ceiling ends Git's search for the repository at `top`.
    fn ran(&self, lead: &[&str], words: &[&str], paths: &[&str]) -> Result<Output, String> {
        self.captured(|git| {
            git.args(lead)
                .arg("-C")
                .arg(self.top)
                .arg("--work-tree=.")
                .args(words)
                .args(paths);
            if let Some(ceiling) = &self.ceiling {
                git.env(CEILING, ceiling);
            }
        })
    }

    /// `above` asks Git for the top level of the repository it finds from `top` in the checks'
    /// environment, and returns the refusal of [`below`] for a top level other than `top`.
    fn above(&self) -> Option<String> {
        let found = self.captured(|git| {
            git.arg("-C").arg(self.top).args(LEVEL);
        });
        below(self.top, &found.ok()?)
    }

    /// `captured` rejects an ignored SIGCHLD before it starts Git: under that disposition the
    /// kernel reaps Git before the capture can collect its exit status.
    fn captured(&self, mut set: impl FnMut(&mut Command)) -> Result<Output, String> {
        refuse_ignored_sigchld()?;
        let child = git_spawned(self.environ, |git| {
            set(git);
            git.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        })
        .map_err(|error: io::Error| format!("git did not start: {error}"))?;
        match captured_within(child, self.limit, &Interrupt::new()) {
            Ok(Ok(Some(output))) => Ok(output),
            Ok(Ok(None)) => Err(format!(
                "git did not end within {} seconds",
                self.limit.as_secs_f64()
            )),
            Ok(Err(error)) => Err(format!("its capture failed: {error}")),
            Err(stop) => Err(format!("signal {} interrupted it", stop.0)),
        }
    }
}
