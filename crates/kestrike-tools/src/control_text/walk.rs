//! A lookup follows every direct declaration, so one test id can reach the same file twice.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::classes::word_edges;
use crate::ownership::{self, PathError};
use crate::paths::pure;
use crate::rust_text::{Lexeme, lexemes};

use super::cfg::word_of;
#[cfg(test)]
use super::declarations::disabled;
use super::declarations::{Declaration, Scan, declarations, opens_inner};
#[cfg(doc)]
use super::generated::spliced;
use super::generated::{spliced_for, too_large};
#[cfg(doc)]
use super::roots::lexed;
use super::roots::{
    LIMIT, Root, in_checkout, open_source_with, placed_root, root_in_checkout, source_root,
    source_text, target_root,
};

/// Where a lookup starts in the package it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Start<'t> {
    /// The library root of the one package named, `lib.rs`: the root of its library target and
    /// of a target whose manifest path is that file. A package with no `lib.rs` gives no scope.
    Library,
    /// The binary root of the one package named, `main.rs`: the root of a target whose manifest
    /// path is that file, and of the plain binary that Cargo infers at that file. The receipt
    /// verifier takes that binary for a library's name where `plain_binary` of
    /// `verify_receipts/rooting.rs` gives it. The conditions here are that helper's checks,
    /// which stand behind the selection of a target, the library's name in a package with no
    /// regular `src/lib.rs`: no `[lib]` table, a regular `src/main.rs`, the discovery of
    /// binaries on, no `[[bin]]` table, and no root for the target in `src/bin`.
    Binary,
    /// The root of the integration target named, `tests/<target>.rs` of the one package named.
    Target(&'t str),
    /// The root of a target whose manifest path is the file named, a file directly in `src` of
    /// the one package named: the target's own root, with its sibling includes, whose modules
    /// resolve under `src`.
    Source(&'t str),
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
    /// A declaration by a header that the reader of a line's start does not take: the
    /// build holds it, and the walk reads no scope from it.
    Unseen,
}

/// The text of each scope that `test`'s module path, its components before the last `::`, reaches
/// from one root of the one package `crate_name`, in source order, with the file that holds it.
/// For
/// [`Start::Library`] that root is the package's `lib.rs`, and for
/// [`Start::Binary`] its `main.rs`, with no fallback from one to the other; the root's modules
/// resolve under `src`. For [`Start::Target`] it is the file
/// `tests/<target>.rs`, whose modules resolve under `tests`; the package needs no `src` entry. For
/// [`Start::Source`] it is the file of that name directly in `src`, read with its sibling includes
/// as a crate's root is, whose modules resolve under `src`.
/// The checkout is a trusted one, whose paths stay stable during the call.
///
/// A `top`, a `crates` directory, a package or a root that is absent, and a `crates` directory or
/// a package that is denied, give no scope, and neither does a missing declaration or module file
/// or an unclosed module. A path override in a form the reader does not read, and a declaration
/// where no item may start, give `None` in the place of a text, also with components left: the build
/// can hold the test there. The walk follows a module declared at
/// its scope's outer depth alone. It reads for the
/// one build `gate` answers for: it follows a declaration, and keeps a scope, whose attributes
/// that build compiles, each weighed ahead of the read below it, so the scopes it gives are
/// the ones that one build holds from the root down.
/// A file of a tools package that includes a module list of that crate's build script is read
/// with the list's declarations in the include's place, as [`spliced`] gives them.
///
/// # Errors
///
/// `InvalidInput`, ahead of any read, for a
/// `crate_name` that is `*`, that holds a NUL or that is no one name of a directory entry, and for
/// a target that holds a NUL or is no such name: a lookup reads one literal package.
/// `InvalidData` with the file's path for a root, a sibling file the root includes or a module
/// file that holds a carriage return with no line feed behind it or that [`lexed`] refuses,
/// with the flat file's path
/// for a module declared with no path attribute whose flat file and `mod.rs` both stand, and
/// with the file of the scope for a declaration or a scope whose attributes `gate` has no
/// meaning for: the sibling file for a declaration inside the text of a sibling that the
/// root includes, and not the root. `InvalidData` with the file's path for a root and for a
/// module file that resolve outside the checkout at `top` ([`in_checkout`]), and, with the
/// file that holds the declarations, for a module on the way that the build of `gate`
/// declares twice and for the last module beside a declaration of it that gives no scope
/// ([`compiled_once`]). The root is read by its path first, so a fault of the root's own read or
/// of a sibling it includes comes ahead of the refusal of a root outside the checkout, and
/// the holder of `declared` asks for a root and for a module file that its checkout holds
/// once ([`Declared::held_once`]): its sources stand still while it lives.
/// `FileTooLarge` with the file of a scope text whose read for its declarations, or whose
/// index of a name's declarations, takes the holder of `declared` past its ceiling. The
/// errors of [`placed_root`] and of [`spliced`] for the
/// includes of a root and of a tools package.
///
/// Reaching module depth 128 returns `InvalidData` with the file containing that scope; an
/// unread path override reached as component 128 contributes its `None`. A walk that
/// enqueues more than 65,536 states, its start among them, returns `InvalidData` with the file
/// of the scope whose declaration passes the bound.
/// The walk counts the text of each module file it reads, once for each declaration that
/// names the file, and returns `FileTooLarge` with the file whose text takes the count past
/// 8 MiB. Every other fault checking or reading a directory, a root or a module file reports its
/// path.
pub(super) fn scopes_from(
    top: &Path,
    test: &str,
    crate_name: &OsStr,
    start: Start<'_>,
    declared: &mut Declared,
    gate: &mut Gate<'_>,
) -> Result<Reached, PathError> {
    let target = match start {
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
    let (mut first, directory, source) = match (start, target) {
        (Start::Source(file), _) => {
            let Some(body) = source_root(&package, file)? else {
                return Ok(Vec::new());
            };
            let source = package.join("src");
            (body, source.clone(), source.join(file))
        }
        (_, Some(target)) => {
            let Some((source, body)) = target_root(&package, target)? else {
                return Ok(Vec::new());
            };
            (Root::plain(body), package.join("tests"), source)
        }
        (_, None) => {
            let Some((root, body)) = placed_root(&package, start == Start::Binary)? else {
                return Ok(Vec::new());
            };
            let source = package.join("src");
            (body, source.clone(), source.join(root))
        }
    };
    // The root is held to the checkout, and the walk holds each module file it opens on
    // the way to it.
    declared.held_once(&source, || root_in_checkout(&source, top))?;
    first.within = Some(top.to_owned());
    let first = Input::Root(first, directory, source);
    let mut names: Vec<_> = test.split("::").collect();
    names.pop();
    let (found, _) = walked(first, &names, declared, false, &mut |_| {}, gate)?;
    Ok(found)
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
    Unseen,
    File(Option<String>),
    Inline(String, Option<String>),
}

impl Child {
    /// The bytes of source that this declaration holds as copies: an inline module's body
    /// and the path of a `path` attribute.
    fn copied(&self) -> usize {
        match self {
            Self::Unknown | Self::Unowned | Self::Unseen => 0,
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
#[cfg(test)]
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
/// attributes its header owns and the offset of its header's keyword.
type Children = Rc<[(String, usize, Child)]>;

struct Scanned {
    scan: Scan,
    names: HashMap<String, Children>,
}

/// The declarations of each name in each scope text, read once: a text's masked code on its first
/// lookup, and a name's declarations in it on that name's first lookup. The text and the name
/// determine the declarations, so callers can reuse one `Declared` across walks.
///
/// The holder's retained source is counted here. A text is kept as its key and beside its
/// mask, so each text read for its declarations is charged twice its length; the index of a
/// name's declarations is charged the runs of attributes, the inline bodies and the paths it
/// copies; and a reader charges the scopes it keeps as texts and masks
/// ([`Declared::charged`]). A holder made by [`Declared::bounded`] refuses the charge that
/// passes its ceiling; every other holder counts and is not bound.
#[derive(Default)]
pub(crate) struct Declared {
    texts: HashMap<String, Scanned>,
    /// The bytes of source the holder retains over its walks: texts, masks and what the
    /// index of a name's declarations copies.
    held: u64,
    /// The most bytes the holder retains, for a holder that is bound.
    ceiling: Option<u64>,
    /// Each root and each module file that a lookup of this holder has held to its
    /// checkout ([`Self::held_once`]).
    contained: HashSet<PathBuf>,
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
                "the reader would retain more than {ceiling} bytes of prepared source over \
                 its lookups"
            );
            return Err(too_large(file, words));
        }
        self.held = held;
        Ok(())
    }

    /// Holds the root or the module file at `path` to its checkout by `check`, once for
    /// this holder. A holder's sources stand still while it lives, as its one read of a
    /// sibling file already takes, so a file that the checkout holds is asked once, and a
    /// refused one each time.
    ///
    /// # Errors
    ///
    /// The error of `check`.
    fn held_once(
        &mut self,
        path: &Path,
        check: impl FnOnce() -> Result<(), PathError>,
    ) -> Result<(), PathError> {
        if !self.contained.contains(path) {
            check()?;
            self.contained.insert(path.to_owned());
        }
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

    /// The count of the declarations of `name` in `body`, a scope text of the file at `file`,
    /// that the reader of a line's start takes, those that a walk does not follow for their
    /// path among them. A header that gives the walk no scope ([`Declaration::Unseen`]) is
    /// not counted.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::children`].
    pub(super) fn count(
        &mut self,
        body: &str,
        name: &str,
        file: &Path,
    ) -> Result<usize, PathError> {
        let children = self.children(body, name, file)?;
        let taken = |(_, _, child): &&(String, usize, Child)| !matches!(child, Child::Unseen);
        Ok(children.iter().filter(taken).count())
    }

    /// Each declaration of `name` in `body`, with the run of attributes its header owns. The
    /// index of the name is charged what it copies, once, where it is made.
    ///
    /// # Errors
    ///
    /// The error of [`Self::charge`] with `file`, the file of `body`, for the text's scan
    /// and for the index of the name, which is then not kept.
    fn children(&mut self, body: &str, name: &str, file: &Path) -> Result<Children, PathError> {
        let scanned = self.scanned(body, file)?;
        if let Some(children) = scanned.names.get(name) {
            return Ok(Rc::clone(children));
        }
        let children: Children = declarations(body, &scanned.scan, name)
            .into_iter()
            .map(|(run, at, declaration)| {
                let child = match declaration {
                    Declaration::Unknown => Child::Unknown,
                    Declaration::Unowned => Child::Unowned,
                    Declaration::Unseen => Child::Unseen,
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
        scanned.names.insert(name.to_owned(), Rc::clone(&children));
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

/// Whether the walk's build leaves the module file at `file` out by the file's own inner
/// gate: the inner attributes at the head of `text`, the file's text, weighed by `gate`. The
/// splice of a generated list asks this where a check that holds an including file's text
/// to the walk's build would refuse the file, and at no other time, so the gate hears of no
/// file that those checks pass, and of each other file where the scope's own weighing asks
/// it. A gate with no answer leaves the file in: the check refuses it.
///
/// # Errors
///
/// The error of [`Declared::inner`] with `file`.
fn left_out(
    declared: &mut Declared,
    text: &str,
    file: &Path,
    gate: &mut Gate<'_>,
) -> Result<bool, PathError> {
    let inner = declared.inner(text, file)?;
    Ok(!inner.is_empty() && gate(&inner) == Some(false))
}

/// The file a walk reads a module from: `file`, the regular file it opened at `target`,
/// which a walk that holds its checkout's top as `within` holds to that top by the
/// descriptor itself ([`in_checkout`]), once for the holder of `declared`
/// ([`Declared::held_once`]).
///
/// # Errors
///
/// The error of [`in_checkout`] for a module file that resolves outside the checkout: one
/// that a `#[path]` attribute names, and one at its default place that is a link.
fn module_file(
    file: File,
    target: &Path,
    within: Option<&Path>,
    declared: &mut Declared,
) -> Result<File, PathError> {
    if let Some(top) = within {
        declared.held_once(target, || in_checkout(&file, target, top))?;
    }
    Ok(file)
}

/// The declarations of one module that a walk's build holds: how many, and how the first of
/// them that gives the walk no scope is declared.
#[derive(Clone, Copy, Default)]
struct Twins {
    held: usize,
    scopeless: Option<&'static str>,
}

/// A declaration that the gate passed and whose file is absent.
const FILELESS: &str = "with no file";
/// A declaration by a header that the walk counts and reads no scope from.
const UNSEEN: &str = "by a header that the reader counts and does not read";

/// Counts one more declaration of the module `named`, by its name and the file that holds
/// its declarations, among the `twins` that a walk's build holds: a declaration the walk
/// selects, and one that gives the walk no scope, with `scopeless` saying how it is
/// declared, [`FILELESS`] or [`UNSEEN`]. One build holds one module of a name.
///
/// # Errors
///
/// `InvalidData` with the file that holds the declarations for the second declaration of
/// a module `on_the_way` to the test, and for the second of the last module where one of
/// them gives no scope: the compiler refuses that text, and the declaration with a scope
/// would answer alone. Two declarations of the last module that each give a scope stay two
/// scopes.
fn compiled_once(
    twins: &mut Twins,
    named: Option<(&str, &Path)>,
    on_the_way: bool,
    scopeless: Option<&'static str>,
) -> Result<(), PathError> {
    twins.held += 1;
    twins.scopeless = twins.scopeless.or(scopeless);
    let Some((name, file)) = named.filter(|_| twins.held > 1) else {
        return Ok(());
    };
    let words = match twins.scopeless {
        _ if on_the_way => format!(
            "the module {name} on the way to the test is declared more than once in the build \
             the reader reads for, and one build holds one module of a name"
        ),
        Some(how) => format!(
            "the module {name} that holds the test is declared more than once in the build \
             the reader reads for, once {how}, and one build holds one module of a name"
        ),
        None => return Ok(()),
    };
    Err(unread(file, words))
}

/// The scope texts the module path `names` reaches from `first` as a lookup from one root reads
/// it, for a reader that holds no build, with no step observed.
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
    let walked = gated_listing_walk(first, names, declared, &mut |_| Some(true));
    walked.map(|(found, _)| found.into_iter().map(|(text, _)| text).collect())
}

/// The scope texts the module path `names` reaches from `first` in one
/// build, each with the file that holds it, as the receipt verifier's lane listing reads them: a
/// module on the way that the reader does not read or that has no file refuses the walk, where a
/// lookup of one test takes it for an empty or an absent one. The walk hands `gate` the run of attributes each
/// declaration's header owns, ahead of opening the declaration's file, and the inner
/// attributes at each scope's head, ahead of the scope's splice and of an inline module's
/// count, and follows only the scopes the build compiles. A scope's file is the module's
/// own file, and for an inline module the file its header stands in.
///
/// # Errors
///
/// `gated_listing_walk` returns `InvalidData` with the module file's path and line for a
/// carriage return at the end of the file or directly before a byte other than a line feed,
/// with the file's path for one that [`lexed`] refuses,
/// and with the flat file's path for a module declared with no path attribute whose flat file
/// and `mod.rs` both stand. At module depth 128, and for a walk that enqueues more than 65,536
/// states, it returns `InvalidData` with the scope's file path, and with the file of the
/// declaring scope for a declaration whose attributes `gate` has no meaning for. Below a
/// root that holds its checkout's top it returns the error of [`in_checkout`] for a module
/// file that resolves outside that checkout, and `InvalidData` with the file that holds the
/// declarations for a module on the way that the build declares twice, and for the last
/// module beside a declaration of it by a header that the reader of a line's start does not
/// take. A fault
/// checking or reading a module file reports its path. The count of [`counted`] covers this
/// walk's module files, its inline modules and its splices into inline modules.
pub(crate) fn gated_listing_walk(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
    gate: &mut Gate<'_>,
) -> Result<(Vec<(String, PathBuf)>, usize), PathError> {
    let (found, rejected) = walked(first, names, declared, true, &mut |_| {}, gate)?;
    let read = |(text, file): (Option<String>, PathBuf)| Some((text?, file));
    Ok((found.into_iter().filter_map(read).collect(), rejected))
}

/// `walk_with` reads each selected module through the descriptor that `open_source_with` returns.
#[cfg(test)]
pub(super) fn walk_with(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
    step: &mut dyn FnMut(&Path),
) -> Result<Vec<String>, PathError> {
    let (found, _) = walked(first, names, declared, false, step, &mut constant_gate)?;
    let read = |(text, _): (Option<String>, PathBuf)| text.unwrap_or_default();
    Ok(found.into_iter().map(read).collect())
}

/// The scopes that a walk reaches, each with the file that holds it, and `None` for one it does not
/// read.
type Reached = Vec<(Option<String>, PathBuf)>;

/// `walked` follows `names` from `first` and gives each text it reaches with the file that holds
/// it, and the count of the scopes at the end of the way that the gate leaves out in a `listing`
/// walk. A module on the way that is declared in a form the reader does not read gives `None` in the
/// place of a text. It follows the module whose name libtest lists as the id's segment, `probe`
/// for `mod r#probe` and `r#type` for `mod r#type`, and names a module's default file and
/// directory by the identifier's word without `r#`. It refuses a module declared with no
/// path attribute for which both `<name>.rs` and `<name>/mod.rs` stand, as Rust does. A
/// `listing` walk also refuses a module on the way that has no file or that is declared in a form
/// the reader does not read.
///
/// The walk reads for one build: it hands
/// the gate the run of attributes each declaration's header owns and follows the declaration
/// only where the gate answers that the build compiles it, ahead of opening the declaration's
/// file, so one build selects each edge of the route. It hands the gate the inner
/// attributes at each scope's head as well, ahead of the scope's splice and of an inline
/// module's count.
/// An answer of `None` refuses the walk. Below a
/// [`Input::Root`], the walk splices the sibling includes of an inline module of the root's
/// own text once those gates have selected the module, and no sooner: the sibling of a
/// module the build leaves out, or that the id's way does not enter, is not opened.
/// A module file's own inner gate is weighed ahead of its scope as well, where a check that
/// holds an including file of a tools package to the walk's build would refuse the file
/// ([`left_out`]): a file that the build leaves out meets none of those checks.
///
/// Module file bytes, selected inline module bytes, and splice growth share one [`LIMIT`] byte
/// budget ([`counted`]).
///
/// Below a root that holds its checkout's top ([`Root::within`]) the walk holds each module
/// file it opens to that top ([`module_file`]). One build holds one module of a name: the
/// walk counts the declarations of each module that its build holds ([`compiled_once`]) and
/// refuses a second one of a module on the way to the test, and a second one of the last
/// module where one of the two gives no scope.
fn walked(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
    listing: bool,
    step: &mut dyn FnMut(&Path),
    gate: &mut Gate<'_>,
) -> Result<(Reached, usize), PathError> {
    let mut opened = |path: &Path| open_source_with(path, || step(path));
    let (path, total) = (names, names.len());
    // The package whose build the walk reads for: the one that holds the start's file, a
    // root directly in its `src` or its `tests`. A module file that includes a generated
    // list is read with that package's list alone.
    let package = match &first {
        Input::Root(_, _, source) | Input::Body(_, _, source) => {
            source.parent().and_then(Path::parent)
        }
        _ => None,
    };
    let package = package.unwrap_or(Path::new("")).to_owned();
    // A state holds whether its text is the root's own: the root, or an inline module of the
    // root's own text, whose sibling includes the walk splices where it selects the module.
    // Its last part is the place of the count of the declarations of its module that the
    // walk's build holds, which the declarations of one name in one scope share.
    let mut pending = vec![(first, names, false, None::<PathBuf>, 0)];
    let mut siblings = None;
    // The checkout's top, to which the walk holds each module file it opens.
    let mut within = None;
    // The declarations of one module that the walk's build holds, by the place a state
    // holds: one build holds one module of a name.
    let mut compiled = vec![Twins::default()];
    // Each state is charged where it is enqueued, the start among them, ahead of the copy of an
    // inline module's text: a parsed text is kept once, and a route to it is read once a state.
    let mut charged = 1_usize;
    let mut found = Vec::new();
    let mut rejected = 0_usize;
    let mut beyond = 0;
    while let Some((input, names, own, declaring, twin)) = pending.pop() {
        let mut inserted = Vec::new();
        let mut rooted = own;
        // This state's module, with the file that holds its declaration, and whether the
        // module stands on the way to the test or is the last one of the id.
        let named = declaring
            .as_deref()
            .map(|file| (path[total - names.len() - 1], file));
        let on_the_way = !names.is_empty();
        let (mut body, directory, attr_dir, source) = match input {
            Input::Unknown => {
                found.push((None, declaring.unwrap_or_default()));
                continue;
            }
            Input::Unseen => {
                compiled_once(&mut compiled[twin], named, on_the_way, Some(UNSEEN))?;
                continue;
            }
            Input::Body(text, dir, source) => (text, dir.clone(), dir, source),
            Input::Root(root, dir, source) => {
                inserted = root.inserted;
                siblings = root.siblings;
                within = root.within;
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
                    compiled_once(&mut compiled[twin], named, on_the_way, Some(FILELESS))?;
                    continue;
                };
                let file = module_file(file, &target, within.as_deref(), declared)?;
                let text = source_text(file, &target)?;
                let asked = &mut |raw: &str| left_out(declared, raw, &target, gate);
                let text = spliced_for(text, &target, &package, asked)?;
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
                    (Some(_), Some(_)) => {
                        let words = format!(
                            "a module with no path attribute has this file and {}, and Rust \
                             refuses a module that both stand for",
                            nested.display()
                        );
                        let error = io::Error::new(io::ErrorKind::InvalidData, words);
                        return Err(PathError::new(&flat, error));
                    }
                    (Some(file), None) => (file, flat),
                    (None, Some(file)) => (file, nested),
                    (None, None) if listing => {
                        let source = declaring.as_deref().unwrap_or(flat.as_path());
                        return Err(absent(source, &[&flat, &nested]));
                    }
                    (None, None) => {
                        compiled_once(&mut compiled[twin], named, on_the_way, Some(FILELESS))?;
                        continue;
                    }
                };
                let file = module_file(file, &target, within.as_deref(), declared)?;
                let text = source_text(file, &target)?;
                let asked = &mut |raw: &str| left_out(declared, raw, &target, gate);
                let text = spliced_for(text, &target, &package, asked)?;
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
        if listing && names.is_empty() && body.contains("/*") {
            let unclosed = |item: &(Lexeme, usize, usize)| item.0 == Lexeme::Unclosed;
            if lexemes(&body).iter().any(unclosed) {
                if declaring.is_some() {
                    counted(&mut beyond, body.len(), &source)?;
                }
                found.push((Some(body), source));
                continue;
            }
        }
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
        // Gate selection precedes byte accounting for both file and inline modules on this path.
        if declaring.is_some() {
            counted(&mut beyond, body.len(), &source)?;
        }
        // The build holds this declaration. A second one of a module on the way is refused:
        // no declaration answers for the pair. Two declarations of the last module are two
        // scopes, which the reader of the scopes refuses, and beside one that gives no scope
        // the pair is refused here.
        compiled_once(&mut compiled[twin], named, on_the_way, None)?;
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
            found.push((Some(body), source));
            continue;
        };
        // Rust names a module's default file and directory by its identifier without `r#`.
        let place = word_of(name);
        // Reading each queued file on pop puts its descendants ahead of the next sibling's fault.
        let children = declared.children(&body, name, &source)?;
        compiled.push(Twins::default());
        for (run, at, decl) in children.iter().rev() {
            // A declaration inside a sibling's text stands in that sibling's file.
            let sibling = Root::sibling(&inserted, *at);
            let file = sibling.unwrap_or(&source);
            if !run.is_empty() {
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
                Child::Unseen => Input::Unseen,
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
                Some(file.to_owned()),
                compiled.len() - 1,
            ));
        }
    }
    Ok((found, rejected))
}
