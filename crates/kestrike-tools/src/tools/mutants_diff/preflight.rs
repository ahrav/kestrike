//! Step 1 and the input checks before it: the variables the run refuses, the invoking checkout's top
//! level, the two revisions, the pins, the artifacts directory, the tool's environment and the tool's
//! version and host.
//!
//! A set Git repository or index variable is refused before the first Git call, which would read it.
//! Every Git call runs with `GIT_NO_REPLACE_OBJECTS=1` and without `GIT_DIFF_OPTS`. The text the tool and
//! Cargo print is read as UTF-8 with each invalid sequence replaced by U+FFFD; the configuration and the
//! workflow file must be UTF-8. Both outputs and both files are read with `\r\n` and `\r` as `\n`.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Output;

use super::config::{self, pins, stables};
use super::options::Options;
use super::process::{INTERRUPT, captured_in, exit_code};
use super::stop::{Fault, Stop};
pub(super) use crate::environ::Environ;
use crate::environ::{get, set};
use crate::git::{REPOSITORY_VARIABLES, is_object_id};
use crate::ownership::{self, foreign_toolchain_paths};
use crate::paths;
use crate::text::{Text, text};
use crate::tools::record_places::top::{Launch, named as printed_path};

pub(super) const CONFIG: &str = ".cargo/mutants.toml";
/// The remote-tracking ref whose merge base with the head is the default base.
const MAIN: &str = "refs/remotes/origin/main";
const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
const DEFAULT_PATH: &str = "/bin:/usr/bin";
pub(super) const DEFAULT_TESTS: [&str; 18] = [
    "--lib",
    "--test",
    "net_unit",
    "--test",
    "failover_unit",
    "--test",
    "storage_unit",
    "--test",
    "cell_unit",
    "--",
    "--skip",
    "bind::",
    "--skip",
    "native::",
    "--skip",
    "soak::",
    "--skip",
    "soak_tests::",
];

/// What step 1 fixed: the top level, the report's first fields, the artifacts directory, the
/// environments of Git and of the tool, and the program that stands for `cargo`.
#[derive(Clone, Debug)]
pub struct Prepared {
    pub(super) options: Options,
    pub(super) top: PathBuf,
    pub(super) base: String,
    pub(super) head: String,
    pub(super) version: Text,
    pub(super) machine: Text,
    pub(super) tests: Vec<Text>,
    pub(super) artifacts: PathBuf,
    pub(super) git_env: Environ,
    pub(super) env: Environ,
    pub(super) cargo: OsString,
}

/// `lossy` decodes command output as UTF-8 with replacement and reads `\r\n` and `\r` as `\n`.
pub(super) fn lossy(bytes: &[u8]) -> Text {
    let decoded = String::from_utf8_lossy(bytes);
    Text::from(decoded.replace("\r\n", "\n").replace('\r', "\n"))
}

/// `join` joins `entry` to `directory` as a path: an absolute entry stands alone, and an empty one leaves
/// the directory with a final `/`.
fn join(directory: &OsStr, entry: &OsStr) -> OsString {
    let (directory, entry) = (directory.as_bytes(), entry.as_bytes());
    if entry.starts_with(b"/") {
        return OsString::from_vec(entry.to_vec());
    }
    let mut joined = directory.to_vec();
    if !joined.is_empty() && !joined.ends_with(b"/") {
        joined.push(b'/');
    }
    joined.extend_from_slice(entry);
    OsString::from_vec(joined)
}

/// `is_file` holds for a path whose target is a regular file; [`ownership::status`] decides which errors
/// read as no file.
pub(super) fn is_file(path: &Path) -> Result<bool, Fault> {
    ownership::is_file(path)
        .map_err(|error| Fault::os(error.error(), Some(error.path().as_os_str())))
}

/// A failed Git call: an exit other than 0 with the call and Git's standard error, a start or wait that
/// failed, or a recorded signal.
pub(super) enum GitError {
    Failed(Text),
    Start(Fault),
    Interrupted(Stop),
}

impl GitError {
    /// `incomplete` is the stop of a failure inside the run's steps: a failed call makes the run
    /// incomplete with its reason, and an unexpected error is the runner's failure.
    pub(super) fn incomplete(self) -> Stop {
        match self {
            Self::Failed(reason) => Stop::incomplete(reason),
            Self::Start(fault) => Stop::failed(&fault),
            Self::Interrupted(stop) => stop,
        }
    }

    /// `rejected` is the stop of a failure in the input checks, where an unexpected error is rejected
    /// input too.
    fn rejected(self) -> Stop {
        match self {
            Self::Failed(reason) => Stop::rejected(reason),
            Self::Start(fault) => Stop::rejected(fault.to_text()),
            Self::Interrupted(stop) => stop,
        }
    }
}

/// `git_output` runs `git -C top ARGS` in `git_env` and returns its exit status and both streams.
fn git_output(git_env: &Environ, top: &OsStr, args: &[&OsStr]) -> Result<Output, GitError> {
    let args = [&[OsStr::new("-C"), top], args].concat();
    match captured_in(OsStr::new("git"), &args, git_env, &INTERRUPT) {
        Err(stop) => Err(GitError::Interrupted(Stop::from(stop))),
        Ok(Err(error)) => Err(GitError::Start(Fault::os(&error, Some(OsStr::new("git"))))),
        Ok(Ok(output)) => Ok(output),
    }
}

fn named(args: &[&OsStr]) -> Text {
    let mut call = Text::from("git");
    for arg in args {
        call = text!(call, " ", arg);
    }
    call
}

/// `failed` is the failure of a call `git ARGS` that exited other than 0: the call, then Git's standard
/// error.
fn failed(args: &[&OsStr], stderr: &[u8]) -> GitError {
    let detail = Text::from(String::from_utf8_lossy(stderr).into_owned()).strip();
    GitError::Failed(text!(named(args), ": ", detail))
}

/// Git prints an object ID as its digits and one line feed. `full_id` returns the ID of a reply in that
/// exact form at `len` digits. On a name, an abbreviated ID or an ID of another length, `full_id`
/// rejects the reply and names the call `git ARGS` that printed it.
fn full_id(args: &[&OsStr], reply: &[u8], len: usize) -> Result<String, Stop> {
    std::str::from_utf8(reply)
        .ok()
        .and_then(|id| id.strip_suffix('\n'))
        .filter(|id| is_object_id(id) && id.len() == len)
        .map(str::to_owned)
        .ok_or_else(|| Stop::rejected(text!(named(args), " printed no object ID")))
}

/// `git` runs `git -C top ARGS` in `git_env` and returns its standard output.
pub(super) fn git(git_env: &Environ, top: &OsStr, args: &[&OsStr]) -> Result<Vec<u8>, GitError> {
    let output = git_output(git_env, top, args)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(failed(args, &output.stderr))
    }
}

/// `commit` returns the full ID of the commit `revision` names. [`full_id`] validates Git's reply, at
/// `len` digits when the caller supplies a length and at the byte length before the trailing line feed
/// otherwise.
fn commit(
    git_env: &Environ,
    top: &Path,
    revision: &OsStr,
    len: Option<usize>,
) -> Result<String, Stop> {
    let mut spec = revision.to_os_string();
    spec.push("^{commit}");
    let args = ["rev-parse", "--verify", "--quiet", "--end-of-options"].map(OsStr::new);
    let args: Vec<&OsStr> = args.into_iter().chain([spec.as_os_str()]).collect();
    match git(git_env, top.as_os_str(), &args) {
        Ok(output) => {
            let len = len.unwrap_or(output.len().saturating_sub(1));
            full_id(&args, &output, len)
        }
        Err(GitError::Failed(_)) => Err(Stop::rejected(text!(
            "unknown revision ",
            Text::from_os(revision).repr()
        ))),
        Err(error) => Err(error.rejected()),
    }
}

/// `main_id` returns the object ID that [`MAIN`] names. `git show-ref --verify` reads a ref by its exact
/// name: a loose or packed ref, or a symbolic ref that resolves. The exact read keeps the default base on
/// the remote-tracking ref alone. After a failed read, `main_id` checks the exit of a second, quiet read.
/// Exit 1 means Git read no ref of that name: the clone holds none, or holds one that is unreadable,
/// malformed, a symbolic ref to an absent ref or a chain of symbolic refs longer than Git follows. Any
/// other exit rejects the run with the first read's standard error.
///
/// On a file system that folds case, Git opens a loose ref file whose name differs from [`MAIN`] in case
/// alone.
///
/// The reply must be a full object ID of the length of `head`, the full ID Git printed for the head in
/// this repository. Git reads an ID of the other hash's length as a name, which a tag or a branch can
/// carry.
fn main_id(git_env: &Environ, top: &OsStr, head: &str) -> Result<String, Stop> {
    let read = ["show-ref", "--verify", "--hash", "--", MAIN].map(OsStr::new);
    let found = git_output(git_env, top, &read).map_err(GitError::rejected)?;
    if !found.status.success() {
        let probe = ["show-ref", "--verify", "--quiet", "--", MAIN].map(OsStr::new);
        let probe = git_output(git_env, top, &probe).map_err(GitError::rejected)?;
        return Err(if exit_code(probe.status) == 1 {
            Stop::rejected(text!(
                "Git reads no ref ",
                MAIN,
                " in this clone; name --base"
            ))
        } else {
            failed(&read, &found.stderr).rejected()
        });
    }
    full_id(&read, &found.stdout, head.len())
}

/// `base_commit` resolves a given `base` to its commit ID, or returns the merge base of `head` and the
/// commit [`MAIN`] names. `base_commit` passes `git merge-base` the object ID that [`main_id`] read, so
/// the base comes from that one read of the ref whatever the clone's refs hold afterward. `head` is the
/// full object ID that [`commit`] returned. For a supplied `base`, [`commit`] checks the resolved ID
/// against `head.len()`. For the default base, [`main_id`] and `base_commit` check the `show-ref` and
/// `merge-base` replies, respectively, against `head.len()`.
///
/// Git searches for a ref spelled as a full object ID before it accepts the ID, and an entry of that
/// spelling can block the search or add a warning. The merge-base call runs with
/// `core.warnAmbiguousRefs` off, which makes Git skip that search for both operands. [`full_id`]
/// validates the reply of
/// a successful call. Exit 1 with empty standard output asks the caller to name `--base`. Other
/// unsuccessful exits report `git merge-base`, its two operands, and standard error.
fn base_commit(
    git_env: &Environ,
    top: &Path,
    base: Option<&OsStr>,
    head: &str,
) -> Result<String, Stop> {
    if let Some(base) = base {
        return commit(git_env, top, base, Some(head.len()));
    }
    let top = top.as_os_str();
    let main = main_id(git_env, top, head)?;
    let call = ["merge-base", head, &main].map(OsStr::new);
    let skip_ref_search = ["-c", "core.warnAmbiguousRefs=false"].map(OsStr::new);
    let args = [&skip_ref_search[..], &call].concat();
    let found = git_output(git_env, top, &args).map_err(GitError::rejected)?;
    if exit_code(found.status) == 1 && found.stdout.is_empty() {
        return Err(Stop::rejected(text!(
            "the head ",
            head,
            " has no merge base with ",
            MAIN,
            "; name --base"
        )));
    }
    if !found.status.success() {
        return Err(failed(&call, &found.stderr).rejected());
    }
    full_id(&call, &found.stdout, head.len())
}

/// `rejected_fault` is the refusal `<Kind>: <text>` of an unexpected error in the input checks.
fn rejected_fault(fault: &Fault) -> Stop {
    Stop::rejected(fault.to_text())
}

/// `read_regular` opens `path` once and returns the bytes of the regular file it names, read through that
/// open, or `None` when it names none; [`ownership::open_regular`] decides which errors read as no file.
///
/// # Errors
///
/// The open, its check or the read fails, as a fault that names the path.
pub(super) fn read_regular(path: &Path) -> Result<Option<Vec<u8>>, Fault> {
    let fault = |error: &std::io::Error| Fault::os(error, Some(path.as_os_str()));
    let opened = ownership::open_regular(path).map_err(|error| fault(error.error()))?;
    let ownership::Opened::File(mut file) = opened else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| fault(&error))?;
    Ok(Some(bytes))
}

/// `read_pins` returns the text of `path` when it is a file, with `\r\n` and `\r` read as `\n`, or an
/// empty text when it is none.
pub(super) fn read_pins(path: &Path) -> Result<String, Stop> {
    let Some(bytes) = read_regular(path).map_err(|fault| rejected_fault(&fault))? else {
        return Ok(String::new());
    };
    let text = String::from_utf8(bytes)
        .map_err(|error| rejected_fault(&Fault::library("Utf8Error", &error.utf8_error())))?;
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// `text_output` runs `program` with `args` in `env` as [`captured_in`] does.
fn text_output(
    program: &OsStr,
    args: &[&str],
    env: &Environ,
) -> Result<io::Result<Output>, crate::process::Interrupted> {
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    captured_in(program, &args, env, &INTERRUPT)
}

/// `tool_version` requires `cargo mutants --version` to print `cargo-mutants PIN` and returns the version.
fn tool_version(cargo: &OsStr, env: &Environ, pin: &str) -> Result<Text, Stop> {
    let install = format!("cargo install --locked --version {pin} cargo-mutants");
    let output = match text_output(cargo, &["mutants", "--version"], env)? {
        Ok(output) => output,
        Err(error) => {
            let fault = Fault::os(&error, Some(cargo));
            return Err(Stop::rejected(text!(
                cargo,
                " cannot run (",
                fault.text(),
                "); install the pinned tool: ",
                install
            )));
        }
    };
    let stdout = lossy(&output.stdout);
    let words = stdout.split();
    let code = exit_code(output.status);
    if code != 0 {
        let lines = lossy(&output.stderr).strip().splitlines();
        let detail = lines.last().cloned().unwrap_or_default();
        return Err(Stop::rejected(text!(
            format!("cargo mutants --version exited {code} ("),
            detail,
            "); install the pinned tool: ",
            install
        )));
    }
    if words.len() != 2 || words[0] != "cargo-mutants" {
        return Err(Stop::rejected(text!(
            "cargo mutants --version printed ",
            stdout.strip().repr(),
            "; install the pinned tool: ",
            install
        )));
    }
    if words[1] != pin {
        return Err(Stop::rejected(text!(
            "cargo mutants is ",
            words[1],
            format!(", the configuration pins {pin}; install it: {install}")
        )));
    }
    Ok(words[1].clone())
}

/// `host_machine` returns the part before the first `-` of the one `host:` line `cargo -vV` prints.
fn host_machine(cargo: &OsStr, env: &Environ) -> Result<Text, Stop> {
    let output = text_output(cargo, &["-vV"], env)?
        .map_err(|error| rejected_fault(&Fault::os(&error, Some(cargo))))?;
    let hosts: Vec<String> = lossy(&output.stdout)
        .splitlines()
        .iter()
        .filter_map(|line| {
            let host = line.to_str()?.strip_prefix("host: ")?;
            Text::from(host).strip().to_str().map(str::to_owned)
        })
        .collect();
    let machine = match hosts.as_slice() {
        [host] => host.split('-').next().unwrap_or_default(),
        _ => "",
    };
    if exit_code(output.status) != 0 || machine.is_empty() {
        return Err(Stop::rejected(text!(cargo, " -vV names no host")));
    }
    Ok(Text::from(machine))
}

/// `refuse_inherited` refuses a set Git repository or index variable and an inherited variable that
/// changes the tool or the build profile.
fn refuse_inherited(environ: &Environ) -> Result<(), Stop> {
    let set_names: Vec<Text> = REPOSITORY_VARIABLES
        .iter()
        .filter(|name| get(environ, name).is_some())
        .map(|&name| Text::from(name))
        .collect();
    if !set_names.is_empty() {
        return Err(Stop::rejected(text!(
            "unset ",
            Text::join(", ", &set_names),
            "; the runner uses the invoking checkout's repository"
        )));
    }
    let inherited = config::build_overrides(environ);
    if !inherited.is_empty() {
        return Err(Stop::rejected(text!(
            "unset ",
            Text::join(", ", &inherited),
            "; the runner sets the tool's options and the build profile"
        )));
    }
    Ok(())
}

/// `private_artifacts` resolves the artifacts directory, `target/mutants` under `top` by default, and
/// refuses it when another user can configure Cargo or rustup through it or an ancestor.
fn private_artifacts(artifacts: Option<&OsStr>, top: &Path) -> Result<PathBuf, Stop> {
    let artifacts = artifacts.map_or_else(|| top.join("target/mutants"), PathBuf::from);
    let artifacts =
        paths::resolve(&artifacts).map_err(|error| rejected_fault(&Fault::os(&error, None)))?;
    let foreign = foreign_toolchain_paths(&artifacts).map_err(|error| {
        rejected_fault(&Fault::os(error.error(), Some(error.path().as_os_str())))
    })?;
    if !foreign.is_empty() {
        let shown: Vec<Text> = foreign
            .iter()
            .map(|path| Text::from_os(path.as_os_str()))
            .collect();
        return Err(Stop::rejected(text!(
            "another user owns or can write ",
            Text::join(", ", &shown),
            ", where Cargo would read configuration; pass --artifacts under a directory only you control"
        )));
    }
    Ok(artifacts)
}

/// `preflight` runs step 1 and the checks before it in the process's working directory and environment.
///
/// # Errors
///
/// A rejected input.
pub fn preflight(launcher: &Path, options: Options) -> Result<Prepared, Stop> {
    let environ: Environ = std::env::vars_os().collect();
    refuse_inherited(&environ)?;
    let mut given = environ.clone();
    set(&mut given, "GIT_NO_REPLACE_OBJECTS", OsString::from("1"));
    given.retain(|(name, _)| name != "GIT_DIFF_OPTS");
    let here = std::env::current_dir()
        .map_err(|error| rejected_fault(&Fault::os(&error, None)))?
        .into_os_string();
    let level = ["rev-parse", "--show-toplevel"].map(OsStr::new);
    let launch = Launch::at(launcher, Path::new(&here), given)
        .map_err(|sentence| Stop::rejected(Text::from(sentence)))?;
    if let Some(refusal) = launch.refused(|given| git(given, &here, &level).ok()) {
        return Err(Stop::rejected(Text::from(refusal)));
    }
    let git_env = launch.environ().clone();
    let cargo = if options.cargo.as_bytes().contains(&b'/') {
        join(&here, &options.cargo)
    } else {
        options.cargo.clone()
    };
    let output = git(&git_env, &here, &level).map_err(GitError::rejected)?;
    let top = printed_path(&output).to_path_buf();
    if let Some(refusal) = launch.strayed(&top) {
        return Err(Stop::rejected(Text::from(refusal)));
    }
    let head = commit(&git_env, &top, &options.head, None)?;
    let base = base_commit(&git_env, &top, options.base.as_deref(), &head)?;
    let config_text = read_pins(&top.join(CONFIG))?;
    let workflow_text = read_pins(&top.join(WORKFLOW))?;
    let (pins, stables) = (pins(&config_text), stables(&workflow_text));
    let ([pin], [stable]) = (pins.as_slice(), stables.as_slice()) else {
        return Err(Stop::rejected(Text::from(format!(
            "{CONFIG} must hold one tool pin line and {WORKFLOW} one STABLE pin"
        ))));
    };
    let artifacts = private_artifacts(options.artifacts.as_deref(), &top)?;
    let env = tool_env(launch.given(), &here, &artifacts, stable);
    let version = tool_version(&cargo, &env, pin)?;
    let machine = host_machine(&cargo, &env)?;
    let tests = options
        .tests
        .clone()
        .unwrap_or_else(|| DEFAULT_TESTS.map(Text::from).to_vec());
    Ok(Prepared {
        options,
        top,
        base,
        head,
        version,
        machine,
        tests,
        artifacts,
        git_env,
        env,
        cargo,
    })
}

/// `tool_env` is the Git environment with each `PATH` entry and a set `CARGO_HOME` and `RUSTUP_HOME`
/// joined to the invoking directory `here`, a `..` after a link kept, and the build variables the run sets.
fn tool_env(git_env: &Environ, here: &OsStr, artifacts: &Path, stable: &str) -> Environ {
    let mut env = git_env.clone();
    let path = get(git_env, "PATH").map_or(OsStr::new(DEFAULT_PATH), OsString::as_os_str);
    let entries: Vec<Vec<u8>> = path
        .as_bytes()
        .split(|&byte| byte == b':')
        .map(|entry| join(here, OsStr::from_bytes(entry)).into_vec())
        .collect();
    let path = OsString::from_vec(entries.join(&b':'));
    for name in ["CARGO_HOME", "RUSTUP_HOME"] {
        if let Some(home) = get(git_env, name).filter(|home| !home.is_empty()) {
            let joined = join(here, home);
            set(&mut env, name, joined);
        }
    }
    let build = artifacts.join("build").into_os_string();
    set(&mut env, "CARGO_PROFILE_DEV_OPT_LEVEL", OsString::from("1"));
    set(
        &mut env,
        "CARGO_PROFILE_DEV_DEBUG",
        OsString::from("line-tables-only"),
    );
    set(&mut env, "RUSTUP_TOOLCHAIN", OsString::from(stable));
    set(&mut env, "CARGO_TARGET_DIR", build.clone());
    set(&mut env, "CARGO_BUILD_BUILD_DIR", build);
    set(&mut env, "PATH", path);
    env
}
