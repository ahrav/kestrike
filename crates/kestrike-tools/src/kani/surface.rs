//! The Kani judge's listing of what a build of `kestrike` compiles: the workspace's manifest, the
//! manifest of each local package the build compiles, every file Git tracks under those
//! packages, and each tracked file at or below a path the build's dependency record names outside
//! those packages.
//!
//! The Kani judge checks the manifests and Rust sources used to build `kestrike` for syntax that
//! configures Kani or references its crate, and checks the harness listing and the cargo
//! configuration the lane records.
//!
//! Each check returns its first refusal as a tool failure that names the manifest or the source
//! and its 1-based line in the comment-blanked view, which keeps every newline of the source.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use regex::{Captures, Regex};
use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::declaration::Declaration;
use super::evidence::{Entry, Evidence};
use super::top::{CEILING, LEVEL, below, ceiling, unredirected};
use crate::classes::{SPACE, WORD, captures_bounded, compiled, is_word};
use crate::environ::Environ;
use crate::genmc::evidence::config_held;
use crate::genmc::refusal::{Error, tool_failure};
use crate::git::git_spawned;
use crate::json::{self, Value};
use crate::process::{self, INTERRUPT, Interrupt, Interrupted};
use crate::python::{iterated, repr, returncode, sorted, truthy, type_name};
use crate::rust_text::{Lexeme, Unreadable, code_text, lexemes, source_text, utf8_text};
use crate::text::{Text, newlines, strip_str};

/// [`compiled_sources`] names these manifests first: the workspace's and those of [`COMPILED`].
pub const MANIFESTS: [&str; 3] = [
    "Cargo.toml",
    "crates/kestrike/Cargo.toml",
    "crates/spdk-sys/Cargo.toml",
];
/// [`compiled_sources`] lists tracked files under both packages.
pub const COMPILED: [&str; 2] = ["crates/kestrike", "crates/spdk-sys"];
/// The local packages that a build of `kestrike` compiles, which the Kani judge scans and
/// hashes: the package, then each package that a path dependency reaches from it. [`packages`]
/// checks the package list against the checkout's manifests; [`build_sources`] lists the
/// packages' tracked files.
pub const PACKAGES: [&str; 3] = [COMPILED[0], COMPILED[1], "crates/kept-threads"];
const MANIFEST: &str = MANIFESTS[0];
/// `cargo kani --lib` builds dependencies from these tables for the library and its build script.
const BUILT_TABLES: [&str; 3] = ["dependencies", "build-dependencies", "build_dependencies"];
/// The bound on the run of `git ls-files`, counted on the monotonic clock from the capture's start.
pub const GIT_SECONDS: u64 = 60;

/// `compiled_sources` returns [`MANIFESTS`], then each name that
/// `git -C <top> --work-tree=. ls-files -z --` lists
/// for the pathspecs `<top>/crates/kestrike`, `<top>/crates/spdk-sys` and `top.join(root)` for each
/// `root` in `extra`, sorted component by component; every
/// path is relative to `top`. `--work-tree=.` pins Git's work tree to `top`, overriding
/// `core.worktree`, and `listed` sets [`CEILING`] to the value of [`ceiling`] for `top`.
/// For a nonempty relative `top`, `listed` first joins `top` to the
/// working directory, so Git resolves the package paths under the directory named by `-C`. Git
/// starts in `environ` after [`unredirected`] removes [`crate::git::REPOSITORY_VARIABLES`] from
/// the child environment, with this process's standard input and both output streams captured under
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
///
/// A `top` below the top level of the repository Git finds from it gives `<words>` of the form
/// `<top> is not the top level of its repository, <level>`, and an error of [`ceiling`] gives its
/// message as `<words>`. A listing that names no file is the tool failure `git ls-files lists no
/// file of the compiled packages`.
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
    if tracked.is_empty() {
        return Err(tool_failure(
            "git ls-files lists no file of the compiled packages".to_owned(),
        ));
    }
    tracked.sort();
    Ok(MANIFESTS.iter().map(PathBuf::from).chain(tracked).collect())
}

/// `build_sources` returns [`MANIFEST`] first, then the manifests of packages reached by
/// [`packages`], then, in the order of [`compiled_sources`], the tracked paths of [`PACKAGES`]
/// and each tracked path at or below a path of `read` outside those packages. `read` holds the
/// paths a build read below the top, relative to it, as [`super::built::Built::below`] returns
/// them.
///
/// # Errors
///
/// `build_sources` propagates errors from [`packages`] and [`compiled_sources`]. It returns a
/// tool failure for a reached member of [`PACKAGES`] with no tracked descendant, for a package of
/// [`PACKAGES`] with a tracked descendant but outside the reach of [`packages`], and for a
/// path of `read` with no tracked file at or below it.
pub fn build_sources(
    top: &Path,
    environ: &Environ,
    read: &[String],
) -> Result<Vec<PathBuf>, Error> {
    let reached = packages(top)?;
    let inside = |path: &&str| {
        PACKAGES
            .iter()
            .any(|package| Path::new(path).starts_with(package))
    };
    let roots: Vec<&str> = PACKAGES[COMPILED.len()..]
        .iter()
        .copied()
        .chain(read.iter().map(String::as_str).filter(|path| !inside(path)))
        .collect();
    let sources = compiled_sources(top, environ, &roots)?;
    let tracked = &sources[MANIFESTS.len()..];
    for package in PACKAGES {
        let below = |path: &PathBuf| path.starts_with(package) && path != Path::new(package);
        match (reached.contains(&package), tracked.iter().any(below)) {
            (true, false) => {
                return Err(tool_failure(format!(
                    "git ls-files lists no file of the compiled package {package}"
                )));
            }
            (false, true) => {
                return Err(tool_failure(format!(
                    "git ls-files lists files of {package}, a package the judge reads, and no \
                     path dependency reaches it from {}: the judge's list names a package the \
                     build does not compile",
                    PACKAGES[0]
                )));
            }
            _ => {}
        }
    }
    for path in read {
        if !tracked.iter().any(|file| file.starts_with(path)) {
            return Err(tool_failure(format!(
                "the build read {} below the checkout, and Git tracks no file at or below it, \
                 so no receipt can bind that input",
                Text::from(path.as_str()).repr()
            )));
        }
    }
    let held = |file: &&PathBuf| {
        PACKAGES.iter().any(|package| file.starts_with(package))
            || read.iter().any(|path| file.starts_with(path))
    };
    let kept: Vec<PathBuf> = tracked.iter().filter(held).cloned().collect();
    for file in &kept {
        let read = read.iter().any(|path| file.starts_with(path));
        let link = std::fs::symlink_metadata(top.join(file));
        if read && link.is_ok_and(|entry| entry.file_type().is_symlink()) {
            return Err(tool_failure(format!(
                "{} is a symbolic link among the inputs the build read, and the judge reads an \
                 input through no link",
                text_of(file).repr()
            )));
        }
        let lone = file.parent() == Some(Path::new(""));
        if lone && file.to_str().is_some_and(super::judge::binds) {
            return Err(tool_failure(format!(
                "the build read {} at the checkout's top, and a receipt binds an evidence file \
                 under that name",
                text_of(file).repr()
            )));
        }
    }
    let manifests = std::iter::once(PathBuf::from(MANIFEST))
        .chain(reached.iter().map(|package| manifest_of(package).into()));
    Ok(manifests.chain(kept).collect())
}

fn manifest_of(package: &str) -> String {
    format!("{package}/{MANIFEST}")
}

/// `inexact` flags a path name that Cargo's dependency record cannot represent exactly: one with
/// white space other than a space, with a space at its end, or with a step that ends in a backslash.
pub fn inexact(name: &str) -> bool {
    name.split('/').any(|step| step.ends_with('\\'))
        || name.ends_with(' ')
        || name.chars().any(|held| held.is_whitespace() && held != ' ')
}

/// `check_names` refuses a checkout in which Git tracks a name that [`inexact`] flags.
///
/// # Errors
///
/// If `git ls-files` fails, `check_names` returns a tool failure with its diagnostic. If
/// [`inexact`] flags a listed name, `check_names` returns a tool failure identifying the first
/// such name.
pub fn check_names(top: &Path, environ: &Environ) -> Result<(), Error> {
    let limit = Duration::from_secs(GIT_SECONDS);
    let names = listed(top, environ, &[""], limit, &INTERRUPT).map_err(|words| {
        tool_failure(format!(
            "git ls-files cannot list the checkout's names: {words}"
        ))
    })?;
    let mut names = names.split(|byte| *byte == 0).map(String::from_utf8_lossy);
    match names.find(|name| inexact(name)) {
        None => Ok(()),
        Some(name) => Err(tool_failure(format!(
            "Git tracks {}, a name that Cargo's dependency record cannot state: it holds white \
             space other than a space, ends in a space, or has a step that ends in a backslash",
            Text::from(&*name).repr()
        ))),
    }
}

pub fn manifests() -> Vec<String> {
    std::iter::once(MANIFEST.to_owned())
        .chain(PACKAGES.map(manifest_of))
        .collect()
}

/// `listed` returns Git's standard output when Git exits 0 and capture of both streams succeeds
/// within `limit` while `interrupt` holds no signal, or an error message otherwise. When Git exits
/// with a nonzero status and [`below`] reports a mismatch for the output of `git -C <top>` with
/// [`LEVEL`], `listed` returns that mismatch.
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
    let ceiling = ceiling(&top, environ)?;
    let output = captured(environ, limit, interrupt, |git| {
        git.arg("-C")
            .arg(&top)
            .arg("--work-tree=.")
            .args(["ls-files", "-z", "--"])
            .args(COMPILED.iter().chain(extra).map(|root| top.join(root)));
        if let Some(ceiling) = &ceiling {
            git.env(CEILING, ceiling);
        }
    })?;
    if !output.status.success() {
        let found = captured(environ, limit, interrupt, |git| {
            git.arg("-C").arg(&top).args(LEVEL);
        });
        if let Some(refusal) = found.ok().and_then(|found| below(&top, &found)) {
            return Err(refusal);
        }
    }
    exited(output)
}

fn captured(
    environ: &Environ,
    limit: Duration,
    interrupt: &Interrupt,
    mut set: impl FnMut(&mut Command),
) -> Result<Output, String> {
    let mut child = git_spawned(environ, |git| {
        unredirected(git);
        set(git);
        git.stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(|error| format!("git cannot start: {error}"))?;
    match process::captured_from(&mut child, limit, interrupt) {
        Ok(Ok(Some(output))) => Ok(output),
        Ok(Ok(None)) => Err(format!(
            "git ls-files did not end within {} seconds",
            limit.as_secs_f64()
        )),
        Ok(Err(error)) if lost(&error) => Err(format!("its capture failed: {error}")),
        Ok(Err(error)) => Err(ended(child, format!("its capture failed: {error}"))),
        Err(Interrupted(signal)) => Err(format!("signal {signal} interrupted it")),
    }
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

/// The names a `kani::` path in a declared source may continue with.
const ADMITTED: [&str; 5] = [PROOF, "any", "assume", "cover", "unwind"];
const PROOF: &str = "proof";
/// The manifest tables `cargo kani` reads verification flags from.
const KANI_TABLES: [&[&str]; 3] = [
    &["workspace", "metadata", "kani"],
    &["package", "metadata", "kani"],
    &["kani"],
];
const DEPENDENCY_TABLES: [&str; 5] = [
    "dependencies",
    "dev-dependencies",
    "dev_dependencies",
    "build-dependencies",
    "build_dependencies",
];
/// The stack of the thread that parses a manifest and drops its tree. Dotted keys inside nested
/// inline tables build a tree thousands of tables deep, and its drop takes one call per table.
const STACK: usize = 64 << 20;

/// Rust whitespace between tokens: Python's `\s` with U+200E and U+200F.
static GAP: LazyLock<String> =
    LazyLock::new(|| format!(r"[{}\x{{200E}}\x{{200F}}]", &SPACE[1..SPACE.len() - 1]));
static KANI_PATH: LazyLock<Regex> = LazyLock::new(|| {
    let gap = GAP.as_str();
    compiled(&format!(r"(?s)kani{gap}*::{gap}*({WORD}+|.)"))
});
static KANI_ALIAS: LazyLock<Regex> = LazyLock::new(|| {
    let gap = GAP.as_str();
    compiled(&format!(r"kani{gap}+as{gap}+{WORD}"))
});
static KANI_CRATE: LazyLock<Regex> = LazyLock::new(|| {
    let gap = GAP.as_str();
    compiled(&format!(r"extern{gap}+crate{gap}+((?:r#)?kani{WORD}*)"))
});
static KANITOOL: LazyLock<Regex> = LazyLock::new(|| compiled("kanitool"));
static PROOF_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    let gap = GAP.as_str();
    compiled(&format!(r"#{gap}*\[{gap}*(?:::{gap}*)?(?:r#)?\z"))
});
static PROOF_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    let gap = GAP.as_str();
    compiled(&format!(
        r#"\A{gap}*(?:\({gap}*\){gap}*)?\]{gap}*(?:#{gap}*\[[^\]]*\]{gap}*)*(?:pub(?:{gap}*\([^)]*\))?{gap}+)?(?:(?:const|async|unsafe){gap}+)*(?:extern{gap}+(?:"[^"]*"{gap}*)?)?fn{gap}+(?:r#)?({WORD}+)"#
    ))
});

/// `Proved` pairs a declared source with its recorded proof names.
pub type Proved = (Text, Vec<String>);

fn text_of(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

fn unreadable(error: Unreadable) -> Error {
    match error {
        Unreadable::Io(error) => Error::Os(error.into_error()),
        Unreadable::NotUtf8(refusal) => tool_failure(refusal.to_string()),
    }
}

/// # Errors
///
/// A read error yields [`Error::Os`]. Invalid UTF-8, a line or table that configures Kani, and
/// text that does not parse as TOML are tool failures.
pub fn check_manifests(top: &Path) -> Result<(), Error> {
    walked(top, true).map(drop)
}

/// `packages` returns the members of [`PACKAGES`] reached by the manifest walk, in [`PACKAGES`]
/// order.
pub fn packages(top: &Path) -> Result<Vec<&'static str>, Error> {
    walked(top, false)
}

fn walked(top: &Path, judged: bool) -> Result<Vec<&'static str>, Error> {
    let shared = stated(top, MANIFEST, judged)?;
    let mut reached = vec![PACKAGES[0]];
    admit(&mut reached, MANIFEST, "", &shared.named, &shared.shared)?;
    let mut next = 0;
    while let Some(&package) = reached.get(next) {
        next += 1;
        let manifest = manifest_of(package);
        let named = stated(top, &manifest, judged)?.named;
        admit(&mut reached, &manifest, package, &named, &shared.shared)?;
    }
    Ok(PACKAGES
        .into_iter()
        .filter(|package| reached.contains(package))
        .collect())
}

enum Place {
    Below(String),
    Shared(String),
}

#[derive(Default)]
struct Stated {
    named: Vec<(String, Place)>,
    shared: BTreeMap<String, Option<String>>,
}

fn stated(top: &Path, manifest: &str, judged: bool) -> Result<Stated, Error> {
    let path = top.join(manifest);
    let text = utf8_text(&path).map_err(unreadable)?;
    let name = if judged {
        path.file_name().map_or_else(Text::new, Text::from_os)
    } else {
        Text::from(manifest)
    };
    if judged {
        for (number, line) in Text::from(text.as_str()).splitlines().iter().enumerate() {
            let line = line.to_str().expect("a line of a UTF-8 text is UTF-8");
            let code = line.split_once('#').map_or(line, |(code, _)| code);
            if code.to_lowercase().contains("kani") && !code.contains("cfg(kani)") {
                return Err(tool_failure(format!(
                    "{name}:{} configures Kani: {}",
                    number + 1,
                    Text::from(code).strip().repr()
                )));
            }
        }
    }
    on_stack(|| {
        let document = syntax(&text, &name)?;
        if judged {
            configured(document.get_ref(), &name)?;
        }
        local(document.get_ref(), manifest)
    })
    .map_err(Error::Os)?
}

fn admit(
    reached: &mut Vec<&'static str>,
    manifest: &str,
    directory: &str,
    named: &[(String, Place)],
    shared: &BTreeMap<String, Option<String>>,
) -> Result<(), Error> {
    let mut found = Vec::new();
    for (entry, place) in named {
        let written = match place {
            Place::Below(path) => Path::new(directory).join(path),
            Place::Shared(key) => match shared.get(key) {
                Some(Some(path)) => PathBuf::from(path),
                Some(None) => continue,
                None => {
                    return Err(tool_failure(format!(
                        "{manifest} takes {entry} from the workspace, and {MANIFEST} names no \
                         such dependency, so the judge cannot tell whether it is a local package"
                    )));
                }
            },
        };
        let Some(local) = folded(&written) else {
            return Err(tool_failure(format!(
                "{manifest} gives {entry} the path {}, which is absolute or climbs above the \
                 checkout, so the judge cannot read the package",
                text_of(&written).repr()
            )));
        };
        let Some(package) = PACKAGES
            .into_iter()
            .find(|package| Path::new(package) == local)
        else {
            return Err(tool_failure(format!(
                "{manifest} names the local package {} in {entry}, outside the packages the \
                 judge reads, {}: a build of {} compiles it, and the judge neither scans nor \
                 hashes its sources",
                local.display(),
                PACKAGES.join(", "),
                PACKAGES[0]
            )));
        };
        if !reached.contains(&package) && !found.contains(&package) {
            found.push(package);
        }
    }
    found.sort_by_key(|package| PACKAGES.iter().position(|listed| listed == package));
    reached.extend(found);
    Ok(())
}

fn local(parsed: &DeTable<'_>, manifest: &str) -> Result<Stated, Error> {
    let mut stated = Stated::default();
    if manifest != MANIFEST {
        let package = holder(parsed.get("package").map(Spanned::get_ref));
        let own = if parsed.get("workspace").is_some() {
            Some("workspace")
        } else if package.is_some_and(|package| package.get("workspace").is_some()) {
            Some("package.workspace")
        } else {
            None
        };
        if let Some(key) = own {
            return Err(tool_failure(format!(
                "{manifest} holds {key}, a workspace of its own, and the judge reads the \
                 dependencies a workspace gives from the {MANIFEST} at the top alone"
            )));
        }
    }
    let mut holders = vec![(String::new(), Some(parsed))];
    for (name, spec) in members(parsed.get("target")) {
        holders.push((format!("target.{name}."), holder(Some(spec))));
    }
    for (scope, table) in holders {
        for kind in BUILT_TABLES {
            for (key, spec) in members(table.and_then(|table| table.get(kind))) {
                let entry = format!("{scope}{kind}.{key}");
                if let Some(place) = placed(spec, key, manifest, &entry)? {
                    stated.named.push((entry, place));
                }
            }
        }
    }
    let workspace = holder(parsed.get("workspace").map(Spanned::get_ref));
    for (key, spec) in members(workspace.and_then(|workspace| workspace.get("dependencies"))) {
        let entry = format!("workspace.dependencies.{key}");
        let path = match placed(spec, key, manifest, &entry)? {
            Some(Place::Below(path)) => Some(path),
            Some(Place::Shared(_)) => return Err(unplaced(manifest, &entry)),
            None => None,
        };
        stated.shared.insert(key.to_owned(), path);
    }
    if manifest != MANIFEST {
        return Ok(stated);
    }
    let mut replaced = vec![("replace".to_owned(), members(parsed.get("replace")))];
    if let Some(DeValue::Table(patch)) = parsed.get("patch").map(Spanned::get_ref) {
        for (source, entries) in patch {
            replaced.push((
                format!("patch.{}", source.get_ref()),
                members(Some(entries)),
            ));
        }
    }
    for (scope, entries) in replaced {
        for (key, spec) in entries {
            let entry = format!("{scope}.{key}");
            match placed(spec, key, manifest, &entry)? {
                Some(place @ Place::Below(_)) => stated.named.push((entry, place)),
                Some(Place::Shared(_)) => return Err(unplaced(manifest, &entry)),
                None => {}
            }
        }
    }
    Ok(stated)
}

fn placed(
    spec: &DeValue<'_>,
    key: &str,
    manifest: &str,
    entry: &str,
) -> Result<Option<Place>, Error> {
    let spec = match spec {
        DeValue::String(_) => return Ok(None),
        DeValue::Table(spec) => spec,
        _ => return Err(unplaced(manifest, entry)),
    };
    if spec.get("base").is_some() {
        return Err(tool_failure(format!(
            "{manifest} gives {entry} a base, which places its path below a directory that the \
             manifest does not state, so the judge cannot place the package"
        )));
    }
    match spec.get("workspace").map(Spanned::get_ref) {
        Some(DeValue::Boolean(true)) => return Ok(Some(Place::Shared(key.to_owned()))),
        Some(_) => return Err(unplaced(manifest, entry)),
        None => {}
    }
    match spec.get("path").map(Spanned::get_ref) {
        Some(DeValue::String(path)) => {
            let path: &str = path.as_ref();
            Ok(Some(Place::Below(path.to_owned())))
        }
        Some(_) => Err(unplaced(manifest, entry)),
        None => Ok(None),
    }
}

fn unplaced(manifest: &str, entry: &str) -> Error {
    tool_failure(format!(
        "{manifest} states {entry} in a form the judge cannot place: a dependency is a version \
         text or a table, its path a text and its workspace member true, and a workspace's own \
         entry, a patch and a replacement inherit nothing"
    ))
}
/// `on_stack` runs `work` on a scoped thread with a stack of [`STACK`] bytes and joins it. The
/// caller receives the returned `T` or resumes the thread's panic.
fn on_stack<T: Send>(work: impl FnOnce() -> T + Send) -> std::io::Result<T> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, work)?;
        Ok(worker
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    })
}

/// `parsed_manifest` refuses as unparsed a text that opens with U+FEFF and an integer with a radix
/// prefix and an empty digit text, both of which [`DeTable::parse`] returns as parsed.
fn syntax<'t>(text: &'t str, name: &dyn std::fmt::Display) -> Result<Spanned<DeTable<'t>>, Error> {
    let unparsed = |error: &str| tool_failure(format!("{name} does not parse: {error}"));
    if text.starts_with('\u{feff}') {
        return Err(unparsed("a byte order mark opens the document"));
    }
    let document = DeTable::parse(text).map_err(|error| unparsed(error.message()))?;
    if (document.get_ref().values()).any(|value| digitless(value.get_ref())) {
        return Err(unparsed("an integer has no digit after its radix prefix"));
    }
    Ok(document)
}

fn configured(parsed: &DeTable<'_>, name: &Text) -> Result<(), Error> {
    for keys in KANI_TABLES {
        if nested(parsed, keys).is_some() {
            return Err(tool_failure(format!(
                "{name} configures Kani in {}",
                keys.join(".")
            )));
        }
    }
    if let Some(renamed) = kani_dependency(parsed) {
        return Err(tool_failure(format!(
            "{name} configures Kani in {renamed}: a dependency whose name or package starts with \
             kani gives a crate a name the source rule reads as another crate"
        )));
    }
    Ok(())
}

fn digitless(value: &DeValue<'_>) -> bool {
    match value {
        DeValue::Integer(integer) => integer.as_str().is_empty(),
        DeValue::Array(items) => items.into_iter().any(|item| digitless(item.get_ref())),
        DeValue::Table(table) => table.values().any(|item| digitless(item.get_ref())),
        _ => false,
    }
}

/// `nested` follows `keys` from `parsed` through tables and gives the value at the last key.
fn nested<'a, 'i>(parsed: &'a DeTable<'i>, keys: &[&str]) -> Option<&'a DeValue<'i>> {
    let (first, rest) = keys.split_first()?;
    let mut value = parsed.get(*first)?.get_ref();
    for key in rest {
        let DeValue::Table(table) = value else {
            return None;
        };
        value = table.get(*key)?.get_ref();
    }
    Some(value)
}

type Entries<'a, 'i> = Vec<(&'a str, &'a DeValue<'i>)>;

/// `members` gives the entries of `value` where it is a table, ordered by the offset of each key
/// in the text, and an empty list for any other value.
fn members<'a, 'i>(value: Option<&'a Spanned<DeValue<'i>>>) -> Entries<'a, 'i> {
    let Some(DeValue::Table(table)) = value.map(Spanned::get_ref) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = table.iter().collect();
    entries.sort_by_key(|(key, _)| key.span().start);
    entries
        .into_iter()
        .map(|(key, value)| (key.get_ref().as_ref(), value.get_ref()))
        .collect()
}

fn holder<'a, 'i>(value: Option<&'a DeValue<'i>>) -> Option<&'a DeTable<'i>> {
    match value {
        Some(DeValue::Table(table)) => Some(table),
        _ => None,
    }
}

/// `kani_dependency` gives `TABLE.NAME` for the first dependency whose name, or whose `package`
/// where that is a string, starts with `kani` in any letter case. The tables are those of
/// [`DEPENDENCY_TABLES`] at top level, under `workspace` and under each `target`, then each source
/// of `patch`. Cargo binds a dependency's crate name to its key, so `k = { package = "kani" }`
/// lets a source spell Kani's crate `k::`.
fn kani_dependency<'i>(parsed: &DeTable<'i>) -> Option<String> {
    let mut holders: Vec<(Vec<&str>, Option<&DeTable<'i>>)> = vec![
        (Vec::new(), Some(parsed)),
        (
            vec!["workspace"],
            holder(parsed.get("workspace").map(Spanned::get_ref)),
        ),
    ];
    for (name, spec) in members(parsed.get("target")) {
        holders.push((vec!["target", name], holder(Some(spec))));
    }
    let mut tables: Vec<(Vec<&str>, Entries<'_, '_>)> = Vec::new();
    for (scope, table) in &holders {
        for kind in DEPENDENCY_TABLES {
            let entries = members(table.and_then(|table| table.get(kind)));
            tables.push(([scope.as_slice(), &[kind]].concat(), entries));
        }
    }
    if let Some(DeValue::Table(patch)) = parsed.get("patch").map(Spanned::get_ref) {
        let mut sources: Vec<_> = patch.iter().collect();
        sources.sort_by_key(|(key, _)| key.span().start);
        for (source, entries) in sources {
            tables.push((
                vec!["patch", source.get_ref().as_ref()],
                members(Some(entries)),
            ));
        }
    }
    let kani = |text: &str| text.to_lowercase().starts_with("kani");
    for (scope, entries) in tables {
        for (name, spec) in entries {
            let package = match spec {
                DeValue::Table(spec) => match spec.get("package").map(Spanned::get_ref) {
                    Some(DeValue::String(package)) => kani(package),
                    _ => false,
                },
                _ => false,
            };
            if kani(name) || package {
                return Some([scope.as_slice(), &[name]].concat().join("."));
            }
        }
    }
    None
}

/// `check_surface` reads every `.rs` file and every declared source that [`build_sources`] lists
/// for `read`. If the raw text
/// contains `kani`, the check rejects a first line beginning with `#!` unless it begins with `#![`
/// (after an optional BOM), a raw string glued to the preceding token, and a Kani spelling outside
/// the admitted names or the declared sources. The check reads the text with its comments blanked
/// and its strings kept; a `cfg(not(kani))` or `cfg!(kani)` switch, a macro that builds a path from
/// the crate's name, an admitted item re-exported from a declared source, a local item or import
/// named `kani`, a local `assert` or `panic` macro and a source included under another extension
/// pass it.
///
/// The lane lists and runs the harnesses of the package's library target alone, so the check
/// rejects a `kani::` path in a declared source outside that target's default layout. The path
/// rule reads the package's manifest and the source's path. A file under `src` that meets the
/// target-layout conditions passes the rule, whether or not a module of the library declares it.
///
/// # Errors
///
/// `check_surface` returns a tool failure for the first violation. It also returns an error if
/// listing sources or reading a `.rs` file or the package's manifest fails.
pub fn check_surface(
    top: &Path,
    expected: &Declaration,
    read: &[String],
) -> Result<Vec<Proved>, Error> {
    check_surface_in(top, expected, &std::env::vars_os().collect(), read)
}

pub(crate) fn check_surface_in(
    top: &Path,
    expected: &Declaration,
    environ: &Environ,
    read: &[String],
) -> Result<Vec<Proved>, Error> {
    let mut proved = Vec::new();
    let declared: Vec<(&Text, PathBuf)> = expected
        .sources
        .iter()
        .filter_map(|name| Some((name, top.join(name.to_os()?))))
        .collect();
    let roots: std::cell::OnceCell<Vec<PathBuf>> = std::cell::OnceCell::new();
    let listed: Vec<PathBuf> = build_sources(top, environ, read)?
        .into_iter()
        .map(|path| top.join(path))
        .collect();
    let recorded: BTreeSet<&Path> = read.iter().map(Path::new).collect();
    for path in &listed {
        let relative = path.strip_prefix(top).unwrap_or(path);
        let named = declared.iter().any(|(_, held)| held == path);
        let rust = path.extension().is_some_and(|extension| extension == "rs");
        if !(rust || named || recorded.contains(relative)) {
            continue;
        }
        let raw = match source_text(path) {
            Ok(raw) => raw,
            Err(Unreadable::NotUtf8(_)) if !(rust || named) => continue,
            Err(error) => return Err(unreadable(error)),
        };
        if !raw.contains("kani") {
            continue;
        }
        let source = text_of(relative);
        let opening = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        if opening.starts_with("#!") && !opening.starts_with("#![") {
            return Err(tool_failure(format!(
                "{source}:1 starts with a `#!` line other than `#![`, which rustc can drop as a \
                 shebang while the comment lexer reads it as code"
            )));
        }
        if let Some((_, begin, _)) = raw
            .match_indices('r')
            .any(|(at, _)| glued(&raw, at))
            .then(|| lexemes(&raw))
            .into_iter()
            .flatten()
            .find(|&(_, begin, _)| glued(&raw, begin))
        {
            return Err(tool_failure(format!(
                "{} opens a raw string directly after a quote, `#` or non-ASCII character, where \
                 rustc can read the `r` as the end of the token before it and the comment lexer \
                 reads a raw string",
                located(&source, &raw, begin)
            )));
        }
        let text = code_text(&raw, relative).map_err(|error| tool_failure(error.to_string()))?;
        let library = || {
            if !in_library(relative, &[]) {
                return Ok(false);
            }
            match roots.get() {
                Some(roots) => Ok(in_library(relative, roots)),
                None => {
                    let read = target_roots(top)?;
                    Ok(in_library(relative, roots.get_or_init(|| read)))
                }
            }
        };
        if let Some(names) = check_spellings(&source, &text, named, &library)? {
            proved.push((source, names));
        }
    }
    for (name, path) in &declared {
        if listed.contains(path) {
            continue;
        }
        match std::fs::symlink_metadata(path) {
            Ok(_) => {
                return Err(tool_failure(format!(
                    "the declared source {name} stands in the checkout outside the files the \
                     judge scans, so no rule reads it"
                )));
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(Error::Os(error)),
        }
    }
    Ok(proved)
}

/// `target_roots` returns the root file of each binary, test, example and bench target that the
/// manifest of the package names by `path`, relative to `top` and with each `.` and `..` folded.
///
/// # Errors
///
/// A read error yields [`Error::Os`]. Invalid UTF-8 and text that does not parse as TOML are tool
/// failures.
fn target_roots(top: &Path) -> Result<Vec<PathBuf>, Error> {
    let name = MANIFESTS[1];
    let text = utf8_text(&top.join(name)).map_err(unreadable)?;
    on_stack(|| {
        let document = syntax(&text, &name)?;
        let mut roots = Vec::new();
        for kind in ["bin", "test", "example", "bench"] {
            let Some(DeValue::Array(targets)) = document.get_ref().get(kind).map(Spanned::get_ref)
            else {
                continue;
            };
            for target in targets {
                if let DeValue::Table(target) = target.get_ref()
                    && let Some(DeValue::String(path)) = target.get("path").map(Spanned::get_ref)
                {
                    let written = Path::new(COMPILED[0]).join(path.as_ref());
                    let named = match target.get("name").map(Spanned::get_ref) {
                        Some(DeValue::String(named)) => Text::from(named.as_ref()).repr(),
                        _ => "with no name".to_owned(),
                    };
                    let root = folded(&written).ok_or_else(|| {
                        tool_failure(format!(
                            "{name} gives the {kind} target {named} the path {}, which is \
                             absolute or climbs above the checkout, so the library rule cannot \
                             place its root",
                            Text::from(path.as_ref()).repr()
                        ))
                    })?;
                    if let Some(link) = linked(top, &written).or_else(|| linked(top, &root)) {
                        return Err(tool_failure(format!(
                            "{name} gives the {kind} target {named} the path {}, which passes \
                             through the symbolic link {}, so the library rule cannot place its \
                             root",
                            Text::from(path.as_ref()).repr(),
                            link.display()
                        )));
                    }
                    roots.push(root);
                }
            }
        }
        Ok(roots)
    })
    .map_err(Error::Os)?
}

pub(super) fn linked(top: &Path, written: &Path) -> Option<PathBuf> {
    let mut prefix = PathBuf::new();
    for component in written.components() {
        prefix.push(component);
        let read = std::fs::symlink_metadata(top.join(&prefix));
        if read.is_ok_and(|entry| entry.file_type().is_symlink()) {
            return Some(prefix);
        }
    }
    None
}

pub(super) fn folded(path: &Path) -> Option<PathBuf> {
    let mut folded = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if folded.pop() => {}
            std::path::Component::Normal(name) => folded.push(name),
            _ => return None,
        }
    }
    Some(folded)
}

/// `in_library` is true for a source of the package's library target, judged by its path
/// `relative` to the checkout's top: a file under the package's `src` directory that stands
/// outside `src/bin`, is not `src/main.rs` and is none of `roots`, the root files of the
/// package's other targets. A true result establishes path eligibility alone.
fn in_library(relative: &Path, roots: &[PathBuf]) -> bool {
    let source = Path::new(COMPILED[0]).join("src");
    let Some(relative) = folded(relative) else {
        return false;
    };
    relative.starts_with(&source)
        && !relative.starts_with(source.join("bin"))
        && relative != source.join("main.rs")
        && !roots.contains(&relative)
}
/// `glued` is true where a raw string opens at `begin`, an `r` before `#*"`, directly after a quote,
/// a `#` or a character outside ASCII, alone or behind a `b` or `c` prefix.
fn glued(raw: &str, begin: usize) -> bool {
    let rest = &raw[begin..];
    let Some(after) = rest.strip_prefix('r') else {
        return false;
    };
    if !after.trim_start_matches('#').starts_with('"') {
        return false;
    }
    let joins = |c: Option<char>| c.is_some_and(|c| matches!(c, '"' | '\'' | '#') || !c.is_ascii());
    let mut before = raw[..begin].chars().rev();
    match before.next() {
        Some('b' | 'c') => joins(before.next()),
        previous => joins(previous),
    }
}
fn located(source: &Text, text: &str, at: usize) -> String {
    format!("{source}:{}", text[..at].matches('\n').count() + 1)
}

/// `word_start` gives the first match of `regex` in `text` at or after `at` whose start follows a
/// character outside Python's word class or the start of `text`. Each pattern passed in opens with
/// a word character, so the check is Python's `\b` at the match's start.
fn word_start<'h>(regex: &Regex, text: &'h str, mut at: usize) -> Option<Captures<'h>> {
    loop {
        let found = regex.captures_at(text, at)?;
        let start = found.get_match().start();
        if !text[..start].chars().next_back().is_some_and(is_word) {
            return Some(found);
        }
        at = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
}

/// `check_spellings` reads the comment-blanked `text` of `source`; `declared` is whether the
/// declaration names the source, and `library` answers whether the source is the library
/// target's. `check_spellings` calls `library` for a declared source that holds a `kani::` path.
fn check_spellings(
    source: &Text,
    text: &str,
    declared: bool,
    library: &dyn Fn() -> Result<bool, Error>,
) -> Result<Option<Vec<String>>, Error> {
    let at = |found: &Captures<'_>| located(source, text, found.get_match().start());
    if let Some(tool) = captures_bounded(&KANITOOL, text, 0) {
        return Err(tool_failure(format!(
            "{} spells kanitool, the attribute namespace Kani's macros expand to, which reaches \
             Kani without an admitted kani:: name",
            at(&tool)
        )));
    }
    if let Some(krate) = word_start(&KANI_CRATE, text, 0) {
        return Err(tool_failure(format!(
            "{} declares extern crate {}, which can import Kani's macros without a kani:: path",
            at(&krate),
            &krate[1]
        )));
    }
    if let Some(alias) = word_start(&KANI_ALIAS, text, 0) {
        return Err(tool_failure(format!(
            "{} spells `kani as NAME`, which imports the crate under another name",
            at(&alias)
        )));
    }
    let mut from = 0;
    let mut proved = None;
    let literals: std::cell::OnceCell<Vec<(usize, usize)>> = std::cell::OnceCell::new();
    let quoted = |at: usize| {
        let spans = literals.get_or_init(|| {
            lexemes(text)
                .into_iter()
                .filter(|(kind, _, _)| matches!(kind, Lexeme::String | Lexeme::Char))
                .map(|(_, begin, end)| (begin, end))
                .collect()
        });
        spans.iter().any(|&(begin, end)| (begin..end).contains(&at))
    };
    while let Some(path) = word_start(&KANI_PATH, text, from) {
        from = path.get_match().end();
        if !declared {
            return Err(tool_failure(format!(
                "{} uses kani:: outside the declared sources",
                at(&path)
            )));
        }
        if !library()? {
            return Err(tool_failure(format!(
                "{} uses kani:: outside the sources of the library target, the one target whose \
                 harnesses the lane lists and runs",
                at(&path)
            )));
        }
        if !ADMITTED.contains(&&path[1]) {
            return Err(tool_failure(format!(
                "{} uses kani::{}, outside the admitted {}",
                at(&path),
                &path[1],
                ADMITTED.join(", ")
            )));
        }
        if &path[1] == PROOF {
            let found = path.get_match();
            let named = (!quoted(found.start()) && PROOF_HEAD.is_match(&text[..found.start()]))
                .then(|| PROOF_ITEM.captures(&text[found.end()..]))
                .flatten();
            proved
                .get_or_insert_with(Vec::new)
                .extend(named.map(|item| item[1].to_owned()));
        }
    }
    Ok(proved)
}

/// `check_config` applies the build-shaping rules of [`config_held`] to the entry that
/// [`Evidence::entry`] caches for `cargo-config.json`. Where that entry is an [`Entry::File`],
/// the judgment and the receipt's digest rest on that one read, whether `config_held` accepts its
/// bytes or refuses them; an error of `Evidence::entry` leaves the cache without an entry, and a
/// later call reads the file again. [`crate::genmc::evidence::check_config`], the GenMC check of
/// the same name, reads the file by its path.
///
/// # Errors
///
/// `check_config` returns the errors of [`Evidence::entry`], the refusals of [`config_held`] for the
/// text it parses, and these tool failures:
///
/// - `the lane left no recorded cargo configuration` for an absent or irregular entry;
/// - `the recorded cargo configuration is unreadable: stream did not contain valid UTF-8` for bytes
///   that are no UTF-8;
/// - `malformed evidence: the bytes of cargo-config.json were taken` for an entry whose bytes
///   [`Evidence::take`] handed to its caller.
pub fn check_config(evidence: &Evidence) -> Result<(), Error> {
    let name = "cargo-config.json";
    let entry = evidence.entry(OsStr::new(name))?;
    config_held(match &*entry {
        Entry::File { bytes, .. } => Some(
            std::str::from_utf8(bytes)
                .map(|text| newlines(text.to_owned()))
                .map_err(|_| Error::Value("stream did not contain valid UTF-8".to_owned())),
        ),
        Entry::Digest { .. } => Some(Err(Error::Runtime(format!(
            "the bytes of {name} were taken"
        )))),
        Entry::Absent | Entry::Irregular => None,
    })
}

/// `check_kani_config` refuses a recorded cargo configuration, `evidence/cargo-config.json`, that
/// sets `alias.kani`, which Cargo runs in place of the `cargo-kani` subcommand, or an `env` name
/// that starts with `KANI`, which reaches the Kani processes Cargo starts. A configuration that
/// parses to a JSON value other than an object passes.
///
/// # Errors
///
/// The check returns a tool failure for an unreadable configuration, a non-object `alias`, or
/// either prohibited setting. It returns [`Error::Type`] if a truthy `env` cannot be iterated, its
/// names cannot be sorted, or it meets a non-string name.
pub fn check_kani_config(evidence: &Evidence) -> Result<(), Error> {
    let config = evidence.json("cargo-config.json")?;
    let Value::Object(config) = &config else {
        return Ok(());
    };
    let empty = Value::Object(json::Object::new());
    let alias = config.get("alias").unwrap_or(&empty);
    let Value::Object(alias) = alias else {
        return Err(tool_failure(format!(
            "malformed evidence: the cargo configuration's alias is {}, where Cargo records a table",
            type_name(alias)
        )));
    };
    if let Some(kani) = alias.get("kani") {
        return Err(tool_failure(format!(
            "the cargo configuration sets alias.kani = {}, which runs in place of cargo-kani",
            repr(kani)
        )));
    }
    let env = config
        .get("env")
        .filter(|env| truthy(env))
        .unwrap_or(&empty);
    let names = iterated(env).ok_or_else(|| {
        Error::Type(format!(
            "the cargo configuration's env is a {}, which does not iterate",
            type_name(env)
        ))
    })?;
    let names = sorted(names.into_owned()).map_err(|_| {
        Error::Type("the cargo configuration's env holds names that do not order".to_owned())
    })?;
    for name in &names {
        let Value::String(name) = name else {
            return Err(Error::Type(format!(
                "the cargo configuration's env holds the {} {}, which has no startswith",
                type_name(name),
                repr(name)
            )));
        };
        if name.starts_with(&Text::from("KANI")) {
            return Err(tool_failure(format!(
                "the cargo configuration sets env.{name}, which redirects the Cargo-launched Kani \
                 processes"
            )));
        }
    }
    Ok(())
}
/// `check_inventory` refuses a `kani-list.json` listing of another shape than `cargo kani list
/// --format json` writes, one that reports a contract harness, and one whose standard harnesses,
/// sorted with repeats kept, differ from the declared harnesses.
///
/// # Errors
///
/// Each refusal is a tool failure.
pub fn check_inventory(expected: &Declaration, listing: &Value) -> Result<(), Error> {
    let Value::Object(listing) = listing else {
        return Err(tool_failure(format!(
            "kani-list.json holds a {}, where `cargo kani list` writes an object",
            type_name(listing)
        )));
    };
    let contracts = harnesses(listing, "contract-harnesses")?;
    if !contracts.is_empty() {
        return Err(tool_failure(format!(
            "the package lists the contract harnesses {}; the declaration names standard \
             harnesses only",
            quoted_list(contracts.iter().take(3))
        )));
    }
    let found = harnesses(listing, "standard-harnesses")?;
    let declared: Vec<Text> = expected
        .harnesses
        .keys()
        .map(|name| Text::from(name.as_str()))
        .collect();
    if found != declared {
        let found_set: BTreeSet<&Text> = found.iter().collect();
        let declared_set: BTreeSet<&Text> = declared.iter().collect();
        return Err(tool_failure(format!(
            "the package's harnesses differ from the declaration: missing {}, undeclared {}",
            quoted_list(declared_set.difference(&found_set).copied()),
            quoted_list(found_set.difference(&declared_set).copied())
        )));
    }
    Ok(())
}

pub fn check_listed(proved: &[Proved], listing: &Value) -> Result<(), Error> {
    let listed = match listing {
        Value::Object(listing) => keyed(listing),
        _ => Vec::new(),
    };
    let placed = |name: &Text| name.to_os().and_then(|path| folded(Path::new(&path)));
    let same = |one: &Text, other: &Text| matches!((placed(one), placed(other)), (Some(one), Some(other)) if one == other);
    let sources = || proved.iter().map(|(source, _)| source);
    if let Some(source) = sources().find(|source| !listed.iter().any(|(key, _)| same(key, source)))
    {
        return Err(tool_failure(format!(
            "the declared source {source} spells kani::{PROOF} and kani-list.json lists no \
             harness in it: the Kani build compiles no harness of that source"
        )));
    }
    if let Some((key, _)) =
        (listed.iter()).find(|(key, _)| !sources().any(|source| same(key, source)))
    {
        return Err(tool_failure(format!(
            "kani-list.json lists a harness in {}, which is no declared source that spells \
             kani::{PROOF}: the source rule read no harness there",
            key.repr()
        )));
    }
    for (source, names) in proved {
        let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for name in names {
            counts.entry(name).or_default().0 += 1;
        }
        let harnesses = listed
            .iter()
            .filter(|(key, _)| same(key, source))
            .flat_map(|(_, harnesses)| harnesses.iter());
        for harness in harnesses {
            let Value::String(harness) = harness else {
                continue;
            };
            let last = harness.to_str().and_then(|path| path.rsplit("::").next());
            let last = last.map(|last| last.strip_prefix("r#").unwrap_or(last));
            if let Some(count) = last.and_then(|last| counts.get_mut(last)) {
                count.1 += 1;
            }
        }
        let short = counts
            .into_iter()
            .find(|(_, (spelled, listed))| listed < spelled);
        if let Some((name, (spelled, listed))) = short {
            return Err(tool_failure(format!(
                "the declared source {source} spells kani::{PROOF} on {spelled} of its \
                 functions named {name}, and kani-list.json lists {listed} harnesses of that \
                 name in it: the Kani build leaves a proof of that source out"
            )));
        }
    }
    Ok(())
}

fn keyed(listing: &json::Object) -> Vec<(&Text, &Vec<Value>)> {
    let Some(Value::Object(files)) = listing.get("standard-harnesses") else {
        return Vec::new();
    };
    files
        .iter()
        .filter_map(|(file, names)| match names {
            Value::Array(names) if !names.is_empty() => Some((file, names)),
            _ => None,
        })
        .collect()
}

/// `harnesses` gives the sorted harness names of every file the listing's `key` maps, an empty
/// list where the key is absent.
fn harnesses(listing: &json::Object, key: &str) -> Result<Vec<Text>, Error> {
    let empty = Value::Object(json::Object::new());
    let found = listing.get(key).unwrap_or(&empty);
    let mut names = Vec::new();
    let shaped = match found {
        Value::Object(files) => files.iter().all(|(_, file)| match file {
            Value::Array(items) => items.iter().all(|item| {
                let Value::String(name) = item else {
                    return false;
                };
                names.push(name.clone());
                true
            }),
            _ => false,
        }),
        _ => false,
    };
    if !shaped {
        let shown: String = json::line(found).chars().take(80).collect();
        return Err(tool_failure(format!(
            "kani-list.json's {key} is {shown}, where `cargo kani list` writes a map of files to \
             lists of harness names"
        )));
    }
    names.sort();
    Ok(names)
}

fn quoted_list<'a>(names: impl IntoIterator<Item = &'a Text>) -> String {
    let quoted: Vec<String> = names.into_iter().map(Text::repr).collect();
    format!("[{}]", quoted.join(", "))
}

#[cfg(test)]
#[path = "surface_checks_tests.rs"]
mod tests;
