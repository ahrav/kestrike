//! A lookup follows every direct declaration, so one test id can reach the same file twice.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::classes::word_edges;
use crate::ownership::{self, PathError};
use crate::paths::pure;
use crate::rust_text::{Lexeme, lexemes};
use crate::rust_tokens::{interpreted, shebang_end};
use crate::text::Text;

use super::cfg::word_of;
use super::declarations::{Declaration, Scan, declarations, disabled, opens_inner};
#[cfg(doc)]
use super::generated::spliced;
use super::generated::too_large;
use super::roots::{
    LIMIT, Root, crate_roots, in_checkout, open_source_with, placed_root, source_root,
    spliced_text, target_root,
};

/// Where a lookup starts in the packages it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start<'t> {
    /// Each root of each package the selector names, `lib.rs` and then `main.rs`.
    Roots,
    /// The library root of the one package named, `lib.rs`: the root of its library target and
    /// of a target whose manifest path is that file. A package with no `lib.rs` gives no scope.
    Library,
    /// The binary root of the one package named, `main.rs`: the root of a target whose manifest
    /// path is that file, and of the plain binary that Cargo infers at that file. The receipt
    /// verifier takes that binary for a library's name under the conditions of
    /// `plain_binary` in `verify_receipts/rooting.rs`: no regular `src/lib.rs` and no `[lib]`
    /// table, a regular `src/main.rs`, the discovery of binaries on, no `[[bin]]` table, and
    /// no root for the target in `src/bin`.
    Binary,
    /// The root of the integration target named, `tests/<target>.rs` of the one package named.
    Target(&'t str),
    /// The root of a target whose manifest path is the file named, a source directly in `src`
    /// of the one package named that the target's one table names: the target's own root,
    /// with its sibling includes, whose modules resolve under `src`.
    Source(&'t str),
}

/// The declarations a walk follows and the way it reads each file it reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Walk {
    /// A package-root walk follows every declaration of a name. It reads a file leniently: a
    /// carriage return alone ends a line and a leading U+FEFF stays as text. A sibling file
    /// that a root includes is spliced without one leading U+FEFF and with a lone carriage
    /// return as written.
    /// A module's default file and directory take the id's segment as written, `r#` included.
    Roots,
    /// A strict walk follows the module whose name libtest lists as the id's segment, `probe`
    /// for `mod r#probe` and `r#type` for `mod r#type`, and names a module's default file and
    /// directory by the identifier's word without `r#`. It refuses a module declared with no
    /// path attribute for which both
    /// `<name>.rs` and `<name>/mod.rs` stand, as Rust does.
    Listing,
    /// A placed walk follows a module declared at its scope's outer depth alone and reads a
    /// file strictly. It reads for one build: its gate weighs the attributes of each module on
    /// the way and of each scope it reaches, and the walk follows what that build compiles.
    /// A reader that holds no build weighs `cfg(any())` and `cfg(false)` alone. The walk over a
    /// package's roots compares a module's name as written.
    Placed,
}

impl Walk {
    pub(super) fn strict(self) -> bool {
        self != Self::Roots
    }
}

/// The root distinguishes scopes from a package's library and binary even when their text agrees;
/// a scope reached from an integration target's root names `tests`.
#[derive(Debug, PartialEq, Eq)]
pub struct Scope {
    /// The directory name under `crates`, including its original OS bytes.
    pub crate_name: OsString,
    pub root: &'static str,
    pub text: String,
    /// Whether `text` is a file's from its first byte, as a crate's root and a module file are:
    /// false for the body of an inline module alone, which starts behind the module's brace.
    pub opens_file: bool,
    /// The file that holds `text`: a root's or a module's own file, and for the body of an
    /// inline module the file its header stands in.
    pub file: PathBuf,
}

fn packages(top: &Path, crate_name: &OsStr) -> Result<Vec<PathBuf>, PathError> {
    let crates = top.join("crates");
    if !ownership::is_dir(top)? {
        return Ok(Vec::new());
    }
    if crate_name == "*" {
        let entries = match fs::read_dir(&crates) {
            Ok(entries) => entries,
            Err(e) if ownership::ignored(&e) || e.kind() == io::ErrorKind::PermissionDenied => {
                return Ok(vec![]);
            }
            Err(e) => return Err(PathError::new(&crates, e)),
        };
        let entries = match entries.collect::<io::Result<Vec<_>>>() {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(vec![]),
            Err(e) => return Err(PathError::new(&crates, e)),
        };
        select_packages(
            &crates,
            entries.into_iter().map(|entry| {
                let name = entry.file_name();
                // A listed file type can classify an entry even when its joined path is too long
                // for a status lookup. At `PATH_MAX` bytes or more, `select_packages` checks the
                // joined path so the caller receives the lookup error.
                let listed = crates.join(&name).as_os_str().len() < libc::PATH_MAX as usize;
                let directory = entry
                    .file_type()
                    .ok()
                    .filter(|ty| listed && !ty.is_symlink())
                    .map(|ty| ty.is_dir());
                (name, directory)
            }),
        )
    } else if Path::new(crate_name)
        .file_name()
        .is_some_and(|n| n == crate_name)
    {
        match ownership::is_dir(&crates) {
            Ok(true) => select_packages(&crates, [(crate_name.into(), None)]),
            Ok(false) => Ok(vec![]),
            Err(e) if e.error().kind() == io::ErrorKind::PermissionDenied => Ok(vec![]),
            Err(e) => Err(e),
        }
    } else {
        Err(PathError::new(
            &crates,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected one crate directory name",
            ),
        ))
    }
}

pub(super) fn select_packages(
    crates: &Path,
    entries: impl IntoIterator<Item = (OsString, Option<bool>)>,
) -> Result<Vec<PathBuf>, PathError> {
    let mut packages = Vec::new();
    for (name, directory) in entries {
        let package = crates.join(name);
        match directory.map_or_else(|| ownership::is_dir(&package), Ok) {
            Ok(true) => (),
            Ok(false) => continue,
            Err(e) if e.error().kind() == io::ErrorKind::PermissionDenied => break,
            Err(e) => return Err(e),
        }
        match ownership::status(&package.join("src")) {
            Ok(Some(_)) => packages.push(package),
            Ok(None) => (),
            Err(e) if e.error().kind() == io::ErrorKind::PermissionDenied => (),
            Err(e) => return Err(e),
        }
    }
    packages.sort_by_cached_key(|p| Text::from_os(p.as_os_str()));
    Ok(packages)
}

const DEPTH_LIMIT: usize = 128;

/// The most states one walk enqueues, its start among them: the bound of the listing reader's
/// search for a module's witness.
pub(super) const STATE_LIMIT: usize = 1 << 16;

pub(crate) enum Input {
    Body(String, PathBuf, PathBuf),
    /// A root with its sibling includes, the directory its modules resolve under and its
    /// file: a [`Input::Body`] whose declarations inside a sibling's text stand in that
    /// sibling's file, and whose inline modules of its own text have their sibling includes
    /// spliced where the walk selects them.
    Root(Root, PathBuf, PathBuf),
    Override(PathBuf),
    Conventional {
        flat: PathBuf,
        directory: PathBuf,
    },
    Unknown,
}

/// Follows the components before the last `::` in a trusted checkout whose paths stay stable
/// during the call. Each reached declaration contributes its own scope, in root and source order.
/// An unrecognized path override contributes empty text even with components left, also on a
/// block that never closes. A missing declaration or target, an unclosed module or
/// `cfg(any())` contributes no scope.
/// Each scope owns its text; a new lookup reads the tree again.
/// A file of a tools package that includes a module list of that crate's build script is read
/// with the list's declarations in the include's place, as [`spliced`] gives them.
///
/// `*` searches all packages in name order; any other selector names one directory literally
/// under a `crates` directory, and an absent or denied `crates` yields no packages.
/// A denied listing yields no packages, a denied package classification retains the prefix
/// already found, and a denied `src` lookup skips that package.
///
/// # Errors
///
/// Reaching module depth 128 returns `InvalidData` with the file containing that scope; an
/// unrecognized path override reached as component 128 contributes its empty text. A walk that
/// enqueues more than 65,536 states, its start among them, returns `InvalidData` with the file
/// of the scope whose declaration passes the bound; a walk within the bound gives its scopes
/// in the same order and number as before.
/// One root's walk counts the text of each module file it reads, once for each declaration that
/// names the file, and returns `FileTooLarge` with the file whose text takes the count past
/// 8 MiB.
/// If a listed entry's joined path exceeds 4,095 bytes, `module_scopes` returns the status
/// lookup error for that path.
/// A directory `top` requires `*` or one literal name; other selectors yield `InvalidInput`.
/// The lookup treats a name containing a NUL as absent. A missing or non-directory `top`
/// yields no scopes before selector validation. Discovery faults other than the absences
/// and denials above, and faults checking or reading a root or module file, report their path.
/// A lookup that reads such an including file of a tools package returns `InvalidData` with the
/// path of an entry the build script refuses, and the other errors of [`spliced`].
/// A root whose include of a readable sibling file carries an outer attribute, outside every
/// parenthesis and bracket group and every `macro_rules!` definition, returns `InvalidData`
/// with the root's path.
pub fn module_scopes(top: &Path, test: &str, crate_name: &OsStr) -> Result<Vec<Scope>, PathError> {
    scopes_with(top, test, crate_name, &mut Declared::default())
}

pub(super) fn scopes_with(
    top: &Path,
    test: &str,
    crate_name: &OsStr,
    declared: &mut Declared,
) -> Result<Vec<Scope>, PathError> {
    let mut names: Vec<_> = test.split("::").collect();
    names.pop();
    let mut scopes = Vec::new();
    for package in packages(top, crate_name)? {
        let source = package.join("src");
        for (root, body) in crate_roots(&package)? {
            let first = Input::Body(body, source.clone(), source.join(root));
            for (text, opens_file, file) in marked(first, &names, declared, &mut |_| {})? {
                scopes.push(Scope {
                    crate_name: package
                        .file_name()
                        .expect("a package has a directory name")
                        .into(),
                    root,
                    text,
                    opens_file,
                    file,
                });
            }
        }
    }
    Ok(scopes)
}

/// The scopes `test`'s module path reaches from one root of the one package `crate_name`. For
/// [`Start::Library`] that root is the package's `lib.rs`, and for
/// [`Start::Binary`] its `main.rs`, with no fallback from one to the other; the root's modules resolve under `src` and its scopes name
/// that root. For [`Start::Target`] it is the file
/// `tests/<target>.rs`, whose modules resolve under `tests` and whose scopes name `tests` as their
/// root; the package needs no `src` entry. For [`Start::Source`] it is the file of that name
/// directly in `src`, read with its sibling includes as a crate's root is, whose modules
/// resolve under `src` and whose scopes name `src` as their root. [`Start::Roots`] gives the scopes of [`scopes_with`].
/// A `top`, a `crates` directory, a package or a root that is absent, and a `crates` directory or
/// a package that is denied, give no scope. A walk from one root follows a module declared at
/// its scope's outer depth alone, and reads each source as a placed test's. It reads for the
/// one build `gate` answers for: it follows a declaration, and keeps a scope, whose attributes
/// that build compiles, each weighed ahead of the read below it, so the scopes it gives are
/// the ones that one build holds from the root down.
///
/// # Errors
///
/// `InvalidInput`, ahead of any read, for a start at one root beside a
/// `crate_name` that is `*`, that holds a NUL or that is no one name of a directory entry, and for
/// a target that holds a NUL or is no such name: a lookup from one root reads one literal package.
/// `InvalidData` with the file's path for a root, a sibling file the root includes or a module
/// file that holds a carriage return with no line feed behind it, with the flat file's path
/// for a module declared with no path attribute whose flat file and `mod.rs` both stand, and
/// with the file of the scope for a declaration or a scope whose attributes `gate` has no
/// meaning for: the sibling file for a declaration inside the text of a sibling that the
/// root includes, and not the root; the
/// walk over a package's roots takes the flat file there. `InvalidData` with the file's path
/// for a root or a module file whose interpreter line opens a comment or a literal that ends
/// below it, for a root and for a module file that resolve outside the
/// checkout at `top` ([`in_checkout`]), and, with the file that holds the declarations, for
/// a module on the way that the build of `gate` declares twice. The root is read by its
/// path first, so a fault of the root's own read or of a sibling it includes comes ahead of
/// the refusal of a root outside the checkout. `FileTooLarge` with the
/// file of a scope text whose read for its declarations, or whose index of a name's
/// declarations, takes the holder of `declared` past
/// its ceiling. Otherwise the errors of
/// [`module_scopes`].
pub(super) fn scopes_from(
    top: &Path,
    test: &str,
    crate_name: &OsStr,
    start: Start<'_>,
    declared: &mut Declared,
    gate: &mut Gate<'_>,
) -> Result<Vec<Scope>, PathError> {
    let target = match start {
        Start::Roots => return scopes_with(top, test, crate_name, declared),
        Start::Library | Start::Binary => None,
        Start::Target(target) | Start::Source(target) => Some(target),
    };
    let named = |name: &OsStr| {
        Path::new(name).file_name().is_some_and(|n| n == name)
            && !name.as_encoded_bytes().contains(&0)
    };
    if crate_name == "*" || !named(crate_name) || !target.is_none_or(|t| named(OsStr::new(t))) {
        return Err(PathError::new(
            &top.join("crates"),
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected one crate directory name and one target name",
            ),
        ));
    }
    let Some(package) = named_package(top, crate_name)? else {
        return Ok(Vec::new());
    };
    let (root, mut first, directory, source) = match (start, target) {
        (Start::Source(file), _) => {
            let Some(body) = source_root(&package, file)? else {
                return Ok(Vec::new());
            };
            let source = package.join("src");
            ("src", body, source.clone(), source.join(file))
        }
        (_, Some(target)) => {
            let Some((source, body)) = target_root(&package, target)? else {
                return Ok(Vec::new());
            };
            ("tests", Root::plain(body), package.join("tests"), source)
        }
        (_, None) => {
            let Some((root, body)) = placed_root(&package, start == Start::Binary)? else {
                return Ok(Vec::new());
            };
            let source = package.join("src");
            (root, body, source.clone(), source.join(root))
        }
    };
    // The root is held to the checkout, and the walk holds each module file it opens on
    // the way to it.
    in_checkout(&source, top)?;
    first.within = Some(top.to_owned());
    let first = Input::Root(first, directory, source);
    let mut names: Vec<_> = test.split("::").collect();
    names.pop();
    let (texts, _) = walked(
        first,
        &names,
        declared,
        Walk::Placed,
        &mut |_| {},
        Some(gate),
    )?;
    let scope = |(text, opens_file, file): Reached| Scope {
        crate_name: crate_name.to_owned(),
        root,
        text,
        opens_file,
        file,
    };
    Ok(texts.into_iter().map(scope).collect())
}

/// The directory of the package `crate_name` names under `top/crates`, or `None` where `top`,
/// `crates` or the package is absent or no directory, or where `crates` or the package is denied.
/// `named_package` returns `Ok(None)` when the process lacks search permission on the package
/// directory.
fn named_package(top: &Path, crate_name: &OsStr) -> Result<Option<PathBuf>, PathError> {
    let crates = top.join("crates");
    let package = crates.join(crate_name);
    let denied = |e: &PathError| e.error().kind() == io::ErrorKind::PermissionDenied;
    for directory in [top, &crates, &package] {
        match ownership::is_dir(directory) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(e) if directory != top && denied(&e) => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    // The status of `<package>/.` needs search permission on the package.
    match ownership::status(&package.join(".")) {
        Err(e) if denied(&e) => Ok(None),
        Err(e) => Err(e),
        Ok(_) => Ok(Some(package)),
    }
}

fn child_path(base: &Path, child: &str) -> PathBuf {
    let child = pure(child);
    if child == "." {
        base.to_owned()
    } else {
        base.join(child)
    }
}

/// One declaration in a form that holds for every directory its scope text is read under.
enum Child {
    Unknown,
    Unowned,
    File(Option<String>),
    Inline(String, Option<String>),
}

impl Child {
    /// The bytes of source that this declaration holds as copies: an inline module's body
    /// and the path of a `path` attribute.
    fn copied(&self) -> usize {
        match self {
            Self::Unknown | Self::Unowned => 0,
            Self::File(path) => path.as_ref().map_or(0, String::len),
            Self::Inline(body, path) => body.len() + path.as_ref().map_or(0, String::len),
        }
    }
}

/// What a walk asks of the build it reads for: whether that build compiles what stands below
/// the attributes it is handed, the run a declaration's header owns or the inner attributes at
/// a scope's head, as the source writes them. `None` says that the attributes hold a condition
/// the caller has no meaning for, which is no answer of `true`.
pub type Gate<'g> = dyn FnMut(&str) -> Option<bool> + 'g;

/// The gate of a reader that holds no build: `cfg(any())` and `cfg(false)` hold in none, and
/// every other attribute is read as one some build satisfies. A run that names `cfg` and
/// holds U+200E or U+200F in its masked code has no answer.
pub(super) fn constant_gate(attributes: &str) -> Option<bool> {
    if !attributes.contains("cfg") {
        return Some(true);
    }
    let masked = crate::rust_text::code(attributes);
    // The lexer reads U+200E and U+200F as white space, and the pattern of a `cfg` does not:
    // one between the tokens of a `cfg` hides it, so such a run has no answer.
    if masked.contains(['\u{200e}', '\u{200f}']) {
        return None;
    }
    Some(!disabled(&masked))
}

/// The refusal of a declaration or a scope in the file at `source` whose `attributes` the
/// walk's gate has no meaning for.
fn unweighed(source: &Path, attributes: &str) -> PathError {
    let shown: Vec<&str> = attributes.split_whitespace().collect();
    let words = format!(
        "an attribute on the way to the test holds a condition the reader cannot weigh: {}",
        shown.join(" ")
    );
    PathError::new(source, io::Error::new(io::ErrorKind::InvalidData, words))
}

fn unread(source: &Path, words: String) -> PathError {
    PathError::new(source, io::Error::new(io::ErrorKind::InvalidData, words))
}

pub(super) fn interpreter_runs_on(text: &str) -> bool {
    if !interpreted(text) {
        return false;
    }
    let line = shebang_end(text);
    let mut ahead = lexemes(text).into_iter();
    ahead.any(|(_, start, end)| start < line && line < end)
}

pub(super) fn run_on(source: &Path) -> PathError {
    let words = "the file's interpreter line opens a comment or a literal that ends below it, \
                 and the compiler reads the file without that line";
    unread(source, words.to_owned())
}

fn names_path(inner: &str) -> bool {
    if !inner.contains("path") {
        return false;
    }
    let masked = crate::rust_text::code(inner);
    let mut named = masked.match_indices("path");
    named.any(|(at, _)| word_edges(&masked, at, at + 4))
}

fn absent(source: &Path, files: &[&Path]) -> PathError {
    let named: Vec<String> = files
        .iter()
        .map(|file| file.display().to_string())
        .collect();
    let words = format!(
        "a module on the way to the test is declared with no file at {}",
        named.join(" or ")
    );
    unread(source, words)
}

/// Each declaration of one name in one scope text as one walk reads it, with the run of
/// attributes its header owns and the offset its header starts at.
type Children = Rc<[(String, usize, Child)]>;

struct Scanned {
    scan: Scan,
    names: HashMap<Walk, HashMap<String, Children>>,
}

/// The declarations of each name in each scope text, read once: a text's masked code and inline
/// modules on its first lookup, and a name's declarations in it on that name's first lookup by
/// each [`Walk`]. The text, name, and walk determine the declarations, so callers can reuse one
/// `Declared` across walks.
///
/// The holder's retained source is counted here. A text is kept as its key and beside its
/// mask, so each text read for its declarations is charged twice its length; the index of a
/// name's declarations is charged the runs of attributes, the inline bodies and the paths it
/// copies; and a reader
/// charges the scopes it keeps as texts and masks ([`Declared::charged`]). A holder made by
/// [`Declared::bounded`] refuses the charge that passes its ceiling; every other holder
/// counts and is not bound.
#[derive(Default)]
pub(crate) struct Declared {
    texts: HashMap<String, Scanned>,
    /// The bytes of source the holder retains over its walks: texts, masks and what the
    /// index of a name's declarations copies.
    held: u64,
    /// The most bytes the holder retains, for a holder that is bound.
    ceiling: Option<u64>,
}

impl Declared {
    /// The declarations of a reader that retains at most `ceiling` bytes of source over its
    /// walks and builds.
    pub(super) fn bounded(ceiling: u64) -> Self {
        Self {
            ceiling: Some(ceiling),
            ..Self::default()
        }
    }

    /// Charges the holder `bytes` of retained source for a scope of the file at `file`.
    ///
    /// # Errors
    ///
    /// `FileTooLarge` with `file` where the charge takes a bound holder past its ceiling;
    /// the bytes are then not counted.
    fn charge(&mut self, bytes: usize, file: &Path) -> Result<(), PathError> {
        let held = self.held.saturating_add(bytes as u64);
        if let Some(ceiling) = self.ceiling.filter(|ceiling| held > *ceiling) {
            let words = format!(
                "the reader retains more than {ceiling} bytes of prepared source over its \
                 lookups"
            );
            return Err(too_large(file, words));
        }
        self.held = held;
        Ok(())
    }

    /// Charges the holder for each of `scopes` that it keeps, a scope's bytes of text and of
    /// mask with the file that holds it, in order.
    ///
    /// # Errors
    ///
    /// The error of [`Self::charge`] for the first scope that passes the ceiling; no scope
    /// of the call is then counted.
    pub(super) fn charged<'p>(
        &mut self,
        scopes: impl IntoIterator<Item = (usize, &'p Path)>,
    ) -> Result<(), PathError> {
        let before = self.held;
        for (bytes, file) in scopes {
            if let Err(over) = self.charge(bytes, file) {
                self.held = before;
                return Err(over);
            }
        }
        Ok(())
    }

    /// The scan of `body`, a scope text of the file at `file`, read on the text's first
    /// lookup and charged then.
    fn scanned(&mut self, body: &str, file: &Path) -> Result<&mut Scanned, PathError> {
        if !self.texts.contains_key(body) {
            self.charge(2 * body.len(), file)?;
            let scanned = Scanned {
                scan: Scan::new(body),
                names: HashMap::new(),
            };
            self.texts.insert(body.to_owned(), scanned);
        }
        let scanned = self.texts.get_mut(body);
        Ok(scanned.expect("the text was just inserted"))
    }

    /// The inner attributes at the head of the scope text `body`, as the source writes them,
    /// which a walk's gate weighs for the scope itself: empty for a text that opens with none.
    /// The head is read on the text's masked code, token by token: blanks and comments may
    /// stand between `#`, `!` and the bracket, so no search of the text for `#!` stands in
    /// for it. A text whose first tokens are not `#` and `!` ([`opens_inner`]) holds no inner
    /// attribute at its head and is not masked for one: the check reads the head's blanks
    /// and comments alone, where masking reads the whole text.
    ///
    /// # Errors
    ///
    /// The error of [`Self::charge`] with `file`, the file of `body`.
    fn inner(&mut self, body: &str, file: &Path) -> Result<String, PathError> {
        if !opens_inner(body) {
            return Ok(String::new());
        }
        Ok(self.scanned(body, file)?.scan.inner(body).to_owned())
    }

    /// Each declaration of `name` in `body` as `walk` reads it, with the run of attributes its
    /// header owns. The index of the name is charged what it copies, once, where it is made.
    ///
    /// # Errors
    ///
    /// The error of [`Self::charge`] with `file`, the file of `body`, for the text's scan
    /// and for the index of the name, which is then not kept.
    fn children(
        &mut self,
        body: &str,
        name: &str,
        walk: Walk,
        file: &Path,
    ) -> Result<Children, PathError> {
        let scanned = self.scanned(body, file)?;
        let known = scanned.names.get(&walk).and_then(|names| names.get(name));
        if let Some(children) = known {
            return Ok(Rc::clone(children));
        }
        let children: Children = declarations(body, &scanned.scan, name, walk)
            .into_iter()
            .map(|(run, at, declaration)| {
                let child = match declaration {
                    Declaration::Unknown => Child::Unknown,
                    Declaration::Unowned => Child::Unowned,
                    Declaration::File(path) => Child::File(path.map(str::to_owned)),
                    Declaration::Inline(text, path) => {
                        Child::Inline(text.to_owned(), path.map(str::to_owned))
                    }
                };
                (run.to_owned(), at, child)
            })
            .collect();
        // The index keeps a copy of each run of attributes, each inline body and each path,
        // also of a declaration that the walk's gate then leaves out.
        let copied = children
            .iter()
            .map(|(run, _, child)| run.len() + child.copied());
        self.charge(copied.sum(), file)?;
        let scanned = self.texts.get_mut(body);
        let scanned = scanned.expect("the text was scanned above");
        let names = scanned.names.entry(walk).or_default();
        names.insert(name.to_owned(), Rc::clone(&children));
        Ok(children)
    }
}

/// `total` tracks bytes beyond the walk's root text: module file bytes, inline module bytes and
/// net growth from inline module splices.
///
/// # Errors
///
/// `counted` returns `FileTooLarge` with `path` when `total` exceeds [`LIMIT`].
fn counted(total: &mut u64, bytes: usize, path: &Path) -> Result<(), PathError> {
    *total = total.saturating_add(bytes as u64);
    if *total <= LIMIT {
        return Ok(());
    }
    let words = format!(
        "the walk's module files, inline modules and splices hold more than {LIMIT} bytes in all"
    );
    Err(too_large(path, words))
}

/// The scope texts the module path `names` reaches from `first` over a package's roots, with
/// no step observed: the walk's own cases.
#[cfg(test)]
pub(super) fn walk(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
) -> Result<Vec<String>, PathError> {
    walk_with(first, names, declared, &mut |_| {})
}

/// # Errors
///
/// The errors of [`gated_listing_walk`] but the gate's.
#[cfg(test)]
pub(super) fn listing_walk(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
) -> Result<Vec<String>, PathError> {
    let gate: &mut Gate<'_> = &mut |_| Some(true);
    let walked = walked(
        first,
        names,
        declared,
        Walk::Listing,
        &mut |_| {},
        Some(gate),
    );
    walked.map(|(found, _)| found.into_iter().map(|(text, ..)| text).collect())
}

/// The scope texts the module path `names` reaches from `first` by [`Walk::Listing`] in one
/// build, each with the file that holds it: the walk hands `gate` the run of attributes each
/// declaration's header owns, ahead of opening the declaration's file, and the inner
/// attributes at each scope's head, ahead of the scope's splice and of an inline module's
/// count, and follows only the scopes the build compiles. A scope's file is the module's
/// own file, and for an inline module the file its header stands in.
///
/// # Errors
///
/// `gated_listing_walk` returns `InvalidData` with the module file's path and line for a
/// carriage return at the end of the file or directly before a byte other than a line feed,
/// and with the flat file's path for a module declared with no path attribute whose flat file
/// and `mod.rs` both stand. At module depth 128, and for a walk that enqueues more than 65,536
/// states, it returns `InvalidData` with the scope's file path, and with the file of the
/// declaring scope for a declaration whose attributes `gate` has no meaning for and for a
/// module on the way that the build of `gate` declares twice. It returns `InvalidData` with
/// the file's path for a file whose interpreter line opens a comment or a literal that ends
/// below it and, below a root that holds its checkout's top, for a module file that
/// resolves outside that checkout. A fault
/// checking or reading a module file reports its path. The count of [`counted`] covers this
/// walk's module files, its inline modules and its splices into inline modules.
pub(crate) fn gated_listing_walk(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
    gate: &mut Gate<'_>,
) -> Result<(Vec<(String, PathBuf)>, usize), PathError> {
    let walked = walked(
        first,
        names,
        declared,
        Walk::Listing,
        &mut |_| {},
        Some(gate),
    );
    walked.map(|(found, rejected)| {
        let scopes = found.into_iter().map(|(text, _, file)| (text, file));
        (scopes.collect(), rejected)
    })
}

/// One scope text a walk reaches: the text, the mark of [`Scope::opens_file`] and the file
/// that holds the text.
type Reached = (String, bool, PathBuf);

/// The file a walk reads a module from: `file`, the regular file it opened at `target`, or,
/// for a strict walk that holds its checkout's top as `within`, the file that
/// [`in_checkout`] holds to that top, opened once `file` is closed.
///
/// # Errors
///
/// The error of [`in_checkout`] for a module file that resolves outside the checkout: one
/// that a `#[path]` attribute names, and one at its default place that is a link.
fn module_file(file: File, target: &Path, within: Option<&Path>) -> Result<File, PathError> {
    let Some(top) = within else {
        return Ok(file);
    };
    // The check opens the file itself, so the first descriptor is closed ahead of it.
    drop(file);
    in_checkout(target, top)
}

/// Counts one more declaration of one module that a walk's build holds, at the place `twin`
/// of `compiled`: a declaration the walk selects, and one that the gate passed and whose
/// file is absent. One build holds one module of a name.
///
/// # Errors
///
/// `InvalidData` for the second declaration of a module `on_the_way` to the test in a
/// strict walk's build, by the module's name, with the file that holds its declarations.
fn compiled_once(
    compiled: &mut [usize],
    twin: usize,
    on_the_way: Option<(&str, &Path)>,
) -> Result<(), PathError> {
    compiled[twin] += 1;
    let Some((name, file)) = on_the_way.filter(|_| compiled[twin] > 1) else {
        return Ok(());
    };
    let words = format!(
        "the module {name} on the way to the test is declared more than once in the build \
         the reader reads for, and one build holds one module of a name"
    );
    Err(unread(file, words))
}

/// `walk_with` reads each selected module through the descriptor that `open_source_with` returns.
#[cfg(test)]
pub(super) fn walk_with(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
    step: &mut dyn FnMut(&Path),
) -> Result<Vec<String>, PathError> {
    let found = marked(first, names, declared, step)?;
    Ok(found.into_iter().map(|(text, ..)| text).collect())
}

/// `marked` gives each text of [`walk_with`] with the mark of [`Scope::opens_file`] and the
/// file of [`Scope::file`].
fn marked(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
    step: &mut dyn FnMut(&Path),
) -> Result<Vec<Reached>, PathError> {
    Ok(walked(first, names, declared, Walk::Roots, step, None)?.0)
}

/// `walked` follows `names` from `first` and gives each text it reaches with the mark of
/// [`Scope::opens_file`] and the file that holds it. With a `gate`, the walk reads for one
/// build: it hands
/// the gate the run of attributes each declaration's header owns and follows the declaration
/// only where the gate answers that the build compiles it, ahead of opening the declaration's
/// file, so one build selects each edge of the route. A strict walk hands the gate the inner
/// attributes at each scope's head as well, ahead of the scope's splice and of an inline
/// module's count.
/// An answer of `None` refuses the walk. Below a
/// [`Input::Root`], the walk splices the sibling includes of an inline module of the root's
/// own text once those gates have selected the module, and no sooner: the sibling of a
/// module the build leaves out, or that the id's way does not enter, is not opened.
///
/// Module file bytes, selected inline module bytes, and splice growth share one [`LIMIT`] byte
/// budget ([`counted`]).
fn walked(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
    walk: Walk,
    step: &mut dyn FnMut(&Path),
    mut gate: Option<&mut Gate<'_>>,
) -> Result<(Vec<Reached>, usize), PathError> {
    let mut opened = |path: &Path| open_source_with(path, || step(path));
    let (path, total) = (names, names.len());
    let listing = walk == Walk::Listing;
    let building = gate.is_some() && walk.strict();
    let read = if listing { Walk::Placed } else { walk };
    // A state holds whether its text is the root's own: the root, or an inline module of the
    // root's own text, whose sibling includes the walk splices where it selects the module.
    // Behind that it holds the mark of its text: whether the text opens a file. Its last
    // part is the place of the count of the declarations of its module that the walk's
    // build compiles, which the declarations of one name in one scope share.
    let mut pending = vec![(first, names, false, true, None::<PathBuf>, 0)];
    let mut siblings = None;
    // The checkout's top, to which a strict walk holds each module file it opens.
    let mut within = None;
    // How many declarations of one module the walk's build compiles, by the place a state
    // holds: one build holds one module of a name.
    let mut compiled = vec![0_usize];
    // Each state is charged where it is enqueued, the start among them, ahead of the copy of an
    // inline module's text: a parsed text is kept once, and a route to it is read once a state.
    let mut charged = 1_usize;
    let mut found = Vec::new();
    let mut rejected = 0_usize;
    let mut beyond = 0;
    while let Some((input, names, own, opens_file, declaring, twin)) = pending.pop() {
        let mut inserted = Vec::new();
        let mut rooted = own;
        // This state's module, with the file that holds its declaration, where the module
        // stands on the way to the test in the build of a strict walk.
        let on_the_way = match &declaring {
            Some(file) if building && !names.is_empty() => {
                Some((path[total - names.len() - 1], file.as_path()))
            }
            _ => None,
        };
        let (mut body, directory, attr_dir, source) = match input {
            Input::Unknown => {
                found.push((String::new(), opens_file, declaring.unwrap_or_default()));
                continue;
            }
            Input::Body(text, dir, source) => (text, dir.clone(), dir, source),
            Input::Root(root, dir, source) => {
                inserted = root.inserted;
                siblings = root.siblings;
                within = root.within.filter(|_| walk.strict());
                rooted = siblings.is_some();
                (root.text, dir.clone(), dir, source)
            }
            Input::Override(target) => {
                let Some(file) = opened(&target)? else {
                    if listing {
                        let source = declaring.as_deref().unwrap_or(target.as_path());
                        return Err(absent(source, &[&target]));
                    }
                    // The gate passed the declaration, so the build holds it with no file.
                    compiled_once(&mut compiled, twin, on_the_way)?;
                    continue;
                };
                let file = module_file(file, &target, within.as_deref())?;
                let text = spliced_text(file, &target, walk)?;
                let base = target.parent().expect("a file has a parent").to_owned();
                (text, base.clone(), base, target)
            }
            Input::Conventional { flat, directory } => {
                let nested = directory.join("mod.rs");
                let flat_file = opened(&flat)?;
                // A fault on either candidate takes precedence over the flat file's text.
                let nested_file = opened(&nested)?;
                let (file, target) = match (flat_file, nested_file) {
                    // Rust refuses a module that both files stand for, so neither proves a test.
                    (Some(_), Some(_)) if walk.strict() => {
                        let words = format!(
                            "a module with no path attribute has this file and {}, and Rust \
                             refuses a module that both stand for",
                            nested.display()
                        );
                        let error = io::Error::new(io::ErrorKind::InvalidData, words);
                        return Err(PathError::new(&flat, error));
                    }
                    (Some(file), _) => (file, flat),
                    (None, Some(file)) => (file, nested),
                    (None, None) if listing => {
                        let source = declaring.as_deref().unwrap_or(flat.as_path());
                        return Err(absent(source, &[&flat, &nested]));
                    }
                    (None, None) => {
                        compiled_once(&mut compiled, twin, on_the_way)?;
                        continue;
                    }
                };
                let file = module_file(file, &target, within.as_deref())?;
                let text = spliced_text(file, &target, walk)?;
                let base = target.parent().expect("a file has a parent").to_owned();
                (text, directory, base, target)
            }
        };
        if total - names.len() >= DEPTH_LIMIT {
            return Err(PathError::new(
                &source,
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("module path reaches the depth limit of {DEPTH_LIMIT}"),
                ),
            ));
        }
        if walk.strict() && opens_file && interpreter_runs_on(&body) {
            return Err(run_on(&source));
        }
        if listing && names.is_empty() && body.contains("/*") {
            let unclosed = |item: &(Lexeme, usize, usize)| item.0 == Lexeme::Unclosed;
            if lexemes(&body).iter().any(unclosed) {
                if declaring.is_some() {
                    counted(&mut beyond, body.len(), &source)?;
                }
                found.push((body, opens_file, source));
                continue;
            }
        }
        if walk.strict()
            && let Some(gate) = &mut gate
        {
            let inner = declared.inner(&body, &source)?;
            match if inner.is_empty() {
                Some(true)
            } else {
                gate(&inner)
            } {
                Some(true) => {}
                Some(false) => {
                    rejected += usize::from(listing && names.is_empty());
                    continue;
                }
                None => return Err(unweighed(&source, &inner)),
            }
            if !names.is_empty() && names_path(&inner) {
                let shown: Vec<&str> = inner.split_whitespace().collect();
                let words = format!(
                    "a module on the way to the test opens with an inner path attribute, \
                     which the reader does not read: {}",
                    shown.join(" ")
                );
                return Err(unread(&source, words));
            }
        }
        // Gate selection precedes byte accounting for both file and inline modules on this path.
        if declaring.is_some() {
            counted(&mut beyond, body.len(), &source)?;
        }
        // The build compiles this declaration. A second one of a module on the way is refused:
        // no declaration answers for the pair. Two declarations of the last module are two
        // scopes, which the reader of the scopes refuses.
        compiled_once(&mut compiled, twin, on_the_way)?;
        // The module is selected: its gates are weighed, so its sibling includes are read.
        if own
            && let Some(siblings) = &mut siblings
            && let Some(spliced) = siblings.module_spliced(&body, &mut |_| {})?
        {
            // Each splice copies the sibling's text, so each counts its growth.
            let added = spliced.len().saturating_sub(body.len());
            counted(&mut beyond, added, &source)?;
            body = spliced;
        }
        let Some((&name, rest)) = names.split_first() else {
            found.push((body, opens_file, source));
            continue;
        };
        // Rust names a module's default file and directory by its identifier without `r#`.
        let place = if walk.strict() { word_of(name) } else { name };
        // Reading each queued file on pop puts its descendants ahead of the next sibling's fault.
        let children = declared.children(&body, name, read, &source)?;
        compiled.push(0);
        for (run, at, decl) in children.iter().rev() {
            // A declaration inside a sibling's text stands in that sibling's file.
            let sibling = Root::sibling(&inserted, *at);
            let file = sibling.unwrap_or(&source);
            if let Some(gate) = &mut gate
                && !run.is_empty()
            {
                match gate(run) {
                    Some(true) => {}
                    Some(false) => continue,
                    None => return Err(unweighed(file, run)),
                }
            }
            charged += 1;
            if charged > STATE_LIMIT {
                let words = format!("the walk reaches more than {STATE_LIMIT} module scopes");
                let error = io::Error::new(io::ErrorKind::InvalidData, words);
                return Err(PathError::new(file, error));
            }
            let mut inline = false;
            let child = match decl {
                Child::Unowned if listing => {
                    let words = format!(
                        "the module {name} on the way to the test is declared behind an \
                         attribute outside the run its header owns or behind a qualifier, \
                         where no item may start, a form the reader does not read"
                    );
                    return Err(unread(file, words));
                }
                Child::Unknown if listing => {
                    let shown: Vec<&str> = run.split_whitespace().collect();
                    let words = format!(
                        "the module {name} on the way to the test is declared with a path \
                         attribute the reader does not read: {}",
                        shown.join(" ")
                    );
                    return Err(unread(file, words));
                }
                Child::Unknown | Child::Unowned => Input::Unknown,
                Child::Inline(text, path) => {
                    let dir = path.as_deref().map_or_else(
                        || child_path(&directory, place),
                        |p| child_path(&attr_dir, p),
                    );
                    inline = true;
                    Input::Body(text.clone(), dir, file.to_owned())
                }
                Child::File(Some(p)) => Input::Override(child_path(&attr_dir, p)),
                Child::File(None) => Input::Conventional {
                    flat: child_path(&directory, &format!("{place}.rs")),
                    directory: child_path(&directory, place),
                },
            };
            // An inline module of the root's own text is the root's own text below it; one
            // inside a sibling's text is the sibling's, and its includes stay as written.
            pending.push((
                child,
                rest,
                rooted && inline && sibling.is_none(),
                !matches!(decl, Child::Inline(..)),
                Some(file.to_owned()),
                compiled.len() - 1,
            ));
        }
    }
    Ok((found, rejected))
}
