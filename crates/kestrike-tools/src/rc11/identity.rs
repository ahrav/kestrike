//! The identity of a herd7 installation: the version herd7 prints, the digest of its executable, its
//! library directory, the digests of the model's closure under that directory and of each litmus file.
//! [`identity`] records it into the evidence directory, and [`check_identity`] holds a recorded
//! identity to the declaration.
//!
//! herd7 finds a model file in its working directory or under `HERDLIB` ahead of its library
//! directory, so [`identity`] refuses a nonempty `HERDLIB` or a closure file in the working directory.

use std::ffi::{OsStr, OsString};
use std::fs::DirBuilder;
use std::io;

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;

use regex::Regex;

use super::reads::{Reads, os_words};
use super::{EXPECTED, LITMUS};
use crate::classes::SPACE;
use crate::environ::Environ;
use crate::genmc::is_file;
use crate::genmc::refusal::{Error, member, read_json, tool_failure};
use crate::hit_gate::write_receipt;
use crate::json::{self, Object, Value};
use crate::paths::{join, pure_os};
use crate::process::{Interrupt, captured, refuse_ignored_sigchld, spawned};
use crate::python::{equal, iterated, repr, str_of};
use crate::text::{Text, newlines, strip_str};

/// The options that widen or skip herd7's checks, which [`check_identity`] refuses in a declaration.
const WIDENING: [&str; 3] = ["-through", "-skipcheck", "-skipchecks"];

static INCLUDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r#"(?m)^{SPACE}*include{SPACE}+"([^"]+)""#)).expect("a valid pattern")
});

/// `identity` reads the declaration under `top`, starts `<herd7> -version` with `environ`, digests the
/// executable at `herd7` as given, the closure under `libdir` and the litmus files under `top`, makes
/// the directory `evidence`, writes `identity.json` and then `pins.txt` there, and returns the line
/// that names the written record. A refused `pins.txt` leaves the new `identity.json` in place.
///
/// # Errors
///
/// `identity` refuses a nonempty `HERDLIB` in `environ` before any start, and a closure file that
/// stands in the working directory before any write. It returns [`Error::Os`] for a failed start,
/// read or directory creation, [`Error::Value`] for a child's stream outside UTF-8, a tool failure for
/// a closure name that is no regular file and for a refused write, and the errors of [`read_json`]
/// and of [`member`] for the declaration.
pub fn identity(
    top: &Path,
    herd7: &OsStr,
    libdir: &OsStr,
    evidence: &OsStr,
    environ: &Environ,
) -> Result<Vec<u8>, Error> {
    let expected = read_json(&top.join(EXPECTED))?;
    if crate::environ::get(environ, "HERDLIB").is_some_and(|set| !set.is_empty()) {
        return Err(tool_failure(
            "HERDLIB is set, so herd7 could load a model file outside its library directory"
                .to_owned(),
        ));
    }
    let version = version(herd7, environ)?;
    let binary = Reads::new()
        .digest(Path::new(herd7))
        .map_err(|error| Error::Os(os_words(&error, Path::new(herd7))))?;
    let Value::String(model) = member(&expected, "model")? else {
        return Err(Error::Type("the declared model is no string".to_owned()));
    };
    let closure = closure(Path::new(libdir), model)?;
    let tests = litmus_digests(top, &mut Reads::new())?;
    let shadowing: Vec<Value> = closure
        .iter()
        .filter(|(name, _)| name.to_os().is_some_and(|name| Path::new(&name).exists()))
        .map(|(name, _)| Value::String(name.clone()))
        .collect();
    if !shadowing.is_empty() {
        return Err(tool_failure(format!(
            "the working directory holds closure files {}, which herd7 would load first",
            repr(&Value::Array(shadowing))
        )));
    }
    let mut named = Object::new();
    named.insert("path", Value::String(Text::from_os(herd7)));
    named.insert("sha256", Value::String(binary.into()));
    let mut record = Object::new();
    record.insert("version", Value::String(version));
    record.insert("binary", Value::Object(named));
    record.insert("libdir", Value::String(Text::from_os(libdir)));
    record.insert("closure", Value::Object(closure));
    record.insert("tests", Value::Object(tests));
    let record = Value::Object(record);
    DirBuilder::new()
        .recursive(true)
        .create(pure(evidence.as_bytes(), b""))
        .map_err(|error| Error::Os(os_words(&error, Path::new(evidence))))?;
    let written = pure(evidence.as_bytes(), b"identity.json");
    let mut text = json::indented(&record).expect("an identity record holds no float");
    text.push('\n');
    write(&written, &text)?;
    write(&pure(evidence.as_bytes(), b"pins.txt"), &pins(&record)?)?;
    let mut line = Object::new();
    line.insert(
        "identity",
        Value::String(Text::from_os(written.as_os_str())),
    );
    let mut line = json::line(&Value::Object(line));
    line.push('\n');
    Ok(line.into_bytes())
}

/// `pure` is `directory` joined with `name` in the form Python's `str` of a path gives it.
fn pure(directory: &[u8], name: &[u8]) -> PathBuf {
    let joined = if name.is_empty() {
        pure_os(directory)
    } else {
        pure_os(&join(directory, name))
    };
    PathBuf::from(OsString::from(OsStr::from_bytes(&joined)))
}

fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_receipt(path, text).map_err(|refusal| tool_failure(refusal.to_string()))
}

/// `version` starts `<herd7> -version` with `environ` and the caller's standard input, and returns its
/// standard output stripped, whatever its exit.
fn version(herd7: &OsStr, environ: &Environ) -> Result<Text, Error> {
    refuse_ignored_sigchld().map_err(tool_failure)?;
    let child = spawned(herd7, environ, &mut |command| {
        command
            .arg("-version")
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(|error| Error::Os(os_words(&error, Path::new(herd7))))?;
    let output = match captured(child, &Interrupt::new()) {
        Ok(output) => output.map_err(Error::Os)?,
        Err(stop) => {
            return Err(tool_failure(format!(
                "the signal {} ended the wait",
                stop.0
            )));
        }
    };
    let decoded = |bytes: Vec<u8>, stream: &str| {
        String::from_utf8(bytes)
            .map_err(|error| Error::Value(format!("herd7's {stream} is no UTF-8: {error}")))
    };
    let printed = decoded(output.stdout, "standard output")?;
    decoded(output.stderr, "standard error")?;
    Ok(Text::from(strip_str(&newlines(printed))))
}

/// `closure` gives the digest of `model`, `stdlib.cat` and each file an `include "<name>"` line of
/// them names, transitively, under `libdir`, keyed by name in sorted order.
///
/// # Errors
///
/// `closure` returns a tool failure for a name that is no regular file under `libdir`, links followed,
/// and [`Error::Os`] for a failed lookup or read.
pub fn closure(libdir: &Path, model: &Text) -> Result<Object, Error> {
    let mut found: Vec<(Text, String)> = Vec::new();
    let mut pending = vec![model.clone(), Text::from("stdlib.cat")];
    let mut reads = Reads::new();
    while let Some(name) = pending.pop() {
        if found.iter().any(|(held, _)| *held == name) {
            continue;
        }
        let os = name
            .to_os()
            .ok_or_else(|| Error::Value(format!("the name {} has no bytes", name.repr())))?;
        let path = libdir.join(os);
        if !is_file(&path).map_err(Error::Os)? {
            return Err(tool_failure(format!(
                "the model closure names {name}, absent from {}",
                Text::from_os(libdir.as_os_str())
            )));
        }
        let bytes = reads
            .bytes(&path)
            .map_err(|error| Error::Os(os_words(&error, &path)))?;
        let text = newlines(String::from_utf8_lossy(bytes).into_owned());
        let digest = crate::python::hexdigest(bytes);
        pending.extend(
            INCLUDE
                .captures_iter(&text)
                .map(|found| Text::from(&found[1])),
        );
        found.push((name, digest));
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    let mut closure = Object::new();
    for (name, digest) in found {
        closure.insert(name, Value::String(digest.into()));
    }
    Ok(closure)
}

/// `litmus_digests` gives the digest of each `*.litmus` entry of the litmus directory under `top`,
/// keyed by its stem in the order of the names, through `reads`.
///
/// # Errors
///
/// `litmus_digests` returns [`Error::Os`] for a failed listing or read, a directory of that name
/// included.
pub fn litmus_digests(top: &Path, reads: &mut Reads) -> Result<Object, Error> {
    let directory = top.join(LITMUS);
    let mut digests = Object::new();
    for name in litmus_names(&directory)? {
        let stem = name.as_bytes().strip_suffix(b".litmus").unwrap_or_default();
        let stem = if stem.is_empty() {
            name.as_bytes()
        } else {
            stem
        };
        let path = directory.join(&name);
        let digest = reads
            .digest(&path)
            .map_err(|error| Error::Os(os_words(&error, &path)))?;
        digests.insert(
            Text::from_os(OsStr::from_bytes(stem)),
            Value::String(digest.into()),
        );
    }
    Ok(digests)
}

/// `litmus_names` gives the names of the `*.litmus` entries of `directory` in byte order. A failed
/// `read_dir` of kind `NotFound`, `NotADirectory` or `PermissionDenied` yields an empty list, as
/// Python's `Path.glob` yields no path there.
///
/// # Errors
///
/// `litmus_names` returns [`Error::Os`] for any other failed listing.
pub fn litmus_names(directory: &Path) -> Result<Vec<OsString>, Error> {
    let listing = match std::fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::PermissionDenied
                    | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(Error::Os(os_words(&error, directory))),
    };
    let mut names = Vec::new();
    for entry in listing {
        let name = entry.map_err(Error::Os)?.file_name();
        if name.as_bytes().ends_with(b".litmus") {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// `pins` is the text of `pins.txt` for `record`: the herd7 version with the executable's digest, the
/// library directory, and one line for each closure file, each line ending in a line feed.
///
/// # Errors
///
/// `pins` returns the errors of [`member`].
fn pins(record: &Value) -> Result<String, Error> {
    let binary = member(record, "binary")?;
    let mut lines = vec![
        format!(
            "- herd7 {}; sha256 {}",
            str_of(member(record, "version")?),
            str_of(member(binary, "sha256")?)
        ),
        format!("- library {}", str_of(member(record, "libdir")?)),
    ];
    if let Value::Object(closure) = member(record, "closure")? {
        for (name, digest) in closure.iter() {
            lines.push(format!("- {name} sha256 {}", str_of(digest)));
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    Ok(text)
}

/// `check_identity` holds the identity `record` to `expected` and to the litmus digests of the
/// checkout that `tests` gives, in this order: the herd7 version, the declared options, the model
/// closure, the litmus digests, and the set of litmus files against the declared tests.
/// `check_identity` calls `tests` after the first three checks pass. Value equality follows Python's
/// `==`.
///
/// # Errors
///
/// `check_identity` returns a tool failure on the first drift it detects, a missing recorded
/// `version` included. It propagates [`Error::Key`] or [`Error::Type`] where a member lookup or a
/// type check fails, and the error of `tests`.
pub fn check_identity(
    expected: &Value,
    record: &Value,
    tests: &mut dyn FnMut() -> Result<Object, Error>,
) -> Result<(), Error> {
    let recorded = |key| crate::genmc::refusal::lookup(record, key);
    let version = recorded("version")?;
    let herd7 = text_of(member(expected, "herd7")?, "the declared herd7")?;
    let reports = match version {
        None => false,
        Some(version) => {
            let mut wanted = herd7.clone();
            wanted.push_str(",");
            text_of(version, "the recorded version")?.starts_with(&wanted)
        }
    };
    if !reports {
        return Err(tool_failure(format!(
            "herd7 reports {}, declared {herd7}",
            repr(version.unwrap_or(&Value::Null))
        )));
    }
    let options = member(expected, "options")?;
    let listed = iterated(options)
        .ok_or_else(|| Error::Type("the declared options are no list".to_owned()))?;
    if listed.iter().any(|option| {
        WIDENING
            .iter()
            .any(|widening| *option == Value::String((*widening).into()))
    }) {
        return Err(tool_failure(format!(
            "the declared options {} widen or skip checks",
            str_of(options)
        )));
    }
    let declared = member(expected, "closure")?;
    let closure = recorded("closure")?.unwrap_or(&Value::Null);
    if !equal(closure, declared) {
        return Err(tool_failure(format!(
            "the model closure {} differs from the declared {}",
            str_of(closure),
            str_of(declared)
        )));
    }
    let tests = Value::Object(tests()?);
    if !equal(recorded("tests")?.unwrap_or(&Value::Null), &tests) {
        return Err(tool_failure(
            "the litmus files changed since the identity was taken".to_owned(),
        ));
    }
    let names = |value: &Value| -> Result<Vec<Text>, Error> {
        let mut names: Vec<Text> = iterated(value)
            .ok_or_else(|| Error::Type("the declared tests are no object".to_owned()))?
            .iter()
            .map(|name| text_of(name, "a test name").cloned())
            .collect::<Result<_, _>>()?;
        names.sort();
        names.dedup();
        Ok(names)
    };
    let (found, wanted) = (names(&tests)?, names(member(expected, "tests")?)?);
    if found != wanted {
        let listed = |names: Vec<Text>| {
            repr(&Value::Array(
                names.into_iter().map(Value::String).collect(),
            ))
        };
        return Err(tool_failure(format!(
            "the litmus files {} differ from the declared tests {}",
            listed(found),
            listed(wanted)
        )));
    }
    Ok(())
}

fn text_of<'v>(value: &'v Value, what: &str) -> Result<&'v Text, Error> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(Error::Type(format!("{what} is no string"))),
    }
}
