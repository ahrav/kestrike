use std::path::Path;

use super::identity::{digested, jar_bytes};
use super::registry::registry;
use super::run::index;
use crate::genmc::refusal::{Error, tool_failure};
use crate::install_digest::listed_whole;
use crate::json::Value;
use crate::judge_quint::declared_for;
use crate::python::{equal, hexdigest, str_of};
use crate::text::Text;

/// `installed` holds the jar at `jar` and the JDK tree at `jdk` to the digests that the registry below
/// `top` declares, the JDK's for `architecture`.
///
/// # Errors
///
/// A tool failure that names the one of the two whose digest differs, the jar ahead of the tree, or
/// an architecture with no archive; and the errors of the registry's read and of the digests.
pub fn installed(top: &Path, architecture: &str, jdk: &Path, jar: &Path) -> Result<(), Error> {
    let registry = Value::Object(registry(top)?.0);
    let declared = |tool: &str, field: &str| {
        let tool = index(&registry, tool, "the registry")?;
        index(tool, field, "the registry's tool")
    };
    let held = |what: &str, path: &Path, found: &str, declared: &Value| {
        if equal(&Value::String(Text::from(found)), declared) {
            return Ok(());
        }
        Err(tool_failure(format!(
            "the {what} {} digests to {found}, declared {}",
            Text::from_os(path.as_os_str()),
            str_of(declared)
        )))
    };
    let archive = declared("jar", "sha256")?;
    held("jar", jar, &hexdigest(&jar_bytes(jar)?), archive)?;
    let java = index(&registry, "java", "the registry")?;
    let install = index(
        declared_for(java, "java", architecture)?,
        "install",
        "the registry's java",
    )?;
    listed_whole(jdk).map_err(|error| tool_failure(error.to_string()))?;
    held("JDK tree", jdk, digested(jdk)?.sha256(), install)
}
