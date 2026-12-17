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
    /// Both the library target and a target whose sole table names `src/lib.rs` resolve to
    /// that file when it is a regular file.
    First,
    /// The crate's binary root, `src/main.rs`: the target's one table names that file, or
    /// [`plain_binary`] resolves the library's name to it.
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
    table: bool,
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
    autobins: bool,
    bin_tables: bool,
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
    let autobins = discovery(package, "autobins")?;
    let library = match member(tables, "lib") {
        None => discovered.then_some(Library {
            name: None,
            path: Written::Absent,
            table: false,
        }),
        Some(DeValue::Table(library)) => Some(Library {
            name: string(library, "name", "lib.name")?,
            path: written(library),
            table: true,
        }),
        Some(_) => return Err("lib is no table".to_owned()),
    };
    let mut found = Vec::new();
    let mut binary = false;
    let mut claimed = Vec::new();
    let mut gated = None;
    let mut bin_tables = false;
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
            bin_tables |= kind == "bin";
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
        autobins,
        bin_tables,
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
    fn of(kind: fs::FileType) -> Self {
        if kind.is_file() {
            Self::File
        } else if kind.is_dir() {
            Self::Directory
        } else if kind.is_symlink() {
            Self::Link
        } else {
            Self::Other
        }
    }

    fn at(path: &Path) -> Result<Self, PathError> {
        match fs::symlink_metadata(path) {
            Ok(found) => Ok(Self::of(found.file_type())),
            Err(error) if ownership::ignored(&error) => Ok(Self::Absent),
            Err(error) => Err(PathError::new(path, error)),
        }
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

/// `keyed_roots` lists `directory` of `package` and returns the package-relative paths of the
/// roots that discovery infers there for `key`, in path order. Discovery matches `key` against
/// the file stem or directory name after replacing each `-` in that stem or name with `_`.
/// `keyed_roots` skips each name that starts with `.` or holds bytes outside UTF-8.
///
/// # Errors
///
/// `keyed_roots` returns an empty list when `ownership::ignored` accepts a `read_dir` error
/// and propagates other `read_dir` errors as `PathError`. It propagates the errors of an
/// entry's type lookup and of [`Entry::at`] for a directory's `main.rs`.
fn keyed_roots(package: &Path, directory: &str, key: &str) -> Result<Vec<String>, PathError> {
    let listed = package.join(directory);
    let entries = match fs::read_dir(&listed) {
        Ok(entries) => entries,
        Err(error) if ownership::ignored(&error) => return Ok(Vec::new()),
        Err(error) => return Err(PathError::new(&listed, error)),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| PathError::new(&listed, error))?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
            continue;
        };
        let at = entry.path();
        let kind = entry
            .file_type()
            .map_err(|error| PathError::new(&at, error))?;
        let stem = if kind.is_dir() {
            Some(name)
        } else {
            name.strip_suffix(".rs")
        };
        if stem.is_none_or(|stem| stem.replace('-', "_") != key) {
            continue;
        }
        if !kind.is_dir() {
            found.push(format!("{directory}/{name}"));
        } else if !matches!(Entry::at(&at.join("main.rs"))?, Entry::Absent) {
            found.push(format!("{directory}/{name}/main.rs"));
        }
    }
    found.sort();
    Ok(found)
}

/// `plain_binary` decides the library's lookup for a package with no regular `src/lib.rs`.
/// `plain_binary` returns [`Rooting::Binary`] when it resolves `target` to the auto-discovered
/// `src/main.rs`: that regular file, a package name, `package.autobins` on, zero `[lib]` and
/// `[[bin]]` tables, and zero roots of [`keyed_roots`] for `target` in `src/bin`.
/// `plain_binary` returns [`Rooting::Unread`] for the first unmet condition and propagates
/// filesystem lookup errors as `PathError`.
fn plain_binary(declared: &Declared, package: &Path, target: &str) -> Result<Rooting, PathError> {
    let binary = format!("leaves {target} to the binary at src/main.rs");
    let clause = if declared
        .library
        .as_ref()
        .is_some_and(|library| library.table)
    {
        "roots its library at src/lib.rs, where no regular file stands".to_owned()
    } else if !ownership::is_file(&package.join("src/main.rs"))? {
        format!("leaves {target} to src/lib.rs or src/main.rs, where no regular file stands")
    } else if !declared.autobins {
        format!("{binary} and turns the discovery of its binaries off")
    } else if declared.bin_tables {
        format!("{binary} beside a [[bin]] table")
    } else if declared.package.is_none() {
        format!("{binary} and names no package")
    } else if let Some(other) = keyed_roots(package, "src/bin", target)?.first() {
        format!("{binary} beside {other}")
    } else {
        return Ok(Rooting::Binary);
    };
    Ok(Rooting::Unread(clause))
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
/// [`Rooting::First`] requires a regular `src/lib.rs`. Without that file the library's lookup
/// delegates to [`plain_binary`], and a table that names `src/lib.rs` yields
/// [`Rooting::Unread`].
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
    let rooted = || ownership::is_file(&package.join("src/lib.rs"));
    if names_library(krate, target) {
        return Ok(match library(&declared, target) {
            Rooting::First if !rooted()? => plain_binary(&declared, &package, target)?,
            found => found,
        });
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
        [Table::At(path, test)] => match rooted_at(path, *test, target) {
            Rooting::First if !rooted()? => Rooting::Unread(format!(
                "roots {target} at {path}, where no regular file stands"
            )),
            found => found,
        },
        [Table::Untyped] => Rooting::Unread(format!(
            "gives the target {target} a path that is no string"
        )),
        [_, _, ..] => Rooting::Unread(format!("declares the target {target} more than once")),
    })
}

#[cfg(test)]
#[path = "rooting_tests.rs"]
mod tests;
