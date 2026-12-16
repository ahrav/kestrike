//! The selection judge uses libtest targets rooted in the library's module tree, each target's
//! root text and module directory, diagnostics for required witnesses that name no source test,
//! and the lane's compiled test listings. Each crate, target, module and test name stays inside
//! the directory it is joined to.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::evidence::read_committed;
use super::fault::Fault;
use super::lane::{Arch, LaneRoot};
use super::shared::{READ_LIMIT, spelled};
use super::values::listed;
use crate::classes::{WORD, compiled, is_word};
use crate::control_text::{module_scopes, placed_root, spliced};
use crate::json::Value;
use crate::ownership;
use crate::python;
use crate::text::{LONE_RETURN, Text, lone_return, newlines, text};

/// `TREE_TARGET` captures the name from matching `name` and `path` lines in any manifest table.
static TREE_TARGET: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"(?m)^name = "({WORD}+)"\npath = "src/{WORD}+\.rs"$"#
    ))
});

/// `component` requires a name for a single directory entry.
///
/// # Errors
///
/// `component` returns a `ValueError` fault if `name` is empty, equals `.` or `..`, or contains
/// `/` or NUL.
fn component<'n>(name: &'n str, what: &str) -> Result<&'n str, Fault> {
    if matches!(name, "" | "." | "..") || name.contains(['/', '\0']) {
        let shown = python::repr_3_9(&Value::String(Text::from(name)));
        return Err(Fault::new(
            "ValueError",
            format!("the {what} {shown} names no entry of its directory"),
        ));
    }
    Ok(name)
}

/// `source_text` reads the file through [`read_committed`] within [`READ_LIMIT`] bytes and
/// converts `\r\n` and `\r` to `\n`.
///
/// # Errors
///
/// `source_text` returns the fault of [`read_committed`], and a `UnicodeDecodeError` fault for
/// bytes outside UTF-8.
fn source_text(path: &Path) -> Result<String, Fault> {
    decoded(path).map(newlines)
}

/// The file's text as [`source_text`] reads it, with the file's own line endings.
fn decoded(path: &Path) -> Result<String, Fault> {
    let path = spelled(path);
    String::from_utf8(read_committed(&path, READ_LIMIT)?).map_err(|error| {
        Fault::new(
            "UnicodeDecodeError",
            text!(path, ": ", error.utf8_error().to_string()),
        )
    })
}

/// The text of a target's Rust root as [`source_text`] reads it. A carriage return with no line
/// feed behind it is refused: Rust reads on through it inside a line comment, so taking it for
/// a line end would list the comment's rest as code. A manifest is read by [`source_text`].
///
/// # Errors
///
/// The faults of [`source_text`], and a `ValueError` fault with the path and the line of the
/// first such carriage return.
fn root_text(path: &Path) -> Result<String, Fault> {
    let text = decoded(path)?;
    match lone_return(&text) {
        Some(line) => {
            let place = text!(spelled(path), ": line ", line.to_string());
            Err(Fault::new("ValueError", text!(place, ": ", LONE_RETURN)))
        }
        None => Ok(newlines(text)),
    }
}

/// `tree_targets` collects names from `crates/<crate>/Cargo.toml` wherever a matching `name`
/// line directly precedes a `path` line for a file `src/<word>.rs`. Such a target compiles the
/// library's module tree under its own root.
///
/// # Errors
///
/// `tree_targets` propagates manifest read faults and returns a `ValueError` if `krate` is
/// empty, equals `.` or `..`, or contains `/` or NUL.
pub fn tree_targets(top: &Path, krate: &str) -> Result<BTreeSet<String>, Fault> {
    let manifest = top
        .join("crates")
        .join(component(krate, "crate")?)
        .join("Cargo.toml");
    let text = source_text(&manifest)?;
    Ok(TREE_TARGET
        .captures_iter(&text)
        .map(|found| found[1].to_owned())
        .collect())
}

/// `LibtestRoot` uses `directory` for module resolution and `listed` for the source name in
/// Cargo's `Running` header.
pub struct LibtestRoot {
    text: String,
    directory: PathBuf,
    source: PathBuf,
    target: String,
    listed: String,
}

impl LibtestRoot {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn lane(&self) -> LaneRoot<'_> {
        LaneRoot::new(&self.text, &self.directory, &self.source)
    }

    /// `listings` returns the target's `--list` and `--list --ignored` output, respectively.
    /// The first lists `names` followed by `ignored`; the second lists `ignored`.
    pub fn listings(&self, names: &[String], ignored: &[String]) -> (String, String) {
        let header = format!(
            "     Running {} (target/debug/deps/{}-0123abcd)",
            self.listed, self.target
        );
        let listing = |names: &mut dyn Iterator<Item = &String>| {
            let mut text = format!("{header}\n");
            let mut count = 0_usize;
            for name in names {
                text.push_str(name);
                text.push_str(": test\n");
                count += 1;
            }
            let plural = if count == 1 { "" } else { "s" };
            text.push_str(&format!("\n{count} test{plural}, 0 benchmarks\n"));
            text
        };
        (
            listing(&mut names.iter().chain(ignored)),
            listing(&mut ignored.iter()),
        )
    }
}

/// `rooted_in_tests` returns whether `target` of the crate `krate` is an integration target, whose
/// root is `crates/<crate>/tests/<target>.rs`: every target but the library target, the crate's
/// name with `_` for each `-`, and the targets of [`tree_targets`], which root in the crate's
/// own roots.
///
/// # Errors
///
/// `rooted_in_tests` propagates manifest read faults and returns a `ValueError` if `krate` or
/// `target` is empty, equals `.` or `..`, or contains `/` or NUL.
pub fn rooted_in_tests(top: &Path, krate: &str, target: &str) -> Result<bool, Fault> {
    let target = component(target, "target")?;
    let library = target == component(krate, "crate")?.replace('-', "_");
    Ok(!library && !tree_targets(top, krate)?.contains(target))
}

/// Where the sources of a required target that another crate's record cites are read from, by
/// the crate's manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rooting {
    /// The crate's first root, `lib.rs` ahead of `main.rs`: the library target, and a target of
    /// [`tree_targets`] whose manifest path is not the crate's binary root.
    First,
    /// The crate's binary root: a target of [`tree_targets`] whose manifest path is `src/main.rs`.
    Binary,
    /// `tests/<target>.rs`: a `[[test]]` table of the target's name with that path or with none,
    /// or no such table where the manifest leaves automatic discovery on and the file stands.
    Tests,
    /// A `[[test]]` table of the target's name roots it at the path held here, which is not
    /// `tests/<target>.rs`.
    Elsewhere(String),
    /// The manifest builds no test target of the name: no `[[test]]` table names it, and
    /// automatic discovery is off or no file `tests/<target>.rs` stands.
    Unbuilt,
}

/// What `line` of a manifest assigns to `key` as a string: `Some(Some(text))` for a basic or a
/// literal string, with any spaces around the key and the `=` and with a comment behind the
/// value, `Some(None)` for a value of another form, and `None` for a line that does not assign
/// the key.
impl Rooting {
    /// Why a reader that takes `tests/<target>.rs` for the root of `target` of the crate `krate`
    /// reads no test there: the words for a target the manifest roots at another file, with
    /// `read` for what the reader takes from the flat file, and for a target the manifest does
    /// not build. `None` for every other rooting. The admission and the listing reader refuse
    /// by these words, so neither takes a flat file for a target declared elsewhere.
    pub fn refusal(&self, krate: &str, target: &str, read: &str) -> Option<String> {
        match self {
            Self::Elsewhere(path) => Some(format!(
                "the manifest of {krate} roots {target} at {path}, and {read} is read from \
                 tests/{target}.rs alone"
            )),
            Self::Unbuilt => Some(format!(
                "the manifest of {krate} builds no test target {target} at tests/{target}.rs"
            )),
            Self::First | Self::Binary | Self::Tests => None,
        }
    }
}

fn assigned<'l>(line: &'l str, key: &str) -> Option<Option<&'l str>> {
    let value = line.trim_start().strip_prefix(key)?;
    let value = value.trim_start().strip_prefix('=')?.trim();
    let quoted = ['"', '\''].into_iter().find_map(|quote| {
        let (text, behind) = value.strip_prefix(quote)?.split_once(quote)?;
        let behind = behind.trim_start();
        (behind.is_empty() || behind.starts_with('#')).then_some(text)
    });
    Some(quoted)
}

/// `rooting` returns how the manifest of the crate `krate` roots `target`. It reads the tables
/// of the manifest by their lines: a table opens at a line that starts with `[`, and holds the
/// lines that assign its `name` and its `path` a string and, for `[package]`, a line that sets
/// `autotests` to `false`. A `path` of a `[[test]]` table that names the target and is written
/// in another form than one string counts as a path elsewhere. The library target reads no
/// manifest. It resolves no root
/// beyond these: a target the manifest roots at another file is told apart, not followed.
///
/// # Errors
///
/// `rooting` propagates manifest read faults and the fault of the status lookup of
/// `tests/<target>.rs`, and returns a `ValueError` if `krate` or `target` is empty, equals `.`
/// or `..`, or contains `/` or NUL.
pub fn rooting(top: &Path, krate: &str, target: &str) -> Result<Rooting, Fault> {
    let target = component(target, "target")?;
    if target == component(krate, "crate")?.replace('-', "_") {
        return Ok(Rooting::First);
    }
    let package = top.join("crates").join(krate);
    let text = source_text(&package.join("Cargo.toml"))?;
    let (mut automatic, mut binary, mut test) = (true, false, None);
    let (mut table, mut name, mut path) = ("", None, None);
    for line in text.lines().chain(["["]) {
        let line = line.trim();
        if line.starts_with('[') {
            if name == Some(target) {
                binary |= path == Some("src/main.rs");
                if table == "[[test]]" {
                    test = Some(path.map(str::to_owned));
                }
            }
            (table, name, path) = (line, None, None);
        } else if let Some(found) = assigned(line, "name") {
            name = found;
        } else if let Some(found) = assigned(line, "path") {
            path = Some(found.unwrap_or(line));
        } else if table == "[package]" {
            let spaced = |letter: &char| !letter.is_whitespace();
            let set: String = line.chars().filter(spaced).collect();
            automatic &= !set.starts_with("autotests=false");
        }
    }
    if TREE_TARGET
        .captures_iter(&text)
        .any(|found| &found[1] == target)
    {
        return Ok(if binary {
            Rooting::Binary
        } else {
            Rooting::First
        });
    }
    let flat = format!("tests/{target}.rs");
    Ok(match test {
        Some(Some(path)) if path != flat => Rooting::Elsewhere(path),
        Some(_) => Rooting::Tests,
        None if automatic && ownership::is_file(&package.join(&flat))? => Rooting::Tests,
        None => Rooting::Unbuilt,
    })
}

/// The library target, the crate's name with `_` for each `-`, and a target of [`tree_targets`]
/// root in the crate's first root, `lib.rs` ahead of `main.rs`, with each sibling `include!`
/// spliced, and resolve their modules under `crates/<crate>/src`. Any other target is
/// `crates/<crate>/tests/<target>.rs` and resolves its modules under `crates/<crate>/tests`,
/// where the crate's manifest builds the target at that file by [`rooting`]: a file of the
/// target's name that the manifest does not build, or builds from another path, is no root.
/// Each root is read as Rust source: one that holds a carriage return with no line feed behind
/// it is refused, since Rust reads on through it inside a line comment.
/// The root `tests/tools.rs` of a tools package holds the case declarations of [`spliced`] in
/// the place of its include. No library root includes a module list of the tools crate's build
/// script: a walk from the tools crate's library root reads `src/tools/mod.rs` spliced.
///
/// # Errors
///
/// `libtest_root` propagates manifest and source read faults. It returns `IndexError` if a
/// library or tree target lacks a crate root file, and `ValueError` if `krate` or `target` is
/// empty, equals `.` or `..`, or contains `/` or NUL, or with the words of
/// [`Rooting::refusal`] if the file `tests/<target>.rs` stands and the manifest does not build
/// the target there. A target with no such file keeps the fault of the file's read. For the
/// root `tests/tools.rs` of a tools
/// package it returns the faults of [`spliced`], each with the path it implicates: the listed
/// directory for a listing that fails, the entry for one the build script refuses or whose
/// status lookup fails, and the root itself where an outer attribute stands on its include.
pub fn libtest_root(top: &Path, krate: &str, target: &str) -> Result<LibtestRoot, Fault> {
    let package = top.join("crates").join(component(krate, "crate")?);
    let target = component(target, "target")?;
    let library = target == krate.replace('-', "_");
    let (text, directory, source, listed) = if !rooted_in_tests(top, krate, target)? {
        let (name, text) = placed_root(&package, false)?
            .ok_or_else(|| Fault::new("IndexError", "list index out of range"))?;
        let directory = package.join("src");
        let listed = if library {
            "unittests src/lib.rs".to_owned()
        } else {
            format!("src/{target}.rs")
        };
        (text, directory.clone(), directory.join(name), listed)
    } else {
        let directory = package.join("tests");
        let source = directory.join(format!("{target}.rs"));
        let listed = format!("tests/{target}.rs");
        let text = root_text(&source)?;
        let built = rooting(top, krate, target)?;
        if let Some(words) = built.refusal(krate, target, "a target's listing") {
            return Err(Fault::new("ValueError", words));
        }
        (spliced(text, &source)?, directory, source, listed)
    };
    Ok(LibtestRoot {
        text,
        directory,
        source,
        target: target.to_owned(),
        listed,
    })
}

/// `rust_files` returns all entries under `directory` whose names end in `.rs`, at any depth, in
/// path order. The walk descends only into entries whose own file type is a directory.
fn rust_files(directory: &Path) -> Result<Vec<PathBuf>, Fault> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(directory) = pending.pop() {
        let failed = |error| Fault::system(&directory, &error);
        for entry in fs::read_dir(&directory).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|error| Fault::system(&path, &error))?;
            if kind.is_dir() {
                pending.push(path.clone());
            }
            if entry.file_name().as_bytes().ends_with(b".rs") {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

fn holds_test(file: &Path) -> Result<bool, Fault> {
    Ok(ownership::is_file(file)? && source_text(file)?.contains("#[test]"))
}

fn declares(scope: &str, function: &str) -> bool {
    scope
        .match_indices(&format!("fn {function}("))
        .any(|(at, _)| !scope[..at].chars().next_back().is_some_and(is_word))
}

/// `witness_sources` returns diagnostics for required `modules` and `tests` of library target
/// `target` of the crate `krate`, the modules first and then the tests, each in the given order:
/// `<crate>/<target>: required module <module> holds no #[test] in its sources` where
/// `crates/<crate>/src/<module path>` is a directory with no `*.rs` file at any depth that holds
/// the text `#[test]`. For a non-directory `path`, the same diagnostic applies if
/// `path.with_extension("rs")` does not name a file containing `#[test]`. The second diagnostic
/// is `<crate>/<target>: required test <id> names no fn of its module's scope` where the first
/// scope the walk reaches for the id holds no `fn <name>(` at a word edge. For a directory,
/// `witness_sources` checks `.rs` paths in sorted order and stops at the first file containing
/// `#[test]`.
///
/// # Errors
///
/// `witness_sources` propagates directory-listing, file-read, and scope-walk faults and returns
/// a `ValueError` if `krate` or a module name is empty, equals `.` or `..`, or contains `/` or
/// NUL.
pub fn witness_sources(
    top: &Path,
    krate: &str,
    target: &str,
    modules: &[&str],
    tests: &[&str],
) -> Result<Vec<String>, Fault> {
    let source = top
        .join("crates")
        .join(component(krate, "crate")?)
        .join("src");
    let mut problems = Vec::new();
    for module in modules {
        let mut path = source.clone();
        for name in module.split("::") {
            path.push(component(name, "module name")?);
        }
        let files = if ownership::is_dir(&path)? {
            rust_files(&path)?
        } else {
            vec![path.with_extension("rs")]
        };
        let mut held = false;
        for file in &files {
            if holds_test(file)? {
                held = true;
                break;
            }
        }
        if !held {
            problems.push(format!(
                "{krate}/{target}: required module {module} holds no #[test] in its sources"
            ));
        }
    }
    // A test's scope depends on its module path alone, so each path is walked once.
    let mut scopes: HashMap<&str, String> = HashMap::new();
    for test in tests {
        let (path, function) = test.rsplit_once("::").unwrap_or(("", test));
        if !scopes.contains_key(path) {
            let walked = module_scopes(top, test, OsStr::new(krate))?;
            let first = walked.into_iter().next().map(|scope| scope.text);
            scopes.insert(path, first.unwrap_or_default());
        }
        if !declares(&scopes[path], function) {
            problems.push(format!(
                "{krate}/{target}: required test {test} names no fn of its module's scope"
            ));
        }
    }
    Ok(problems)
}

/// `compiled_ignores` returns `None` when `compiled` and `declared` contain the same names in
/// the same order. Otherwise, it returns:
/// `<crate>/<target> on <arch>: the sources compile the ignores <compiled>, and the inventory declares <declared>`,
/// with Python-style lists. [`LaneRoot::lane_ignores`] supplies `compiled` for the tests the
/// registry ignores for the target.
pub fn compiled_ignores(
    krate: &str,
    target: &str,
    arch: Arch,
    compiled: &[String],
    declared: &[&str],
) -> Option<String> {
    if compiled
        .iter()
        .map(String::as_str)
        .eq(declared.iter().copied())
    {
        return None;
    }
    let compiled: Vec<Text> = compiled
        .iter()
        .map(|name| Text::from(name.as_str()))
        .collect();
    let declared: Vec<Text> = declared.iter().map(|&name| Text::from(name)).collect();
    Some(format!(
        "{krate}/{target} on {}: the sources compile the ignores {}, and the inventory declares {}",
        arch.name(),
        listed(&compiled),
        listed(&declared)
    ))
}
