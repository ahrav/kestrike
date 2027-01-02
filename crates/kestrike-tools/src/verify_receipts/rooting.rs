//! [`rooting`] resolves a required target's source root from the crate manifest. A target is
//! rooted by its own declaration alone: the `[lib]` table, a `[[test]]` or `[[bin]]` table
//! whose name, with `_` for each `-`, is the target's, or the file Cargo infers for it. The
//! library, each such table and each inferred file is a candidate, and a target is rooted
//! where exactly one candidate is eligible and unclaimed. A declaration the readers take no
//! root from is a refusal with its reason, and no file is guessed for it. The table that roots
//! a target also says whether its test executable runs libtest or the target's own `main`, and
//! a `harness` member of `[lib]`, a `[[test]]` or a `[[bin]]` table that is no boolean is a fault.
//! A table whose `test` member is `false` roots no target for a command that names no kind,
//! `[lib]` as a `[[test]]` or a `[[bin]]` table, and stays the candidate of the command that
//! names it. An `[[example]]` or a `[[bench]]` table of the target's key that sets
//! `test = true` is a candidate for a command that names no kind, which builds it as a test
//! executable of the key, and no reader takes a root from it. A command that names one kind
//! counts the candidates of that kind alone: `--lib` the library, and `--test` the `[[test]]`
//! tables and the test files that Cargo infers. A manifest roots a target only in a package
//! that Cargo builds: where a written
//! `[[test]]`, `[[bin]]`, `[[example]]` or `[[bench]]` table has no one regular file for its
//! source, a rooting a reader would take is a refusal that names the table and the places
//! read.

use std::fs;
use std::path::Path;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::fault::Fault;
use super::shared::spelled;
use super::witnesses::{component, manifest_text};
use crate::control_text::root_in_checkout;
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
    /// The target's sole table names a file directly in `src`.
    /// `First` covers `src/lib.rs`; `Binary` covers `src/main.rs`. The admission and the
    /// listing reader read that file as the target's own root.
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

    /// The words that refuse the admission's read of a cited test of `target` of `krate`, or
    /// `None` for a rooting it reads: every root but a path no reader follows, a target the
    /// manifest does not build and a declaration no reader takes a root from.
    #[cfg(target_os = "linux")]
    pub(super) fn cited_refusal(&self, krate: &str, target: &str) -> Option<String> {
        self.refusal(krate, target, "a cited test")
    }
}

enum Written {
    Absent,
    Text(String),
    Untyped,
}

struct Table {
    kind: &'static str,
    name: String,
    path: Written,
    tested: Option<bool>,
    /// The table sets `harness = false`: Cargo builds its test executable without libtest,
    /// and that executable runs the target's own `main` and no `#[test]` function.
    custom: bool,
}

impl Table {
    fn keyed(&self, key: &str) -> bool {
        self.name.replace('-', "_") == key
    }

    fn claims(&self, root: &str) -> bool {
        matches!(&self.path, Written::Text(path)
            if components(path).is_some() && named(path).eq(root.split('/')))
    }
}

fn named(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|part| !matches!(*part, "" | "."))
}

struct Library {
    name: Option<String>,
    path: Written,
    table: bool,
    /// The `[lib]` table sets `harness = false`, with the effect [`Table::custom`] states.
    custom: bool,
    /// The `[lib]` table does not set `test = false`. A library whose tests are off builds
    /// no test executable for a command that names no kind, and `--lib` builds it.
    tested: bool,
}

struct Declared {
    /// The package's name, which a manifest that declares a package holds as a string.
    package: String,
    automatic: bool,
    /// An explicit `[lib]` table takes precedence over Cargo's library discovery. Without
    /// `[lib]`, `package.autolib = false` yields `None`.
    library: Option<Library>,
    tables: Vec<Table>,
    /// What [`sought`] returns for each written table of [`KINDS`], in the manifest's order
    /// within each kind.
    sought: Vec<Sought>,
    autobins: bool,
    /// The first clause [`featured`] returns for a `[[test]]` or `[[bin]]` table whose name,
    /// with `_` for each `-`, equals the target.
    gated: Option<String>,
    /// The sentence for the first `[[test]]` table whose `harness` member is no boolean, which
    /// [`rooting_and_harness`] gives as the refusal of the test tables' reader.
    untyped: Option<String>,
    /// Each `[[example]]` and `[[bench]]` table whose name, with `_` for each `-`, is the
    /// target: its kind, its name and whether its tests are on, or `None` for a `test`
    /// member that is no boolean. Cargo leaves the tests of such a table off where it
    /// writes no `test` member.
    aside: Vec<(&'static str, String, Option<bool>)>,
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

/// `harnessed` returns whether `table`, which `shown` names, sets `harness = false`, or the
/// sentence that names the table where its `harness` member is no boolean.
fn harnessed(table: &DeTable<'_>, shown: &str) -> Result<bool, String> {
    match member(table, "harness") {
        None => Ok(false),
        Some(DeValue::Boolean(on)) => Ok(!*on),
        Some(_) => Err(format!("the {shown} holds a harness that is no boolean")),
    }
}

/// `tested` returns whether `table` leaves its tests on, which a table with no `test` member
/// does, or `None` where the member is no boolean: the one check of the `test` member of
/// `[lib]`, of a `[[test]]` table and of a `[[bin]]` table.
fn tested(table: &DeTable<'_>) -> Option<bool> {
    match member(table, "test") {
        None => Some(true),
        Some(DeValue::Boolean(on)) => Some(*on),
        Some(_) => None,
    }
}

/// The editions later than 2015 that Cargo 1.99.0 accepts as `package.edition`.
const LATER_EDITIONS: [&str; 3] = ["2018", "2021", "2024"];

/// `later` returns whether `package.edition` is a string of [`LATER_EDITIONS`]. An `edition`
/// that is absent or `"2015"` is the 2015 edition, and so is read one that the workspace
/// gives, `edition.workspace = true`, whose value stands in another manifest: a file the
/// build may leave out then roots no target.
///
/// # Errors
///
/// The sentence for an `edition` that Cargo takes for no package: a string of no edition
/// of this reader's list, and a value that is neither a string nor the table that
/// inherits the workspace's.
fn later(package: &DeTable<'_>) -> Result<bool, String> {
    match member(package, "edition") {
        None => Ok(false),
        Some(DeValue::String(edition)) if &**edition == "2015" => Ok(false),
        Some(DeValue::String(edition)) if LATER_EDITIONS.contains(&&**edition) => Ok(true),
        Some(DeValue::String(_)) => {
            Err("package.edition names no edition the reader takes".to_owned())
        }
        Some(DeValue::Table(inherited))
            if matches!(member(inherited, "workspace"), Some(DeValue::Boolean(true))) =>
        {
            Ok(false)
        }
        Some(_) => {
            Err("package.edition is neither a string nor inherited from the workspace".to_owned())
        }
    }
}

/// `inferring` returns Cargo's discovery of the targets of `kind`, `test` or `bin`, for a
/// manifest whose `[package]` omits the member that governs it: on where the manifest
/// writes no `kind` member, or where `later` says that the package's edition is one of
/// [`LATER_EDITIONS`]. Under the 2015 edition a written `[[kind]]` table, as an empty
/// `kind` array, turns that discovery off.
fn inferring(tables: &DeTable<'_>, later: bool, kind: &str) -> bool {
    later || member(tables, kind).is_none()
}

/// `discovery` returns whether Cargo discovers the targets that the member `key` of
/// `[package]` governs: the boolean the member holds, or `inferred` where `[package]` omits
/// it.
fn discovery(package: &DeTable<'_>, key: &str, inferred: bool) -> Result<bool, String> {
    match member(package, key) {
        None => Ok(inferred),
        Some(DeValue::Boolean(on)) => Ok(*on),
        Some(_) => Err(format!("package.{key} is no boolean")),
    }
}

/// `featured` supplies the reason for [`Rooting::Unread`] when the `[[kind]]` table `name`
/// holds a `required-features` member containing a nonempty array or a value of another type.
/// When `counted` is false, the table contributes zero candidates, so `featured` returns
/// `None` even for a nonempty `required-features` array.
fn featured(table: &DeTable<'_>, kind: &str, name: &str, counted: bool) -> Option<String> {
    match member(table, "required-features") {
        None => None,
        Some(DeValue::Array(features)) if features.is_empty() || !counted => None,
        Some(DeValue::Array(_)) => Some(format!(
            "gives the {kind} target {name} required features, which no reader evaluates"
        )),
        Some(_) => Some(format!(
            "gives the {kind} target {name} a required-features member that is no array"
        )),
    }
}

/// The kinds of target table that Cargo roots at a file of their own, each with the directory
/// where Cargo looks for the source of a table with no `path`.
const KINDS: [(&str, &str); 4] = [
    ("test", "tests"),
    ("bin", "src/bin"),
    ("example", "examples"),
    ("bench", "benches"),
];

/// A written target table with the places of its source.
struct Sought {
    /// The words `the <kind> target <name>`, as a clause names the table.
    named: String,
    /// The table writes its `path`, the one place of its source.
    written: bool,
    /// The package-relative places of the table's source: its `path`, or the places where
    /// Cargo looks for a table of its name with none.
    places: Vec<String>,
}

/// The most characters of a place that a clause of [`unfound`] shows.
const SHOWN: usize = 256;

/// `shown` is `place` as a clause of [`unfound`] shows it: whole, or cut behind [`SHOWN`]
/// characters with the count of the bytes left out, so that a long `path` of a manifest
/// does not grow each refusal that names it.
fn shown(place: &str) -> String {
    let cut: String = place.chars().take(SHOWN).collect();
    match place.len() - cut.len() {
        0 => cut,
        more => format!("{cut} and {more} more bytes"),
    }
}

/// `sought` returns the `[[kind]]` table `name` of the package `package` with the places of
/// its source, `directory` being the kind's of [`KINDS`], or `None` for a `path` of another
/// TOML type. The source of a table with no `path` stands at `<directory>/<name>.rs` or
/// `<directory>/<name>/main.rs`, and that of a binary of the package's name also at
/// `src/main.rs`. No further place is read, so a package of the 2015 edition that relies on
/// an older default place of Cargo's is refused.
fn sought(
    table: &DeTable<'_>,
    (kind, directory): (&str, &str),
    name: &str,
    package: &str,
) -> Option<Sought> {
    let (written, places) = match written(table) {
        Written::Text(path) => (true, vec![path]),
        Written::Absent => {
            let mut places = vec![
                format!("{directory}/{name}.rs"),
                format!("{directory}/{name}/main.rs"),
            ];
            if kind == "bin" && name == package {
                places.insert(0, "src/main.rs".to_owned());
            }
            (false, places)
        }
        Written::Untyped => return None,
    };
    Some(Sought {
        named: format!("the {kind} target {name}"),
        written,
        places,
    })
}

/// `regular` returns whether `place` of `package` holds a regular file, behind any link.
/// A place that names no entry holds none: an absent one, one behind a component that is
/// no directory, one whose links loop, and one whose name the system takes for too long.
///
/// # Errors
///
/// `regular` propagates every other status lookup error as `PathError`.
fn regular(package: &Path, place: &str) -> Result<bool, PathError> {
    match ownership::is_file(&package.join(place)) {
        Err(error) if error.error().raw_os_error() == Some(libc::ENAMETOOLONG) => Ok(false),
        found => found,
    }
}

/// `unfound` returns the clause of the first of `sought` that has no one source: a table
/// none of whose places holds a regular file of `package` by [`regular`], and a table with
/// no `path` two of whose places hold one, between which Cargo does not choose. The rule
/// reads no `test`, `harness` or `required-features` member and no kind of command, so it
/// also refuses a table that a test command leaves out of its build.
///
/// # Errors
///
/// `unfound` propagates the errors of [`regular`].
fn unfound(sought: &[Sought], package: &Path) -> Result<Option<String>, PathError> {
    for table in sought {
        let mut standing = Vec::new();
        for place in &table.places {
            if regular(package, place)? {
                standing.push(shown(place));
            }
        }
        let named = &table.named;
        let clause = match standing.as_slice() {
            [_] => continue,
            [] if table.written => format!(
                "roots {named} at {}, where no regular file stands",
                shown(&table.places[0])
            ),
            [] => {
                let places: Vec<String> = table.places.iter().map(|place| shown(place)).collect();
                let listed = places.join(" or ");
                format!("gives {named} no path, where no regular file stands at {listed}")
            }
            [one, other, ..] => format!(
                "gives {named} no path, where a regular file stands at both {one} and {other}"
            ),
        };
        return Ok(Some(clause));
    }
    Ok(None)
}

fn declared(text: &str, target: &str) -> Result<Declared, String> {
    let document = DeTable::parse(text).map_err(|error| error.message().to_owned())?;
    let tables = document.get_ref();
    let Some(DeValue::Table(package)) = member(tables, "package") else {
        return Err("the manifest holds no [package] table".to_owned());
    };
    // Cargo refuses a package with no name and one with an empty name, so no target fact is
    // read from such a manifest.
    let Some(named) = string(package, "name", "package.name")? else {
        return Err("the [package] table holds no name, and a package names itself".to_owned());
    };
    if named.is_empty() {
        return Err("the [package] table holds an empty name, which names no package".to_owned());
    }
    let later = later(package)?;
    let automatic = discovery(package, "autotests", inferring(tables, later, "test"))?;
    let discovered = discovery(package, "autolib", true)?;
    let autobins = discovery(package, "autobins", inferring(tables, later, "bin"))?;
    let library = match member(tables, "lib") {
        None => discovered.then_some(Library {
            name: None,
            path: Written::Absent,
            table: false,
            custom: false,
            tested: true,
        }),
        Some(DeValue::Table(library)) => Some(Library {
            name: string(library, "name", "lib.name")?,
            path: written(library),
            table: true,
            custom: harnessed(library, "[lib] table")?,
            tested: tested(library)
                .ok_or("the [lib] table holds a test member that is no boolean")?,
        }),
        Some(_) => return Err("lib is no table".to_owned()),
    };
    let mut found = Vec::new();
    let (mut gated, mut untyped) = (None, None);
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
            let tested = tested(table);
            // The untyped `harness` of a `[[test]]` table is the refusal of the test tables'
            // reader, which stands behind every fault of this read.
            let custom = match harnessed(table, &format!("[[{kind}]] table {name}")) {
                Err(words) if kind == "test" => {
                    untyped.get_or_insert(words);
                    false
                }
                custom => custom?,
            };
            if gated.is_none() && name.replace('-', "_") == target {
                let counted = kind == "test" || tested != Some(false);
                gated = featured(table, kind, name, counted);
            }
            found.push(Table {
                kind,
                name: name.to_string(),
                path: written(table),
                tested,
                custom,
            });
        }
    }
    let mut places = Vec::new();
    let mut aside = Vec::new();
    for kind in KINDS {
        // The loop above refuses a `test` or `bin` member of another shape. An `example` or
        // `bench` member of another shape holds no table that a place is taken from.
        let Some(DeValue::Array(items)) = member(tables, kind.0) else {
            continue;
        };
        for item in items {
            if let DeValue::Table(table) = item.get_ref()
                && let Some(DeValue::String(name)) = member(table, "name")
            {
                // A `test` or `bin` table of the target's key whose tests are not off is the
                // target's own candidate: `tabled` roots it at its file or refuses it.
                let own = matches!(kind.0, "test" | "bin")
                    && name.replace('-', "_") == target
                    && tested(table) != Some(false);
                if !own {
                    places.extend(sought(table, kind, name, &named));
                }
                if matches!(kind.0, "example" | "bench") && name.replace('-', "_") == target {
                    let on = member(table, "test").map_or(Some(false), |_| tested(table));
                    aside.push((kind.0, name.to_string(), on));
                }
            }
        }
    }
    Ok(Declared {
        package: named,
        automatic,
        library,
        tables: found,
        sought: places,
        autobins,
        gated,
        untyped,
        aside,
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
/// `None` for, or whose `path` member has another TOML type. `library` says that the
/// lookup is of the library alone, which counts no discovered file: a path that is a
/// string is then left uncompared, since Cargo builds the library whatever file the path
/// names, and a `path` of another type, with which Cargo takes no manifest, still refuses.
fn incomparable(claims: &[&Table], target: &str, library: bool) -> Option<String> {
    claims.iter().find_map(|claim| {
        let (kind, table) = (claim.kind, &claim.name);
        match &claim.path {
            Written::Untyped => Some(format!(
                "gives the {kind} target {table} a path that is no string and leaves {target} \
                 to discovery"
            )),
            Written::Text(path) if !library && components(path).is_none() => Some(format!(
                "roots the {kind} target {table} at {path}, which is no package-relative file \
                 path, and leaves {target} to discovery"
            )),
            Written::Text(_) | Written::Absent => None,
        }
    })
}

pub(super) fn names_library(krate: &str, target: &str) -> bool {
    target == krate.replace('-', "_")
}

/// `Entry` classifies the final path component itself, including symbolic links.
#[derive(Clone, Copy)]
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

enum Stop {
    Unread(String),
    Failed(PathError),
}

impl From<PathError> for Stop {
    fn from(error: PathError) -> Self {
        Self::Failed(error)
    }
}

#[derive(Clone)]
struct Inferred {
    name: String,
    path: String,
    entry: Entry,
}

impl Inferred {
    fn rooting(&self, test: bool, target: &str) -> Result<Rooting, Stop> {
        let (path, shown) = (&self.path, self.entry.shown());
        match self.entry {
            Entry::File => Ok(rooted_at(path, test, target)),
            _ => Err(Stop::Unread(format!(
                "leaves {target} to {path}, which is {shown}"
            ))),
        }
    }
}

/// The most entries of one discovery directory that [`keyed_roots`] lists.
pub(super) const ENTRIES: usize = 4096;

/// The most roots of one key that [`keyed_roots`] takes from one discovery directory.
pub(super) const MATCHES: usize = 16;

/// `keyed_roots` lists `directory` of `package` and returns the package-relative paths of the
/// roots that discovery infers there for `key`, in path order. Discovery matches `key` against
/// the file stem or directory name after replacing each `-` in that stem or name with `_`.
/// `keyed_roots` skips each name that starts with `.` or holds bytes outside UTF-8. It
/// lists within two budgets: [`ENTRIES`] entries of the directory, charged ahead of each
/// entry's read, and [`MATCHES`] roots of the key.
///
/// # Errors
///
/// `keyed_roots` returns an empty list when `ownership::ignored` accepts a `read_dir` error
/// and propagates other `read_dir` errors as `PathError`. It propagates the errors of an
/// entry's type lookup and of [`Entry::at`] for a directory's `main.rs`. A directory that
/// holds more than [`ENTRIES`] entries, or more than [`MATCHES`] roots of `key`, is a
/// `PathError` that names the directory.
fn keyed_roots(package: &Path, directory: &str, key: &str) -> Result<Vec<Inferred>, PathError> {
    let listed = package.join(directory);
    let entries = match fs::read_dir(&listed) {
        Ok(entries) => entries,
        Err(error) if ownership::ignored(&error) => return Ok(Vec::new()),
        Err(error) => return Err(PathError::new(&listed, error)),
    };
    let over = |words: String| PathError::new(&listed, std::io::Error::other(words));
    let mut found = Vec::new();
    for (count, entry) in entries.enumerate() {
        if count >= ENTRIES {
            let words = format!("the directory holds more than {ENTRIES} entries");
            return Err(over(words));
        }
        let entry = entry.map_err(|error| PathError::new(&listed, error))?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
            continue;
        };
        let at = entry.path();
        let kind = entry
            .file_type()
            .map_err(|error| PathError::new(&at, error))?;
        let keyed = |name: &str| name.replace('-', "_") == key;
        if let Some(stem) = name.strip_suffix(".rs").filter(|stem| keyed(stem)) {
            found.push(Inferred {
                name: stem.to_owned(),
                path: format!("{directory}/{name}"),
                entry: Entry::of(kind),
            });
        } else if kind.is_dir() && keyed(name) {
            let entry = Entry::at(&at.join("main.rs"))?;
            if !matches!(entry, Entry::Absent) {
                found.push(Inferred {
                    name: name.to_owned(),
                    path: format!("{directory}/{name}/main.rs"),
                    entry,
                });
            }
        }
        if found.len() > MATCHES {
            let words = format!("the directory holds more than {MATCHES} roots of the key {key}");
            return Err(over(words));
        }
    }
    found.sort_by(|one, other| one.path.cmp(&other.path));
    Ok(found)
}

/// `Listed` holds the roots of [`keyed_roots`] for one key under the directories of one
/// package. `roots` calls `listing` with the directory's path before each uncached lookup,
/// and reuses the roots after a successful lookup for that directory. A package that is
/// [`Listed::held_to`] a checkout gives no root that resolves outside it.
struct Listed<'a> {
    package: &'a Path,
    key: &'a str,
    held: Vec<(&'static str, Vec<Inferred>)>,
    listing: &'a mut dyn FnMut(&Path),
    /// The top of the checkout that each inferred file is held to.
    within: Option<&'a Path>,
}

impl<'a> Listed<'a> {
    fn new(package: &'a Path, key: &'a str, listing: &'a mut dyn FnMut(&Path)) -> Self {
        Self {
            package,
            key,
            held: Vec::new(),
            listing,
            within: None,
        }
    }

    /// These roots with each regular file among them held to the checkout at `top`, by the
    /// containment check of the reader of a root: a discovery directory that is a link out
    /// of the checkout so gives the rooting no file.
    fn held_to(mut self, top: &'a Path) -> Self {
        self.within = Some(top);
        self
    }

    fn roots(&mut self, directory: &'static str) -> Result<&[Inferred], PathError> {
        let at = match self.held.iter().position(|(held, _)| *held == directory) {
            Some(at) => at,
            None => {
                (self.listing)(&self.package.join(directory));
                let roots = keyed_roots(self.package, directory, self.key)?;
                for root in &roots {
                    if let (Some(top), Entry::File) = (self.within, root.entry) {
                        root_in_checkout(&self.package.join(&root.path), top)?;
                    }
                }
                self.held.push((directory, roots));
                self.held.len() - 1
            }
        };
        Ok(&self.held[at].1)
    }
}

fn inferred(
    declared: &Declared,
    listed: &mut Listed<'_>,
    kind: &str,
) -> Result<Vec<Inferred>, PathError> {
    if kind == "test" {
        return Ok(listed.roots("tests")?.to_vec());
    }
    let mut roots = Vec::new();
    let name = &declared.package;
    let main = listed.package.join("src/main.rs");
    if name.replace('-', "_") == listed.key && ownership::is_file(&main)? {
        roots.push(Inferred {
            name: name.clone(),
            path: "src/main.rs".to_owned(),
            entry: Entry::File,
        });
    }
    roots.extend_from_slice(listed.roots("src/bin")?);
    Ok(roots)
}

/// `plain_binary` decides the library's lookup for a package with no regular `src/lib.rs`.
/// `plain_binary` returns [`Rooting::Binary`] when it resolves `target` to the auto-discovered
/// `src/main.rs`: that regular file, the discovery of binaries on, zero `[lib]` and
/// `[[bin]]` tables, and zero roots of [`keyed_roots`] for `target` in `src/bin`.
/// `plain_binary` returns [`Rooting::Unread`] for the first unmet condition and propagates
/// filesystem lookup errors as `PathError`.
fn plain_binary(
    declared: &Declared,
    listed: &mut Listed<'_>,
    target: &str,
) -> Result<Rooting, PathError> {
    let binary = format!("leaves {target} to the binary at src/main.rs");
    let clause = if declared
        .library
        .as_ref()
        .is_some_and(|library| library.table)
    {
        "roots its library at src/lib.rs, where no regular file stands".to_owned()
    } else if !ownership::is_file(&listed.package.join("src/main.rs"))? {
        format!("leaves {target} to src/lib.rs or src/main.rs, where no regular file stands")
    } else if !declared.autobins {
        format!("{binary} and turns the discovery of its binaries off")
    } else if declared.tables.iter().any(|table| table.kind == "bin") {
        format!("{binary} beside a [[bin]] table")
    } else if let Some(other) = listed.roots("src/bin")?.first() {
        format!("{binary} beside {}", other.path)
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
    let package = &declared.package;
    if named.is_none() && package.replace('-', "_") != target {
        return Rooting::Unread(format!("names its package {package}"));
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

/// The targets under one key that a command builds a test executable for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    /// Every target of the key: the command names no kind, as `cargo test --workspace` does.
    Every,
    /// The package's library alone, which `--lib` selects.
    Library,
    /// The integration target of the key alone, which `--test <target>` selects.
    Test,
}

#[cfg(target_os = "linux")]
impl Kind {
    /// The kind that the command of a lane's entry of `krate` and `target` selects: the lane
    /// script runs `--lib` for the target named as its crate's library and `--test <target>`
    /// for every other one.
    pub(super) fn of_entry(krate: &str, target: &str) -> Self {
        if names_library(krate, target) {
            Self::Library
        } else {
            Self::Test
        }
    }
}

struct Candidate {
    shown: String,
    rooting: Rooting,
    /// The command of one kind that builds the candidate's test executable: `--lib` for
    /// the library, `--test` for an integration target, and none for a binary.
    selected: Option<Kind>,
    /// The table that declares the candidate sets `harness = false`.
    custom: bool,
}

/// The kind of target that roots a target: the crate's library, an integration test, a
/// `[[test]]` table or a test file that Cargo infers, or a binary, a `[[bin]]` table or a
/// binary that Cargo infers. A root's file says nothing of it: a `[[test]]` table and a
/// `[[bin]]` table can name one file of `src`, and Cargo heads the listing of each by its
/// kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Library,
    Test,
    Binary,
}

impl Candidate {
    fn owner(&self) -> Owner {
        match self.selected {
            Some(Kind::Library) => Owner::Library,
            Some(Kind::Test) => Owner::Test,
            Some(Kind::Every) | None => Owner::Binary,
        }
    }
}

/// When the crate directory has a different name, `renamed` supplies the reason for
/// [`Rooting::Unread`] if the library's key matches `target`. Cargo builds the library's test
/// executable under that key, so the library counts toward `target`. A `[lib]` table or a
/// regular `src/lib.rs` file establishes the library target.
fn renamed(declared: &Declared, package: &Path, target: &str) -> Result<Option<String>, PathError> {
    let Some(library) = &declared.library else {
        return Ok(None);
    };
    let keyed = |name: &str| name.replace('-', "_") == target;
    let clause = match &library.name {
        Some(name) if keyed(name) => format!("names its library {name}"),
        None if keyed(&declared.package) => format!("names its package {}", declared.package),
        _ => return Ok(None),
    };
    let stands = library.table || ownership::is_file(&package.join("src/lib.rs"))?;
    Ok(stands.then_some(clause))
}

fn pathless(
    declared: &Declared,
    listed: &mut Listed<'_>,
    table: &Table,
    target: &str,
) -> Result<Rooting, Stop> {
    let (kind, name) = (table.kind, &table.name);
    let mut roots = inferred(declared, listed, kind)?;
    roots.retain(|root| root.name == *name);
    single(&roots, kind == "test", target)?.map_or_else(
        || match kind {
            "test" => Ok(Rooting::Unbuilt),
            _ => Err(Stop::Unread(format!(
                "gives the bin target {name} no path, and the reader finds no source for it"
            ))),
        },
        Ok,
    )
}

fn single(roots: &[Inferred], test: bool, target: &str) -> Result<Option<Rooting>, Stop> {
    let mut found = None;
    for root in roots {
        found = Some(root.rooting(test, target)?);
    }
    match roots {
        [one, other, ..] => Err(Stop::Unread(format!(
            "leaves {target} to {} and {}, which both stand",
            one.path, other.path
        ))),
        _ => Ok(found),
    }
}

fn tabled(
    declared: &Declared,
    listed: &mut Listed<'_>,
    target: &str,
    asked: Kind,
) -> Result<Vec<Candidate>, Stop> {
    let mut found = Vec::new();
    for table in declared.tables.iter().filter(|table| table.keyed(target)) {
        let (kind, name) = (table.kind, &table.name);
        let test = kind == "test";
        if table.tested.is_none() {
            return Err(Stop::Unread(format!(
                "gives the {kind} target {name} a test member that is no boolean"
            )));
        }
        let (rooting, shown) = match &table.path {
            Written::Untyped => {
                return Err(Stop::Unread(format!(
                    "gives the target {target} a path that is no string"
                )));
            }
            Written::Text(path) => {
                let mut rooting = rooted_at(path, test, target);
                let library = listed.package.join("src/lib.rs");
                if rooting == Rooting::First && !ownership::is_file(&library)? {
                    return Err(Stop::Unread(format!(
                        "roots {target} at {path}, where no regular file stands"
                    )));
                }
                // A binary's table at the flat test file of its key builds a binary from
                // that file, and no reader takes a test target's root from a binary: the
                // refusal names the table by its kind, where the path alone would read
                // as the test target's own.
                if !test && names(path, &["tests", &format!("{target}.rs")]) {
                    rooting = Rooting::Unread(format!(
                        "roots the bin target {name} at {path}, which is a binary's root and \
                         no test target's"
                    ));
                }
                (rooting, format!("the [[{kind}]] table {name} at {path}"))
            }
            Written::Absent => {
                let rooting = pathless(declared, listed, table, target)?;
                (rooting, format!("the [[{kind}]] table {name}"))
            }
        };
        // Path validation can fail even for a table with `test = false`, so `tabled`
        // validates the path before skipping the table. Such a table builds no test
        // executable for a command that names no kind, and a `--test` command builds the
        // test target it names whatever the member says.
        if table.tested == Some(false) && !(test && asked == Kind::Test) {
            continue;
        }
        let selected = test.then_some(Kind::Test);
        found.push(Candidate {
            shown,
            rooting,
            selected,
            custom: table.custom,
        });
    }
    Ok(found)
}

fn discovered(
    declared: &Declared,
    listed: &mut Listed<'_>,
    kind: &str,
    target: &str,
    asked: Kind,
) -> Result<Vec<Candidate>, Stop> {
    let test = kind == "test";
    let on = if test {
        declared.automatic
    } else {
        declared.autobins
    };
    if !on {
        return Ok(Vec::new());
    }
    let tables = declared.tables.iter().filter(|table| table.kind == kind);
    let tables: Vec<&Table> = tables.collect();
    let mut roots = inferred(declared, listed, kind)?;
    roots.retain(|root| !tables.iter().any(|table| table.name == root.name));
    let keyed = tables.iter().any(|table| table.keyed(target));
    if roots.is_empty() && (keyed || !test) {
        return Ok(Vec::new());
    }
    if let Some(clause) = incomparable(&tables, target, asked == Kind::Library) {
        return Err(Stop::Unread(clause));
    }
    roots.retain(|root| !tables.iter().any(|table| table.claims(&root.path)));
    let mut found = Vec::new();
    let mut rest = roots.as_slice();
    while let Some(first) = rest.first() {
        let named = rest.iter().take_while(|root| root.name == first.name);
        let (same, others) = rest.split_at(named.count());
        if let Some(rooting) = single(same, test, target)? {
            let shown = format!("the inferred {kind} {}", first.path);
            let selected = test.then_some(Kind::Test);
            found.push(Candidate {
                shown,
                rooting,
                selected,
                custom: false,
            });
        }
        rest = others;
    }
    Ok(found)
}

fn candidates(
    declared: &Declared,
    listed: &mut Listed<'_>,
    (krate, target): (&str, &str),
    kind: Kind,
) -> Result<Vec<Candidate>, Stop> {
    let mut found = Vec::new();
    let package = listed.package;
    let selected = Some(Kind::Library);
    let custom = matches!(&declared.library, Some(library) if library.custom);
    let tested = declared
        .library
        .as_ref()
        .is_none_or(|library| library.tested);
    if names_library(krate, target) {
        let rooting = match library(declared, target) {
            Rooting::First if !ownership::is_file(&package.join("src/lib.rs"))? => {
                // A `--lib` command runs no binary: the crate then has no library to read.
                if kind == Kind::Library {
                    return Ok(found);
                }
                plain_binary(declared, listed, target)?
            }
            rooting => rooting,
        };
        match rooting {
            Rooting::Unread(clause) => return Err(Stop::Unread(clause)),
            // A library with `test = false` builds no test executable for a command that
            // names no kind, so it is no candidate there, as `tabled` sets a `[[test]]` table
            // aside behind its path's validation. A `--lib` command builds the library it
            // names whatever the member says.
            Rooting::First if kind == Kind::Every && !tested => {}
            Rooting::First => {
                let shown = "its library".to_owned();
                found.push(Candidate {
                    shown,
                    rooting,
                    selected,
                    custom,
                });
            }
            _ => {}
        }
    } else if let Some(clause) = renamed(declared, package, target)? {
        let shown = "its library".to_owned();
        let rooting = Rooting::Unread(clause);
        found.push(Candidate {
            shown,
            rooting,
            selected,
            custom,
        });
    }
    found.extend(tabled(declared, listed, target, kind)?);
    // An example or a bench whose tests are on is built as a test executable of its key by a
    // command that names no kind, and no command of one kind selects it.
    for (table, name, on) in &declared.aside {
        let Some(on) = on else {
            return Err(Stop::Unread(format!(
                "gives the {table} target {name} a test member that is no boolean"
            )));
        };
        if *on {
            let clause = format!(
                "builds the {table} target {name} with its tests on as the test executable \
                 of {target}, and no reader takes a root from an example or a bench"
            );
            found.push(Candidate {
                shown: format!("the [[{table}]] table {name}"),
                rooting: Rooting::Unread(clause),
                selected: None,
                custom: false,
            });
        }
    }
    for table in ["test", "bin"] {
        found.extend(discovered(declared, listed, table, target, kind)?);
    }
    Ok(found)
}

/// `rooting` returns how the manifest of the crate `krate` roots `target`, read as TOML from
/// the target's own tables. A target is named by its executable key, its manifest name with
/// `_` for each `-`: a table and an inferred file are found under that key, and a table's
/// own spelling names the file Cargo infers for it. For a command that names no kind, the
/// candidates under the key are counted across kinds: the library, each `[[test]]` and
/// `[[bin]]` table, and each test or binary that discovery infers. A `[[bin]]` table with
/// `test = false` is no candidate and still
/// owns its file, an explicit table counts once in the place of the file inferred for it, and
/// a file that another table of the same kind claims by its path is no candidate. One
/// candidate roots the target, none gives [`Rooting::Unbuilt`], and two or more give
/// [`Rooting::Unread`] with a clause that names them. For a target named as the crate's library it reads the `[package]`
/// and `[lib]` tables: every reader of a library takes its root from this manifest read, a
/// holder at its crate's library among them. With `package.autolib = false`, `rooting` requires an
/// explicit `[lib]` table to recognize the library; otherwise it returns [`Rooting::Unread`].
/// [`Rooting::First`] requires a regular `src/lib.rs`. Without that file the library's lookup
/// delegates to [`plain_binary`], and a table that names `src/lib.rs` yields
/// [`Rooting::Unread`].
/// `rooting` counts the library under its normalized key: `lib.name`, or the package name by
/// default, with `-` replaced by `_`. When the library key differs from the crate directory's
/// name, a sole library candidate yields [`Rooting::Unread`] with a clause that names the
/// library or the package, and a further candidate under the same key yields the count's
/// [`Rooting::Unread`].
/// `rooting` takes the discovery of test files and of binaries from `package.autotests` and
/// `package.autobins`, and from [`inferring`] where `[package]` omits the member: under
/// the 2015 edition a manifest that writes a `test` or `bin` member infers no further file
/// of that kind, and a target that such a file alone would root gives [`Rooting::Unbuilt`].
/// For a target
/// no table names, a file that a `[[test]]` table of another name writes as its path gives
/// [`Rooting::Unbuilt`]. With automatic discovery enabled, the first such table whose path
/// makes [`components`] return `None`, or whose `path` member has another TOML type, yields
/// [`Rooting::Unread`] before file inference. The clause names the table in both cases and
/// includes the path value when it is a string. A [`Kind::Library`] lookup compares no
/// path of a test or a binary, so beside such a path that is a string it is rooted as
/// the library's own declaration roots it, and a `path` of another type refuses it too.
/// A `[[test]]` or `[[bin]]` table whose name, with `_` for each `-`, equals `target` and
/// whose `required-features` member holds a nonempty array or a value of another type yields
/// [`Rooting::Unread`] with a clause that names the table, ahead of the library's lookup and
/// of discovery. A `[[bin]]` table with `test = false` builds zero test executables, so a
/// nonempty `required-features` array of such a table yields zero refusals.
/// `rooting` reads the path of a `[[bin]]` table with `test = false` before it sets the
/// table aside. A `path` value of any TOML type other than string yields
/// [`Rooting::Unread`], and so does an absent `path` when zero or two sources that Cargo
/// infers match the table's name.
/// A `[[test]]` table with `test = false` is set aside the same way for a command that names
/// no kind, which builds no test executable for it, and is a candidate for [`Kind::Test`],
/// since `--test` builds the target it names whatever the member says. A `test` member of
/// a table of the target's key that is no boolean yields [`Rooting::Unread`].
/// An `[[example]]` or a `[[bench]]` table of the target's key counts where it sets
/// `test = true`: a command that names no kind builds it as a test executable of the key,
/// so beside another candidate it yields the count's [`Rooting::Unread`], and alone a
/// [`Rooting::Unread`] that names the table, since no reader takes a root from it. Such a
/// table with its tests off, as Cargo has them where it writes no `test` member, is no
/// candidate, and no command of one kind counts it.
/// The library of a `[lib]` table with `test = false` is set aside the same way: it is no
/// candidate for [`Kind::Every`], where a `[[test]]` or `[[bin]]` table of its key or an
/// inferred file then answers alone by its own setting, and it is the candidate for
/// [`Kind::Library`], since `--lib` builds the library whatever the member says. The
/// refusals of the library's lookup stand ahead of that, as a table's path is validated.
/// A root that a reader takes, [`Rooting::First`], [`Rooting::Binary`], [`Rooting::Source`]
/// or [`Rooting::Tests`], stands only in a package that Cargo builds. Where [`unfound`] names
/// a written `[[test]]`, `[[bin]]`, `[[example]]` or `[[bench]]` table whose `path` names no
/// regular file, or which has no `path` and no one default place with a regular file,
/// `rooting` returns [`Rooting::Unread`] with the clause that names the table and the places
/// read, for a command of every kind, and every other answer stands.
/// Each `rooting` call lists `tests` and `src/bin` at most once each.
/// `kind` is the kind of target that the asking command builds a test executable for, and
/// the candidates of that kind alone are counted: every candidate for [`Kind::Every`], the
/// library for [`Kind::Library`] and the `[[test]]` tables and inferred tests for
/// [`Kind::Test`]. A binary of the key beside the library so refuses no `--lib` command,
/// and a key that a binary alone holds gives a `--test` command [`Rooting::Unbuilt`]. With
/// no library candidate, [`Kind::Library`] yields [`Rooting::Unread`] with a clause that
/// says the manifest roots no library: [`plain_binary`] is not asked, and the binary it
/// resolves is never the answer. Every other refusal that the declarations of another kind
/// raise stands for each kind.
/// A [`Kind::Test`] command names its package, `-p <krate>`, and Cargo selects the package
/// of that name in whatever directory it stands, so for that kind a manifest whose
/// `package.name` is not `krate` yields [`Rooting::Unread`] with a clause that names both:
/// the directory's manifest declares no target of the command. A command that names no
/// package builds each package, and the library's lookup keeps the rule of its own name.
///
/// # Errors
///
/// `rooting` returns the manifest's read faults and the fault of the status lookup of
/// `tests/<target>.rs`, `tests/<target>` or `tests/<target>/main.rs` and of a place that
/// [`unfound`] reads; the fault of a listing of `tests` or `src/bin` that fails otherwise
/// than for a directory that does not stand, with the directory; the fault of
/// [`root_in_checkout`], with the path, for a manifest that
/// resolves outside the checkout at `top` and for a regular file that discovery infers in
/// `tests` or `src/bin` and that resolves outside it, as each file of a directory that is
/// a link out of the checkout does; the fault of [`keyed_roots`], with the directory, for
/// a `tests` or `src/bin` that holds more than [`ENTRIES`] entries or more than
/// [`MATCHES`] roots of the target's key; a `ValueError` fault that names the
/// manifest and the line where it holds a carriage return with no line feed behind it, which
/// ends no line of TOML, while a line that ends in a carriage return and a line feed is read;
/// a `ValueError` fault that names the
/// manifest where it is no TOML document, holds no `[package]` table, holds a `[package]`
/// table with no `name` or with an empty one, or holds a
/// `package.name`, `package.edition`, `package.autotests`, `package.autobins`,
/// `package.autolib`, `lib`, `lib.name`, `test` or `bin` member, a
/// target's `name`, the `harness` of `[lib]` or of a `[[bin]]` table or the `test` of `[lib]`
/// with the wrong TOML
/// type, or a `package.edition` that names no edition of the reader's list; a
/// `RuntimeError` fault where the thread that parses the manifest does not start; a
/// `Refusal` fault, `unreadable input <manifest>: <sentence>`, the words of the test
/// tables' reader, where the `harness` of a `[[test]]` table is no boolean; and a
/// `ValueError` fault if `krate` or `target`
/// is empty, equals `.` or `..`, or contains `/` or NUL.
///
/// The readers ask [`rooting_and_harness`] and [`rooted`], which give this answer beside
/// the rooting table's own facts; the cases ask it alone.
#[cfg(test)]
pub(super) fn rooting(top: &Path, krate: &str, target: &str, kind: Kind) -> Result<Rooting, Fault> {
    rooting_and_harness(top, krate, target, kind).map(|(rooting, _)| rooting)
}

/// `rooting_and_harness` returns [`rooting`]'s answer for `target` and whether the target
/// runs its own harness by the table that roots it: the one candidate is the library, a
/// `[[test]]` table or a `[[bin]]` table, and its own table sets `harness = false`. The
/// setting is the rooting table's alone. A table changes no answer for a target of its key
/// that another table or the library roots, also where the build sets the table itself
/// aside, and a target that Cargo infers with no table has no setting.
///
/// # Errors
///
/// The faults of [`rooting`].
pub(super) fn rooting_and_harness(
    top: &Path,
    krate: &str,
    target: &str,
    kind: Kind,
) -> Result<(Rooting, bool), Fault> {
    rooted(top, krate, target, kind).map(|(rooting, custom, _)| (rooting, custom))
}

/// `rooted` returns the answers of [`rooting_and_harness`] for `target` and the kind of
/// the one candidate that roots it, or `None` where none or more than one does and where
/// the declaration is refused ahead of the count.
///
/// # Errors
///
/// The faults of [`rooting`].
pub(super) fn rooted(
    top: &Path,
    krate: &str,
    target: &str,
    kind: Kind,
) -> Result<(Rooting, bool, Option<Owner>), Fault> {
    let target = component(target, "target")?;
    let package = top.join("crates").join(component(krate, "crate")?);
    let manifest = package.join("Cargo.toml");
    let text = manifest_text(&manifest)?;
    // The manifest is read by its path first, so a fault of its own read stands ahead of
    // the refusal of one that resolves outside the checkout.
    root_in_checkout(&manifest, top)?;
    let declared = on_stack(|| declared(&text, target))
        .map_err(|error| {
            let words = format!("the manifest's reader thread does not start: {error}");
            Fault::new("RuntimeError", words)
        })?
        .map_err(|words| Fault::new("ValueError", text!(spelled(&manifest), ": ", words)))?;
    if let Some(words) = &declared.untyped {
        let words = text!("unreadable input ", manifest, ": ", words);
        return Err(Fault::new("Refusal", words));
    }
    // A `--test` command names its package, and Cargo selects the package of that name in
    // whatever directory it stands: this manifest roots the command's target only where it
    // names that package.
    if kind == Kind::Test && declared.package != krate {
        let named = &declared.package;
        let clause = format!(
            "names its package {named}, which a command on the package {krate} does not build"
        );
        return Ok((Rooting::Unread(clause), false, None));
    }
    if let Some(clause) = &declared.gated {
        return Ok((Rooting::Unread(clause.clone()), false, None));
    }
    let mut unobserved = |_: &Path| {};
    let mut listed = Listed::new(&package, target, &mut unobserved).held_to(top);
    let found = match candidates(&declared, &mut listed, (krate, target), kind) {
        Ok(found) => found,
        Err(Stop::Unread(clause)) => return Ok((Rooting::Unread(clause), false, None)),
        Err(Stop::Failed(error)) => return Err(error.into()),
    };
    let built = |one: &&Candidate| kind == Kind::Every || one.selected == Some(kind);
    let found: Vec<&Candidate> = found.iter().filter(built).collect();
    let custom = matches!(found.as_slice(), [one] if one.custom);
    let owner = match found.as_slice() {
        [one] => Some(one.owner()),
        _ => None,
    };
    let rooting = match found.as_slice() {
        [] if kind == Kind::Library => Rooting::Unread("roots no library at src/lib.rs".to_owned()),
        [] => Rooting::Unbuilt,
        [one] => one.rooting.clone(),
        many => {
            let shown: Vec<&str> = many.iter().map(|one| one.shown.as_str()).collect();
            let listed = shown.join(" and ");
            Rooting::Unread(format!(
                "declares the target {target} more than once: {listed}"
            ))
        }
    };
    // A build that stops compiles no target, so a root that a reader would take roots none.
    let read = matches!(
        rooting,
        Rooting::First | Rooting::Binary | Rooting::Source(_) | Rooting::Tests
    );
    if read && let Some(clause) = unfound(&declared.sought, &package)? {
        return Ok((Rooting::Unread(clause), false, None));
    }
    Ok((rooting, custom, owner))
}

/// Whether `table`, a table at or below `[profile]`, writes a `debug-assertions` member:
/// a profile's own, a package's of `[profile.<name>.package.<spec>]` or the build
/// scripts' of `[profile.<name>.build-override]`.
#[cfg(target_os = "linux")]
fn writes_assertions(table: &DeTable<'_>) -> bool {
    table.iter().any(|(key, value)| {
        key.get_ref() == "debug-assertions"
            || matches!(value.get_ref(), DeValue::Table(below) if writes_assertions(below))
    })
}

/// `assertions_written` returns whether a profile of the root manifest `Cargo.toml` of the
/// checkout at `top` writes a `debug-assertions` member. Such a member can give a build
/// another value of `debug_assertions` than its profile's default, and a reader that
/// models no profile then holds the option undecided. A checkout with no regular file at
/// its root manifest writes none, and no other source of a profile is read.
///
/// # Errors
///
/// The faults of [`manifest_text`] for a root manifest that stands and is not read, a
/// `ValueError` fault that names it where it is no TOML document, and the fault of a
/// reader thread that does not start.
#[cfg(target_os = "linux")]
pub(super) fn assertions_written(top: &Path) -> Result<bool, Fault> {
    let manifest = top.join("Cargo.toml");
    if !ownership::is_file(&manifest)? {
        return Ok(false);
    }
    let text = manifest_text(&manifest)?;
    let written = || {
        let document = DeTable::parse(&text).map_err(|error| error.message().to_owned())?;
        Ok(match member(document.get_ref(), "profile") {
            Some(DeValue::Table(profiles)) => writes_assertions(profiles),
            _ => false,
        })
    };
    on_stack(written)
        .map_err(|error| {
            let words = format!("the manifest's reader thread does not start: {error}");
            Fault::new("RuntimeError", words)
        })?
        .map_err(|words: String| Fault::new("ValueError", text!(spelled(&manifest), ": ", words)))
}

#[cfg(test)]
#[path = "rooting_tests.rs"]
mod tests;
