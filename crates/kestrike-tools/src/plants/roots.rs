//! The roots of a crate's test targets in one tree, as Cargo names them.
//!
//! [`target_roots`] starts `cargo metadata --no-deps` on the manifest of one crate of a tree and
//! prints, for each test target Cargo lists for that crate, the target's root as a path relative to
//! the tree and whether a walk of the target's modules starts there. Cargo reads the manifest; this
//! module reads Cargo's JSON and the file system.
//!
//! Cargo runs with the tree as its `CARGO_HOME`. Cargo ends its search for a workspace root and for
//! configuration at its home directory, so the answer depends on the tree's files alone, wherever
//! the tree stands.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::files::strerror;
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, unrecognized};
use crate::environ::Environ;
use crate::json::{self, Object, Value};
use crate::process::{self, Interrupt};
use crate::text::{Text, text};

const TOOL: &str = "plant-runner roots";
const USAGE: &str = "usage: plant-runner roots [-h] TREE CRATE";

/// The time one answer of Cargo may take. Cargo reads a workspace's manifests and lists a few
/// directories for it, which takes tens of milliseconds.
const LIMIT: Duration = Duration::from_secs(60);

const TABLE: [Opt; 2] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["TREE"],
        kind: Kind::Positional,
    },
];

/// `parse` reads `TREE` and `CRATE`: the table's positional row takes the first, and the one
/// leftover argument is the second.
fn parse(args: &[OsString]) -> Parsed<(OsString, OsString)> {
    let help = format!("{USAGE}\n\n{}", include_str!("roots.md"));
    let reader = Reader::new(TOOL, USAGE, &help, Prefixes::Refuse, &TABLE);
    match reader.parse_known(args) {
        Parsed::Run((values, extras)) => {
            let tree = values.get("TREE").expect("a required argument");
            match extras.as_slice() {
                [krate] => Parsed::Run((tree.to_os_string(), krate.clone())),
                [] => reader.refuse("the following arguments are required: CRATE".to_owned()),
                [_, rest @ ..] => reader.refuse(unrecognized(rest)),
            }
        }
        Parsed::Help(text) => Parsed::Help(text),
        Parsed::Refused { code, text } => Parsed::Refused { code, text },
    }
}

/// A tree's top with every link resolved, and the manifest of its crate under that top.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub tree: PathBuf,
    pub manifest: PathBuf,
}

impl Place {
    /// `of` resolves `tree` from the working directory and names the manifest of the crate at the
    /// relative path `krate` under it.
    ///
    /// # Errors
    ///
    /// `krate` is absolute or holds a `..` component, or `tree` resolves to no directory.
    pub(super) fn of(tree: &OsStr, krate: &OsStr) -> Result<Self, Text> {
        crate::paths::plain(Path::new(krate))
            .map_err(|outside| text!("the crate ", outside.to_string()))?;
        let unusable = |why: String| text!("the tree ", Text::from_os(tree), " ", why);
        let top = fs::canonicalize(tree)
            .map_err(|error| unusable(format!("cannot be resolved: {}", strerror(&error))))?;
        match fs::metadata(&top) {
            Ok(status) if status.is_dir() => Ok(Self {
                manifest: top.join(krate).join("Cargo.toml"),
                tree: top,
            }),
            Ok(_) => Err(unusable("is no directory".to_owned())),
            Err(error) => Err(unusable(format!("cannot be read: {}", strerror(&error)))),
        }
    }
}

/// `asked` starts `cargo metadata --no-deps` for the place's manifest, in the place's tree, and
/// returns Cargo's standard output. The child's environment is `environ` with the tree as
/// `CARGO_HOME`, and `asked` searches `environ`'s `PATH` when `cargo` is nonempty and contains no
/// `/`. If the run reaches `limit`, `asked` kills and reaps the child.
///
/// # Errors
///
/// SIGCHLD is ignored, Cargo cannot be started or followed, it runs past `limit`, or it exits with
/// another code than 0. On a nonzero exit, `asked` reports the exit code and appends the first
/// nonblank line of Cargo's standard error, trimmed, if one exists.
pub(super) fn asked(
    place: &Place,
    environ: &Environ,
    cargo: &OsStr,
    limit: Duration,
) -> Result<Vec<u8>, Text> {
    process::refuse_ignored_sigchld().map_err(Text::from)?;
    let mut environ = environ.clone();
    crate::environ::set(
        &mut environ,
        "CARGO_HOME",
        place.tree.clone().into_os_string(),
    );
    let started = process::spawned(cargo, &environ, &mut |command| {
        command
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .args(["--offline", "--manifest-path"])
            .arg(&place.manifest)
            .current_dir(&place.tree)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let child = started.map_err(|error| text!("cargo cannot be started: ", strerror(&error)))?;
    let output = match process::captured_within(child, limit, &Interrupt::new()) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            let seconds = limit.as_secs_f64().to_string();
            return Err(text!("cargo ran past ", seconds, " seconds"));
        }
        Ok(Err(error)) => return Err(text!("cargo's run cannot be followed: ", strerror(&error))),
        Err(stop) => {
            return Err(text!(
                "cargo's run was interrupted by signal ",
                stop.0.to_string()
            ));
        }
    };
    let code = process::exit_code(output.status);
    if code == 0 {
        return Ok(output.stdout);
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let first = said.lines().find(|line| !line.trim().is_empty());
    let mut reason = text!("cargo metadata exited ", code.to_string());
    if let Some(line) = first {
        reason.push_str(": ");
        reason.push_str(line.trim());
    }
    Err(reason)
}

fn member<'a>(object: &'a Object, name: &str, of: &str) -> Result<&'a Value, Text> {
    object
        .get(name)
        .ok_or_else(|| text!(of, " of cargo's answer holds no `", name, "`"))
}

fn string<'a>(object: &'a Object, name: &str, of: &str) -> Result<&'a Text, Text> {
    match member(object, name, of)? {
        Value::String(found) => Ok(found),
        _ => Err(text!(
            of,
            " of cargo's answer holds a `",
            name,
            "` that is no string"
        )),
    }
}

fn objects<'a>(object: &'a Object, name: &str, of: &str) -> Result<Vec<&'a Object>, Text> {
    let Value::Array(items) = member(object, name, of)? else {
        return Err(text!(
            of,
            " of cargo's answer holds a `",
            name,
            "` that is no list"
        ));
    };
    let held = items.iter().map(|item| match item {
        Value::Object(found) => Ok(found),
        _ => Err(text!(
            of,
            " of cargo's answer holds a member of `",
            name,
            "` that is no object"
        )),
    });
    held.collect()
}

/// `targets` reads Cargo's answer `answer` and returns the test targets of the package whose
/// manifest is `manifest`, each as its name and the `src_path` Cargo names, in the order of the
/// names' bytes. A test target is one whose `kind` is the list of the one string `test`.
///
/// # Errors
///
/// The answer is no UTF-8 or no JSON object with unique members; it lacks `packages` or a package's
/// `manifest_path`, the matching package's `targets`, or one of that package's targets' `kind`,
/// `name` or `src_path`, or holds one in another type; it holds no package of the manifest or
/// several; or two test targets share a name.
pub(super) fn targets(answer: &[u8], manifest: &Path) -> Result<Vec<(Text, Text)>, Text> {
    let read = std::str::from_utf8(answer).map_err(|_| Text::from("cargo's answer is no UTF-8"))?;
    let top = match json::parse_unique(read) {
        Ok(Value::Object(top)) => top,
        Ok(_) => return Err(Text::from("cargo's answer is no JSON object")),
        Err(error) => {
            return Err(text!(
                "cargo's answer is no JSON with unique members: ",
                error.to_string()
            ));
        }
    };
    let wanted = Text::from_os(manifest.as_os_str());
    let mut packages = Vec::new();
    for package in objects(&top, "packages", "the top")? {
        if *string(package, "manifest_path", "a package")? == wanted {
            packages.push(package);
        }
    }
    let [package] = packages.as_slice() else {
        let count = packages.len().to_string();
        return Err(text!(
            "cargo's answer holds ",
            count,
            " packages of the manifest ",
            wanted
        ));
    };
    let test = [Value::String(Text::from("test"))];
    let mut found: Vec<(Text, Text)> = Vec::new();
    for target in objects(package, "targets", "the package")? {
        let name = string(target, "name", "a target")?;
        let root = string(target, "src_path", "a target")?;
        let Value::Array(kind) = member(target, "kind", "a target")? else {
            return Err(Text::from(
                "a target of cargo's answer holds a `kind` that is no list",
            ));
        };
        if kind.as_slice() != test.as_slice() {
            continue;
        }
        if found.iter().any(|(held, _)| held == name) {
            return Err(text!(
                "cargo's answer holds two test targets named ",
                name.clone()
            ));
        }
        found.push((name.clone(), root.clone()));
    }
    found.sort();
    Ok(found)
}

/// `root` places the target root `named`, the absolute path Cargo gives, in `tree`. It returns the
/// root relative to `tree` after lexical normalization of `.` and `..`, and whether a walk starts
/// there: the path as Cargo names it resolves, each link followed, to the lexically normalized
/// absolute path, and a regular file stands there. A lookup that fails counts as a root where no
/// walk starts. It returns `None` for a root outside `tree`, for `tree` itself and for a name that
/// holds a lone surrogate.
///
/// # Errors
///
/// `named` is a relative path.
pub(super) fn root(tree: &Path, named: &Text) -> Result<Option<(Text, bool)>, Text> {
    let Some(given) = named.to_os() else {
        return Ok(None);
    };
    if !given.as_bytes().starts_with(b"/") {
        return Err(text!(
            "cargo's answer names the relative root ",
            named.clone()
        ));
    }
    let normal = PathBuf::from(OsString::from_vec(crate::paths::normalize(
        given.as_bytes(),
    )));
    let relative = match normal.strip_prefix(tree) {
        Ok(relative) if !relative.as_os_str().is_empty() => Text::from_os(relative.as_os_str()),
        _ => return Ok(None),
    };
    let resolved = fs::canonicalize(&given).is_ok_and(|reached| reached == normal);
    let starts = resolved && fs::metadata(&normal).is_ok_and(|status| status.is_file());
    Ok(Some((relative, starts)))
}

/// `listed` reads Cargo's answer `answer`. For each test target for which [`root`] returns `Some`,
/// the object it returns maps the target's name to the list of its root and whether a walk starts
/// there.
///
/// # Errors
///
/// Those of [`targets`] and of [`root`].
pub(super) fn listed(answer: &[u8], place: &Place) -> Result<Value, Text> {
    let mut object = Object::new();
    for (name, named) in targets(answer, &place.manifest)? {
        if let Some((relative, starts)) = root(&place.tree, &named)? {
            let entry = vec![Value::String(relative), Value::Bool(starts)];
            object.insert(name, Value::Array(entry));
        }
    }
    Ok(Value::Object(object))
}

/// `target_roots` reads the command line `args` after the word `roots` and prints the object of
/// [`listed`] for the tree and the crate it names, as one line on `out`, and returns 0. Cargo starts
/// with a copy of `env` whose `CARGO_HOME` is the tree. `target_roots` returns 1
/// where Cargo gave no answer it can read, and 2 for a tree or a crate it refuses, each with the
/// reason as one line on `err`. The help goes to `out` with exit 0, a refused command line to `err`
/// with the reader's code, and a line that `out` refuses returns 120.
pub fn target_roots(
    args: &[OsString],
    env: &Environ,
    out: &mut impl Write,
    err: &mut impl Write,
) -> u8 {
    let (tree, krate) = match parse(args) {
        Parsed::Run(named) => named,
        Parsed::Help(text) => {
            return match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
                Ok(()) => 0,
                Err(_) => super::UNANNOUNCED,
            };
        }
        Parsed::Refused { code, text } => {
            let _ = err.write_all(text.as_bytes());
            return code;
        }
    };
    let mut unanswered = |code: u8, reason: Text| {
        let shown = crate::text::escaped(&reason.to_string());
        let _ = writeln!(err, "{TOOL}: {shown}").and_then(|()| err.flush());
        code
    };
    let place = match Place::of(&tree, &krate) {
        Ok(place) => place,
        Err(reason) => return unanswered(2, reason),
    };
    let answer = asked(&place, env, OsStr::new("cargo"), LIMIT);
    match answer.and_then(|answer| listed(&answer, &place)) {
        Ok(object) => match writeln!(out, "{}", json::line(&object)).and_then(|()| out.flush()) {
            Ok(()) => 0,
            Err(_) => super::UNANNOUNCED,
        },
        Err(reason) => unanswered(1, reason),
    }
}

#[cfg(test)]
#[path = "roots_tests.rs"]
mod tests;
