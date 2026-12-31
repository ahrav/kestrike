use std::path::Path;

use super::identity::{digested, jar_bytes};
use super::registry::{REGISTRY, registry};
use super::run::index;
use crate::genmc::refusal::{Error, tool_failure};
use crate::install_digest::listed_whole;
use crate::json::Value;
use crate::python::{equal, hexdigest, repr, str_of};
use crate::text::Text;

fn declared<'r>(registry: &'r Value, tool: &str, field: &str) -> Result<&'r Value, Error> {
    let tool = index(registry, tool, "the registry")?;
    index(tool, field, "the registry's tool")
}

fn held(what: &str, path: &Path, found: &str, declared: &Value) -> Result<(), Error> {
    if equal(&Value::String(Text::from(found)), declared) {
        return Ok(());
    }
    Err(tool_failure(format!(
        "the {what} {} digests to {found}, declared {}",
        Text::from_os(path.as_os_str()),
        str_of(declared)
    )))
}

/// One read of the registry: the SHA-256 that it declares for the TLA+ tools jar, and its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredJar {
    pub sha256: String,
    pub registry: String,
}

/// # Errors
///
/// The errors of [`registry`], [`Error::Key`] and [`Error::Type`] for a registry without the member, and
/// a tool failure for a digest that is no string.
pub fn declared_jar(top: &Path) -> Result<DeclaredJar, Error> {
    let (declaration, registry) = registry(top)?;
    match declared(&Value::Object(declaration), "jar", "sha256")? {
        Value::String(sha256) => Ok(DeclaredJar {
            sha256: sha256.to_string(),
            registry,
        }),
        other => Err(tool_failure(format!(
            "{REGISTRY} declares the jar's SHA-256 as {}, no string",
            repr(other)
        ))),
    }
}

/// Returns the bytes of `jar` and their SHA-256, which equals [`declared_jar`]'s.
pub fn held_jar(top: &Path, jar: &Path) -> Result<(Vec<u8>, String), Error> {
    let archive = Value::String(declared_jar(top)?.sha256.into());
    jar_held(&archive, jar)
}

fn jar_held(archive: &Value, jar: &Path) -> Result<(Vec<u8>, String), Error> {
    let bytes = jar_bytes(jar)?;
    let found = hexdigest(&bytes);
    held("jar", jar, &found, archive)?;
    Ok((bytes, found))
}

pub fn installed(top: &Path, jdk: &Path, jar: &Path) -> Result<(), Error> {
    let registry = Value::Object(registry(top)?.0);
    jar_held(declared(&registry, "jar", "sha256")?, jar)?;
    let install = declared(&registry, "java", "install")?;
    listed_whole(jdk).map_err(|error| tool_failure(error.to_string()))?;
    held("JDK tree", jdk, digested(jdk)?.sha256(), install)
}
