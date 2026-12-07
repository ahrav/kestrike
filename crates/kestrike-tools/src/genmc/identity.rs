//! The identity of a provisioned GenMC toolchain. The provisioning recipe writes `identity.json` inside the
//! toolchain directory; [`check_identity`] holds that record to the declaration and to the files of the
//! lane's host, and [`identity`] writes the record and its pin lines into the evidence directory. Each
//! digest check hashes the bytes of one pass through one open descriptor. The children `rustc -vV` and
//! `ldd` start with the environment the caller hands in and run with no deadline.
//!
//! `identity` trusts the directories named by `--toolchain` and `--evidence`, their ancestors, and the
//! record it reads there: it hashes, starts, lists and writes files by name, so a writer of one of those
//! directories can change what a later step finds, the compiler the record names among them.

use std::ffi::{OsStr, OsString};
use std::fs::{DirBuilder, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output, Stdio};

use sha2::{Digest, Sha256};

use super::case::EXPECTED;
use super::evidence::{lookup_error, resolved};
use super::refusal::{Error, lookup, member, open_file, read_json, tool_failure};
use super::sources::{is_file, under_target, walk};
use crate::environ::Environ;
use crate::hit_gate::write_receipt;
use crate::json::{self, Object, Value};
use crate::ownership::{PathError, is_dir};
use crate::paths::{join, pure_os, resolve_spelled_text};
use crate::process::{Interrupt, captured, refuse_ignored_sigchld, spawned};
use crate::python::{equal, iterated, repr, returncode, same, str_of, truthy};
use crate::text::{Text, newlines, text};

pub(super) const RECIPE: &str = "verification/genmc/provision.sh";
pub(super) const PATCHES: &str = "verification/genmc/patches";

/// Each member of the record that names a file, with the member that holds its digest.
const RECORDED: [(&str, &str); 4] = [
    ("rustc", "sha256"),
    ("binary", "sha256"),
    ("libllvm", "sha256"),
    ("genmc_std", "tree"),
];

/// `Host` supplies the host-specific inputs to [`check_identity`].
pub enum Host<'a> {
    /// The lane's host: `toolchain` is the directory the lane names as given, `provisioned` the record
    /// read from `identity.json` there, and `environ` the environment the children start with.
    Lane {
        toolchain: &'a Text,
        provisioned: &'a Value,
        environ: &'a Environ,
    },
    /// A host other than the lane's, where [`check_identity`] checks the record against the declaration
    /// and the committed files under `top`.
    Away,
}

/// `identity` reads the declaration under `top` and `<toolchain>/identity.json`, checks the record on the
/// lane's host, makes the directory `evidence` with its parents, writes the record there as
/// `identity.json` and its pin lines as `pins.txt`, and returns the line that names the written record.
/// `identity` reads the record once and uses it as the provisioned record. An error ahead of the
/// directory's creation leaves the evidence as it stood; an error of [`pin_lines`], the lone-surrogate
/// error and a refusal of the `pins.txt` write come behind the write of `identity.json`, which stays.
///
/// # Errors
///
/// `identity` propagates errors from [`read_json`], [`check_identity`] and [`pin_lines`]. It returns
/// [`Error::Os`] if directory creation fails, reports a writer refusal as a tool failure, and returns
/// [`Error::Value`] for pin lines that hold a lone surrogate, which UTF-8 cannot encode.
pub fn identity(
    top: &Path,
    toolchain: &OsStr,
    evidence: &OsStr,
    environ: &Environ,
) -> Result<Vec<u8>, Error> {
    let expected = read_json(&top.join(EXPECTED))?;
    let record = read_json(&joined(toolchain.as_bytes(), "identity.json"))?;
    let lane = Host::Lane {
        toolchain: &Text::from_os(toolchain),
        provisioned: &record,
        environ,
    };
    check_identity(top, &expected, &record, &lane)?;
    let directory = pure(Path::new(evidence));
    DirBuilder::new()
        .recursive(true)
        .create(&directory)
        .map_err(Error::Os)?;
    let written = joined(evidence.as_bytes(), "identity.json");
    let mut text = json::indented_by_nonfinite(&record, 2);
    text.push('\n');
    write(&written, &text)?;
    let mut pins = Text::join("\n", &pin_lines(&record)?);
    pins.push_str("\n");
    let pins = pins.to_str().ok_or_else(|| {
        Error::Value("the pin lines hold a lone surrogate, which UTF-8 cannot encode".to_owned())
    })?;
    write(&joined(evidence.as_bytes(), "pins.txt"), pins)?;
    let mut named = Object::new();
    named.insert(
        "identity",
        Value::String(Text::from_os(written.as_os_str())),
    );
    let mut line = json::line(&Value::Object(named));
    line.push('\n');
    Ok(line.into_bytes())
}

/// `joined` is the pure POSIX path of `name` under `directory`, or of `directory` for an empty `name`.
pub(super) fn joined(directory: &[u8], name: &str) -> PathBuf {
    let path = pure_os(&join(directory, name.as_bytes()));
    PathBuf::from(OsString::from(OsStr::from_bytes(&path)))
}

pub(super) fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_receipt(path, text).map_err(|refusal| tool_failure(refusal.to_string()))
}

/// `check_identity` refuses `record` if it disagrees with `expected`, has an invalid file entry, or
/// identifies a file on `host` that has changed since the recipe recorded it. The checks run in this order:
/// the upstream commit, the LLVM version, the declared `rustc` members, a rustup name and toolchain for
/// `rustc`, the four recorded files, on [`Host::Lane`] the record against the provisioned one and
/// [`check_installed`], a C++ compiler, the committed patches by name and digest under `top`, and the
/// recipe's digest.
///
/// # Errors
///
/// `check_identity` returns a tool failure for each refusal. It propagates [`Error::Key`] from
/// [`member`], [`Error::Type`] from [`lookup`] and `object`, and errors from [`check_installed`] and
/// from reading the patches and the recipe.
pub fn check_identity(
    top: &Path,
    expected: &Value,
    record: &Value,
    host: &Host<'_>,
) -> Result<(), Error> {
    let upstream = lookup(record, "upstream")?;
    let declared = member(expected, "upstream")?;
    if !equals(upstream, declared) {
        return refuse(format!(
            "the toolchain builds GenMC {}, declared {}",
            shown(upstream),
            str_of(declared)
        ));
    }
    let llvm = lookup(record, "llvm")?;
    let declared = member(expected, "llvm")?;
    if !equals(llvm, declared) {
        return refuse(format!(
            "the toolchain links LLVM {}, declared {}",
            shown(llvm),
            str_of(declared)
        ));
    }
    declared_rustc(record, member(expected, "rustc")?)?;
    let rustc = member(record, "rustc")?;
    for key in ["name", "toolchain"] {
        if !matches!(object(rustc)?.get(key), Some(Value::String(_))) {
            return refuse("the toolchain's rustc names no rustup toolchain".to_owned());
        }
    }
    for (name, digest) in RECORDED {
        let field = if name == "rustc" { "toolchain" } else { "path" };
        if let Some(gap) = recorded_gap(record, name, digest, field)? {
            return refuse(format!("the toolchain record {gap}"));
        }
    }
    if let Host::Lane {
        toolchain,
        provisioned,
        environ,
    } = host
    {
        if !std::ptr::eq(record, *provisioned) && !equal(record, provisioned) {
            return refuse(format!(
                "the toolchain record differs from the identity provisioned at {toolchain}"
            ));
        }
        check_installed(expected, record, environ)?;
    }
    if !matches!(lookup(record, "cxx")?, Some(Value::String(cxx)) if !cxx.is_empty()) {
        return refuse("the toolchain records no C++ compiler".to_owned());
    }
    let committed = patches(&top.join(PATCHES))?;
    if !equals(lookup(record, "patches")?, &committed) {
        return refuse(
            "the toolchain was built with patches other than the committed ones".to_owned(),
        );
    }
    let recipe = lookup(record, "recipe")?;
    let digest = Value::String(streamed(File::open(top.join(RECIPE)).map_err(Error::Os)?)?.into());
    if !equals(recipe, &digest) {
        return refuse("the toolchain was built by another revision of provision.sh".to_owned());
    }
    Ok(())
}

/// `declared_rustc` compares `declared` with an object built from `record.rustc` at the keys yielded by
/// `declared`, and refuses a mismatch. It treats a missing or falsy `rustc` as an empty object and uses
/// `null` for missing keys.
///
/// # Errors
///
/// `declared_rustc` returns a tool failure on mismatch. It returns [`Error::Type`] if a truthy `rustc`
/// of a non-object type is read at a key, if `declared` has a non-iterable type, or if a key is an array
/// or object.
fn declared_rustc(record: &Value, declared: &Value) -> Result<(), Error> {
    let found = lookup(record, "rustc")?.filter(|rustc| truthy(rustc));
    let keys = iterated(declared).ok_or_else(|| {
        Error::Type(format!(
            "the declared rustc {} is not iterable",
            repr(declared)
        ))
    })?;
    let members = match found {
        Some(rustc) if !keys.is_empty() => Some(object(rustc)?),
        _ => None,
    };
    let mut pairs: Vec<(Value, Value)> = Vec::new();
    for key in keys.iter() {
        let value = match key {
            Value::String(name) => members.and_then(|rustc| rustc.get_text(name)).cloned(),
            Value::Array(_) | Value::Object(_) => {
                return Err(Error::Type(format!(
                    "the declared rustc key {} is unhashable",
                    repr(key)
                )));
            }
            _ => None,
        };
        let value = value.unwrap_or(Value::Null);
        match pairs.iter_mut().find(|(kept, _)| same(kept, key)) {
            Some((_, slot)) => *slot = value,
            None => pairs.push((key.clone(), value)),
        }
    }
    let held = match declared {
        Value::Object(_) => {
            let mut built = Object::new();
            for (key, value) in &pairs {
                if let Value::String(name) = key {
                    built.insert(name.clone(), value.clone());
                }
            }
            equal(&Value::Object(built), declared)
        }
        _ => false,
    };
    if held {
        return Ok(());
    }
    let shown: Vec<String> = pairs
        .iter()
        .map(|(key, value)| format!("{}: {}", repr(key), repr(value)))
        .collect();
    refuse(format!(
        "the toolchain's rustc {{{}}} differs from the declared {}",
        shown.join(", "),
        str_of(declared)
    ))
}

/// `recorded_gap` requires `record[name]` to be an object containing a nonempty string at `field` and 64
/// lowercase hexadecimal digits at `digest`. It checks `record` alone and returns `None` on success or the
/// first failed requirement as text.
///
/// # Errors
///
/// `recorded_gap` returns [`Error::Type`] if `record` has a non-object type.
pub fn recorded_gap(
    record: &Value,
    name: &str,
    digest: &str,
    field: &str,
) -> Result<Option<String>, Error> {
    let Some(Value::Object(entry)) = lookup(record, name)? else {
        return Ok(Some(format!("names no {field} for {name}")));
    };
    if !matches!(entry.get(field), Some(Value::String(text)) if !text.is_empty()) {
        return Ok(Some(format!("names no {field} for {name}")));
    }
    let hex = |text: &Text| {
        text.len() == 64
            && text
                .code_points()
                .all(|code| matches!(code, 0x30..=0x39 | 0x61..=0x66))
    };
    if !matches!(entry.get(digest), Some(Value::String(text)) if hex(text)) {
        return Ok(Some(format!("holds no SHA-256 {digest} for {name}")));
    }
    Ok(None)
}

/// `check_installed` checks, in order: the recorded digest of `<rustc.toolchain>/bin/rustc`, the
/// identity that binary reports to `-vV` against `expected["rustc"]`, the recorded digests of the
/// `genmc` binary and the libLLVM file, the libLLVM path that `ldd` reports for the binary against the
/// recorded one, both resolved and compared as texts, and the recorded [`tree`] of the `genmc-std`
/// directory. File checks and digest reads use `pathlib` path spelling; `ldd` and diagnostics that
/// quote a recorded path use the record's text. The caller has passed `record` through
/// [`check_identity`]: `rustc` pairs `toolchain` with the SHA-256 of `bin/rustc`; `binary` and `libllvm`
/// pair `path` with `sha256`; `genmc_std` pairs its directory `path` with `tree`.
///
/// # Errors
///
/// `check_installed` returns a tool failure for each refusal and for a child that fails. It propagates
/// [`Error::Key`] from [`member`], [`Error::Os`] from a failed read, and the errors of [`rustc_identity`],
/// [`loaded_llvm`], [`tree`] and the resolution of the recorded libLLVM path.
pub fn check_installed(expected: &Value, record: &Value, environ: &Environ) -> Result<(), Error> {
    let rustc = object(member(record, "rustc")?)?;
    let compiler = path_of(rustc.get("toolchain"))
        .map(|toolchain| joined(toolchain.as_os_str().as_bytes(), "bin/rustc"));
    let Some(compiler) = recorded_digest(compiler, rustc.get("sha256"))? else {
        return refuse("the rustc binary changed since the recipe recorded it".to_owned());
    };
    let toolchain = rustc.get("toolchain").and_then(text_of).unwrap_or_default();
    let reported = rustc_identity(&compiler, &spelled(&toolchain, "bin/rustc"), environ)?;
    let declared = member(expected, "rustc")?;
    if !equal(&reported, declared) {
        return refuse(format!(
            "rustc now reports {}, declared {}",
            repr(&reported),
            str_of(declared)
        ));
    }
    let binary = object(member(record, "binary")?)?;
    let binary_path = path_of(binary.get("path"));
    let hashed = recorded_digest(binary_path.as_deref().map(pure), binary.get("sha256"))?;
    let (Some(binary_path), Some(_)) = (binary_path, hashed) else {
        return refuse("the genmc binary changed since the recipe built it".to_owned());
    };
    let library = object(member(record, "libllvm")?)?;
    let library_path = path_of(library.get("path")).map(|path| pure(&path));
    if recorded_digest(library_path, library.get("sha256"))?.is_none() {
        return refuse("the libLLVM genmc loads changed since the recipe built it".to_owned());
    }
    let named = binary.get("path").and_then(text_of).unwrap_or_default();
    let loaded = Text::from_os(loaded_llvm(&binary_path, &named, environ)?.as_os_str());
    let Some(Value::String(named)) = library.get("path") else {
        return Err(Error::Key(Text::from("path").repr()));
    };
    if loaded != resolve_spelled_text(named).map_err(lookup_error)? {
        return refuse(format!("genmc now loads {loaded}, recorded {named}"));
    }
    let std = object(member(record, "genmc_std")?)?;
    let held = match path_of(std.get("path")).map(|path| pure(&path)) {
        Some(root) if is_directory(&root)? => {
            equals(std.get("tree"), &Value::String(tree(&root)?.into()))
        }
        _ => false,
    };
    if !held {
        return refuse("the shipped genmc-std changed since the recipe built it".to_owned());
    }
    Ok(())
}

/// `rustc_identity` starts `<compiler> -vV` and returns its `release`, `commit-hash` and `LLVM version`
/// fields as the members `release`, `commit` and `llvm`, each `null` where no line holds it. A field is
/// a line that holds `: `, split at the first one, and a later line of a name replaces an earlier one.
///
/// # Errors
///
/// `rustc_identity` returns the tool failure `rustc -vV failed for <named>: <words>` for a child that
/// cannot start or exits other than 0, and the errors of [`ran`]; `named` is the compiler's path as the
/// record spells it.
pub fn rustc_identity(compiler: &Path, named: &Text, environ: &Environ) -> Result<Value, Error> {
    let printed = ran(compiler.as_os_str(), OsStr::new("-vV"), environ)?
        .map_err(|words| tool_failure(format!("rustc -vV failed for {named}: {words}")))?;
    let lines = Text::from(printed.as_str()).splitlines();
    let field = |wanted: &str| {
        lines
            .iter()
            .rev()
            .filter_map(|line| line.to_str()?.split_once(": "))
            .find(|(name, _)| *name == wanted)
            .map_or(Value::Null, |(_, value)| Value::String(value.into()))
    };
    let mut reported = Object::new();
    reported.insert("release", field("release"));
    reported.insert("commit", field("commit-hash"));
    reported.insert("llvm", field("LLVM version"));
    Ok(Value::Object(reported))
}

/// `loaded_llvm` starts `ldd <binary>`, the first `ldd` on the `PATH` of `environ`, and returns the
/// resolved target of the first line whose name, behind leading white space, starts with `libLLVM` and
/// whose target after ` => ` remains nonempty after trimming any suffix beginning at the last ` (`. A
/// target such as `not found` resolves as a path below the working directory.
///
/// # Errors
///
/// `loaded_llvm` returns the tool failure `ldd cannot list what <named> loads: <words>` for a child that
/// cannot start or exits with a nonzero status, `<named> loads no libLLVM` when no `libLLVM` line has a
/// nonempty target, and the errors of [`ran`] and of the target's resolution; `named` is the record's
/// text of `binary`.
pub fn loaded_llvm(binary: &Path, named: &Text, environ: &Environ) -> Result<PathBuf, Error> {
    let printed = ran(OsStr::new("ldd"), binary.as_os_str(), environ)?
        .map_err(|words| tool_failure(format!("ldd cannot list what {named} loads: {words}")))?;
    for line in Text::from(printed.as_str()).splitlines() {
        let line = line.strip();
        let line = line.to_str().expect("a line of UTF-8 text is UTF-8");
        let (name, target) = line.split_once(" => ").unwrap_or((line, ""));
        let target = target
            .rsplit_once(" (")
            .map_or(target, |(target, _)| target);
        if name.starts_with("libLLVM") && !target.is_empty() {
            return resolved(Path::new(target));
        }
    }
    refuse(format!("{named} loads no libLLVM"))
}

/// `tree` is the SHA-256, in hex, over one line for each regular file under `root`, links to one
/// included, whose path below `root` holds no component named `target`: the path below `root`, a NUL
/// byte, the file's SHA-256 in hex, and a line feed. The lines stand in the order of the paths'
/// components, the order of Python's sort of `pathlib` paths. A directory reached through a link below
/// `root`, and a subdirectory whose listing is refused permission, add no line.
///
/// # Errors
///
/// `tree` returns [`Error::Os`] for a failed lookup or read and for a listing that fails for a reason
/// other than a refused permission, [`Error::Runtime`] for directories nested past
/// [`crate::genmc::WALK_DEPTH`], and [`Error::Value`] when an included file's path relative to `root`
/// contains invalid UTF-8.
pub fn tree(root: &Path) -> Result<String, Error> {
    let mut files = Vec::new();
    for path in walk(root).map_err(lookup_error)? {
        if is_file(&path).map_err(Error::Os)? && !under_target(&path, root) {
            files.push(path);
        }
    }
    files.sort_unstable();
    let mut digest = Sha256::new();
    for path in files {
        let below = path.strip_prefix(root).unwrap_or(&path);
        let parts: Vec<&[u8]> = below
            .components()
            .map(|part| part.as_os_str().as_bytes())
            .collect();
        let below = parts.join(&b'/');
        let below = std::str::from_utf8(&below).map_err(|error| {
            Error::Value(format!(
                "the path {} is no UTF-8: {error}",
                Text::from_os(OsStr::from_bytes(&below)).repr()
            ))
        })?;
        let file = digest_of(&path)?.ok_or_else(|| {
            Error::Os(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is no regular file", Text::from_os(path.as_os_str())),
            ))
        })?;
        digest.update(below.as_bytes());
        digest.update(b"\0");
        digest.update(file.as_bytes());
        digest.update(b"\n");
    }
    Ok(crate::python::hex(&digest.finalize()))
}

/// `pin_lines` returns the lines of `pins.txt` for `record`: the upstream commit with the binary's digest
/// and the C++ compiler, the recipe's digest with the `genmc-std` tree, one line for each recorded patch
/// in the record's order, the LLVM version with the libLLVM path, its digest and the clang version, and
/// the `rustc` release, commit and LLVM version. `pin_lines` formats nontext values like Python's `str`.
/// The patch lines follow the record's order, where `identity.json` sorts the keys, so the two files can
/// list the patches in different orders.
///
/// # Errors
///
/// `pin_lines` returns [`Error::Key`] for the first member it reads that the record lacks, and
/// [`Error::Type`] when it tries to read members of a nonobject value.
pub fn pin_lines(record: &Value) -> Result<Vec<Text>, Error> {
    let binary = member(record, "binary")?;
    let library = member(record, "libllvm")?;
    let std = member(record, "genmc_std")?;
    let at = |value: &Value, key: &str| member(value, key).map(str_of);
    let mut lines = vec![text!(
        "- GenMC ",
        at(record, "upstream")?,
        "; genmc sha256 ",
        at(binary, "sha256")?,
        "; built by ",
        at(record, "cxx")?
    )];
    lines.push(text!(
        "- recipe sha256 ",
        at(record, "recipe")?,
        "; genmc-std tree ",
        at(std, "tree")?
    ));
    for (name, digest) in object(member(record, "patches")?)?.iter() {
        lines.push(text!("- patch ", name, " sha256 ", str_of(digest)));
    }
    lines.push(text!(
        "- LLVM ",
        at(record, "llvm")?,
        "; ",
        at(library, "path")?,
        " sha256 ",
        at(library, "sha256")?,
        "; ",
        at(record, "clang")?
    ));
    let rustc = member(record, "rustc")?;
    lines.push(text!(
        "- rustc ",
        at(rustc, "release")?,
        " ",
        at(rustc, "commit")?,
        " (LLVM ",
        at(rustc, "llvm")?,
        ")"
    ));
    Ok(lines)
}

/// `patches` maps each `.patch` entry name in `directory` to the SHA-256 digest of its bytes. If
/// `is_directory` returns `false` or listing `directory` yields `PermissionDenied`, `patches` returns an
/// empty object.
///
/// # Errors
///
/// `patches` returns [`Error::Os`] for another failed lookup, listing or read.
fn patches(directory: &Path) -> Result<Value, Error> {
    let mut found = Object::new();
    if !is_directory(directory)? {
        return Ok(Value::Object(found));
    }
    let listed = std::fs::read_dir(directory).and_then(|entries| {
        entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<Vec<OsString>>>()
    });
    let mut names = match listed {
        Ok(names) => names,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Vec::new(),
        Err(error) => return Err(Error::Os(error)),
    };
    names.retain(|name| name.as_bytes().ends_with(b".patch"));
    names.sort_unstable();
    for name in names {
        let digest = streamed(File::open(directory.join(&name)).map_err(Error::Os)?)?;
        found.insert(Text::from_os(&name), Value::String(digest.into()));
    }
    Ok(Value::Object(found))
}

/// `ran` starts `program` with the one argument `arg` through [`spawned`], which gives the child exactly
/// the variables of `environ` and searches a bare `program` along their `PATH`, with standard input
/// inherited, and returns its UTF-8 standard output with `\r\n` and lone `\r` normalized to `\n`. The
/// inner `Err` describes a failed start, a capture error, or an unsuccessful exit; the capture's
/// `Interrupt` belongs to the call and stays unset.
///
/// # Errors
///
/// Before starting `program`, `ran` maps an error from [`refuse_ignored_sigchld`] to a tool failure.
/// `ran` returns [`Error::Value`] if stdout or stderr contains invalid UTF-8, even on an unsuccessful
/// exit.
fn ran(program: &OsStr, arg: &OsStr, environ: &Environ) -> Result<Result<String, String>, Error> {
    refuse_ignored_sigchld().map_err(tool_failure)?;
    let started = spawned(program, environ, &mut |command| {
        command
            .arg(arg)
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let child = match started {
        Ok(child) => child,
        Err(error) => return Ok(Err(error.to_string())),
    };
    let interrupt = Interrupt::new();
    let output: Output = match captured(child, &interrupt) {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Ok(Err(error.to_string())),
        Err(stop) => return Ok(Err(format!("the signal {} ended the wait", stop.0))),
    };
    let decoded = |bytes: Vec<u8>, stream: &str| {
        String::from_utf8(bytes)
            .map(newlines)
            .map_err(|error| Error::Value(format!("the child's {stream} is no UTF-8: {error}")))
    };
    let printed = decoded(output.stdout, "standard output")?;
    decoded(output.stderr, "standard error")?;
    if output.status.success() {
        Ok(Ok(printed))
    } else {
        Ok(Err(ended(output.status)))
    }
}

fn ended(status: ExitStatus) -> String {
    match returncode(status) {
        code if code < 0 => format!("the signal {} ended it", -code),
        code => format!("it exited with {code}"),
    }
}

/// `recorded_digest` returns `path` where it names a regular file, links followed, whose bytes hash to
/// the text `recorded`, and `None` otherwise. `recorded_digest` opens the file once and hashes its bytes
/// through that descriptor.
///
/// # Errors
///
/// `recorded_digest` returns [`Error::Os`] for a failed lookup, open or read.
fn recorded_digest(
    path: Option<PathBuf>,
    recorded: Option<&Value>,
) -> Result<Option<PathBuf>, Error> {
    let Some(path) = path else {
        return Ok(None);
    };
    let digest = digest_of(&path)?;
    let held = digest.is_some_and(|digest| equals(recorded, &Value::String(digest.into())));
    Ok(held.then_some(path))
}

/// `digest_of` follows symlinks and returns the hex SHA-256 digest of the regular file it reads through
/// one open descriptor, or `None` for a path that names no regular file.
///
/// # Errors
///
/// `digest_of` returns [`Error::Os`] for a failed lookup, open or read.
fn digest_of(path: &Path) -> Result<Option<String>, Error> {
    let Some(file): Option<File> = open_file(path).map_err(Error::Os)? else {
        return Ok(None);
    };
    streamed(file).map(Some)
}

/// `is_directory` follows symlinks and returns `true` when `path` names a directory; a path that is
/// missing, that crosses a component that is no directory or a link loop, or that holds a NUL byte
/// yields `false`.
///
/// # Errors
///
/// `is_directory` returns [`Error::Os`] for another failed lookup.
fn is_directory(path: &Path) -> Result<bool, Error> {
    is_dir(path).map_err(|error| Error::Os(PathError::into_error(error)))
}

/// `path_of` is the path a member names: the bytes of a text, or `None` for a missing member, a member
/// that is no text, and a text with a surrogate that no byte stands for.
fn path_of(value: Option<&Value>) -> Option<PathBuf> {
    match value {
        Some(Value::String(text)) => text.to_os().map(PathBuf::from),
        _ => None,
    }
}

fn streamed(mut file: File) -> Result<String, Error> {
    let mut digest = Sha256::new();
    let mut block = vec![0; 1 << 16];
    loop {
        match file.read(&mut block) {
            Ok(0) => break,
            Ok(read) => digest.update(&block[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(Error::Os(error)),
        }
    }
    Ok(crate::python::hex(&digest.finalize()))
}

fn text_of(value: &Value) -> Option<Text> {
    match value {
        Value::String(text) => Some(text.clone()),
        _ => None,
    }
}

/// `spelled` joins `name` to the path `text`, preserves each retained component's text, skips empty and
/// `.` components, and keeps the root of `text`: `//` where `text` starts with exactly two slashes, `/`
/// where it starts with one or three or more.
fn spelled(text: &Text, name: &str) -> Text {
    let root = if text.starts_with(&"//".into()) && !text.starts_with(&"///".into()) {
        "//"
    } else if text.starts_with(&"/".into()) {
        "/"
    } else {
        ""
    };
    let mut whole = text.clone();
    whole.push_str("/");
    whole.push_str(name);
    let mut parts: Vec<Text> = Vec::new();
    let mut rest = whole;
    loop {
        let (part, after) = rest.partition(b'/');
        if !part.is_empty() && part != "." {
            parts.push(part);
        }
        if after.is_empty() {
            break;
        }
        rest = after;
    }
    let mut spelled = Text::from(root);
    spelled.push_text(&Text::join("/", &parts));
    spelled
}

/// `pure` is `path` in the form a `pathlib` path takes: empty and `.` components and a trailing slash
/// dropped, `..` kept, so a file check and a read see the path the record's text names.
fn pure(path: &Path) -> PathBuf {
    joined(path.as_os_str().as_bytes(), "")
}

fn object(value: &Value) -> Result<&Object, Error> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(Error::Type(format!(
            "the record reads members of {}, which is no object",
            repr(other)
        ))),
    }
}

/// `equals` is Python's `found == declared`, a missing member reading as `None`.
fn equals(found: Option<&Value>, declared: &Value) -> bool {
    equal(found.unwrap_or(&Value::Null), declared)
}

fn shown(found: Option<&Value>) -> Text {
    found.map_or_else(|| "None".into(), str_of)
}

fn refuse<T>(reason: String) -> Result<T, Error> {
    Err(tool_failure(reason))
}

#[cfg(test)]
#[path = "identity_tests.rs"]
pub(super) mod tests;
