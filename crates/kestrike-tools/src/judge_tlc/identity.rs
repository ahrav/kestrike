//! The TLC judge's `identity` command records the Java runtime, the JDK tree, the TLC jar and the
//! committed models of a lane run in `identity.json` and `pins.txt` of the evidence directory.
//!
//! `identity` trusts the paths `--java` and `--jar` name, which it reads, hashes and starts by name,
//! and the directory `--evidence` names, which it makes and writes.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use super::registry::model_digests;
use super::run::digests;
use crate::environ::Environ;
use crate::fis_controller::SystemError;
use crate::genmc::refusal::{Error, tool_failure};
use crate::hit_gate::write_receipt;
use crate::install_digest::{DigestError, InstallDigest, install_digest};
use crate::json::{self, Integer, Object, Value};
use crate::paths;
use crate::process::{Interrupt, Overlong, captured_within, refuse_ignored_sigchld, spawned};
use crate::text::{self, Text};
use crate::tla_check::{Archive, member};
use crate::verify_receipts::{Link, open_nowait};

/// `identity` rejects a jar larger than `JAR_BOUND` bytes.
pub const JAR_BOUND: u64 = 256 << 20;

/// The seconds `java -version` has to exit with both streams at their end.
pub const JAVA_VERSION_SECONDS: u64 = 60;

static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    crate::classes::compiled(&format!(
        r"(?m)^Implementation-Version: (.+?){}*$",
        crate::classes::SPACE
    ))
});

fn os(error: &io::Error, path: &Path) -> Error {
    Error::Os(io::Error::new(
        error.kind(),
        SystemError::of(error, &[path]).to_string(),
    ))
}

pub(super) fn jar_bytes(jar: &Path) -> Result<Vec<u8>, Error> {
    let file = open_nowait(jar, Link::Followed).map_err(|error| os(&error, jar))?;
    let kind = file
        .metadata()
        .map_err(|error| os(&error, jar))?
        .file_type();
    if !(kind.is_file() || kind.is_dir()) {
        return Err(tool_failure(format!(
            "{} is no regular file",
            Text::from_os(jar.as_os_str())
        )));
    }
    let mut bytes = Vec::new();
    file.take(JAR_BOUND + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| os(&error, jar))?;
    if bytes.len() as u64 > JAR_BOUND {
        return Err(tool_failure(format!(
            "{} is larger than {JAR_BOUND} bytes",
            Text::from_os(jar.as_os_str())
        )));
    }
    Ok(bytes)
}

/// `manifest_version` returns the first `Implementation-Version` of the jar's manifest, or `None`.
fn manifest_version(bytes: &[u8]) -> Result<Option<String>, Error> {
    let manifest = member(bytes, "META-INF/MANIFEST.MF").map_err(|error| match error {
        Archive::Missing(line) => Error::Key(Text::from(line).repr()),
        Archive::Bad(line) | Archive::Os(line) | Archive::Refused(line) => tool_failure(line),
        Archive::Uncaught(line) => Error::Runtime(line),
    })?;
    let text = String::from_utf8(manifest).map_err(|error| {
        Error::Runtime(format!(
            "the manifest is not UTF-8 from byte {}",
            error.utf8_error().valid_up_to()
        ))
    })?;
    Ok(VERSION.captures(&text).map(|found| found[1].to_owned()))
}

fn decoded(bytes: Vec<u8>, stream: &str) -> Result<String, Error> {
    String::from_utf8(bytes)
        .map(text::newlines)
        .map_err(|error| {
            Error::Runtime(format!(
                "java -version wrote {stream} that is not UTF-8 from byte {}",
                error.utf8_error().valid_up_to()
            ))
        })
}

/// `java_version` starts `<java> -version` with `environ` and returns the first line of its standard
/// error, or of its standard output where standard error is empty, or the empty text, whatever the
/// child's exit status.
fn java_version(java: &Path, environ: &Environ) -> Result<Text, Error> {
    refuse_ignored_sigchld().map_err(tool_failure)?;
    let child = spawned(
        java.as_os_str(),
        environ,
        Overlong::Refused,
        &mut |command| {
            command
                .arg("-version")
                .stdin(Stdio::inherit())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        },
    )
    .map_err(|error| os(&error, java))?;
    let interrupt = Interrupt::new();
    let limit = Duration::from_secs(JAVA_VERSION_SECONDS);
    let output = match captured_within(child, limit, &interrupt) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            return Err(tool_failure(format!(
                "java -version did not end within {JAVA_VERSION_SECONDS} seconds"
            )));
        }
        Ok(Err(error)) => return Err(Error::Os(error)),
        Err(stop) => {
            return Err(tool_failure(format!(
                "the signal {} ended the wait for java -version",
                stop.0
            )));
        }
    };
    let stdout = decoded(output.stdout, "standard output")?;
    let stderr = decoded(output.stderr, "standard error")?;
    let chosen = if stderr.is_empty() { stdout } else { stderr };
    Ok(Text::from(chosen)
        .splitlines()
        .into_iter()
        .next()
        .unwrap_or_default())
}

/// `install_root` is the directory two levels above the resolved `java` path.
fn install_root(java: &Path) -> Result<PathBuf, Error> {
    let resolved = paths::resolve(java).map_err(|error| match error.raw_os_error() {
        Some(_) => os(&error, java),
        None => Error::Runtime(error.to_string()),
    })?;
    resolved
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            Error::Runtime(format!(
                "{} has fewer than two directories above it",
                Text::from_os(resolved.as_os_str())
            ))
        })
}

pub(super) fn digested(root: &Path) -> Result<InstallDigest, Error> {
    install_digest(root).map_err(|error| match error {
        DigestError::NameNotUtf8 { .. } => Error::Runtime(error.to_string()),
        other => Error::Os(io::Error::other(other.to_string())),
    })
}

fn tree(root: &Path) -> Result<Value, Error> {
    let digest = digested(root)?;
    let mut found = Object::new();
    found.insert("sha256", Value::String(Text::from(digest.sha256())));
    found.insert("files", Value::Integer(Integer::from(digest.files())));
    Ok(Value::Object(found))
}

fn text_value(text: impl Into<Text>) -> Value {
    Value::String(text.into())
}

/// `identity` writes the identity record and the pins of the lane's `java` and `jar` into `evidence`,
/// which it makes with its parents, and the record's `models` from the models under `top`.
pub fn identity(
    top: &Path,
    java: &Path,
    jar: &Path,
    evidence: &Path,
    environ: &Environ,
) -> Result<(), Error> {
    let bytes = jar_bytes(jar)?;
    let version = manifest_version(&bytes)?;
    let reported = java_version(java, environ)?;
    let install = tree(&install_root(java)?)?;
    let resolved_jar = paths::resolve(jar).map_err(|error| os(&error, jar))?;
    let sha = crate::python::hexdigest(&bytes);
    let models = digests(&model_digests(top)?);
    let mut java_record = Object::new();
    java_record.insert("path", text_value(Text::from_os(java.as_os_str())));
    java_record.insert("version", Value::String(reported.clone()));
    java_record.insert("install", install.clone());
    let mut jar_record = Object::new();
    jar_record.insert("path", text_value(Text::from_os(resolved_jar.as_os_str())));
    jar_record.insert("sha256", text_value(sha.as_str()));
    jar_record.insert(
        "version",
        version.as_deref().map_or(Value::Null, text_value),
    );
    let mut record = Object::new();
    record.insert("java", Value::Object(java_record));
    record.insert("jar", Value::Object(jar_record));
    record.insert("models", models.clone());
    fs::create_dir_all(evidence).map_err(|error| os(&error, evidence))?;
    let document = json::indented_by_nonfinite(&Value::Object(record), 2) + "\n";
    let written = |name: &str, text: &str| {
        write_receipt(&evidence.join(name), text)
            .map_err(|refusal| tool_failure(refusal.to_string()))
    };
    written("identity.json", &document)?;
    let tree_sha = match &install {
        Value::Object(found) => found
            .get("sha256")
            .map(crate::python::str_of)
            .unwrap_or_default(),
        _ => Text::new(),
    };
    let mut pins = text::text!(
        "- ",
        reported,
        " at ",
        java.as_os_str(),
        "; install sha256 ",
        tree_sha,
        "\n- tla2tools.jar ",
        version.as_deref().unwrap_or("None"),
        "; sha256 ",
        sha
    );
    if let Value::Object(models) = &models {
        for (name, digest) in models.iter() {
            pins.push_str("\n- ");
            if *name == "tla_check" {
                pins.push_str(super::registry::RUNNER_DIR);
            } else {
                pins.push_str("tla/");
                pins.push_text(name);
            }
            pins.push_str(" sha256 ");
            pins.push_text(&crate::python::str_of(digest));
        }
    }
    pins.push_str("\n");
    let encoded = pins.to_str().ok_or_else(|| {
        Error::Value("the pin lines hold a lone surrogate, which UTF-8 cannot encode".to_owned())
    })?;
    written("pins.txt", encoded)
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
