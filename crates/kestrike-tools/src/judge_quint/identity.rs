//! [`identity`] records the JDK, Node.js, Apalache and Quint a lane runs: each tool's path, the text
//! it prints for its version, the digest of its install tree, the Apalache version the installed
//! Quint launches, the caller's listing of the bound files and, for a shard, its run. It writes the
//! record as `identity.json` and its pin lines as `pins.txt` in the evidence directory.
//!
//! The record holds one call's paths, shard index and run, and bound-file listing. [`identity`]
//! digests each tree once and reads [`TAG_SOURCE`] and the registry once each through [`read_below`],
//! which refuses a link below its directory. [`identity`] resolves `--apalache` once and uses that
//! path as the record's `path` and as the digested root. [`identity`] waits for the Java, Node.js
//! and Quint version outputs and every tree's digest, then makes the evidence directory and writes
//! `identity.json` followed by `pins.txt`, each through [`write_output`], which preserves the
//! destination on refusal.
//!
//! [`identity`] starts each tool through [`spawned`] with exactly the caller-supplied environment.
//! It connects standard input to the null device and captures both output streams. For a tool named
//! without a `/`, [`spawned`] searches the supplied `PATH`. In the tool, a descriptor that lacks the
//! close-on-exec flag stays open, and a signal this process ignores, SIGPIPE excepted, stays
//! ignored. Each child has [`VERSION_LIMIT`] on the monotonic clock, starting when
//! [`captured_within`] begins, to exit and close both streams; past it the capture sends SIGKILL to
//! that child, reaps it and returns no output. The capture polls and signals the child by its id,
//! which names that child while this process is its one waiter and SIGCHLD keeps the default
//! disposition or a handler with `SA_NOCLDWAIT` clear; [`identity`] checks that disposition ahead
//! of each start and refuses the start under any other. A tool's text counts regardless of its exit
//! status. [`identity`] decodes each stream as strict UTF-8 and reads `\r\n` and a lone `\r` as
//! `\n`.
//!
//! `identity` acts with its caller's authority. It trusts, with their ancestors, the checkout's top,
//! the four tools' paths and install trees, the evidence directory and, for a relative path, the
//! working directory: it starts, digests, makes and writes by name, so a writer of one of those
//! directories can change what a later step finds.

use std::ffi::OsStr;
use std::fs::DirBuilder;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use super::architecture::label;
use super::installation::{REGISTRY, architecture, digest_error};
use super::models::{JUDGE, with_judge};
use super::readers::{read_below, read_json, write_output};
use super::run::{CI_RUN, HOST_RUN, Run, RunKind, shard_run};
use crate::classes::compiled;
use crate::environ::Environ;
use crate::genmc::evidence::resolved as followed;
use crate::genmc::refusal::{Error, openable, tool_failure};
use crate::guest_binder::VERSION_LIMIT;
use crate::install_digest::{InstallDigest, install_digest};
use crate::json::{self, Integer, Object, Value};
use crate::paths::{join, parent_os, parts_os, pure_bytes};
use crate::process::{Interrupt, Overlong, captured_within, refuse_ignored_sigchld, spawned};
use crate::python::str_of;
use crate::text::{self, Text, text};

/// The directory of the sources whose digest the member [`JUDGE`] of the record's `models` holds.
const JUDGE_SOURCES: &str = "crates/kestrike-tools/src/judge_quint";

/// The file below the `node_modules` root whose text names the Apalache version Quint launches.
const TAG_SOURCE: &str = "@informalsystems/quint/dist/src/apalache.js";

static TAG: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"DEFAULT_APALACHE_VERSION_TAG = '([^']+)'"));

/// The texts of `--java`, `--node`, `--apalache`, `--quint` and `--evidence`, each as its caller
/// gave it. The record holds `java`, `node` and `quint` as given and `apalache` resolved.
#[derive(Clone, Copy, Debug)]
pub struct Paths<'a> {
    pub java: &'a OsStr,
    pub node: &'a OsStr,
    pub apalache: &'a OsStr,
    pub quint: &'a OsStr,
    pub evidence: &'a OsStr,
}

/// A shard's index and the values of `GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT` and `QUINT_HOST_RUN`,
/// each present or absent, from which [`shard_run`] reads its run. The record holds `index` as
/// given.
#[derive(Clone, Copy, Debug)]
pub struct Shard<'a> {
    pub index: usize,
    pub run_id: Option<&'a Text>,
    pub attempt: Option<&'a Text>,
    pub host: Option<&'a Text>,
}

struct Tool {
    version: String,
    install: InstallDigest,
}

struct Installation {
    java: Tool,
    node: Tool,
    /// `--apalache` with its links resolved.
    distribution: PathBuf,
    apalache: InstallDigest,
    quint: Tool,
    /// The version [`TAG`] captures in [`TAG_SOURCE`], or null.
    launched: Value,
}

/// `identity` runs these steps in order and returns at the first error:
///
/// 1. With a shard, [`shard_run`] reads the run from `run_id`, `attempt` and `host`.
/// 2. For a relative `paths.quint`, `identity` prepends the working directory. It uses the
///    resulting absolute path's second lexical parent as the `node_modules` root.
/// 3. `identity` runs `<java> -version` and keeps the first line of its text, split where
///    `str.splitlines()` splits, or the empty text. It digests the second parent of the resolved
///    `paths.java` as the JDK tree.
/// 4. `identity` runs `<node> --version` and keeps its whole text. It digests the second parent of
///    the resolved `paths.node` as the Node.js tree.
/// 5. `identity` resolves `paths.apalache`, records the resolved path and digests that directory.
/// 6. `identity` digests the `node_modules` tree; [`TAG_SOURCE`] below that root gives the launched
///    Apalache version, the first capture of `DEFAULT_APALACHE_VERSION_TAG = '([^']+)'` or null;
///    `<quint> --version` then gives its whole text.
/// 7. `identity` accepts the listing in `models` or returns its error unchanged, and records it as
///    [`with_judge`] gives it. It then reads the registry below `top`, by which the record's trees have
///    the [`architecture`] that the pin lines name.
/// 8. `identity` creates the evidence directory and any missing parent directories.
/// 9. With a shard, `identity` adds the member `shard`: `index`; `ci` with the run and attempt, or
///    `host` with the run's name and `registry`, the SHA-256 of one read of the registry below
///    `top`; `output`, the resolved `<evidence>/quint`; and `executable`, the resolved
///    `paths.quint`.
/// 10. `identity` writes the record to `identity.json` with sorted keys, an indent of two and a
///     final line feed. It then writes `pins.txt`: one line each for the JDK and Node.js, each with the
///     [`label`] of that architecture behind the version, one each for Apalache and
///     Quint, one for each member of `models` whose name starts with `quint/`, in the listing's
///     order, and `- crates/kestrike-tools/src/judge_quint sha256 <digest>` with the member
///     [`JUDGE`] that [`with_judge`] adds.
///
/// A tool's text is its standard output followed by its standard error, each decoded on its own,
/// with `str.strip()` whitespace trimmed from both ends. `identity` completes steps 1 to 7 before
/// it creates a directory or a file. A failed write of `identity.json` preserves the destination,
/// and a failed write of `pins.txt` preserves the new `identity.json` and the prior state of
/// `pins.txt`. `identity` replaces both files in place using only the new record.
///
/// # Errors
///
/// A refusal of [`shard_run`], [`read_json`], [`read_below`] or [`write_output`] passes unchanged. `identity`
/// returns the tool failure `<tool> <flag> ran past the bound of <limit>` for a tool that holds a
/// stream open past [`VERSION_LIMIT`], and a tool failure with the sentence of
/// [`refuse_ignored_sigchld`] for a SIGCHLD disposition under which a child's exit cannot be read.
/// It returns [`Error::Os`] for a tool that cannot start, a failed capture, a working directory
/// that cannot be read, a failed walk or entry of [`install_digest`], a failed read of
/// [`TAG_SOURCE`] or the registry, a directory that cannot be made and a writer's fault. It returns
/// [`Error::Value`] `embedded null byte` for a NUL in a tool's path, in `paths.evidence` or where a
/// path is resolved, and [`Error::Value`] for invalid UTF-8 in a stream or [`TAG_SOURCE`], a tree
/// entry's name outside UTF-8 and pin lines that hold a lone surrogate, which UTF-8 cannot encode.
/// It returns [`Error::Index`] for a path with fewer than two parents, [`Error::Loop`] for a link
/// loop met where a path is resolved, and [`Error::Runtime`] for links nested past
/// [`crate::paths::DEPTH`] there.
pub fn identity(
    top: &Path,
    paths: &Paths<'_>,
    shard: Option<&Shard<'_>>,
    models: Result<&Object, Error>,
    environ: &Environ,
) -> Result<(), Error> {
    identity_within(top, paths, shard, models, environ, VERSION_LIMIT)
}

/// `identity_within` is [`identity`] with `limit` in place of [`VERSION_LIMIT`].
pub(super) fn identity_within(
    top: &Path,
    paths: &Paths<'_>,
    shard: Option<&Shard<'_>>,
    models: Result<&Object, Error>,
    environ: &Environ,
    limit: Duration,
) -> Result<(), Error> {
    let run = shard
        .map(|shard| shard_run(shard.run_id, shard.attempt, shard.host))
        .transpose()?;
    let modules = two_up(&absolute(paths.quint)?)?;
    let tool = |path: &OsStr, flag: &str| -> Result<Tool, Error> {
        let version = output(path, flag, environ, limit)?;
        let resolved = followed(Path::new(path))?;
        let install = digested(&two_up(resolved.as_os_str().as_bytes())?)?;
        Ok(Tool { version, install })
    };
    let mut java = tool(paths.java, "-version")?;
    java.version = first_line(&java.version).to_owned();
    let node = tool(paths.node, "--version")?;
    let distribution = followed(Path::new(paths.apalache))?;
    let apalache = digested(&distribution)?;
    let install = digested(&modules)?;
    let launched = apalache_tag(&modules)?;
    let version = output(paths.quint, "--version", environ, limit)?;
    let found = Installation {
        java,
        node,
        distribution,
        apalache,
        quint: Tool { version, install },
        launched,
    };
    let models = with_judge(models?);
    let mut record = found.record(paths, &models);
    let (registry, _) = read_json(top, Path::new(REGISTRY))?;
    let built_for = architecture(&registry, &record)?;
    let evidence = openable(Path::new(paths.evidence))?;
    DirBuilder::new()
        .recursive(true)
        .create(pure(evidence.as_os_str().as_bytes()))
        .map_err(Error::Os)?;
    if let (Some(shard), Some(run)) = (shard, &run) {
        let member = shard_member(top, paths, shard.index, run, evidence)?;
        record.insert("shard", member);
    }
    let mut written = json::indented_by_nonfinite(&Value::Object(record), 2);
    written.push('\n');
    write_output(&evidence.join("identity.json"), &written)?;
    let pins = found.pin_lines(paths, built_for, &models);
    let pins = pins.to_str().ok_or_else(|| {
        Error::Value("the pin lines hold a lone surrogate, which UTF-8 cannot encode".to_owned())
    })?;
    write_output(&evidence.join("pins.txt"), pins)
}

fn shard_member(
    top: &Path,
    paths: &Paths<'_>,
    index: usize,
    run: &Run,
    evidence: &Path,
) -> Result<Value, Error> {
    let mut member = Object::new();
    member.insert("index", Value::Integer(Integer::from(index)));
    match run.kind() {
        RunKind::Github { id, attempt } => {
            let run = [
                (CI_RUN[0], Value::String(Text::from(id))),
                (CI_RUN[1], Value::String(Text::from(attempt))),
            ];
            member.insert("ci", members(run));
        }
        RunKind::Host(host) => {
            let name = Value::String(Text::from(host.name()));
            member.insert("host", members([(HOST_RUN, name)]));
            let registry = read_below(top, Path::new(REGISTRY))?;
            member.insert("registry", Value::String(Text::from(registry.digest())));
        }
    }
    member.insert("output", spelled(&followed(&evidence.join("quint"))?));
    member.insert("executable", spelled(&followed(Path::new(paths.quint))?));
    Ok(Value::Object(member))
}

impl Installation {
    fn record(&self, paths: &Paths<'_>, models: &Object) -> Object {
        let text = |text: &str| Value::String(Text::from(text));
        let given = |path: &OsStr| Value::String(Text::from_os(path));
        let mut record = Object::new();
        record.insert(
            "java",
            members([
                ("path", given(paths.java)),
                ("version", text(&self.java.version)),
                ("install", install_member(&self.java.install)),
            ]),
        );
        record.insert(
            "node",
            members([
                ("path", given(paths.node)),
                ("version", text(&self.node.version)),
                ("install", install_member(&self.node.install)),
            ]),
        );
        record.insert(
            "apalache",
            members([
                ("path", spelled(&self.distribution)),
                ("install", install_member(&self.apalache)),
            ]),
        );
        record.insert(
            "quint",
            members([
                ("path", given(paths.quint)),
                ("install", install_member(&self.quint.install)),
                ("apalache", self.launched.clone()),
                ("version", text(&self.quint.version)),
            ]),
        );
        record.insert("models", Value::Object(models.clone()));
        record
    }

    /// `pin_lines` ends each `pins.txt` line with a line feed and formats each model digest as
    /// [`str_of`] writes its value.
    fn pin_lines(&self, paths: &Paths<'_>, built_for: &str, models: &Object) -> Text {
        let host = label(built_for);
        let mut lines = vec![
            text!(
                "- ",
                self.java.version,
                host,
                " at ",
                paths.java,
                "; install sha256 ",
                self.java.install.sha256()
            ),
            text!(
                "- node ",
                self.node.version,
                host,
                " at ",
                paths.node,
                "; install sha256 ",
                self.node.install.sha256()
            ),
            text!(
                "- apalache at ",
                self.distribution,
                "; install sha256 ",
                self.apalache.sha256()
            ),
            text!(
                "- quint ",
                self.quint.version,
                "; node_modules sha256 ",
                self.quint.install.sha256()
            ),
        ];
        let bound = Text::from("quint/");
        lines.extend(
            models
                .iter()
                .filter(|(name, _)| name.starts_with(&bound))
                .map(|(name, digest)| {
                    text!("- model or runner ", name, " sha256 ", str_of(digest))
                }),
        );
        if let Some(digest) = models.get(JUDGE) {
            lines.push(text!("- ", JUDGE_SOURCES, " sha256 ", str_of(digest)));
        }
        let mut pins = Text::join("\n", &lines);
        pins.push_str("\n");
        pins
    }
}

fn members<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn install_member(install: &InstallDigest) -> Value {
    members([
        ("sha256", Value::String(Text::from(install.sha256()))),
        ("files", Value::Integer(Integer::from(install.files()))),
    ])
}

fn spelled(path: &Path) -> Value {
    Value::String(Text::from_os(path.as_os_str()))
}

fn pure(path: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(&pure_bytes(path)))
}

fn digested(root: &Path) -> Result<InstallDigest, Error> {
    install_digest(root).map_err(digest_error)
}

/// `absolute` prepends the working directory to a relative path and returns the pure path's bytes.
/// It keeps each link and each `..` as written.
fn absolute(path: &OsStr) -> Result<Vec<u8>, Error> {
    let bytes = path.as_bytes();
    if bytes.starts_with(b"/") {
        return Ok(pure_bytes(bytes));
    }
    let base = std::env::current_dir().map_err(Error::Os)?;
    Ok(pure_bytes(&join(base.as_os_str().as_bytes(), bytes)))
}

/// `two_up` returns the pure form of the second lexical parent of `path`.
///
/// # Errors
///
/// `two_up` returns [`Error::Index`] when `path` has fewer than two names.
fn two_up(path: &[u8]) -> Result<PathBuf, Error> {
    if parts_os(path).1.len() < 2 {
        return Err(Error::Index(format!(
            "{} has fewer than two parents",
            Text::from_os(OsStr::from_bytes(path))
        )));
    }
    Ok(pure(&parent_os(&parent_os(path))))
}

/// The text before the first code point at which `str.splitlines()` ends a line.
fn first_line(text: &str) -> &str {
    text.split(|c: char| text::is_line_break(u32::from(c)))
        .next()
        .unwrap_or_default()
}

/// `output` starts `tool` with the one argument `flag` and returns the text it prints: standard
/// output followed by standard error. `output` decodes each stream as UTF-8, converts `\r\n` and
/// lone `\r` to `\n`, and trims `str.strip()` whitespace from both ends of the joined text. `output`
/// alone waits for the child from the start to the reap, so the capture's kill by id reaches that
/// child alone.
///
/// # Errors
///
/// `output` returns [`Error::Value`] `embedded null byte` for a NUL in `tool`, a tool failure with
/// the error message from [`refuse_ignored_sigchld`] if that check fails, [`Error::Os`] for a
/// failed start or capture, the tool failure `<tool> <flag> ran past the bound of <limit>` when the
/// capture ends the child at `limit`, and [`Error::Value`] for a stream with invalid UTF-8.
fn output(tool: &OsStr, flag: &str, environ: &Environ, limit: Duration) -> Result<String, Error> {
    openable(Path::new(tool))?;
    refuse_ignored_sigchld().map_err(tool_failure)?;
    let child = spawned(tool, environ, Overlong::Refused, &mut |command| {
        command
            .arg(flag)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(Error::Os)?;
    let unrecorded = Interrupt::new();
    let captured = match captured_within(child, limit, &unrecorded) {
        Ok(Ok(captured)) => captured,
        Ok(Err(error)) => return Err(Error::Os(error)),
        Err(stop) => {
            let signal = stop.0;
            return Err(Error::Os(io::Error::other(format!(
                "the signal {signal} ended the capture"
            ))));
        }
    };
    let Some(output) = captured else {
        return Err(tool_failure(format!(
            "{} {flag} ran past the bound of {limit:?}",
            Text::from_os(tool)
        )));
    };
    let decoded = |bytes: Vec<u8>, stream: &str| {
        String::from_utf8(bytes)
            .map(text::newlines)
            .map_err(|error| {
                let named = text!(tool, " ", flag, " writes a standard ", stream);
                Error::Value(format!("{named} that is no UTF-8: {error}"))
            })
    };
    let mut printed = decoded(output.stdout, "output")?;
    printed.push_str(&decoded(output.stderr, "error")?);
    Ok(text::strip_str(&printed).to_owned())
}

/// `apalache_tag` reads [`TAG_SOURCE`] below `modules` once, decodes it as UTF-8, converts `\r\n`
/// and lone `\r` to `\n`, and returns the first capture of [`TAG`] as a string, or null.
///
/// # Errors
///
/// An error of [`read_below`] passes unchanged, and invalid UTF-8 is [`Error::Value`].
fn apalache_tag(modules: &Path) -> Result<Value, Error> {
    let read = read_below(modules, Path::new(TAG_SOURCE))?;
    let source = String::from_utf8(read.into_bytes())
        .map(text::newlines)
        .map_err(|error| Error::Value(format!("{TAG_SOURCE} is no UTF-8: {error}")))?;
    let tag = TAG.captures(&source).and_then(|found| found.get(1));
    Ok(tag.map_or(Value::Null, |tag| Value::String(Text::from(tag.as_str()))))
}
