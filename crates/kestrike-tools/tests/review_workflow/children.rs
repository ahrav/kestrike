//! Each of the two `bash` cases builds its tree in a [`Scratch`] of its own, writes each stand-in with
//! [`executable`] and starts the child under [`bounded`], which gives the child the null device as
//! standard input, pipes for both output streams and a process group of its own.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use crate::restart::{bounded, executable};

use super::workflow::{BASE_SHA, HEAD_SHA, REPO};
use super::{Scratch, directory, write};

/// The longest run of a child, on the monotonic clock.
const LIMIT: Duration = Duration::from_secs(120);

/// The base64 form of `x-access-token:workflow-regression-token`.
pub const AUTH: &str = "eC1hY2Nlc3MtdG9rZW46d29ya2Zsb3ctcmVncmVzc2lvbi10b2tlbg==";

pub const TOKEN: &str = "workflow-regression-token";

const GH: &str = "#!/bin/sh\nprintf \"%s\\n\" \"$BASE_SHA\"\n";

/// The `git` stand-in appends one record a call to `$GIT_CALLS`: a line `call`, a line `arg <value>` for
/// each argument and a line `config <name>=<value>` for each variable of its environment whose name starts
/// with `GIT_CONFIG_`. With zero arguments, it exits 1 after recording the call. It prints `$GIT_INFO` for
/// `rev-parse`.
const GIT: &str = "#!/bin/sh\n\
{\n\
  printf 'call\\n'\n\
  for arg in \"$@\"; do printf 'arg %s\\n' \"$arg\"; done\n\
  env -0 | grep -z '^GIT_CONFIG_' | tr '\\0' '\\n' | sed 's/^/config /'\n\
} >> \"$GIT_CALLS\" || exit 1\n\
[ \"$#\" -gt 0 ] || exit 1\n\
if [ \"$1\" = rev-parse ]; then printf '%s\\n' \"$GIT_INFO\"; fi\n";

const PYTHON: &str = "#!/bin/sh\necho rendered\nexit \"${FAIL-0}\"\n";

/// One call of the `git` stand-in.
#[derive(Debug, PartialEq, Eq)]
pub struct Call {
    pub argv: Vec<String>,
    pub config: BTreeMap<String, String>,
}

/// `calls` parses the `git` stand-in's record.
///
/// # Panics
///
/// A line is none of the record's three forms, or an `arg` or `config` line stands ahead of every `call`
/// line.
pub fn calls(record: &str) -> Vec<Call> {
    let mut calls: Vec<Call> = Vec::new();
    for line in record.lines() {
        if line == "call" {
            calls.push(Call {
                argv: Vec::new(),
                config: BTreeMap::new(),
            });
            continue;
        }
        let call = calls.last_mut();
        let call = call.unwrap_or_else(|| panic!("{line:?} stands ahead of every call"));
        if let Some(value) = line.strip_prefix("arg ") {
            call.argv.push(value.to_owned());
        } else if let Some((name, value)) =
            line.strip_prefix("config ").and_then(|v| v.split_once('='))
        {
            call.config.insert(name.to_owned(), value.to_owned());
        } else {
            panic!("{line:?} is no line of the record");
        }
    }
    calls
}

fn on_path(binaries: &Path) -> OsString {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let mut joined = binaries.as_os_str().to_owned();
    joined.push(":");
    joined.push(path);
    joined
}

/// `fetch` runs `body` as `bash --noprofile --norc -eo pipefail -c <body>` in a scratch tree with the
/// `gh` and `git` stand-ins first on `PATH`. The child gets the test process's environment less each
/// `GIT_CONFIG_*` variable, with the variables of the workflow's step set to one pull request. `fetch`
/// returns the child's output and the `git` stand-in's record, or the error of its read.
pub fn fetch(body: &str) -> (Output, Result<String, String>) {
    let scratch = Scratch::new();
    let root = scratch.path();
    let binaries = root.join("bin");
    directory(&binaries);
    let info = root.join("info");
    directory(&info);
    executable(&binaries.join("gh"), GH);
    executable(&binaries.join("git"), GIT);
    let record = root.join("git-calls");
    let mut command = Command::new("bash");
    command
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", body])
        .current_dir(root);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_CONFIG_") {
            command.env_remove(name);
        }
    }
    command
        .env("PATH", on_path(&binaries))
        .env("GH_TOKEN", TOKEN)
        .env("GITHUB_REPOSITORY", REPO)
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env("BASE_SHA", BASE_SHA)
        .env("HEAD_SHA", HEAD_SHA)
        .env("RUNNER_TEMP", root)
        .env("GIT_CALLS", &record)
        .env("GIT_INFO", &info);
    let output = bounded(command, LIMIT);
    let recorded = fs::read_to_string(&record);
    let recorded = recorded.map_err(|error| format!("{}: {error}", record.display()));
    (output, recorded)
}

/// The entry at `chaos/READINESS.md` ahead of a render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    /// A file that holds `old\n`.
    Plain,
    /// A link to the file `target.md`.
    Link,
    /// An empty directory.
    Directory,
}

/// `tree` builds a scratch tree that holds `chaos/tools/validate_contract.py`, the file `target.md` with
/// `target\n`, the file `staged.md` with `staged\n`, a link `chaos/READINESS.md.new` to `staged.md`,
/// `claim` at `chaos/READINESS.md` and the `python3` stand-in under `bin/`.
pub fn tree(claim: Claim) -> Scratch {
    let scratch = Scratch::new();
    let root = scratch.path();
    directory(&root.join("chaos/tools"));
    write(&root.join("chaos/tools/validate_contract.py"), "");
    let binaries = root.join("bin");
    directory(&binaries);
    executable(&binaries.join("python3"), PYTHON);
    let entry = root.join("chaos/READINESS.md");
    let (target, staged) = (root.join("target.md"), root.join("staged.md"));
    write(&target, "target\n");
    write(&staged, "staged\n");
    let link = |to: &Path, at: &Path| {
        std::os::unix::fs::symlink(to, at)
            .unwrap_or_else(|error| panic!("{}: {error}", at.display()));
    };
    link(&staged, &root.join("chaos/READINESS.md.new"));
    match claim {
        Claim::Link => link(&target, &entry),
        Claim::Directory => {
            fs::create_dir(&entry).unwrap_or_else(|error| panic!("{}: {error}", entry.display()))
        }
        Claim::Plain => write(&entry, "old\n"),
    }
    scratch
}

/// `render` runs `bash -c <script>` in the tree `tree` built, with its `bin/` first on the child's `PATH`
/// and `FAIL` set to `1` where `fail` holds and to `0` otherwise.
pub fn render(tree: &Scratch, script: &str, fail: bool) -> Output {
    let root = tree.path();
    let mut command = Command::new("bash");
    command
        .args(["-c", script])
        .current_dir(root)
        .env("FAIL", if fail { "1" } else { "0" })
        .env("PATH", on_path(&root.join("bin")));
    bounded(command, LIMIT)
}
