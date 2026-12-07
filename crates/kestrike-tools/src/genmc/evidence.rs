//! The GenMC lane checks the recorded Cargo configuration that shapes the kernels' build, and each
//! case's command line and environment. The caller vouches for the evidence directory and the checkout
//! root it names, and these functions read the files under both as the caller's own.

use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::refusal::{
    Error, listed, member, openable, parse_json, read_strict, string, strings, tool_failure,
};
use crate::genmc::is_file;
use crate::json::{Object, Text, Value};
use crate::paths::{joined, name, parent, parts, parts_os, resolve, walks_whole};
use crate::python::{equal, repr, str_of};

const OPTION: &str = "--dump-error-graph=";

/// The rule [`check_command`] applies to the graph and manifest arguments of a recorded command:
/// [`Site::Lane`] where the judgment runs on the host that ran the lane, [`Site::Away`] on another host,
/// where [`check_command`] compares the recorded graph file name and manifest suffix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    /// The graph argument, resolved, equals the resolved graph path, and the manifest argument,
    /// resolved, equals the manifest: the declared text for an absolute package, and the declared
    /// path joined to the resolved checkout root for a relative one.
    Lane,
    /// The graph argument's file name equals that of the resolved graph path, and the manifest
    /// argument's last parts equal the manifest's parts under the checkout root. The comparison is of
    /// names; the caller compares the recorded graph and checkout roots across cases.
    Away,
}

/// The graph directory and the checkout that a case's recorded command names, as the command wrote
/// them. `graph` is the parent of the graph option's path, and `checkout` the parts of the
/// manifest argument with as many last parts removed as the declared manifest has under the checkout
/// root; an absolute path's root, `/` or `//`, is its first part. `checkout` is empty where the checkout
/// root is the manifest itself, and where the argument has no more parts than are removed.
///
/// Both are read from the text alone as pure POSIX paths, and two commands have equal roots where both
/// texts are equal. Redundant slashes, `.` steps and a trailing slash change neither text. A link, a
/// `..` step, a `//` root or a relative spelling gives other roots where it stands in the text the type
/// holds: the graph's directory, or the parts the manifest argument keeps. Two spellings that differ in
/// the graph's last part alone, or in the manifest's removed parts alone, give equal roots: two links
/// to the manifest in one directory give one `checkout`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    graph: String,
    checkout: Vec<String>,
}

/// The components of `path` behind those of `root`, where both texts have the same root and `root`'s
/// components are the first of `path`'s, each component as [`parts`] reads it.
fn relative_to<'p>(path: &'p str, root: &str) -> Option<Vec<&'p str>> {
    let (path_root, names) = parts(path);
    let (root_root, prefix) = parts(root);
    (path_root == root_root && names.starts_with(&prefix)).then(|| names[prefix.len()..].to_vec())
}

const SHAPING_TABLES: [&str; 5] = ["profile", "target", "unstable", "patch", "source"];

const SHAPING_BUILD_KEYS: [&str; 8] = [
    "rustc",
    "rustc-wrapper",
    "rustc-workspace-wrapper",
    "target",
    "target-dir",
    "build-dir",
    "rustflags",
    "rustdocflags",
];

const SHAPING_ENV_PREFIXES: [&str; 3] = ["CASE", "RUST", "CARGO"];

/// The one `target` table a recorded configuration may hold: the aarch64 table of the repository's
/// `.cargo/config.toml`, which enables LSE atomics. It changes with that file.
static ADMITTED_TARGET: LazyLock<Value> = LazyLock::new(|| {
    crate::json::parse(
        r#"{"cfg(target_arch = \"aarch64\")": {"rustflags": ["-C", "target-feature=+lse"], "rustdocflags": ["-C", "target-feature=+lse"]}}"#,
    )
    .expect("the admitted target table is JSON")
});

/// `check_config` rejects build-shaping entries in `evidence/cargo-config.json`: a shaping table, a
/// shaping `build` key and an `[env]` name with a shaping prefix. A `target` table equal to
/// the repository's aarch64 LSE table is the one admitted table.
///
/// # Errors
///
/// `check_config` returns a tool failure for a configuration that is no regular file, bytes that are
/// no UTF-8, text the JSON reader refuses (nesting past [`crate::json::MAX_DEPTH`] included), a value
/// that is no object, a `build` or `env` that is no object, and a shaping entry. A failed lookup or
/// read of the file is [`Error::Os`].
pub fn check_config(evidence: &Path) -> Result<(), Error> {
    let path = evidence.join("cargo-config.json");
    let read = if is_file(&path).map_err(Error::Os)? {
        Some(read_strict(&path))
    } else {
        None
    };
    config_held(read)
}

/// `config_held` holds the configuration `read` to the rules of [`check_config`]: `None` for no regular
/// file, or the file's text decoded as strict UTF-8 with `\r\n` and a lone `\r` as `\n`, or the error
/// of its read. A failed decode arrives as [`Error::Value`], which gives the refusal of an unreadable
/// configuration, and [`Error::Runtime`] gives malformed evidence.
///
/// # Errors
///
/// The errors of [`check_config`].
pub(super) fn config_held(read: Option<Result<String, Error>>) -> Result<(), Error> {
    let Some(read) = read else {
        return Err(tool_failure(
            "the lane left no recorded cargo configuration".to_owned(),
        ));
    };
    let config = match read.and_then(|text| parse_json(&text)) {
        Ok(config) => config,
        Err(Error::Runtime(error)) => {
            return Err(tool_failure(format!("malformed evidence: {error}")));
        }
        Err(Error::Value(error)) => {
            return Err(tool_failure(format!(
                "the recorded cargo configuration is unreadable: {error}"
            )));
        }
        Err(error) => return Err(error),
    };
    let Value::Object(config) = &config else {
        return Err(tool_failure(
            "the recorded cargo configuration is not a table".to_owned(),
        ));
    };
    let empty = Object::new();
    let table = |key: &str| match config.get(key) {
        None => Ok(&empty),
        Some(Value::Object(table)) => Ok(table),
        Some(_) => Err(tool_failure(format!(
            "malformed evidence: the recorded cargo configuration's {key} is not a table"
        ))),
    };
    let build = table("build")?;
    let env = table("env")?;
    let mut entries: Vec<String> = SHAPING_TABLES
        .iter()
        .filter(|&&table| {
            config
                .get(table)
                .is_some_and(|value| !(table == "target" && equal(value, &ADMITTED_TARGET)))
        })
        .map(|&table| table.to_owned())
        .collect();
    entries.extend(
        SHAPING_BUILD_KEYS
            .iter()
            .filter(|key| build.get(key).is_some())
            .map(|key| format!("build.{key}")),
    );
    let mut names: Vec<_> = env.iter().map(|(name, _)| name.clone()).collect();
    names.sort();
    entries.extend(
        names
            .iter()
            .filter(|name| {
                let name = name.to_string();
                SHAPING_ENV_PREFIXES
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
            })
            .map(|name| format!("env.{name}")),
    );
    if entries.is_empty() {
        Ok(())
    } else {
        Err(tool_failure(format!(
            "the cargo configuration sets {}",
            entries.join(", ")
        )))
    }
}

/// `path` as [`resolve`] resolves it, with a NUL byte refused where the walk looks a name up: in the
/// first component that holds one, when the walk reads that far, and in the resolved path. A component
/// behind a link whose target leads back to that link is kept as written and looked up only as part of
/// the resolved path, so a NUL there counts unless a later `..` cancels its component. The walk's steps
/// and its lookups are those of `Path.resolve()` of Python 3.9.23 and of each later release of Python
/// 3.9, and the NUL is refused where that method's lookups raise for it.
pub(super) fn resolved(path: &Path) -> Result<PathBuf, Error> {
    let raw = path.as_os_str().as_bytes();
    if let Some(nul) = raw.iter().position(|&byte| byte == 0) {
        let before = raw[..nul]
            .iter()
            .rposition(|&byte| byte == b'/')
            .map_or(0, |slash| slash + 1);
        if walks_whole(&raw[..before]).map_err(lookup_error)? {
            openable(path)?;
        }
    }
    let resolved = resolve(path).map_err(lookup_error)?;
    openable(&resolved)?;
    Ok(resolved)
}

/// `lookup_error` maps an error that holds a [`crate::paths::Loop`] to [`Error::Loop`], another error
/// of kind `Other`, which the walks give for links nested past [`crate::paths::DEPTH`] and for
/// directories nested past [`crate::genmc::WALK_DEPTH`], to [`Error::Runtime`], and every other error
/// to [`Error::Os`].
pub(super) fn lookup_error(error: io::Error) -> Error {
    if error
        .get_ref()
        .is_some_and(|inner| inner.is::<crate::paths::Loop>())
    {
        Error::Loop(error.to_string())
    } else if error.kind() == io::ErrorKind::Other {
        Error::Runtime(error.to_string())
    } else {
        Error::Os(error)
    }
}

/// `ran_declared` returns the roots when `argv` matches the declared command under `site`'s rule and
/// `None` on mismatch. `under` holds the manifest's parts under the checkout root, and an empty `under`
/// gives an empty checkout.
fn ran_declared(
    argv: &[String],
    record: &Value,
    options: &Value,
    graph: &Path,
    manifest: &Path,
    under: &[&str],
    site: Site,
) -> Result<Option<Roots>, Error> {
    let [head @ .., graph_option, manifest_argument] = argv else {
        return Ok(None);
    };
    let mut wanted = vec![member(member(record, "binary")?, "path")?.clone()];
    wanted.extend(listed(options, "the declared options")?.iter().cloned());
    if !equal(&strings(head), &Value::Array(wanted)) {
        return Ok(None);
    }
    let Some(path) = graph_option.strip_prefix(OPTION) else {
        return Ok(None);
    };
    let (root, names) = parts(manifest_argument);
    let written: Vec<&str> = [root]
        .into_iter()
        .filter(|root| !root.is_empty())
        .chain(names)
        .collect();
    let kept = if under.is_empty() {
        0
    } else {
        written.len().saturating_sub(under.len())
    };
    let declared = match site {
        Site::Lane => {
            resolved(Path::new(path))?.as_os_str() == graph.as_os_str()
                && resolved(Path::new(manifest_argument))?.as_os_str() == manifest.as_os_str()
        }
        Site::Away => {
            let graph_name = parts_os(graph.as_os_str().as_bytes()).1.last().copied();
            name(path).as_bytes() == graph_name.unwrap_or_default() && written[kept..] == *under
        }
    };
    if !declared {
        return Ok(None);
    }
    Ok(Some(Roots {
        graph: parent(path),
        checkout: written[..kept]
            .iter()
            .map(|&part| part.to_owned())
            .collect(),
    }))
}

/// `check_command` checks the recorded command and environment of case `name`. The command is the
/// record's binary path, the declared options, `--dump-error-graph=` with the case's graph file in
/// `evidence`, and the manifest `<root>/<package's parent>/run-<name>/Cargo.toml`; the environment
/// holds exactly the case's five pinned entries.
///
/// The checkout root is resolved before the manifest's path is built from it. Under [`Site::Lane`] the
/// graph and manifest arguments are resolved before they are compared, each comparison of the resolved
/// spellings byte for byte, so a path with the root `//` differs from the same components under `/`.
/// Under [`Site::Away`] the two arguments are read as text: the graph argument's last component, as
/// [`parts`] reads it, equals the resolved graph path's file name, and the manifest argument's last
/// components equal the manifest's components under the checkout root. A declared command returns
/// its [`Roots`], which the caller compares across the cases of one lane run.
///
/// # Errors
///
/// `check_command` returns a tool failure for a command or environment mismatch, [`Error::Key`] for a
/// member the declaration or the identity record lacks, [`Error::Type`] for a member of another JSON
/// type, [`Error::Value`] for a recorded path whose resolution looks up a name that holds a NUL byte and
/// for a declared package whose manifest lies outside the resolved checkout root, [`Error::Runtime`] for
/// a path whose lookup meets links nested past [`crate::paths::DEPTH`], [`Error::Loop`] for one whose
/// lookup meets a link loop, and [`Error::Os`]
/// for another failed lookup. The graph path, the declared package and then the checkout root are read
/// first, for an absolute package as for a relative one, and a manifest outside the checkout root is
/// refused ahead of every other member and argument.
///
/// The manifest of an absolute package lies under the checkout root where its text has the root's
/// root text and begins with the root's components, each component as [`parts`] reads it. The manifest
/// is read as text alone, so a manifest spelled through a link into the checkout lies outside it and
/// one that leaves it by a `..` step behind the root's components lies under it. A relative package is
/// joined to the resolved root and lies under it. The value error's text is `'<manifest>' is not in the
/// subpath of '<root>' OR one path is relative and the other is absolute.`, with each path as
/// [`Text::repr`] writes it.
#[allow(clippy::too_many_arguments)]
pub fn check_command(
    root: &Path,
    name: &str,
    expected: &Value,
    record: &Value,
    argv: &[String],
    env: &Object,
    evidence: &Path,
    site: Site,
) -> Result<Roots, Error> {
    let graph = resolved(&evidence.join(format!("genmc-{name}.dot")))?;
    let package = string(member(expected, "package")?, "the declared package")?;
    let tail = joined(
        &joined(&parent(package), &format!("run-{name}")),
        "Cargo.toml",
    );
    let checkout = resolved(root)?;
    let (manifest, under) = if tail.starts_with('/') {
        // The manifest is UTF-8 text, so it lies under no checkout root whose path is no UTF-8 text.
        let Some(under) = checkout
            .to_str()
            .and_then(|checkout| relative_to(&tail, checkout))
        else {
            return Err(Error::Value(format!(
                "{} is not in the subpath of {} OR one path is relative and the other is absolute.",
                Text::from(tail.as_str()).repr(),
                Text::from_os(checkout.as_os_str()).repr()
            )));
        };
        (PathBuf::from(&tail), under)
    } else {
        let mut manifest = checkout;
        manifest.push(&tail);
        (manifest, parts(&tail).1)
    };
    let options = member(expected, "options")?;
    let Some(roots) = ran_declared(argv, record, options, &graph, &manifest, &under, site)? else {
        let mut joined = Vec::new();
        let declared = listed(options, "the declared options")?;
        for item in declared.iter() {
            let Value::String(item) = item else {
                return Err(Error::Type("a declared option is no string".to_owned()));
            };
            joined.push(item);
        }
        return Err(tool_failure(format!(
            "{name} ran {}, not genmc {} {OPTION}{} {}",
            repr(&strings(argv)),
            Text::join(" ", joined),
            graph.display(),
            manifest.display()
        )));
    };
    let rustc = member(record, "rustc")?;
    let mut pinned = Object::new();
    pinned.insert("CASE", Value::String(name.into()));
    pinned.insert("RUSTUP_TOOLCHAIN", member(rustc, "name")?.clone());
    let mut compiler = str_of(member(rustc, "toolchain")?);
    compiler.push_str("/bin/rustc");
    pinned.insert("RUSTC", Value::String(compiler));
    pinned.insert("RUSTC_WRAPPER", Value::String("".into()));
    pinned.insert("RUSTC_WORKSPACE_WRAPPER", Value::String("".into()));
    let env = Value::Object(env.clone());
    let pinned = Value::Object(pinned);
    if !equal(&env, &pinned) {
        return Err(tool_failure(format!(
            "{name} ran with {}, not {}",
            repr(&env),
            repr(&pinned)
        )));
    }
    Ok(roots)
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;
