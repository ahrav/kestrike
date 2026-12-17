//! [`rooting`] resolves a required target's source root from the crate manifest. A target is
//! rooted by its own declaration alone: the `[lib]` table, a `[[test]]` or `[[bin]]` table of
//! its name, or the file Cargo infers for it. A declaration the readers take no root from is
//! a refusal with its reason, and no file is guessed for it.

use std::fs;
use std::path::Path;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::fault::Fault;
use super::shared::spelled;
use super::witnesses::{component, manifest_text};
use crate::ownership::{self, PathError};
use crate::research_artifacts::on_stack;
use crate::text::text;

/// Where a crate's manifest roots one required target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Rooting {
    /// The crate's first root, `lib.rs` ahead of `main.rs`: the library target, and a target
    /// whose one table names a file directly in `src`, with `Binary` taking `src/main.rs`.
    First,
    /// The crate's binary root: the target's one table names `src/main.rs`.
    Binary,
    /// The target's one table names the file held here, a file directly in `src` that is
    /// neither `lib.rs` nor `main.rs`. A holder and the listing reader read the crate's roots
    /// for it; a place another crate's list gives is refused.
    Source(String),
    /// `tests/<target>.rs`: a `[[test]]` table of the target's name names that file, or Cargo
    /// infers it, for a table with no path or with automatic discovery on, where that file
    /// is a regular file and discovery resolves the target to that path alone.
    Tests,
    /// The target's root is the file held here, which no reader follows: the path its table
    /// writes, or `tests/<target>/main.rs` where Cargo infers that file.
    Elsewhere(String),
    /// `Unbuilt` means the named test target at `tests/<target>.rs` falls outside the set the
    /// manifest builds.
    Unbuilt,
    /// The manifest declares the target in a form no reader takes a root from. The text is the
    /// clause of the refusal behind `the manifest of <crate>`.
    Unread(String),
}

impl Rooting {
    /// The words that refuse a reader of `tests/<target>.rs` for `target` of `krate`, with
    /// `read` for what that reader takes from the file, or `None` for a rooting it reads.
    pub(super) fn refusal(&self, krate: &str, target: &str, read: &str) -> Option<String> {
        match self {
            Self::Elsewhere(path) => Some(format!(
                "the manifest of {krate} roots {target} at {path}, and {read} is read from \
                 tests/{target}.rs alone"
            )),
            Self::Unbuilt => Some(format!(
                "the manifest of {krate} builds no test target {target} at tests/{target}.rs"
            )),
            Self::Unread(clause) => Some(format!("the manifest of {krate} {clause}")),
            Self::First | Self::Binary | Self::Source(_) | Self::Tests => None,
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn cited_refusal(&self, krate: &str, target: &str) -> Option<String> {
        match self {
            Self::Source(path) => Some(format!(
                "the manifest of {krate} roots {target} at {path}, and a cited test is read from \
                 src/lib.rs or src/main.rs alone"
            )),
            _ => self.refusal(krate, target, "a cited test"),
        }
    }
}

enum Written {
    Absent,
    Text(String),
    Untyped,
}

enum Table {
    Inferred,
    At(String, bool),
    Untyped,
}

struct Library {
    name: Option<String>,
    path: Written,
}

/// The `path` member of a `[[test]]` table whose name differs from the target's.
struct Claim {
    table: String,
    /// The written path, or `None` for a `path` member of another TOML type.
    path: Option<String>,
}

struct Declared {
    package: Option<String>,
    automatic: bool,
    /// An explicit `[lib]` table takes precedence over Cargo's library discovery. Without
    /// `[lib]`, `package.autolib = false` yields `None`.
    library: Option<Library>,
    tables: Vec<Table>,
    /// Whether a `[[bin]]` table of the target's name writes no path.
    binary: bool,
    /// The paths that `[[test]]` tables of other names write.
    claimed: Vec<Claim>,
    /// The first clause [`featured`] returns for a `[[test]]` or `[[bin]]` table whose name,
    /// with `_` for each `-`, equals the target.
    gated: Option<String>,
}

fn member<'a, 'i>(table: &'a DeTable<'i>, key: &str) -> Option<&'a DeValue<'i>> {
    table.get(key).map(Spanned::get_ref)
}

fn string(table: &DeTable<'_>, key: &str, what: &str) -> Result<Option<String>, String> {
    match member(table, key) {
        None => Ok(None),
        Some(DeValue::String(value)) => Ok(Some(value.to_string())),
        Some(_) => Err(format!("{what} is no string")),
    }
}

fn written(table: &DeTable<'_>) -> Written {
    match member(table, "path") {
        None => Written::Absent,
        Some(DeValue::String(path)) => Written::Text(path.to_string()),
        Some(_) => Written::Untyped,
    }
}

/// Cargo enables target discovery by default when `[package]` omits `key`.
fn discovery(package: &DeTable<'_>, key: &str) -> Result<bool, String> {
    match member(package, key) {
        None => Ok(true),
        Some(DeValue::Boolean(on)) => Ok(*on),
        Some(_) => Err(format!("package.{key} is no boolean")),
    }
}

/// `featured` supplies the reason for [`Rooting::Unread`] when the `[[kind]]` table `name`
/// holds a `required-features` member containing a nonempty array or a value of another type.
fn featured(table: &DeTable<'_>, kind: &str, name: &str) -> Option<String> {
    match member(table, "required-features") {
        None => None,
        Some(DeValue::Array(features)) if features.is_empty() => None,
        Some(DeValue::Array(_)) => Some(format!(
            "gives the {kind} target {name} required features, which no reader evaluates"
        )),
        Some(_) => Some(format!(
            "gives the {kind} target {name} a required-features member that is no array"
        )),
    }
}

fn declared(text: &str, target: &str) -> Result<Declared, String> {
    let document = DeTable::parse(text).map_err(|error| error.message().to_owned())?;
    let tables = document.get_ref();
    let Some(DeValue::Table(package)) = member(tables, "package") else {
        return Err("the manifest holds no [package] table".to_owned());
    };
    let automatic = discovery(package, "autotests")?;
    let discovered = discovery(package, "autolib")?;
    let library = match member(tables, "lib") {
        None => discovered.then_some(Library {
            name: None,
            path: Written::Absent,
        }),
        Some(DeValue::Table(library)) => Some(Library {
            name: string(library, "name", "lib.name")?,
            path: written(library),
        }),
        Some(_) => return Err("lib is no table".to_owned()),
    };
    let mut found = Vec::new();
    let mut binary = false;
    let mut claimed = Vec::new();
    let mut gated = None;
    for kind in ["test", "bin"] {
        let unread = || format!("{kind} is no array of tables");
        let items = match member(tables, kind) {
            None => continue,
            Some(DeValue::Array(items)) => items,
            Some(_) => return Err(unread()),
        };
        for item in items {
            let DeValue::Table(table) = item.get_ref() else {
                return Err(unread());
            };
            let Some(DeValue::String(name)) = member(table, "name") else {
                return Err(format!("a [[{kind}]] table holds no name that is a string"));
            };
            if gated.is_none() && name.replace('-', "_") == target {
                gated = featured(table, kind, name);
            }
            if name.as_ref() != target {
                let path = match written(table) {
                    Written::Absent => continue,
                    Written::Text(path) => Some(path),
                    Written::Untyped => None,
                };
                if kind == "test" {
                    let table = name.to_string();
                    claimed.push(Claim { table, path });
                }
                continue;
            }
            match (written(table), kind == "test") {
                (Written::Absent, true) => found.push(Table::Inferred),
                (Written::Absent, false) => binary = true,
                (Written::Text(path), test) => found.push(Table::At(path, test)),
                (Written::Untyped, _) => found.push(Table::Untyped),
            }
        }
    }
    Ok(Declared {
        package: string(package, "name", "package.name")?,
        automatic,
        library,
        tables: found,
        binary,
        claimed,
        gated,
    })
}

/// `COMPARED` bounds the number of named components that [`components`] keeps for exact
/// matching.
const COMPARED: usize = 3;

/// The named components of a package-relative file path: the first [`COMPARED`] of them and
/// the count of all.
#[derive(Debug, PartialEq, Eq)]
struct Named<'p> {
    kept: [&'p str; COMPARED],
    count: usize,
}

impl<'p> Named<'p> {
    /// Every named component of the path, or `None` for a path of more than [`COMPARED`].
    fn parts(&self) -> Option<&[&'p str]> {
        self.kept.get(..self.count)
    }
}

/// `components` reads `path` as a package-relative file path in one pass and stores at most
/// [`COMPARED`] slices. It skips each empty component and each `.` component. It returns
/// `None` for a path that starts with `/`, for a path that holds a `..` component, and for a
/// path whose last component is empty or `.`.
fn components(path: &str) -> Option<Named<'_>> {
    if path.starts_with('/') {
        return None;
    }
    let mut kept = [""; COMPARED];
    let mut count = 0_usize;
    let mut last = "";
    for part in path.split('/') {
        if part == ".." {
            return None;
        }
        last = part;
        if matches!(part, "" | ".") {
            continue;
        }
        if let Some(slot) = kept.get_mut(count) {
            *slot = part;
        }
        count += 1;
    }
    (!matches!(last, "" | ".")).then_some(Named { kept, count })
}

/// `names` returns `true` exactly when [`components`] accepts `path` and its named components
/// match `shape` within the [`COMPARED`]-component limit.
fn names(path: &str, shape: &[&str]) -> bool {
    components(path).is_some_and(|named| named.parts() == Some(shape))
}

fn rooted_at(path: &str, test: bool, target: &str) -> Rooting {
    let flat = format!("{target}.rs");
    match components(path).as_ref().and_then(Named::parts) {
        Some(["tests", file]) if test && *file == flat => Rooting::Tests,
        Some(["src", "lib.rs"]) => Rooting::First,
        Some(["src", "main.rs"]) => Rooting::Binary,
        Some(["src", file]) if file.ends_with(".rs") => Rooting::Source(path.to_owned()),
        _ => Rooting::Elsewhere(path.to_owned()),
    }
}

/// `incomparable` supplies the reason for [`Rooting::Unread`] when a claim prevents path
/// comparison during discovery: the first of `claims` whose path [`components`] returns
/// `None` for, or whose `path` member has another TOML type.
fn incomparable(claims: &[Claim], target: &str) -> Option<String> {
    claims.iter().find_map(|claim| {
        let table = &claim.table;
        match &claim.path {
            None => Some(format!(
                "gives the test target {table} a path that is no string and leaves {target} to \
                 discovery"
            )),
            Some(path) if components(path).is_none() => Some(format!(
                "roots the test target {table} at {path}, which is no package-relative file \
                 path, and leaves {target} to discovery"
            )),
            Some(_) => None,
        }
    })
}

pub(super) fn names_library(krate: &str, target: &str) -> bool {
    target == krate.replace('-', "_")
}

/// `Entry` classifies the final path component itself, including symbolic links.
enum Entry {
    Absent,
    File,
    Directory,
    Link,
    Other,
}

impl Entry {
    fn at(path: &Path) -> Result<Self, PathError> {
        let kind = match fs::symlink_metadata(path) {
            Ok(found) => found.file_type(),
            Err(error) if ownership::ignored(&error) => return Ok(Self::Absent),
            Err(error) => return Err(PathError::new(path, error)),
        };
        Ok(if kind.is_file() {
            Self::File
        } else if kind.is_dir() {
            Self::Directory
        } else if kind.is_symlink() {
            Self::Link
        } else {
            Self::Other
        })
    }

    /// `shown` supplies the entry description in a [`Rooting::Unread`] diagnostic.
    fn shown(&self) -> &'static str {
        match self {
            Self::Link => "a symbolic link",
            Self::Directory => "a directory",
            Self::Absent | Self::File | Self::Other => "no regular file",
        }
    }
}

/// `inferred` returns the root that test discovery gives the name `target` in `package`,
/// reading each entry's own type by [`Entry::at`]. The candidates are the regular file
/// `tests/<target>.rs` and a regular `main.rs` in the directory `tests/<target>`. A name that
/// starts with `.` yields [`Rooting::Unbuilt`]. Discovery checks `tests/<target>/main.rs`
/// only when `tests/<target>` is a directory. A `tests/<target>.rs` or a `main.rs` that is a
/// symbolic link, a directory or a special file yields [`Rooting::Unread`] with its path.
///
/// # Errors
///
/// `inferred` propagates a `PathError` for a failed `symlink_metadata` call on
/// `tests/<target>`, `tests/<target>.rs`, or `tests/<target>/main.rs` when
/// `ownership::ignored` returns `false`.
fn inferred(package: &Path, target: &str) -> Result<Rooting, PathError> {
    if target.starts_with('.') {
        return Ok(Rooting::Unbuilt);
    }
    let tests = package.join("tests");
    let unread = |path: String, entry: &Entry| {
        let shown = entry.shown();
        Rooting::Unread(format!("leaves {target} to {path}, which is {shown}"))
    };
    let flat = match Entry::at(&tests.join(format!("{target}.rs")))? {
        Entry::Absent => false,
        Entry::File => true,
        entry => return Ok(unread(format!("tests/{target}.rs"), &entry)),
    };
    let directory = tests.join(target);
    let nested = match Entry::at(&directory)? {
        Entry::Directory => match Entry::at(&directory.join("main.rs"))? {
            Entry::Absent => false,
            Entry::File => true,
            entry => return Ok(unread(format!("tests/{target}/main.rs"), &entry)),
        },
        Entry::Absent | Entry::File | Entry::Link | Entry::Other => false,
    };
    Ok(match (flat, nested) {
        (true, false) => Rooting::Tests,
        (false, true) => Rooting::Elsewhere(format!("tests/{target}/main.rs")),
        (true, true) => Rooting::Unread(format!(
            "leaves {target} to tests/{target}.rs and tests/{target}/main.rs, which both stand"
        )),
        (false, false) => Rooting::Unbuilt,
    })
}

fn library(declared: &Declared, target: &str) -> Rooting {
    let Some(library) = &declared.library else {
        let clause = "turns the discovery of its library off and holds no [lib] table";
        return Rooting::Unread(clause.to_owned());
    };
    let named = library.name.as_ref();
    if let Some(name) = named.filter(|name| *name != target) {
        return Rooting::Unread(format!("names its library {name}"));
    }
    let package = declared.package.as_ref();
    if named.is_none()
        && let Some(name) = package.filter(|name| name.replace('-', "_") != target)
    {
        return Rooting::Unread(format!("names its package {name}"));
    }
    if declared.binary || !declared.tables.is_empty() {
        return Rooting::Unread(format!("declares the target {target} more than once"));
    }
    match &library.path {
        Written::Absent => Rooting::First,
        Written::Text(path) if names(path, &["src", "lib.rs"]) => Rooting::First,
        Written::Text(path) => Rooting::Unread(format!("roots its library at {path}")),
        Written::Untyped => Rooting::Unread(format!(
            "gives the target {target} a path that is no string"
        )),
    }
}

/// `rooting` returns how the manifest of the crate `krate` roots `target`, read as TOML from
/// the target's own tables. For a target named as the crate's library it reads the `[package]`
/// and `[lib]` tables; a caller that reads the library with no manifest tests
/// [`names_library`] ahead of the call. With `package.autolib = false`, `rooting` requires an
/// explicit `[lib]` table to recognize the library; otherwise it returns [`Rooting::Unread`].
/// `rooting` uses `package.autotests` alone to determine automatic test discovery, including
/// for 2015-edition crates with explicit `[[test]]` tables. For a target
/// no table names, a file that a `[[test]]` table of another name writes as its path gives
/// [`Rooting::Unbuilt`]. With automatic discovery enabled, the first such table whose path
/// makes [`components`] return `None`, or whose `path` member has another TOML type, yields
/// [`Rooting::Unread`] before file inference. The clause names the table in both cases and
/// includes the path value when it is a string.
/// A `[[test]]` or `[[bin]]` table whose name, with `_` for each `-`, equals `target` and
/// whose `required-features` member holds a nonempty array or a value of another type yields
/// [`Rooting::Unread`] with a clause that names the table, ahead of the library's lookup and
/// of discovery.
///
/// # Errors
///
/// `rooting` returns the manifest's read faults and the fault of the status lookup of
/// `tests/<target>.rs`, `tests/<target>` or `tests/<target>/main.rs`; a `ValueError` fault that names the
/// manifest and the line where it holds a carriage return with no line feed behind it, which
/// ends no line of TOML, while a line that ends in a carriage return and a line feed is read;
/// a `ValueError` fault that names the
/// manifest where it is no TOML document, holds no `[package]` table, or holds a
/// `package.name`, `package.autotests`, `package.autolib`, `lib`, `test` or `bin` member or a
/// target's `name` with the wrong TOML type; and a `ValueError` fault if `krate` or `target`
/// is empty, equals `.` or `..`, or contains `/` or NUL.
pub(super) fn rooting(top: &Path, krate: &str, target: &str) -> Result<Rooting, Fault> {
    let target = component(target, "target")?;
    let package = top.join("crates").join(component(krate, "crate")?);
    let manifest = package.join("Cargo.toml");
    let text = manifest_text(&manifest)?;
    let declared = on_stack(|| declared(&text, target))
        .map_err(|error| {
            let words = format!("the manifest's reader thread does not start: {error}");
            Fault::new("RuntimeError", words)
        })?
        .map_err(|words| Fault::new("ValueError", text!(spelled(&manifest), ": ", words)))?;
    if let Some(clause) = &declared.gated {
        return Ok(Rooting::Unread(clause.clone()));
    }
    if names_library(krate, target) {
        return Ok(library(&declared, target));
    }
    let inferred = || inferred(&package, target);
    // Cargo discovers no target at a file that a `[[test]]` table of another name roots.
    let discovered = |found: Rooting| {
        let flat = format!("{target}.rs");
        let taken = |parts: &[&str]| {
            let mut paths = declared
                .claimed
                .iter()
                .filter_map(|claim| claim.path.as_deref());
            paths.any(|path| names(path, parts))
        };
        match found {
            Rooting::Tests if taken(&["tests", &flat]) => Rooting::Unbuilt,
            Rooting::Elsewhere(_) if taken(&["tests", target, "main.rs"]) => Rooting::Unbuilt,
            found => found,
        }
    };
    Ok(match declared.tables.as_slice() {
        [] if !declared.automatic => Rooting::Unbuilt,
        [] => match incomparable(&declared.claimed, target) {
            Some(clause) => Rooting::Unread(clause),
            None => discovered(inferred()?),
        },
        [Table::Inferred] => inferred()?,
        [Table::At(path, test)] => rooted_at(path, *test, target),
        [Table::Untyped] => Rooting::Unread(format!(
            "gives the target {target} a path that is no string"
        )),
        [_, _, ..] => Rooting::Unread(format!("declares the target {target} more than once")),
    })
}

#[cfg(test)]
#[path = "rooting_tests.rs"]
mod tests;
