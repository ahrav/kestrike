//! The selection judge uses libtest targets rooted in the library's module tree, each target's
//! root text and module directory, diagnostics for required witnesses that name no source test,
//! and the lane's compiled test listings. Each crate, target, module and test name stays inside
//! the directory it is joined to.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::evidence::read_committed;
use super::fault::Fault;
use super::lane::{Arch, LaneRoot};
use super::rooting::{Kind, Owner, Rooting, rooted};
use super::shared::{READ_LIMIT, spelled};
use super::values::listed;
use crate::control_text::{
    LIMIT, Root, lexed, placed_root, root_in_checkout, source_root, spliced,
};
use crate::json::Value;
use crate::ownership;
use crate::python;
use crate::text::{LONE_RETURN, Text, lone_return, newlines, text};

/// `component` requires a name for a single directory entry.
///
/// # Errors
///
/// `component` returns a `ValueError` fault if `name` is empty, equals `.` or `..`, or contains
/// `/` or NUL.
pub(super) fn component<'n>(name: &'n str, what: &str) -> Result<&'n str, Fault> {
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
pub(super) fn source_text(path: &Path) -> Result<String, Fault> {
    decoded(path, READ_LIMIT).map(newlines)
}

/// The text of the file at `path`, read within `limit` bytes, as [`source_text`] reads it,
/// with the file's own line endings.
fn decoded(path: &Path, limit: u64) -> Result<String, Fault> {
    let path = spelled(path);
    String::from_utf8(read_committed(&path, limit)?).map_err(|error| {
        Fault::new(
            "UnicodeDecodeError",
            text!(path, ": ", error.utf8_error().to_string()),
        )
    })
}

/// The fault of a carriage return with no line feed behind it on `line` of the file at `path`.
fn returned(path: &Path, line: usize) -> Fault {
    let place = text!(spelled(path), ": line ", line.to_string());
    Fault::new("ValueError", text!(place, ": ", LONE_RETURN))
}

/// The text of a crate's manifest for its TOML parse: the decoded bytes with the file's own
/// line endings. TOML ends a line at a line feed or at a carriage return with a line feed
/// behind it, and Cargo refuses a manifest that holds a carriage return alone, so the parse is
/// handed no text in which that byte reads as a line's end.
///
/// # Errors
///
/// The faults of [`source_text`], and a `ValueError` fault with the manifest's path and the line
/// of the first carriage return with no line feed behind it.
pub(super) fn manifest_text(path: &Path) -> Result<String, Fault> {
    let text = decoded(path, READ_LIMIT)?;
    match lone_return(&text) {
        Some(line) => Err(returned(path, line)),
        None => Ok(text),
    }
}

/// The text of a target's Rust root as [`source_text`] reads it, without one byte order mark
/// at its start, which Rust drops too, and as [`lexed`] gives it. The root is read within
/// [`LIMIT`] bytes, the bound of the admission's read of the same file, so that the two
/// readers take and refuse one root alike. A carriage return with no line
/// feed behind it is refused: Rust reads on through it inside a line comment, so taking it for
/// a line end would list the comment's rest as code. A manifest is read by [`manifest_text`].
///
/// # Errors
///
/// The faults of [`source_text`], with [`LIMIT`] in the place of its bound, and of [`lexed`],
/// and a `ValueError` fault with the path and the
/// line of the first such carriage return.
fn root_text(path: &Path) -> Result<String, Fault> {
    let mut text = decoded(path, LIMIT)?;
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    match lone_return(&text) {
        Some(line) => Err(returned(path, line)),
        None => Ok(lexed(newlines(text), path)?),
    }
}

/// `LibtestRoot` uses `directory` for module resolution and `listed` for the source name in
/// Cargo's `Running` header.
pub struct LibtestRoot {
    /// The root's text, with each span of it that holds the text of a sibling file the root
    /// includes and the sibling files a walk splices into an inline module it selects.
    root: Root,
    directory: PathBuf,
    source: PathBuf,
    krate: String,
    target: String,
    listed: String,
}

impl LibtestRoot {
    pub fn text(&self) -> &str {
        &self.root.text
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn lane(&self) -> LaneRoot<'_> {
        LaneRoot::new(&self.root.text, &self.directory, &self.source)
            .with_siblings(&self.root)
            .of_package(&self.krate)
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

/// Every target is rooted by [`rooted`], the classifier the admission uses. The library target,
/// the crate's name with `_` for each `-`, reads `lib.rs`, or for a [`Rooting::Binary`] answer
/// `main.rs`; a manifest that names or roots the library otherwise is refused with
/// [`super::rooting::Rooting::refusal`]'s message before any source is read. A target whose
/// table names `src/lib.rs` reads that file, a target at `src/main.rs` that root alone, and a
/// target at another file directly in `src` its own file: the listing's bytes, its source and
/// its header come from the one root the manifest declares, so two targets that share a
/// module tree through an include are each listed from their own root. The header is
/// Cargo's for the kind of target that roots it ([`Owner`]): `unittests <path>` for the
/// library and for a binary, a `[[bin]]` table's or an inferred one's, and the path alone
/// for an integration test, a `[[test]]` table at a file of `src` among them. Each is read
/// with its sibling `include!` spliced, the ones of its own scope in its text and the ones of an inline module where a walk selects that module, and resolves its modules under `crates/<crate>/src`. Any other target is
/// `crates/<crate>/tests/<target>.rs` and resolves its modules under `crates/<crate>/tests`,
/// where the crate's manifest builds the target at that file by [`rooted`]: a file of the
/// target's name that the manifest does not build, or builds from another path, is no root.
/// Each root is read as Rust source: one that holds a carriage return with no line feed behind
/// it is refused, since Rust reads on through it inside a line comment. That refusal is a
/// `ValueError` fault for `tests/<target>.rs` and an `OSError` fault for a root of `src` or a
/// sibling file it includes. One that [`lexed`] refuses is an `OSError` fault for each of them.
/// The root `tests/tools.rs` of a tools package holds the case declarations of [`spliced`] in
/// the place of its include. No library root includes a module list of the tools crate's build
/// script: a walk from the tools crate's library root reads `src/tools/mod.rs` spliced.
///
/// # Errors
///
/// `libtest_root` propagates manifest and source read faults. It returns `IndexError` if a
/// target the manifest roots at a file of `src` lacks that file, and `ValueError` if `krate` or `target` is
/// empty, equals `.` or `..`, or contains `/` or NUL. It returns a `ValueError` with
/// [`super::rooting::Rooting::refusal`]'s message, before any source is read, for a library
/// the manifest names or roots otherwise, for a target the manifest roots at a path no reader
/// follows and for a declaration no reader takes a root from. For a target the manifest does
/// not build, `tests/<target>.rs` is read first: a fault of that read is returned, and the
/// same `ValueError` behind a read that succeeds. For the
/// root `tests/tools.rs` of a tools
/// package it returns the faults of [`spliced`], each with the path it implicates: the listed
/// directory for a listing that fails, the entry for one the build script refuses or whose
/// status lookup fails, and the root itself where an outer attribute stands on its include
/// and where its package holds no regular file `build.rs` at its top. It returns the fault
/// of [`root_in_checkout`] with the root's path for a root that resolves outside the checkout at
/// `top`; the root is read by its path first, so a fault of the root's own read or of a
/// sibling it includes comes ahead of that refusal.
pub fn libtest_root(top: &Path, krate: &str, target: &str) -> Result<LibtestRoot, Fault> {
    let package = top.join("crates").join(component(krate, "crate")?);
    let target = component(target, "target")?;
    let (rooted, _, owner) = rooted(top, krate, target, Kind::Every)?;
    // Cargo heads the unit tests of a library and of a binary with `unittests` ahead of
    // the root's path, and an integration test with its path alone.
    let headed = |path: &str| match owner {
        Some(Owner::Library | Owner::Binary) => format!("unittests {path}"),
        Some(Owner::Test) | None => path.to_owned(),
    };
    if !matches!(rooted, Rooting::Unbuilt)
        && let Some(words) = rooted.refusal(krate, target, "a target's listing")
    {
        return Err(Fault::new("ValueError", words));
    }
    let (text, directory, source, listed) = match rooted {
        Rooting::Source(ref path) => {
            // The path names one file directly in `src`, by its last component.
            let file = path.rsplit('/').next().unwrap_or(path);
            let read = source_root(&package, file)?
                .ok_or_else(|| Fault::new("IndexError", "list index out of range"))?;
            let directory = package.join("src");
            (read, directory.clone(), directory.join(file), headed(path))
        }
        Rooting::First | Rooting::Binary => {
            let binary = matches!(rooted, Rooting::Binary);
            let (name, read) = placed_root(&package, binary)?
                .ok_or_else(|| Fault::new("IndexError", "list index out of range"))?;
            let directory = package.join("src");
            let listed = match &rooted {
                Rooting::Binary => headed("src/main.rs"),
                _ => headed("src/lib.rs"),
            };
            (read, directory.clone(), directory.join(name), listed)
        }
        Rooting::Tests | Rooting::Elsewhere(_) | Rooting::Unbuilt | Rooting::Unread(_) => {
            let directory = package.join("tests");
            let source = directory.join(format!("{target}.rs"));
            let listed = format!("tests/{target}.rs");
            let text = root_text(&source)?;
            if let Some(words) = rooted.refusal(krate, target, "a target's listing") {
                return Err(Fault::new("ValueError", words));
            }
            let read = Root::plain(spliced(text, &source)?);
            (read, directory, source, listed)
        }
    };
    // The root is held to the checkout, and each walk from it holds the module files it
    // opens to the same top.
    root_in_checkout(&source, top)?;
    let root = Root {
        within: Some(top.to_owned()),
        ..text
    };
    Ok(LibtestRoot {
        root,
        directory,
        source,
        krate: krate.to_owned(),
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

/// `witness_sources` returns diagnostics for required `modules` and `tests` of library target
/// `target` of the crate `krate`, the modules first and then the tests, each in the given order:
/// `<crate>/<target>: required module <module> holds no #[test] in its sources` where
/// `crates/<crate>/src/<module path>` is a directory with no `*.rs` file at any depth that holds
/// the text `#[test]`. For a non-directory `path`, the same diagnostic applies if
/// `path.with_extension("rs")` does not name a file containing `#[test]`. The second diagnostic
/// is `<crate>/<target>: required test <reason>` with the reason that [`Catalog::unresolved`] gives
/// for a test that the workspace lane cites in that target: among them one that no build of the
/// lane declares, one that the target's build drops and one of a target whose manifest roots it at
/// another file. For a directory,
/// `witness_sources` checks `.rs` paths in sorted order and stops at the first file containing
/// `#[test]`.
///
/// # Errors
///
/// `witness_sources` propagates directory-listing, file-read, and scope-walk faults and returns
/// a `ValueError` if `krate` or a module name is empty, equals `.` or `..`, or contains `/` or
/// NUL. The catalog that resolves a test is compiled for Linux alone, so a call elsewhere that
/// names a test is a `Crash` fault that says so.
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
    problems.extend(unresolved(top, krate, target, tests)?);
    Ok(problems)
}

/// The diagnostics of [`witness_sources`] for its required tests, in their order.
#[cfg(target_os = "linux")]
fn unresolved(top: &Path, krate: &str, target: &str, tests: &[&str]) -> Result<Vec<String>, Fault> {
    use super::catalog::{Builds, Catalog};
    use super::placement::{Place, Resolved};
    use super::{lane::Mode, quint_cases::Runner, starts::Starts};

    let quint = Runner::new(Starts::own(top));
    let declaration = super::quint_declaration::QuintDeclaration::new(top);
    let mut catalog = Catalog::new(top, &quint, &declaration, &Value::Null, &[], &[]);
    let (named, held) = (Text::from(krate), Text::from(target));
    let place = Resolved::Target(Place {
        krate: &named,
        target: &held,
    });
    let mut problems = Vec::new();
    for test in tests {
        let builds = Builds::Each(Mode::Plain);
        if let Some(reason) = catalog.unresolved(&Text::from(*test), place, builds)? {
            problems.push(format!("{krate}/{target}: required test {reason}"));
        }
    }
    Ok(problems)
}

#[cfg(not(target_os = "linux"))]
fn unresolved(_: &Path, _: &str, _: &str, tests: &[&str]) -> Result<Vec<String>, Fault> {
    if tests.is_empty() {
        return Ok(Vec::new());
    }
    let reason = "a required test is resolved by the catalog, which is compiled for Linux alone";
    Err(Fault::new("Crash", reason.to_owned()))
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
