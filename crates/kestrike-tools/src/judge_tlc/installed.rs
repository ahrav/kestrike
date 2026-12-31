use std::path::Path;

use super::identity::{digested, jar_bytes};
use super::registry::registry;
use super::run::index;
use crate::genmc::refusal::{Error, tool_failure};
use crate::install_digest::listed_whole;
use crate::json::Value;
use crate::python::{equal, hexdigest, str_of};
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

/// The SHA-256 that `verification/tlc/expected.json` under `top` declares for the TLA+ tools jar.
pub fn declared_jar(top: &Path) -> Result<Value, Error> {
    declared(&Value::Object(registry(top)?.0), "jar", "sha256").cloned()
}

/// Returns the SHA-256 of `jar`, which equals [`declared_jar`]'s.
pub fn held_jar(top: &Path, jar: &Path) -> Result<String, Error> {
    jar_held(&Value::Object(registry(top)?.0), jar)
}

fn jar_held(registry: &Value, jar: &Path) -> Result<String, Error> {
    let archive = declared(registry, "jar", "sha256")?;
    let found = hexdigest(&jar_bytes(jar)?);
    held("jar", jar, &found, archive)?;
    Ok(found)
}

pub fn installed(top: &Path, jdk: &Path, jar: &Path) -> Result<(), Error> {
    let registry = Value::Object(registry(top)?.0);
    jar_held(&registry, jar)?;
    let install = declared(&registry, "java", "install")?;
    listed_whole(jdk).map_err(|error| tool_failure(error.to_string()))?;
    held("JDK tree", jdk, digested(jdk)?.sha256(), install)
}
