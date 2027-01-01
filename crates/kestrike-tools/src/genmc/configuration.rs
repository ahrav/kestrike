//! [`shaping`] names the entries of a Cargo configuration that replace or wrap the compiler,
//! retarget or reflag a build, change a profile or replace a source.

use std::sync::LazyLock;

use crate::environ::Environ;
use crate::json::{Object, Text, Value};
use crate::python::equal;

/// `paths` overrides a dependency's source with a local directory. `host` configures the linker
/// and compiler flags for host builds, including build scripts and proc macros, and
/// `target-applies-to-host` selects whether `target` applies to those builds.
pub const SHAPING_TABLES: [&str; 9] = [
    "profile",
    "target",
    "unstable",
    "patch",
    "source",
    "paths",
    "resolver",
    "host",
    "target-applies-to-host",
];

pub const SHAPING_BUILD_KEYS: [&str; 9] = [
    "rustc",
    "rustc-wrapper",
    "rustc-workspace-wrapper",
    "target",
    "target-dir",
    "build-dir",
    "dep-info-basedir",
    "rustflags",
    "rustdocflags",
];

pub const SHAPING_ENV_PREFIXES: [&str; 3] = ["CASE", "RUST", "CARGO"];

/// Cargo runs an alias of either name in place of the subcommand a lane starts, `cargo-kani` or
/// `cargo-miri`.
pub const SUBCOMMAND_ALIASES: [&str; 2] = ["kani", "miri"];

/// A configuration may hold this one `target` table, which enables LSE atomics for rustc and
/// rustdoc on aarch64.
pub static ADMITTED_TARGET: LazyLock<Value> = LazyLock::new(|| {
    crate::json::parse(
        r#"{"cfg(target_arch = \"aarch64\")": {"rustflags": ["-C", "target-feature=+lse"], "rustdocflags": ["-C", "target-feature=+lse"]}}"#,
    )
    .expect("the admitted target table is JSON")
});

/// `NotTable` names the configuration key whose value must be a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotTable(pub &'static str);

fn table<'c>(config: &'c Object, key: &'static str) -> Result<Option<&'c Object>, NotTable> {
    match config.get(key) {
        None => Ok(None),
        Some(Value::Object(table)) => Ok(Some(table)),
        Some(_) => Err(NotTable(key)),
    }
}

fn admitted(table: &str, value: &Value) -> bool {
    table == "target" && equal(value, &ADMITTED_TARGET)
}

/// `shaping` names each entry of `config` that shapes a build, in this order: the members of
/// [`SHAPING_TABLES`], with `target` named where its value differs from [`ADMITTED_TARGET`],
/// `build.<key>` for each key of [`SHAPING_BUILD_KEYS`], and `env.<name>` for each `[env]` name with
/// a prefix from [`SHAPING_ENV_PREFIXES`], in lexicographic order by environment name.
///
/// # Errors
///
/// [`NotTable`] identifies the first non-table value among `build` and `env`, in that order.
pub fn shaping(config: &Object) -> Result<Vec<String>, NotTable> {
    let build = table(config, "build")?;
    let env = table(config, "env")?;
    let mut entries: Vec<String> = SHAPING_TABLES
        .iter()
        .filter(|&&table| {
            config
                .get(table)
                .is_some_and(|value| !admitted(table, value))
        })
        .map(|&table| table.to_owned())
        .collect();
    if let Some(build) = build {
        entries.extend(
            SHAPING_BUILD_KEYS
                .iter()
                .filter(|key| build.get(key).is_some())
                .map(|key| format!("build.{key}")),
        );
    }
    let mut names: Vec<&Text> = env
        .into_iter()
        .flat_map(Object::iter)
        .map(|(name, _)| name)
        .filter(|name| {
            let shown = name.to_string();
            SHAPING_ENV_PREFIXES
                .iter()
                .any(|prefix| shown.starts_with(prefix))
        })
        .collect();
    names.sort();
    entries.extend(names.iter().map(|name| format!("env.{name}")));
    Ok(entries)
}

/// `projected` returns the part of `config` that a lane records: every member of
/// [`SHAPING_TABLES`] that `config` holds, every key of [`SHAPING_BUILD_KEYS`] that its `build`
/// holds, every name of its `env`, and each key of [`SUBCOMMAND_ALIASES`] that its `alias` holds.
/// `projected` preserves a
/// `target` equal to [`ADMITTED_TARGET`] and uses `null` as a presence marker for every other
/// selected entry. [`shaping`] returns the same entries for `config` and for its projection.
///
/// # Errors
///
/// [`NotTable`] identifies the first non-table value among `build`, `env` and `alias`, in that order.
pub fn projected(config: &Object) -> Result<Object, NotTable> {
    let build = table(config, "build")?;
    let env = table(config, "env")?;
    let alias = table(config, "alias")?;
    let mut kept = Object::new();
    for name in SHAPING_TABLES {
        if let Some(value) = config.get(name) {
            let value = if admitted(name, value) {
                ADMITTED_TARGET.clone()
            } else {
                Value::Null
            };
            kept.insert(name, value);
        }
    }
    let mut withheld = |member: &str, names: Vec<Text>| {
        if !names.is_empty() {
            let mut table = Object::new();
            for name in names {
                table.insert(name, Value::Null);
            }
            kept.insert(member, Value::Object(table));
        }
    };
    let present = |table: &Object, keys: &[&str]| -> Vec<Text> {
        keys.iter()
            .filter(|key| table.get(key).is_some())
            .map(|&key| Text::from(key))
            .collect()
    };
    if let Some(build) = build {
        withheld("build", present(build, &SHAPING_BUILD_KEYS));
    }
    if let Some(env) = env {
        withheld("env", env.iter().map(|(name, _)| name.clone()).collect());
    }
    if let Some(alias) = alias {
        withheld("alias", present(alias, &SUBCOMMAND_ALIASES));
    }
    Ok(kept)
}

const SHAPING_VARIABLES: [&str; 8] = [
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "RUSTC_BOOTSTRAP",
];

/// `shapes_as_variable` matches names in [`SHAPING_VARIABLES`]; `CARGO_BUILD_<KEY>` for each key of
/// [`SHAPING_BUILD_KEYS`]; `CARGO_<TABLE>` and each name that starts with `CARGO_<TABLE>_` for each
/// member of [`SHAPING_TABLES`], which covers `CARGO_TARGET_DIR` and `CARGO_HOST_LINKER`; and each
/// name that starts with `CARGO_ENV_`. `<KEY>` and `<TABLE>` are in upper case with `_` for each `-`.
pub fn shapes_as_variable(name: &str) -> bool {
    let upper = |key: &str| key.to_ascii_uppercase().replace('-', "_");
    if SHAPING_VARIABLES.contains(&name) {
        return true;
    }
    let Some(key) = name.strip_prefix("CARGO_") else {
        return false;
    };
    key.starts_with("ENV_")
        || key.strip_prefix("BUILD_").is_some_and(|key| {
            SHAPING_BUILD_KEYS
                .iter()
                .any(|shaping| upper(shaping) == key)
        })
        || SHAPING_TABLES.iter().any(|table| {
            key.strip_prefix(upper(table).as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
        })
}

/// Whether `environ` holds no variable that [`shapes_as_variable`] names, apart from those of
/// `assigned`, which the caller sets itself.
///
/// # Errors
///
/// A sentence that names the variables, each once and in the order of their bytes.
pub(crate) fn unshaped_variables(environ: &Environ, assigned: &[&str]) -> Result<(), String> {
    let names = environ.iter().filter_map(|(name, _)| name.to_str());
    let shapes = |name: &&str| shapes_as_variable(name) && !assigned.contains(name);
    let mut set: Vec<&str> = names.filter(shapes).collect();
    set.sort_unstable();
    set.dedup();
    if set.is_empty() {
        return Ok(());
    }
    let set = set.join(", ");
    Err(format!("the environment sets {set}, which shapes a build"))
}

#[cfg(test)]
#[path = "configuration_tests.rs"]
mod tests;
