use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;

use regex::Regex;

use super::check::check_identity;
use super::declaration::{check_declaration, read_within};
use crate::classes::{SPACE, compiled};
use crate::environ::{self, Environ};
use crate::genmc::input::member;
use crate::genmc::refusal::{Error, tool_failure};
use crate::hit_gate::write_receipt;
use crate::install_digest::{DigestError, InstallDigest, install_digest};
use crate::json::{self, Integer, Object, Value};
use crate::paths::{parent_os, parts_os, pure_os};
use crate::process::{Interrupt, Interrupted, Overlong, captured, refuse_ignored_sigchld, spawned};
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
/// Precondition: the caller is each probe's one waiter until `identity` reaps it, and the process may
/// signal each probe it starts. `captured` sends SIGKILL by the probe's process id where an output
/// reader fails to start; the id names the probe while the caller holds it unreaped.
/// [`refuse_ignored_sigchld`] checks the SIGCHLD disposition alone, ahead of the first start.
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
    let expected = read_within(declaration)?;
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
    let declared = member(member(&expected, "verus")?, "install")?;
    if matches!(declared, Value::String(pin) if *pin == install.sha256()) {
        refuse_ignored_sigchld().map_err(tool_failure)?;
        let version = version_text(&program, environ)?;
        let mut fields = HashMap::new();
        for found in FIELD.captures_iter(&version) {
            fields.insert(found[1].to_owned(), found[2].to_owned());
        }
        let z3 = strip_str(&version_text(&joined(&installed, b"z3"), environ)?).to_owned();
        let commit = commit(&read_within(&joined(&installed, b"version.json"))?)?;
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
    let pins_line = pins_text(&record, &install);
    let record = Value::Object(record);
    let mut text = json::indented_by_nonfinite(&record, 2);
    text.push('\n');
    let written = joined(&evidence, b"identity.json");
    write(&written, &text)?;
    write(&joined(&evidence, b"pins.txt"), &pins_line?)?;
    check_identity(&expected, &record)?;
    let mut line = json::line(&members([(
        "identity",
        os_text(written.as_os_str().as_bytes()),
    )]));
    line.push('\n');
    Ok(line.into_bytes())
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
    let child = spawned(
        program.as_os_str(),
        environ,
        Overlong::Refused,
        &mut |command| {
            command
                .arg("--version")
                .stdin(Stdio::inherit())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        },
    )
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

/// `joined` places `name`, one component, behind the components of `directory` with its empty and
/// `.` components dropped, and keeps the root that leads `directory`.
fn joined(directory: &[u8], name: &'static [u8]) -> PathBuf {
    let (root, mut names) = parts_os(directory);
    names.push(name);
    PathBuf::from(OsStr::from_bytes(&[root, &names.join(&b'/')].concat()))
}

fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_receipt(path, text).map_err(|refusal| tool_failure(refusal.to_string()))
}

fn os_error(error: io::Error, path: &Path) -> Error {
    let path = Text::from_os(path.as_os_str()).repr();
    Error::Os(io::Error::new(error.kind(), format!("{error}: {path}")))
}

fn digested(error: DigestError) -> Error {
    match error {
        DigestError::NameNotUtf8 { .. } => Error::Value(error.to_string()),
        DigestError::Entry(entry) => {
            let path = PathBuf::from(OsStr::from_bytes(&pure_os(
                entry.path().as_os_str().as_bytes(),
            )));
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
