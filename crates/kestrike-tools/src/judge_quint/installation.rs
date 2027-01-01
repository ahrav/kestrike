//! The Quint judge holds an installation to the registry `verification/quint/expected.json`: [`trees`]
//! holds two staged trees to the registry's install digests, and [`check_identity`] holds an identity
//! record's tools, trees and models to the registry and to its caller's listing of the bound files.
//! Every refusal is a tool failure, [`Code::ToolFailure`](crate::genmc::refusal::Code::ToolFailure)
//! (exit status 2), and a check ends at its first refusal or error.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::architecture::{AARCH64, X86_64, declared_for, variant};
use super::models::with_judge;
use super::readers::{joined, read_json};
use crate::genmc::refusal::{Error, contains, lookup, member, tool_failure};
use crate::install_digest::{DigestError, install_digest, listed_whole};
use crate::json::{Object, Value};
use crate::paths::pure_bytes;
use crate::python::{equal, repr, same, str_of, truthy};
use crate::text::{Text, text};

/// The registry's path below the checkout's top.
pub const REGISTRY: &str = "verification/quint/expected.json";

const NULL: &Value = &Value::Null;

/// `trees` reads the registry below `top` once through [`read_json`] and takes its `node.install` and
/// `quint.install` before digesting `node`, `node`'s from its [`variant`] for `architecture`; it
/// digests `modules` only once the digest of `node` equals
/// `node.install`. It digests each root in the form [`pure_bytes`] gives, empty and `.` components
/// dropped. [`install_digest`] treats links below each root as leaves. `trees` compares declared
/// values of any JSON type with [`equal`] and formats the declared value with [`str_of`] on a mismatch.
///
/// # Errors
///
/// A refusal of [`read_json`] passes unchanged, and so does the one of [`variant`] for an architecture
/// with no archive. A registry whose `node` or `quint` is absent, holds no
/// `install` or is no object is the tool failure `<registry> declares no node or quint install digest:
/// <error>`, `<registry>` the path [`joined`] spells. A digest other than the declared one is the tool
/// failure `the staged node tree digests to <digest>, declared <value>`, with `node_modules` for the
/// tree at `modules`. A failed walk or entry of [`install_digest`] is [`Error::Os`] of that failure's
/// kind, holding the [`DigestError`] that names the path, and a name or a link target outside UTF-8 is
/// [`Error::Value`].
pub fn trees(top: &Path, architecture: &str, node: &Path, modules: &Path) -> Result<(), Error> {
    trees_by(top, architecture, node, modules, |root| {
        install_digest(root).map(|found| found.sha256().to_owned())
    })
}

/// `trees_by` is [`trees`] with `digest` in place of the SHA-256 that [`install_digest`] gives a root.
pub(super) fn trees_by(
    top: &Path,
    architecture: &str,
    node: &Path,
    modules: &Path,
    mut digest: impl FnMut(&Path) -> Result<String, DigestError>,
) -> Result<(), Error> {
    let below = Path::new(REGISTRY);
    let registry = read_json(top, below)?.0;
    variant("node", architecture)?;
    let declared = |tool: &str| install_for(&registry, tool, architecture);
    let (first, second) = declared("node")
        .and_then(|first| Ok((first, declared("quint")?)))
        .map_err(|error| {
            tool_failure(format!(
                "{} declares no node or quint install digest: {error}",
                joined(top, below)
            ))
        })?;
    for (name, root, declared) in [("node", node, first), ("node_modules", modules, second)] {
        let root = PathBuf::from(OsStr::from_bytes(&pure_bytes(root.as_os_str().as_bytes())));
        let found = digest(&root).map_err(digest_error)?;
        if !equal(&Value::String(Text::from(found.as_str())), declared) {
            return Err(tool_failure(format!(
                "the staged {name} tree digests to {found}, declared {}",
                str_of(declared)
            )));
        }
    }
    Ok(())
}

/// `installed` verifies each tool tree's SHA-256 digest against the tool's `install` entry for
/// `architecture` in the registry below `top`, in the order of `tools`.
///
/// # Errors
///
/// `installed` returns the tool failure `the <tool> tree <path> digests to <digest>, declared <value>`
/// for the first tree whose digest differs. `installed` propagates registry lookup errors, tree
/// digest errors and the refusal of [`variant`].
pub fn installed(top: &Path, architecture: &str, tools: [(&str, &Path); 4]) -> Result<(), Error> {
    let registry = read_json(top, Path::new(REGISTRY))?.0;
    for (tool, root) in tools {
        let declared = install_for(&registry, tool, architecture)?;
        listed_whole(root).map_err(digest_error)?;
        let found = install_digest(root).map_err(digest_error)?;
        if !equal(&Value::String(Text::from(found.sha256())), declared) {
            return Err(tool_failure(format!(
                "the {tool} tree {} digests to {}, declared {}",
                Text::from_os(root.as_os_str()),
                found.sha256(),
                str_of(declared)
            )));
        }
    }
    Ok(())
}

pub(super) fn digest_error(error: DigestError) -> Error {
    let kind = match &error {
        DigestError::Walk { error, .. } => error.kind(),
        DigestError::Entry(entry) => entry.error().kind(),
        DigestError::NameNotUtf8 { .. } => return Error::Value(error.to_string()),
    };
    Error::Os(io::Error::new(kind, error))
}

fn subscript<'v>(object: &'v Object, key: &str) -> Result<&'v Value, Error> {
    object
        .get(key)
        .ok_or_else(|| Error::Key(Text::from(key).repr()))
}

/// `install_for` is the install digest that `registry` declares for `tool` on `architecture`.
fn install_for<'v>(
    registry: &'v Object,
    tool: &str,
    architecture: &str,
) -> Result<&'v Value, Error> {
    let declared = subscript(registry, tool)?;
    member(declared_for(declared, tool, architecture)?, "install")
}

/// `architecture` is the one whose declared JDK the identity `record` states: [`AARCH64`] where its
/// JDK tree has the digest declared for that one, and else [`X86_64`], by whose digests
/// [`check_identity`] then holds or refuses the record's trees. So both trees of a record have the
/// digests of one architecture.
pub(super) fn architecture(registry: &Object, record: &Object) -> Result<&'static str, Error> {
    let found = recorded_install(subscript(record, "java")?)?;
    Ok(match install_for(registry, "java", AARCH64) {
        Ok(declared) if equal(found, declared) => AARCH64,
        _ => X86_64,
    })
}

/// `check_identity` stops at the first failed check. In order, it checks the java version, the JDK
/// tree, the node version and tree, the Apalache tree, the quint version and tree, the Apalache version
/// quint launches, and the record's `models` against `models`, the caller's listing of the bound
/// files. Version lookups and the quint tree check use an empty object for a missing `java`, `node` or
/// `quint`; the JDK, Node.js and Apalache tree checks subscript `record` directly. The digest of the
/// JDK tree decides the [`architecture`] by whose digests the JDK and the Node.js tree are held.
/// Tree checks treat an
/// `install` that [`truthy`] holds false as a missing digest. The java check reads the registry ahead
/// of the record; the later checks read the record first.
///
/// The java check passes where the declared version, written by [`str_of`] between double quotes,
/// is a substring of a reported text, an element of a reported array by [`same`], or a key of a
/// reported object. The remaining checks use [`equal`], and the `models` check compares the record's
/// `models` with the listing as [`with_judge`] gives it, member by member with [`same`], in any order
/// of their members.
///
/// The caller passes a registry and a record whose values each nest within
/// [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels: `check_identity` writes a declared or reported
/// value by recursion, once per level.
///
/// # Errors
///
/// A mismatch returns its tool failure: `java reports <version>, declared <version>` when the
/// double-quoted declared version fails the containment check; `the JDK install tree is neither of the
/// declared ones`, with both digests, or for a registry that declares one alone `the JDK install tree differs from the
/// declared sha256 <digest>`; `node reports <version>, declared <version>`; `the Node.js install tree
/// differs from the declared sha256 <digest>`; `the Apalache install tree differs from the declared
/// sha256 <digest>`; `quint <version> or its node_modules tree differs from the declared <version>
/// install`; `quint launches Apalache <version>, declared <version>`; and `the model, runner or replay
/// source changed since the identity was taken`. Mismatch messages format reported values with
/// [`repr`] and declared values with [`str_of`]. A member missing from the registry, or a `node` or
/// `apalache` missing from `record` where a tree check subscripts it, is [`Error::Key`]; a record
/// without `java` ends at the java version's refusal where the registry declares `java.version`. A
/// member read from a non-object, and a reported java version that is a number, a boolean or null,
/// is [`Error::Type`]. A failed listing passed as `models` propagates its error at the final check.
pub fn check_identity(
    registry: &Object,
    record: &Object,
    models: Result<&Object, Error>,
) -> Result<(), Error> {
    let empty = Value::Object(Object::new());
    let tool = |key: &str| record.get(key).unwrap_or(&empty);
    let declared = |key: &str, field: &str| member(subscript(registry, key)?, field);
    let java = str_of(declared("java", "version")?);
    let quoted = Value::String(text!("\"", java, "\""));
    let reported = lookup(tool("java"), "version")?;
    let empty_text = Value::String(Text::new());
    if !contains(
        reported.unwrap_or(&empty_text),
        "java versions",
        &quoted,
        "a version",
    )? {
        return Err(tool_failure(format!(
            "java reports {}, declared {}",
            repr(reported.unwrap_or(NULL)),
            java
        )));
    }
    let tree = |key: &str, name: &str| {
        let found = recorded_install(subscript(record, key)?)?;
        let declared = install_for(registry, key, architecture(registry, record)?)?;
        if equal(found, declared) {
            return Ok(());
        }
        if key == "java"
            && let Ok(arm) = install_for(registry, key, AARCH64)
        {
            return Err(tool_failure(format!(
                "the {name} install tree is neither of the declared ones: sha256 {} for {X86_64} and {} for {AARCH64}",
                str_of(declared),
                str_of(arm)
            )));
        }
        Err(tool_failure(format!(
            "the {name} install tree differs from the declared sha256 {}",
            str_of(declared)
        )))
    };
    tree("java", "JDK")?;
    let reported = lookup(tool("node"), "version")?.unwrap_or(NULL);
    let node = declared("node", "version")?;
    if !equal(reported, node) {
        return Err(tool_failure(format!(
            "node reports {}, declared {}",
            repr(reported),
            str_of(node)
        )));
    }
    tree("node", "Node.js")?;
    tree("apalache", "Apalache")?;
    let quint = tool("quint");
    let reported = lookup(quint, "version")?.unwrap_or(NULL);
    let version = declared("quint", "version")?;
    if !equal(reported, version) || !equal(recorded_install(quint)?, declared("quint", "install")?)
    {
        return Err(tool_failure(format!(
            "quint {} or its node_modules tree differs from the declared {} install",
            repr(reported),
            str_of(version)
        )));
    }
    let launched = lookup(quint, "apalache")?.unwrap_or(NULL);
    let apalache = declared("apalache", "version")?;
    if !equal(launched, apalache) {
        return Err(tool_failure(format!(
            "quint launches Apalache {}, declared {}",
            repr(launched),
            str_of(apalache)
        )));
    }
    let found = record.get("models").unwrap_or(NULL);
    if !listed(found, &with_judge(models?)) {
        return Err(tool_failure(
            "the model, runner or replay source changed since the identity was taken".to_owned(),
        ));
    }
    Ok(())
}

fn listed(found: &Value, listing: &Object) -> bool {
    let Value::Object(found) = found else {
        return false;
    };
    let index: BTreeMap<&Text, &Value> =
        listing.iter().map(|(name, value)| (name, value)).collect();
    found.len() == listing.len()
        && found
            .iter()
            .all(|(name, value)| index.get(name).is_some_and(|listed| same(value, listed)))
}

fn recorded_install(tool: &Value) -> Result<&Value, Error> {
    match lookup(tool, "install")? {
        Some(install) if truthy(install) => Ok(lookup(install, "sha256")?.unwrap_or(NULL)),
        _ => Ok(NULL),
    }
}

pub fn declared_versions(top: &Path) -> Result<[Text; 2], Error> {
    let registry = read_json(top, Path::new(REGISTRY))?.0;
    Ok([
        version_of(&registry, "quint")?,
        version_of(&registry, "java")?,
    ])
}

/// The version of the one tool `tool` as [`REGISTRY`] declares it. A caller makes a path of it, so a string with a
/// lone surrogate, which no path holds, is refused.
pub fn declared_version(top: &Path, tool: &str) -> Result<String, Error> {
    let version = version_of(&read_json(top, Path::new(REGISTRY))?.0, tool)?;
    version
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| undeclared(tool))
}

fn version_of(registry: &Object, tool: &str) -> Result<Text, Error> {
    match registry.get(tool).map(|row| lookup(row, "version")) {
        Some(Ok(Some(Value::String(version)))) => Ok(version.clone()),
        _ => Err(undeclared(tool)),
    }
}

fn undeclared(tool: &str) -> Error {
    tool_failure(format!(
        "{REGISTRY} declares no version of {tool} as a string"
    ))
}
