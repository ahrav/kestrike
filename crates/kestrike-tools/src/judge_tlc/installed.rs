use std::path::Path;

use super::identity::{digested, jar_bytes};
use super::registry::{REGISTRY, registry, registry_read};
use super::run::index;
use crate::genmc::refusal::{Error, tool_failure};
use crate::install_digest::listed_whole;
use crate::json::Value;
use crate::measure::sha256::is_hex;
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

/// The words with which each TLC opens the line that names its version.
pub const BANNER: &str = "TLC2 Version";

/// What the registry declares for the TLA+ tools jar: its SHA-256, and the line in which its TLC names its
/// own version in the log of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredJar {
    pub sha256: String,
    pub banner: String,
}

/// One read of the registry: the SHA-256 of its bytes, and what they declare for the jar.
pub struct JarRegistry {
    pub digest: String,
    pub jar: Result<DeclaredJar, Error>,
}

/// # Errors
///
/// The error of [`registry`] for a file whose bytes it could not read. `jar` holds each other one of its
/// errors, [`Error::Key`] and [`Error::Type`] for a registry without a member, and a tool failure for a
/// digest other than 64 lowercase hexadecimal digits or a banner other than one line that holds [`BANNER`].
pub fn jar_registry(top: &Path) -> Result<JarRegistry, Error> {
    let (digest, declaration) = registry_read(top)?;
    let jar = declaration.and_then(|declaration| jar_of(&Value::Object(declaration)));
    Ok(JarRegistry { digest, jar })
}

fn jar_of(registry: &Value) -> Result<DeclaredJar, Error> {
    let member = |field, holds: fn(&str) -> bool, wanted| {
        let value = declared(registry, "jar", field)?;
        let text = match value {
            Value::String(text) => text.to_str().filter(|text| holds(text)),
            _ => None,
        };
        text.map(str::to_owned).ok_or_else(|| {
            let found = repr(value);
            tool_failure(format!(
                "{REGISTRY} declares the jar's {field} as {found}, {wanted}"
            ))
        })
    };
    Ok(DeclaredJar {
        sha256: member("sha256", is_hex, "not 64 lowercase hexadecimal digits")?,
        banner: member(
            "banner",
            |text| text.contains(BANNER) && !text.contains(['\n', '\r']),
            "not one line that holds `TLC2 Version`",
        )?,
    })
}

/// Returns the bytes of `jar` and their SHA-256, which equals the one that [`jar_registry`] reads.
pub fn held_jar(top: &Path, jar: &Path) -> Result<(Vec<u8>, String), Error> {
    let archive = Value::String(jar_registry(top)?.jar?.sha256.into());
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
