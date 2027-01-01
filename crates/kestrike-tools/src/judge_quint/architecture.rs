//! The architectures that the registries `verification/quint/expected.json` and
//! `verification/tlc/expected.json` declare archives for. The JDK and Node.js hold machine code, so each
//! has an archive and an install digest of its own for each of them. The archive of Apalache holds its
//! solver for both, and Quint's package and the jar of the TLA+ tools hold no machine code, so these
//! three are declared once.
//!
//! A tool's own members are those of [`X86_64`]. For [`AARCH64`] a tool of [`NATIVE`] has its `url`,
//! its `sha256` and its `install` in its member of that name.

use crate::genmc::refusal::{Error, member, tool_failure};
use crate::json::Value;
use crate::text::Text;

/// The architecture whose archives stand in a tool's own members.
pub const X86_64: &str = "x86_64";
/// The architecture whose archives stand in the member of its name.
pub const AARCH64: &str = "aarch64";
/// The tools with an archive for each architecture.
const NATIVE: [&str; 2] = ["java", "node"];
/// The member of a join's manifest entry that names a shard's architecture other than [`X86_64`].
const MEMBER: &str = "architecture";

/// `variant` is the member of `tool` that holds its archive for `architecture`, and `None` where
/// that is the tool itself.
///
/// # Errors
///
/// A tool failure that names `architecture`, where the registry declares no archive for it.
pub fn variant(tool: &str, architecture: &str) -> Result<Option<&'static str>, Error> {
    match architecture {
        X86_64 => Ok(None),
        AARCH64 => Ok(NATIVE.contains(&tool).then_some(AARCH64)),
        other => Err(tool_failure(format!(
            "the pinned tools are declared for {X86_64} and {AARCH64}, and this host is {other}"
        ))),
    }
}

/// `declared_for` is the part of `declared`, the registry's entry of `tool`, that holds its archive for
/// `architecture`, by [`variant`].
///
/// # Errors
///
/// The refusal of [`variant`], and the error of [`member`] for an entry with no such part.
pub fn declared_for<'v>(
    declared: &'v Value,
    tool: &str,
    architecture: &str,
) -> Result<&'v Value, Error> {
    match variant(tool, architecture)? {
        Some(own) => member(declared, own),
        None => Ok(declared),
    }
}

/// `noted` adds `architecture` to a shard's `entry` where it is not [`X86_64`], so the manifest of a
/// join of `x86_64` shards keeps its bytes.
pub(super) fn noted(entry: &mut crate::json::Object, architecture: &str) {
    if architecture != X86_64 {
        entry.insert(MEMBER, Value::String(Text::from(architecture)));
    }
}

/// `recorded` is the architecture that [`noted`] left in `entry`.
pub(super) fn recorded(entry: &Value) -> &str {
    match entry {
        Value::Object(entry) => match entry.get(MEMBER) {
            Some(Value::String(name)) => name.to_str().unwrap_or(X86_64),
            _ => X86_64,
        },
        _ => X86_64,
    }
}
