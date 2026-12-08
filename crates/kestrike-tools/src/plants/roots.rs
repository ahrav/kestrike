//! The roots of a crate's test targets in one tree, as Cargo names them.
//!
//! [`target_roots`] starts `cargo metadata --no-deps` on the manifest of one crate of a tree and
//! prints, for each test target Cargo lists for that crate, the target's root as a path relative to
//! the tree and whether a walk of the target's modules starts there. Cargo reads the manifest; this
//! module reads Cargo's JSON and the file system.
//!
//! Cargo gets the tree as its `CARGO_HOME`. For a crate below the tree's top, Cargo ends its search
//! for a workspace root at its home directory, so the search reads manifests of the tree alone. For a
//! crate at the tree's top the search starts above the tree, and a manifest whose `package.workspace`
//! names a directory above the tree sends Cargo there: in both layouts Cargo reads manifests above
//! the tree, and [`asked`] returns an error where Cargo refuses one. [`targets`] returns an error for
//! an answer whose `workspace_root` lies outside the tree.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::files::strerror;
use super::judge::{member, string};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::environ::Environ;
use crate::json::{self, Object, Value};
use crate::process::{self, Interrupt};
use crate::text::{Text, text};

const TOOL: &str = "plant-runner roots";
const USAGE: &str = "usage: plant-runner roots [-h] --cargo PATH TREE CRATE";

/// The time one answer of Cargo may take. Cargo reads a workspace's manifests and lists a few
/// directories for it, which takes tens of milliseconds.
const LIMIT: Duration = Duration::from_secs(60);

const TABLE: [Opt; 3] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--cargo"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
    Opt {
        names: &["TREE"],
        kind: Kind::Positional,
    },
];

/// `parse` reads `--cargo`, `TREE` and `CRATE` and returns them in that order: the table's
/// positional row takes `TREE`, and the one leftover argument is `CRATE`. `parse` returns the
/// reader's help and each of the reader's refusals first. On a command line the reader accepts,
/// `parse` rejects each argument ahead of the first `--` that the table reads as an unknown
/// option. The first `--` ends the
/// options wherever it appears; `parse` consumes that marker and treats each later `--` as a value.
fn parse(args: &[OsString]) -> Parsed<[OsString; 3]> {
    let help = format!("{USAGE}\n\n{}", include_str!("roots.md"));
    let reader = Reader::new(TOOL, USAGE, &help, Prefixes::Refuse, &TABLE);
    let mut unknown = Vec::new();
    let mut ended = None;
    for (at, arg) in args.iter().enumerate() {
        match reader.reads(arg) {
            Ok(Reads::End) => {
                ended = Some(at);
                break;
            }
            Ok(Reads::Unknown) => unknown.push(arg.clone()),
            _ => {}
        }
    }
    match reader.parse_known(args) {
        Parsed::Run(_) if !unknown.is_empty() => reader.refuse(unrecognized(&unknown)),
        Parsed::Run((values, mut extras)) => {
            // The leftovers end with every argument behind the first `--`, less `TREE` where it
            // stands there. The reader drops that `--` only where it stands beside `TREE`, so a
            // `--` directly ahead of those arguments is the one that ended the options.
            let behind = ended.map_or(0, |at| args.len() - at - 1);
            if let Some(marker) = extras.len().checked_sub(behind + 1)
                && ended.is_some()
                && extras[marker] == "--"
            {
                extras.remove(marker);
            }
            let given = |name| {
                values
                    .get(name)
                    .expect("a required argument")
                    .to_os_string()
            };
            match extras.as_slice() {
                [krate] => Parsed::Run([given("--cargo"), given("TREE"), krate.clone()]),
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
    /// relative path `krate` under it, after lexical normalization.
    ///
    /// # Errors
    ///
    /// `tree` resolves to no directory, or the manifest's path is absolute, holds a `..` component
    /// or leads, with each link followed, outside the tree.
    pub(super) fn of(tree: &OsStr, krate: &OsStr) -> Result<Self, Text> {
        let unusable = |why: String| text!("the tree ", Text::from_os(tree), " ", why);
        let top = fs::canonicalize(tree)
            .map_err(|error| unusable(format!("cannot be resolved: {}", strerror(&error))))?;
        match fs::metadata(&top) {
            Ok(status) if status.is_dir() => {}
            Ok(_) => return Err(unusable("is no directory".to_owned())),
            Err(error) => return Err(unusable(format!("cannot be read: {}", strerror(&error)))),
        }
        let manifest = crate::paths::confined(&top, &Path::new(krate).join("Cargo.toml"))
            .map_err(|outside| text!("the crate's manifest ", outside.to_string()))?;
        let normal = crate::paths::normalize(manifest.as_os_str().as_bytes());
        Ok(Self {
            manifest: PathBuf::from(OsString::from_vec(normal)),
            tree: top,
        })
    }
}

/// `asked` runs the program `cargo` as `cargo metadata --no-deps` for `place.manifest` in this
/// process's working
/// directory and returns Cargo's standard output. Cargo and rustup search for configuration and
/// toolchain files from that working directory upward, and Cargo reads `config.toml` or the older
/// `config` at the tree's
/// top as its home's configuration. The child's environment is `environ` with the
/// tree as `CARGO_HOME`, and `asked` searches `environ`'s `PATH` when `cargo` is nonempty and
/// contains no `/`. If the run reaches `limit`, `asked` kills and reaps the child.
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

fn objects<'a>(object: &'a Object, name: &str, of: &str) -> Result<Vec<&'a Object>, Text> {
    let Value::Array(items) = member(object, name, of)? else {
        return Err(text!(of, " holds a `", name, "` that is no list"));
    };
    let held = items.iter().map(|item| match item {
        Value::Object(found) => Ok(found),
        _ => Err(text!(
            of,
            " holds a member of `",
            name,
            "` that is no object"
        )),
    });
    held.collect()
}

const TOP: &str = "the top of cargo's answer";
const PACKAGE: &str = "a package of cargo's answer";
const TARGET: &str = "a target of cargo's answer";

/// `rooted` checks the `workspace_root` that Cargo's answer `top` names against `tree`: the root,
/// after lexical normalization of `.` and `..`, is `tree` or a path below it.
///
/// # Errors
///
/// `workspace_root` is missing, has a non-string value, contains a lone surrogate, or normalizes to
/// a path outside `tree`.
fn rooted(top: &Object, tree: &Path) -> Result<(), Text> {
    let named = string(top, "workspace_root", TOP)?;
    let inside = named.to_os().is_some_and(|given| {
        let normal = crate::paths::normalize(given.as_bytes());
        Path::new(OsStr::from_bytes(&normal)).starts_with(tree)
    });
    if inside {
        return Ok(());
    }
    Err(text!(
        "cargo's answer names the workspace root ",
        named.clone(),
        " outside the tree"
    ))
}

/// `targets` reads Cargo's answer `answer` and returns the test targets of the package whose
/// manifest is `place.manifest`, each as its name and the `src_path` Cargo names, in the order of
/// the names' bytes. A test target has `kind` equal to `["test"]`.
///
/// # Errors
///
/// The answer is no UTF-8 or no JSON object with unique members; [`rooted`] refuses its
/// `workspace_root` for `place.tree`; it lacks `packages` or a package's
/// `manifest_path`, the matching package's `targets`, or one of that package's targets' `kind`,
/// `name` or `src_path`, or holds one in another type, a `kind` with a member that is no string
/// among them; it holds no package of the manifest or several; or two test targets share a name.
pub(super) fn targets(answer: &[u8], place: &Place) -> Result<Vec<(Text, Text)>, Text> {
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
    rooted(&top, &place.tree)?;
    let wanted = Text::from_os(place.manifest.as_os_str());
    let mut packages = Vec::new();
    for package in objects(&top, "packages", TOP)? {
        if *string(package, "manifest_path", PACKAGE)? == wanted {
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
    for target in objects(package, "targets", "the package of cargo's answer")? {
        let name = string(target, "name", TARGET)?;
        let root = string(target, "src_path", TARGET)?;
        let Value::Array(kind) = member(target, "kind", TARGET)? else {
            return Err(Text::from(
                "a target of cargo's answer holds a `kind` that is no list",
            ));
        };
        if kind.iter().any(|held| !matches!(held, Value::String(_))) {
            return Err(Text::from(
                "a target of cargo's answer holds a `kind` with a member that is no string",
            ));
        }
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
    for (name, named) in targets(answer, place)? {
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
/// where `--cargo` is empty or Cargo gave no answer it can read, and 2 for a `--cargo` that is no
/// absolute path and for a tree or a crate it refuses, each with the
/// reason as one line on `err`. The help goes to `out` with exit 0, a refused command line to `err`
/// with the reader's code, and a line that `out` refuses returns 120.
pub fn target_roots(
    args: &[OsString],
    env: &Environ,
    out: &mut impl Write,
    err: &mut impl Write,
) -> u8 {
    let [cargo, tree, krate] = match parse(args) {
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
    if cargo.is_empty() {
        return unanswered(1, Text::from("the caller names no Cargo"));
    }
    if !cargo.as_bytes().starts_with(b"/") {
        let named = Text::from_os(&cargo);
        return unanswered(2, text!("the Cargo ", named, " is no absolute path"));
    }
    let place = match Place::of(&tree, &krate) {
        Ok(place) => place,
        Err(reason) => return unanswered(2, reason),
    };
    let answer = asked(&place, env, &cargo, LIMIT);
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
