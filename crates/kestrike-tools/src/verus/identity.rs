use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;

use regex::Regex;

use super::declaration::{check_declaration, nested_within};
use crate::classes::{SPACE, compiled};
use crate::environ::{self, Environ};
use crate::genmc::refusal::{Code, Error, Refusal, read_json};
use crate::hit_gate::write_receipt;
use crate::install_digest::{DigestError, InstallDigest, install_digest};
use crate::json::{self, Integer, Object, Value};
use crate::paths::{parent_os, parts_os, pure_os, root};
use crate::process::{Interrupt, Interrupted, captured, refuse_ignored_sigchld, spawned};
use crate::python::{self, WORD};
use crate::text::{Text, newlines, strip_str};

/// A field of the verifier's `--version` output, a line `<spaces><word>: <rest>`.
static FIELD: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?m)^{SPACE}*({}+): (.+)$", *WORD)));

/// `identity` reads the declaration at `declaration` once and checks it, digests the directory of
/// `verus`, and starts `<verus> --version` and `<its directory>/z3 --version` and reads
/// `version.json` there only where that digest is the declared `install`. It then writes
/// `identity.json` and `pins.txt` into `evidence`, made with its parents, and returns the line
/// `{"identity": "<evidence>/identity.json"}` once [`check_identity`] admits the record. Each path
/// uses Python's `str(Path(...))` spelling; a start takes `environ` and this process's working
/// directory, has no time limit, and searches the `PATH` of `environ` for a program whose name holds
/// no `/`. After digesting the install, `identity` opens the two programs and `version.json` again by
/// name, so the digest describes the files those opens find only while no other process changes the
/// tree.
///
/// # Errors
///
/// A refused declaration, a refused install or record, a SIGCHLD this process ignores, and a
/// writer's refusal are [`Error::Refusal`]; a start, a directory or a digest that fails is
/// [`Error::Os`]; a `version.json` without `verus` is [`Error::Key`]; output outside UTF-8, a
/// `version.json` or `verus` of another shape, and a record or a name outside UTF-8 are other
/// variants.
pub(crate) fn identity(
    declaration: &Path,
    verus: &OsStr,
    evidence: &OsStr,
    environ: &Environ,
) -> Result<Vec<u8>, Error> {
    let expected = read_json(declaration)?;
    nested_within(&expected, declaration)?;
    check_declaration(&expected)?;
    let verus = pure_os(verus.as_bytes());
    let program = PathBuf::from(OsStr::from_bytes(&verus));
    let installed = parent_os(&verus);
    let install = install_digest(Path::new(OsStr::from_bytes(&installed))).map_err(digested)?;
    let solver = environ::get(environ, "VERUS_Z3_PATH");
    let mut record = Object::new();
    record.insert("binary", members([("path", os_text(&verus))]));
    record.insert(
        "install",
        members([
            ("files", Value::Integer(Integer::from(install.files()))),
            ("sha256", Value::String(Text::from(install.sha256()))),
        ]),
    );
    record.insert(
        "z3_path",
        solver.map_or(Value::Null, |path| Value::String(Text::from_os(path))),
    );
    let declared = pin(pins(&expected)?, "install")?;
    if matches!(declared, Value::String(pin) if *pin == install.sha256()) {
        refuse_ignored_sigchld().map_err(refused)?;
        let version = version_text(&program, environ)?;
        let mut fields = HashMap::new();
        for found in FIELD.captures_iter(&version) {
            fields.insert(found[1].to_owned(), found[2].to_owned());
        }
        let z3 = strip_str(&version_text(&joined(&installed, b"z3"), environ)?).to_owned();
        let version_json = joined(&installed, b"version.json");
        let read = read_json(&version_json)?;
        nested_within(&read, &version_json)?;
        let commit = commit(&read)?;
        let field = |name: &str| fields.get(name).map_or(Value::Null, |value| string(value));
        record.insert("version", field("Version"));
        record.insert("platform", field("Platform"));
        record.insert("z3", string(&z3));
        let toolchain = fields
            .get("Toolchain")
            .map_or("", |value| value.split(' ').next().unwrap_or_default());
        record.insert("toolchain", string(toolchain));
        record.insert("commit", commit);
    }
    let evidence = pure_os(evidence.as_bytes());
    let evidence_directory = PathBuf::from(OsStr::from_bytes(&evidence));
    fs::create_dir_all(&evidence_directory)
        .map_err(|error| os_error(error, &evidence_directory))?;
    let pins = pins_text(&record, &install);
    let record = Value::Object(record);
    let mut text = json::indented_by_nonfinite(&record, 2);
    text.push('\n');
    let written = joined(&evidence, b"identity.json");
    write(&written, &text)?;
    write(&joined(&evidence, b"pins.txt"), &pins?)?;
    check_identity(&expected, &record)?;
    let mut line = json::line(&members([(
        "identity",
        os_text(written.as_os_str().as_bytes()),
    )]));
    line.push('\n');
    Ok(line.into_bytes())
}

/// `check_identity` judges `record` against the `verus` pins of `expected`, a declaration that
/// [`check_declaration`] admits, in order: the record is an object; its `install` is an object whose
/// `sha256` is the declared `install`; its `version`, `commit`, `toolchain` and `platform` each equal
/// their pins by [`python::equal`]; its `z3` is a text that opens with `Z3 version <pin> `; it names a
/// verifier path, absolute; and its `z3_path` is the file `z3` beside that path.
///
/// # Errors
///
/// `check_identity` returns a tool failure for the first check that `record` fails, [`Error::Key`]
/// where `expected` lacks a pin that a check reads, and [`Error::Type`] where `expected` or its
/// `verus` is no object.
pub fn check_identity(expected: &Value, record: &Value) -> Result<(), Error> {
    let pinned = pins(expected)?;
    let Value::Object(record) = record else {
        return Err(refused(
            "the identity record must be a JSON object".to_owned(),
        ));
    };
    let member = |key: &str| record.get(key).unwrap_or(&Value::Null);
    let install = pin(pinned, "install")?;
    let held = |found: &Object| python::equal(found.get("sha256").unwrap_or(&Value::Null), install);
    if !matches!(member("install"), Value::Object(found) if held(found)) {
        return Err(refused(format!(
            "the Verus install tree differs from the declared sha256 {}",
            python::str_of(install)
        )));
    }
    for key in ["version", "commit", "toolchain", "platform"] {
        let declared = pin(pinned, key)?;
        if !python::equal(member(key), declared) {
            return Err(refused(format!(
                "verus {key} {}, declared {}",
                python::repr(member(key)),
                python::repr(declared)
            )));
        }
    }
    let declared = python::str_of(pin(pinned, "z3")?);
    let mut opening = Text::from("Z3 version ");
    opening.push_text(&declared);
    opening.push_str(" ");
    if !matches!(member("z3"), Value::String(z3) if z3.starts_with(&opening)) {
        return Err(refused(format!(
            "the solver reports {}, declared Z3 {declared}",
            python::repr(member("z3"))
        )));
    }
    let path = match member("binary") {
        Value::Object(binary) => binary.get("path"),
        _ => None,
    };
    let Some(Value::String(path)) = path else {
        return Err(refused(
            "the identity record names no verifier path".to_owned(),
        ));
    };
    if path.is_empty() {
        return Err(refused(
            "the identity record names no verifier path".to_owned(),
        ));
    }
    if path.as_bytes().first() != Some(&b'/') {
        return Err(refused(format!(
            "the verifier path {} is not absolute, so its solver would resolve from PATH",
            path.repr()
        )));
    }
    let solver = solver_beside(path);
    if !python::equal(member("z3_path"), &Value::String(solver.clone())) {
        return Err(refused(format!(
            "the verifier's solver path VERUS_Z3_PATH={} is not the identified solver {solver}",
            python::repr(member("z3_path"))
        )));
    }
    Ok(())
}

/// `version_text` starts `program --version` with standard input inherited and returns its standard
/// output with each `\r\n` and `\r` read as `\n`, once both of its outputs have closed and it has
/// exited.
///
/// # Errors
///
/// [`Error::Os`] where the start, a read or the wait fails, and [`Error::Value`] where either output
/// holds bytes outside UTF-8.
fn version_text(program: &Path, environ: &Environ) -> Result<String, Error> {
    let failed = |error: io::Error| os_error(error, program);
    let child = spawned(program.as_os_str(), environ, &mut |command| {
        command
            .arg("--version")
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(failed)?;
    // A fresh `Interrupt` records no signal, so `captured` returns only once the child has ended.
    let output = captured(child, &Interrupt::new())
        .unwrap_or_else(|Interrupted(signal)| Err(io::Error::other(format!("signal {signal}"))))
        .map_err(failed)?;
    let decoded = |bytes: Vec<u8>| {
        String::from_utf8(bytes).map_err(|error| {
            Error::Value(format!(
                "{} --version writes bytes outside UTF-8: {error}",
                Text::from_os(program.as_os_str()).repr()
            ))
        })
    };
    let stdout = decoded(output.stdout)?;
    decoded(output.stderr)?;
    Ok(newlines(stdout))
}

fn commit(version: &Value) -> Result<Value, Error> {
    let Value::Object(version) = version else {
        return Err(Error::Type(format!(
            "version.json holds a {}, not an object",
            python::type_name(version)
        )));
    };
    match version.get("verus") {
        Some(Value::Object(verus)) => Ok(verus.get("commit").cloned().unwrap_or(Value::Null)),
        Some(other) => Err(Error::Type(format!(
            "the verus member of version.json holds a {}, not an object",
            python::type_name(other)
        ))),
        None => Err(Error::Key("'verus'".to_owned())),
    }
}

fn pins(expected: &Value) -> Result<&Object, Error> {
    let Value::Object(expected) = expected else {
        return Err(Error::Type("the declaration is no object".to_owned()));
    };
    match expected.get("verus") {
        Some(Value::Object(pins)) => Ok(pins),
        Some(_) => Err(Error::Type("the declared verus is no object".to_owned())),
        None => Err(Error::Key("'verus'".to_owned())),
    }
}

fn pin<'a>(pins: &'a Object, key: &str) -> Result<&'a Value, Error> {
    pins.get(key)
        .ok_or_else(|| Error::Key(Text::from(key).repr()))
}

/// `pins_text` writes `None` for a member the record lacks or holds as null.
///
/// # Errors
///
/// [`Error::Value`] where a member holds a surrogate, which UTF-8 cannot encode.
fn pins_text(record: &Object, install: &InstallDigest) -> Result<String, Error> {
    let mut text = Text::from("- verus ");
    for (key, behind) in [
        ("version", " at "),
        ("commit", "; "),
        ("platform", "; toolchain "),
        ("toolchain", "\n- "),
        ("z3", " at "),
        ("z3_path", "\n"),
    ] {
        text.push_text(&python::str_of(record.get(key).unwrap_or(&Value::Null)));
        text.push_str(behind);
    }
    text.push_str(&format!(
        "- install tree sha256 {} over {} files\n",
        install.sha256(),
        install.files()
    ));
    text.to_str().map(str::to_owned).ok_or_else(|| {
        Error::Value("pins.txt is not written: its text holds a surrogate".to_owned())
    })
}

/// `solver_beside` is Python's `str(Path(path).parent / "z3")`, read over the code points of a text
/// that can hold a surrogate no file name spells.
fn solver_beside(path: &Text) -> Text {
    let mut names = vec![Text::new()];
    for code in path.code_points() {
        if code == u32::from(b'/') {
            names.push(Text::new());
        } else if let Some(name) = names.last_mut() {
            let _ = name.push_code_point(code);
        }
    }
    names.retain(|name| !name.is_empty() && *name != ".");
    names.pop();
    names.push(Text::from("z3"));
    let mut solver = Text::from(root(path.as_bytes()));
    solver.push_text(&Text::join("/", &names));
    solver
}

/// `joined` places `name`, one component, behind the components of `directory` with its empty and
/// `.` components dropped, and keeps the root that leads `directory`.
fn joined(directory: &[u8], name: &'static [u8]) -> PathBuf {
    let (root, mut names) = parts_os(directory);
    names.push(name);
    PathBuf::from(OsStr::from_bytes(&[root, &names.join(&b'/')].concat()))
}

fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_receipt(path, text).map_err(|refusal| refused(refusal.to_string()))
}

fn refused(reason: String) -> Error {
    Error::Refusal(Refusal::new(Code::ToolFailure, reason))
}

fn os_error(error: io::Error, path: &Path) -> Error {
    let path = Text::from_os(path.as_os_str()).repr();
    Error::Os(io::Error::new(error.kind(), format!("{error}: {path}")))
}

fn digested(error: DigestError) -> Error {
    match error {
        DigestError::NameNotUtf8 { .. } => Error::Value(error.to_string()),
        DigestError::Entry(entry) => {
            let path = entry.path().to_path_buf();
            os_error(entry.into_error(), &path)
        }
        error => Error::Os(io::Error::other(error.to_string())),
    }
}

fn members<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn os_text(bytes: &[u8]) -> Value {
    Value::String(Text::from_os(OsStr::from_bytes(bytes)))
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
