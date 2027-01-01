//! What the catalog's check knows of files before it reads a row: the kernel package's texts and the
//! defects of their includes, the files each module declaration of the crate loads, the standing of each
//! file the package includes from the crate, a loom test's model source and its message literals, the
//! `check!` messages of a kernel text, and the tests and bindings a row may cite.
//!
//! An included file stands as production when a chain of live declarations from a crate root (`mod.rs`,
//! `lib.rs` or `main.rs` of the crate's source directory) loads it, and as excluded when every chain
//! that loads it passes a test-only item. The classifier determines a module file's standing by
//! searching the files that declare it. A lookup of a file whose search is in progress yields an
//! empty standing, and a search that receives one, directly or from a search it starts, is
//! partial. The classifier keeps the standing of a search that is not partial and
//! recomputes every other standing at its next lookup.
//! A bare `mod name;` loads `name.rs` or `name/mod.rs` from the
//! directory its module file's declarations load from: the crate's source directory for a root, `D` for
//! `D/mod.rs` and for the sibling `D.rs`, and its own directory for a file a path attribute loads. A
//! `#[path = "..."]` on a `mod` item loads that path from the module file's own directory, and inside
//! inline `mod` blocks both load from the declaring directory extended by the blocks' names. A module
//! file that declares a file inside inline modules loads from a directory above the file's own, so
//! the classifier searches the module files that load from each ancestor directory
//! until it finds a production standing, which for a module file is its bare standing. A path
//! attribute counts in a root, in a module file whose bare declarations load from the included file's
//! directory, and nowhere else. Among a macro's tokens, other than the one definition of [`WRAPPER`] and
//! its admitted calls, a path attribute or a `mod` keyword loads nothing and is refused.
//! The classifier reports a declaration elsewhere when the included file is declared only by path
//! attributes outside the roots and the module files whose bare declarations load from its
//! directory.
//!
//! The classification excludes a file only where the search by name accounts for every way the
//! compiler could load it. [`scope_files`] attempts to tokenize each regular `.rs` file it finds
//! under the crate's source directory once; it checks tree confinement for each symbolic link
//! whose name ends in `.rs` and the survey skips the read through the link; a search that names
//! the link as a module file reads the text behind it. While that directory holds one
//! of these constructs, [`scope_files`]
//! classifies as production every file the declarations would otherwise exclude, and
//! [`Scope::stop`] names the first construct with its place. The constructs are a symbolic link
//! under the source directory, whatever it leads to, and a link at the source directory or at a
//! directory between it and the tree's top, which leaves the source directory unlisted; a
//! directory whose listing fails with `PermissionDenied` or holds an entry whose type cannot be
//! read, and the source directory where, after its confinement check passes, its status cannot
//! be read for a reason other than a missing entry,
//! each named as a directory that cannot be listed; a directory that lists an entry whose name
//! ends in `.rs` and returns `PermissionDenied` on lookup, named as a
//! directory that cannot be
//! searched; a `.rs` entry that is no regular file; a `.rs` file that cannot be read, that holds a
//! lone `\r` or that the token reader refuses; a macro whose tokens hold `mod` or a path
//! attribute, except the one definition of [`WRAPPER`] and its calls as told below, and the word
//! `macro`; the name [`WRAPPER`] elsewhere than at the head of that definition and of those calls;
//! a `mod` keyword outside macro tokens that does not start a
//! module declaration; a module declaration whose name holds a character outside ASCII; an
//! attribute whose tokens hold `path` directly before `=`, at any depth of the file's tokens, in
//! another form than `#[path = "..."] mod name;` with an escape-free cooked literal; an attribute
//! of that form where it stands inside an inline module, where its target's name does not end in
//! `.rs`, or where its target stands outside the crate's source directory; an `include!`, unless
//! it is `::core::include!("mod.rs");` at the top of a file directly in the source directory, or
//! its argument is one escape-free cooked literal that names, from the including file's
//! directory and by plain components, a regular source whose tokens the
//! classification read and that
//! holds neither a `mod` keyword nor an attribute with `path` before `=`; and, in a source under
//! `bin` of the source directory, a `mod name;` declaration, an attribute with `path` before
//! `=`, or an `include!`. A judged path attribute whose target leaves the checkout ends the
//! classification in every source the classifier tokenizes. For a judged attribute inside an
//! inline module, [`scope_files`] scans the crate's source directory and resolves
//! the target from the file's directory and from its stem directory, each extended by the inline
//! modules' names, and a placement outside the checkout ends the classification; for a file
//! named `mod.rs`, `lib.rs` or `main.rs` both directories are the file's own. The parse of a
//! module file resolves such a target from the one directory that file's bare declarations load
//! from, extended by the inline modules' names.
//!
//! One macro's calls declare modules that the rule reads. [`WRAPPER`] hands `mod name;` to the
//! `unit_test!` in scope at its call, so some test targets compile the module and the others drop it.
//! In trees where [`Survey::wraps`] is true, the classification and the model source lookup treat each
//! call that [`wrapper_call`] reads as an item as its enclosed declaration. In other trees the call is
//! opaque.
//!
//! Repository paths are texts relative to the checkout's top. A path joins with `/`, drops empty and
//! `.` components and keeps `..`, and a root of exactly two slashes stays. The confinement check
//! first tests a path attribute's target against the checkout, using the path text for missing
//! entries. If the confinement check rejects the target, the lookup and the classification report a
//! path outside the checkout regardless of the target's entries. A target the checkout holds
//! names its file by the place its walk reaches, each link followed before the `..` after it, as the
//! compiler opens the target where the entry before each `..`, and each link before the file's own
//! name, is a directory once its links are followed. Where such an entry is missing, a regular file
//! or a link to either, or where the target ends in `/`, `.` or `..`, the compiler opens no
//! file: the lookup returns no model source and the classifier finds no declaration. For the
//! classification a declaration also loads the file that a link on the way to its target leads to,
//! where that file is the included file being classified.
//! Paths sort component by component, and the include defects by their file's path as text. A
//! refusal is the catalog check's `scope file` refusal with its sentence, in the order the rules meet it; the classification gives each
//! distinct sentence once. Offsets are byte offsets of the source, which its scanned texts share. A
//! word edge of a pattern stands
//! where [`is_word`] holds on one side only, a letter, a number or `_` of any script.
//!
//! Each function trusts the directories its caller names, the kernel package, the checkout root and
//! the crate tree. A source it reads stands under the checkout root: [`kernel_texts`], the walk of the
//! crate's path holders and the declared package ask [`crate::paths::within`] or
//! [`crate::paths::confined`] before a read, the classification asks [`crate::paths::confined`] before
//! each read through its [`Reader`], and the model source lookup asks
//! [`confined_text`] before each read through its own. Build state under a `target` component
//! of the kernel package is set aside and neither read nor held to the root. A [`Reader`] that itself
//! refuses a path outside the checkout gives the error of [`Outside::into_error`], which no function
//! here reads as a missing file.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::fs;
use std::io;
use std::mem;
use std::num::NonZero;
use std::ops::Range;
use std::panic::resume_unwind;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{self, AtomicUsize};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::thread;

use regex::Regex;
use sha2::{Digest, Sha256};

use super::check_guard::{KEYWORDS, is_segment};
use super::sites::{
    Members, SourceRefusal, direct_entries, ident, in_matcher, in_production, lexed_alike, line_of,
    opener,
};
use crate::classes::{SPACE, WORD, bounded_iter, compiled, is_word};
use crate::genmc::{
    INCLUDED, WALK_DEPTH, check_names, is_file, no_nul, read_decoded, sources::read_regular,
    under_target, walk,
};
use crate::json::{Text, Value};
use crate::paths::{
    Outside, confined, joined, name, normalize, parent, parts, plain, pure, reached, resolve,
    single, within,
};
use crate::production_text::blanked;
use crate::rust_text::{Lexeme, blank, code, lexemes};
use crate::rust_tokens::{self, Bracket, Entry, Kind as Token, LiteralKind, Tokens};
use crate::selector::{WRAPPER, wrapper_call, wrapper_definitions};
use crate::text::{lone_return, newlines};

/// The crate whose module tree holds the model sources and the included production files.
pub const CRATE: &str = "crates/kestrike/src";

/// The name of every refusal this module gives.
const SCOPE_FILE: &str = "scope file";

/// `Reader` returns the text at a checkout-relative path with the file's original line endings, or the
/// error of
/// reading it, [`io::ErrorKind::NotFound`] for a file that does not exist and the error of
/// [`Outside::into_error`] for a path it refuses, unread, as outside the checkout.
pub type Reader<'r> = &'r dyn Fn(&str) -> io::Result<String>;

/// A walk of the kernel package: the sources at a package's path under a checkout root, as
/// [`package_sources`](crate::genmc::package_sources) lists them, or the error that stops the walk.
pub type PackageWalk<'w> = &'w dyn Fn(&Path, &Path) -> io::Result<Vec<PathBuf>>;

/// The Rust source `read` gives for the repository path `path` once [`confined`] finds it under the
/// checkout `root`, with each `\r\n` normalized to `\n`; confinement failure returns before `read` runs.
///
/// # Errors
///
/// The error of [`Outside::into_error`] for a refused path, which names `path`, the error of `read`,
/// and the error of [`SourceRefusal::into_error`] for a text that holds a lone `\r`.
pub fn confined_text(root: &Path, path: &str, read: Reader<'_>) -> io::Result<String> {
    confined(root, Path::new(path)).map_err(Outside::into_error)?;
    SourceRefusal::lines(read(path)?).map_err(SourceRefusal::into_error)
}

/// The repository path of the place that `path` reaches under the checkout `root`, where `path` is a
/// module file's path as the compiler records it, each `..` kept, or `None` where [`stepped`]
/// rejects `path`: a non-directory before `..`, an intermediate symlink that fails to resolve to a
/// directory, or a final component of `""`, `.` or `..`.
///
/// The path checked is `path` as the operating system opens it, each link followed before the `..`
/// after it and a link at the file's own name last: it stands under `root`, and so does the directory
/// it is opened in. The path returned is that directory, by the place its links lead to, joined with
/// the file's name as written, so that a module's children load beside the name the compiler opened
/// and a link at that name is the read's to follow. The path read is the one returned, which reaches
/// the file the check admitted.
///
/// # Errors
///
/// The refusal, which names `path` or its lexical normal form, of a path that is absolute; of one
/// whose walk leaves `root`, by its `..` components where its normal form climbs out too and else by
/// its links; of one whose walk cannot be followed; and of one whose directory has no form as text.
/// [`within`] judges a missing component by the path's text, so a path it refuses is refused whatever
/// [`stepped`] finds.
fn placed(root: &Path, path: &str) -> Result<Option<String>, Outside> {
    if path.starts_with('/') {
        plain(Path::new(path))?;
    }
    within(root, &root.join(path)).map_err(|walked| climbed(path, walked))?;
    if !stepped(root, path) {
        return Ok(None);
    }
    let home = reached(root, &root.join(parent(path)))?;
    let home = home
        .to_str()
        .ok_or_else(|| Outside::textless(path.to_owned()))?;
    Ok(Some(joined(home, name(path))))
}

/// `climbed` returns the error from [`plain`] for the path's lexical normal form where that form is
/// absolute or climbs by `..`, and `walked`, the refusal of the path's walk, for every other path.
pub(super) fn climbed(path: &str, walked: Outside) -> Outside {
    let lexical = plain(Path::new(&normpath(path)));
    lexical.err().unwrap_or(walked)
}

/// `stepped` checks the parent steps, intermediate symlinks, and final name of `path` under `root`.
/// The components before each `..` name a directory, each link followed, and each component before
/// the last that is a symlink resolves to a directory as the operating system follows its target. A
/// missing entry, a regular file, a link to either, or an entry whose status cannot be read causes
/// `stepped` to reject a following `..`. A final component of `""`, `.` or `..` names a directory
/// and is rejected. `stepped` can accept a path whose parent directory is missing, so a reader can
/// give a file under it.
fn stepped(root: &Path, path: &str) -> bool {
    let mut walked = root.to_owned();
    let mut components = path.split('/').peekable();
    while let Some(component) = components.next() {
        if components.peek().is_none() {
            return !matches!(component, "" | "." | "..");
        }
        if component == ".." && !walked.is_dir() {
            return false;
        }
        walked.push(component);
        if walked.is_symlink() && !walked.is_dir() {
            return false;
        }
    }
    true
}

/// One refusal of the catalog's check, a `scope file` refusal with its sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    message: String,
}

impl Refusal {
    fn scope(message: String) -> Self {
        Self { message }
    }

    /// The refusal's name in the check's report.
    pub fn name(&self) -> &'static str {
        SCOPE_FILE
    }

    /// The refusal's sentence.
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// A model source lookup can fail during path validation or after reading a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// A path or a path attribute's target that the lookup cannot hold to the checkout.
    Outside(Outside),
    /// A file the lookup reads that the token reader refuses or that holds a lone `\r`: the file as
    /// the compiler records it, the line and the refusal's reason.
    NoRust {
        file: String,
        line: usize,
        reason: String,
    },
}

impl fmt::Display for Unread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unread::Outside(outside) => outside.fmt(f),
            Unread::NoRust { file, line, reason } => write!(f, "{file}:{line}: {reason}"),
        }
    }
}

/// The suffix of `path`'s name: from its last `.`, unless that `.` leads or ends the name.
fn name_suffix(path: &str) -> &str {
    let name = name(path);
    match name.rfind('.') {
        Some(at) if at > 0 && at < name.len() - 1 => &name[at..],
        _ => "",
    }
}

pub(super) fn stem(path: &str) -> &str {
    let name = name(path);
    &name[..name.len() - name_suffix(path).len()]
}

/// The sibling module file of `directory`: its path with `.rs` appended to the whole name, which a
/// bare `mod` of the directory's name loads.
///
/// # Errors
///
/// `sibling` refuses a directory with an empty name, such as `.`.
fn sibling(directory: &str) -> io::Result<String> {
    if name(directory).is_empty() {
        return Err(io::Error::other(format!("{directory} has an empty name")));
    }
    Ok(format!("{}.rs", pure(directory)))
}

/// The lexical normal form of `path`: each `..` drops the component before it, and a `..` that leads
/// an absolute path is dropped.
fn normpath(path: &str) -> String {
    String::from_utf8(normalize(path.as_bytes())).expect("a UTF-8 path normalizes to UTF-8")
}

/// `target` under the directory `base` as the compiler records it, the join of [`Path::join`]: each
/// component of `target` as written, a `.` and an empty one among them, and `target` alone where it
/// is absolute.
fn under(base: &str, target: &str) -> String {
    let joined = Path::new(base).join(target);
    let text = joined.to_str().expect("two texts join to a text");
    text.to_owned()
}

/// The directory of the module file `path` as the compiler records it, the parent of
/// [`Path::parent`]: `path` up to its last component, with the `.` and the empty components before
/// that component gone and each earlier one as written.
fn directory(path: &str) -> String {
    Path::new(path)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or("")
        .to_owned()
}

/// Whether the name of `path` ends in `.rs`.
fn named_rs(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.as_encoded_bytes().ends_with(b".rs"))
}

/// The text of `path`.
///
/// # Errors
///
/// `text_of` refuses a path that is no UTF-8.
fn text_of(path: &Path) -> io::Result<String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is no UTF-8 path", path.display()),
        )
    })
}

/// The start of a path attribute, `#[path` or `#![path`, or of `#[cfg_attr(` whose `path =` [`path_attributes`]
/// looks for in code.
static ATTRIBUTE_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A#{SPACE}*!?{SPACE}*\[{SPACE}*(?:path|cfg_attr{SPACE}*\()"
    ))
});

static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A{SPACE}*=")));

/// A `#[path = "..."]` attribute on a `mod` item declared by a file, other outer attributes and a
/// visibility between them: group `path` holds the path, `mod` the keyword and `name` the module.
static DECLARED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"#{SPACE}*\[{SPACE}*path{SPACE}*={SPACE}*"(?P<path>[^"]*)"{SPACE}*\]{SPACE}*(?:#{SPACE}*\[[^\]]*\]{SPACE}*)*(?:pub(?:\([^)]*\))?{SPACE}+)?(?P<mod>mod){SPACE}+(?:r#)?(?P<name>{WORD}+){SPACE}*;"#
    ))
});

pub(super) static INCLUDE: LazyLock<Regex> = LazyLock::new(|| compiled("include"));

/// The words by which a text loads a file through `include!`, or gives that macro another name.
static LOADS: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!("include{SPACE}*!|include{SPACE}+as{SPACE}")));

/// The name of the macro whose last argument is a kernel's message.
const CHECK: &str = "check";

/// The white space of the Rust lexer: U+0009 to U+000D, U+0020, U+0085, U+200E, U+200F, U+2028 and
/// U+2029.
const LEXER_SPACE: &str = "\t\n\u{b}\u{c}\r \u{85}\u{200e}\u{200f}\u{2028}\u{2029}";

/// What stands between a message and the bracket that closes its call: white space of
/// [`LEXER_SPACE`], with at most one comma in it, and then a closing bracket.
static LAST_ARGUMENT: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A[{LEXER_SPACE}]*(?:,[{LEXER_SPACE}]*)?[)\]}}]")));

/// The `(start, end)` of each path attribute of `text` in order, each search resuming at the end of the
/// last: `#[path` or `#![path` with no word character after `path`, or `#[cfg_attr(` with a `path` that
/// no word character precedes, then white space and `=`, before the first `]`. A `cfg_attr` match ends
/// at the `=` after the last such `path`.
pub(super) fn path_attributes(text: &str) -> Vec<(usize, usize)> {
    scanned(text, false).0
}

/// [`path_attributes`] of `view`, a text with its comments and literals blanked, where a `path` in
/// the predicate of a `cfg_attr` is a configuration option: the predicate runs from the `(` to the
/// first `,` outside inner parentheses, and the `cfg_attr` applies the attributes behind it.
fn applied_paths(view: &str) -> Vec<(usize, usize)> {
    scanned(view, true).0
}

/// The path attributes of `text` as [`path_attributes`] lists them, or as [`applied_paths`] does
/// where `predicates` is set, and the count of bytes charged behind the `cfg_attr` heads: the span
/// of each search for a `]`, the span of each search for the last `path` before it, and the bytes
/// each predicate scan visits. The heads before one `]` share both searches, and the predicates of
/// two heads share no byte, so the count stays within three times the length of `text`.
fn scanned(text: &str, predicates: bool) -> (Vec<(usize, usize)>, usize) {
    let mut found = Vec::new();
    let mut read = 0;
    let mut region: Option<(usize, Option<(usize, usize)>)> = None;
    let mut at = 0;
    while let Some(offset) = text[at..].find('#') {
        let start = at + offset;
        let Some(head) = ATTRIBUTE_HEAD.find(&text[start..]) else {
            at = start + 1;
            continue;
        };
        let head_end = start + head.end();
        let end = if head.as_str().ends_with("path") {
            let after = text[head_end..].chars().next();
            (!after.is_some_and(is_word)).then_some(head_end)
        } else {
            let (close, last) = match region {
                Some(kept) if head_end < kept.0 => kept,
                _ => {
                    let close = text[head_end..]
                        .find(']')
                        .map_or(text.len(), |offset| head_end + offset);
                    read += close - head_end;
                    *region.insert((close, last_path(text, head_end, close, &mut read)))
                }
            };
            let from = if predicates {
                let (applied, scanned) = applied_from(text, head_end, close);
                read += scanned;
                applied
            } else {
                head_end
            };
            last.filter(|&(path, _)| path >= from).map(|(_, end)| end)
        };
        match end {
            Some(end) => {
                found.push((start, end));
                at = end;
            }
            None => at = start + 1,
        }
    }
    (found, read)
}

/// The offset of the last `path` between `from` and `close` that no word character precedes and
/// white space and `=` follow, and the end of that `=`. Each call adds the span it searches to
/// `read`.
fn last_path(text: &str, from: usize, close: usize, read: &mut usize) -> Option<(usize, usize)> {
    *read += close - from;
    text[from..close]
        .rmatch_indices("path")
        .map(|(offset, _)| from + offset)
        .filter(|&path| !text[..path].chars().next_back().is_some_and(is_word))
        .find_map(|path| {
            let after = path + "path".len();
            let assigned = ASSIGNED.find(&text[after..])?;
            Some((path, after + assigned.end()))
        })
}

/// `applied_from` returns the offset from which [`scanned`] counts a `path` of the `cfg_attr`
/// whose `(` stands before `from`, and the count of bytes read to find it. The first `,` outside
/// inner parentheses ends the predicate and gives its own offset. `applied_from` treats the first
/// `#` that no word character follows as a boundary at any parenthesis depth; the `#` of a raw
/// identifier such as `r#path` continues the scan. A `)` outside inner parentheses, or `close`
/// itself, ends the scan with the offset `close`.
fn applied_from(text: &str, from: usize, close: usize) -> (usize, usize) {
    let mut depth = 0_usize;
    let bytes = &text.as_bytes()[from..close];
    let names = |after: usize| text[after..close].chars().next().is_some_and(is_word);
    for (offset, byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' if depth == 0 => return (close, offset + 1),
            b')' => depth -= 1,
            b',' if depth == 0 => return (from + offset, offset + 1),
            b'#' if !names(from + offset + 1) => {
                return (from + offset, offset + 1);
            }
            _ => {}
        }
    }
    (close, close - from)
}

/// The offsets of the `mod` keywords of `text` that neither `#` nor a word character precedes and no
/// word character follows, in order.
pub(super) fn mod_keywords(text: &str) -> impl Iterator<Item = usize> {
    text.match_indices("mod")
        .map(|(offset, _)| offset)
        .filter(move |&offset| {
            let before = text[..offset].chars().next_back();
            let after = text[offset + 3..].chars().next();
            !before.is_some_and(|c| c == '#' || is_word(c)) && !after.is_some_and(is_word)
        })
}

/// One path attribute: the path the compiler records for its target, each component as written,
/// and what [`placed`] returns for the target joined to its base: the place, `None` if [`stepped`]
/// returns false, or the refusal.
type Spelling = (String, Result<Option<String>, Outside>);

/// What the module declarations of one module file load.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Loads {
    bare: BTreeSet<String>,
    attributed: BTreeMap<String, BTreeSet<String>>,
    /// Under each declared name, each path attribute in the module file's order.
    written: BTreeMap<String, Vec<Spelling>>,
    /// The files that [`led`] gives for the candidates of the bare declarations and for the places
    /// of the paired path attributes, in that order.
    led: [BTreeSet<String>; 2],
    /// The refusal of the first paired path attribute whose target [`placed`] refuses.
    outside: Option<Outside>,
    refusals: Vec<Refusal>,
}

impl Loads {
    /// Whether a bare declaration, or with `attribute` a path attribute, loads `path` by its name
    /// as written. With `included`, a declaration whose link leads to `path` loads it too: the file
    /// is the one being classified, and it gives its own children no standing by that link.
    fn holds(&self, path: &str, attribute: bool, included: bool) -> bool {
        let written = if attribute {
            self.attributed.contains_key(path)
        } else {
            self.bare.contains(path)
        };
        written || (included && self.led[usize::from(attribute)].contains(path))
    }
}

/// The repository path of the file that the operating system opens at `place` under `root`, where
/// a link on the way makes that path another text than `place`. `led` returns `None` when
/// `root.join(place).exists()` is false, `reached` fails, or the resolved path has no UTF-8
/// spelling distinct from `place`.
fn led(root: &Path, place: &str) -> Option<String> {
    let at = root.join(place);
    if !at.exists() {
        return None;
    }
    let end = reached(root, &at).ok()?;
    end.to_str().filter(|end| *end != place).map(str::to_owned)
}

/// One path attribute of a `mod` declaration. `direct` is true for `#[path = ...]` and false for a
/// `path` in `cfg_attr`, `cooked` is true for a cooked string literal, `target` is the literal's
/// content, and `hash` and `line` place the attribute's `#`.
pub(crate) struct PathAttribute {
    hash: usize,
    line: usize,
    pub(crate) direct: bool,
    pub(crate) cooked: bool,
    pub(crate) target: String,
}

/// One `mod` declaration among the direct entries of a group.
struct Declaration {
    /// The offset of its first attribute, doc comment, `pub` or `mod`.
    start: usize,
    /// The offset past its `;` or past an inline module's closing brace.
    end: usize,
    /// The names of the inline modules around it, outermost first.
    prefix: Vec<String>,
    name: String,
    /// The offset of its `mod` keyword.
    keyword: usize,
    /// The token table index of an inline module's brace group.
    body: Option<usize>,
    /// Its outer path attributes in source order.
    paths: Vec<PathAttribute>,
    malformed: bool,
    /// True where every group enclosing the declaration, up to the file's top, is an inline module's
    /// body.
    scoped: bool,
    /// True where a call of [`WRAPPER`] holds the declaration.
    wrapped: bool,
}

/// What a group's direct entries are: a module's items (the file's top, or the body of an inline
/// module that stands among items), code, or an attribute's arguments.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    Items,
    Code,
    Arguments,
}

/// The names one macro invocation holds directly behind `mod`, at any depth. A name's first flag is
/// true where a brace group follows it in which every `mod` stands before a name and a brace group,
/// and every `mod` of the invocation stands before a name. Its second flag is true where its `mod`
/// is a direct entry of the invocation's group.
type Forms = Vec<(String, bool, bool)>;

/// The macro paths whose invocation declares no module, each compared with an invocation's path as
/// its tokens spell it. An entry opens with `::` and a crate's name, and the lookup takes that name
/// for the crate the toolchain ships: under a root's `extern crate .. as core` or a dependency
/// renamed to `core`, `::core::compile_error` still matches by its spelling.
const CLEARED: [&str; 1] = ["::core::compile_error"];

/// `lib.rs`, the root of the crate's library target, includes `mod.rs` at the crate root via
/// `::core::include!("mod.rs");`.
const WRAPPERS: [&str; 1] = ["lib.rs"];

/// The declarations, macros and path attributes of one module file's tokens.
#[derive(Default)]
struct Declarations {
    /// Sorted by `start`.
    items: Vec<Declaration>,
    /// Each macro's line, the byte range between its brackets, and whether its entries hold `mod`
    /// or an attribute that names `path`.
    macros: Vec<(usize, Range<usize>, bool)>,
    /// The count of attributes that name `path`.
    attributes: usize,
    /// The offset and the line of the `#` of each attribute that names `path` or whose tokens
    /// hold `path` directly before `=` at any depth.
    named: Vec<(usize, usize)>,
    /// The groups whose direct entries hold an inner path attribute; `None` stands for the top.
    inner: BTreeSet<Option<usize>>,
    /// Under each module's inline prefix, joined by `::` and empty for the top, the forms of each
    /// opaque macro invocation that starts an item of that module. An invocation is opaque unless it
    /// is one of `calls`, or its path stands on [`CLEARED`] and its tokens hold no `mod`.
    opaque: BTreeMap<String, Vec<Forms>>,
    /// The offset of the name `include` of each item invocation at the top that reads
    /// `::core::include!("mod.rs");`.
    splices: Vec<usize>,
    /// What each group holds of `path` directly before `=`.
    assigned: Assigned,
    /// Whether `fn` stands directly before a name among the direct entries of the top.
    functions: bool,
    /// The lines of the calls of [`WRAPPER`] whose declarations stand in `items`.
    calls: Vec<usize>,
    /// The line and the byte range of the bracket group of each definition of [`WRAPPER`] that
    /// `macros` leaves out.
    definitions: Vec<(usize, Range<usize>)>,
    /// The lines of each name [`WRAPPER`] that heads none of those, in a reading of the whole source.
    strays: Vec<usize>,
}

fn keyword(source: &str, entry: &Entry, word: &str) -> bool {
    matches!(entry.kind(), Token::Ident { raw: false }) && source[entry.range()] == *word
}

fn folded(name: &str) -> String {
    name.replace('\u{212a}', "K")
}

fn sign(source: &str, entry: &Entry, sign: &str) -> bool {
    matches!(entry.kind(), Token::Punct) && source[entry.range()] == *sign
}

fn bracket(entry: &Entry) -> Option<Bracket> {
    match entry.kind() {
        Token::Group { bracket, .. } => Some(*bracket),
        _ => None,
    }
}

/// The index in `items` of a macro's token group where a macro starts at `at`: the group behind a
/// name and `!`, or behind `macro_rules`, `!` and a name. A keyword counts as a name.
fn macro_tokens(source: &str, items: &[(usize, &Entry)], at: usize) -> Option<usize> {
    let entry = |offset: usize| items.get(at + offset).map(|&(_, entry)| entry);
    let name = ident(source, entry(0)?)?;
    if !sign(source, entry(1)?, "!") {
        return None;
    }
    let rules = name == "macro_rules" && entry(2).and_then(|entry| ident(source, entry)).is_some();
    let group = if rules { 3 } else { 2 };
    bracket(entry(group)?).map(|_| at + group)
}

/// The path of the macro invocation whose name stands at `at` in `items`, where the invocation
/// starts an item: the path opens `items` or stands behind a `;`, a group or a doc comment. The path
/// runs through the `::`-joined names ending at `at`, each earlier one a segment by [`is_segment`],
/// and includes any `::` or `$` that stands directly before the first of them. An unraw name of
/// [`KEYWORDS`] at `at` names no macro.
fn item_path(source: &str, items: &[(usize, &Entry)], at: usize) -> Option<String> {
    let entry = |at: usize| items[at].1;
    if KEYWORDS.iter().any(|word| keyword(source, entry(at), word)) {
        return None;
    }
    let mut start = at;
    while start >= 2 && sign(source, entry(start - 1), "::") && is_segment(source, entry(start - 2))
    {
        start -= 2;
    }
    if start >= 1
        && ["::", "$"]
            .iter()
            .any(|lead| sign(source, entry(start - 1), lead))
    {
        start -= 1;
    }
    let starts = start.checked_sub(1).is_none_or(|before| {
        let before = entry(before);
        sign(source, before, ";")
            || bracket(before).is_some()
            || matches!(before.kind(), Token::DocComment)
    });
    starts.then(|| {
        items[start..=at]
            .iter()
            .map(|(_, entry)| &source[entry.range()])
            .collect()
    })
}

/// What each group of a file's tokens holds of `path` directly before `=`, by the group's index
/// in the token table: `any` at any depth, and `listed` behind the group's first direct `,` at
/// any depth outside a macro's tokens. `listed` answers for a `cfg_attr` list, whose entries
/// before that `,` are the predicate, where `path` is a configuration option.
#[derive(Default)]
struct Assigned {
    any: Vec<bool>,
    listed: Vec<bool>,
}

/// [`Assigned`] of `tokens`, and the sum of the direct-entry counts of the groups it reads: each
/// group that holds `path` directly before `=` at any depth, from the last to the first, so a
/// nested group's results are ready before its parent reads them. Every other group's answers
/// are false.
fn assigned(source: &str, tokens: &Tokens) -> (Assigned, usize) {
    let entries = tokens.entries();
    let mut found = Assigned {
        any: vec![false; entries.len()],
        listed: vec![false; entries.len()],
    };
    let mut open = vec![false; entries.len()];
    let mut holders = BTreeSet::new();
    for (at, entry) in entries.iter().enumerate() {
        let assigned = ident(source, entry) == Some("path")
            && entries
                .get(at + 1)
                .is_some_and(|next| next.group() == entry.group() && sign(source, next, "="));
        let mut above = entry.group().filter(|_| assigned);
        while let Some(group) = above.filter(|group| holders.insert(*group)) {
            above = entries[group].group();
        }
    }
    let mut read = 0;
    for &group in holders.iter().rev() {
        let items = direct_entries(tokens, Some(group));
        read += items.len();
        let comma = items.iter().position(|(_, entry)| sign(source, entry, ","));
        let hidden: BTreeSet<usize> = (0..items.len())
            .filter_map(|at| macro_tokens(source, &items, at))
            .collect();
        for (at, &(index, entry)) in items.iter().enumerate() {
            let direct = ident(source, entry) == Some("path")
                && items
                    .get(at + 1)
                    .is_some_and(|(_, next)| sign(source, next, "="));
            let shown = direct || (open[index] && !hidden.contains(&at));
            found.any[group] |= direct || found.any[index];
            open[group] |= shown;
            found.listed[group] |= shown && comma.is_some_and(|comma| at > comma);
        }
    }
    (found, read)
}

/// Whether the attribute whose bracket group is `group` names `path`: its first entry is `path`, or
/// it is `cfg_attr` and its parenthesis group holds, behind the first `,` among its direct entries,
/// `path` directly before `=` at any depth outside a macro's tokens. The entries before that `,` are
/// the predicate, where `path` is a configuration option.
fn names_path(source: &str, tokens: &Tokens, assigned: &Assigned, group: usize) -> bool {
    let mut held = tokens.direct_entries(Some(group)).into_iter().flatten();
    match (held.next(), held.next()) {
        (Some((_, first)), _) if ident(source, first) == Some("path") => true,
        (Some((_, first)), Some((list, second))) => {
            ident(source, first) == Some("cfg_attr")
                && bracket(second) == Some(Bracket::Parenthesis)
                && assigned.listed[list]
        }
        _ => false,
    }
}

fn path_value(source: &str, entries: &[(usize, &Entry)]) -> Option<(bool, Range<usize>)> {
    let [(_, name), (_, equals), (_, literal)] = entries else {
        return None;
    };
    if ident(source, name) != Some("path")
        || !sign(source, equals, "=")
        || !source[literal.range()].ends_with(['"', '#'])
    {
        return None;
    }
    match literal.kind() {
        Token::Literal {
            kind: LiteralKind::Str,
            content: Some(content),
        } => Some((true, content.clone())),
        Token::Literal {
            kind: LiteralKind::RawStr,
            content: Some(content),
        } => Some((false, content.clone())),
        _ => None,
    }
}

/// Whether `entries`, those of an attribute or of an entry of a `cfg_attr` list, are a `path` attribute
/// whatever its value is: it opens with `path`, and not with a path such as `path::name`.
fn is_path(source: &str, entries: &[(usize, &Entry)]) -> bool {
    let named = entries.first().and_then(|(_, name)| ident(source, name)) == Some("path");
    named && !matches!(entries.get(1), Some((_, next)) if sign(source, next, "::"))
}

/// The path attributes of the attribute whose bracket group is `group`, in order, and whether it
/// applies a `path` that [`path_value`] does not read.
fn held_paths(
    source: &str,
    tokens: &Tokens,
    hash: &Entry,
    group: usize,
) -> (Vec<PathAttribute>, bool) {
    let attribute = |direct: bool, (cooked, content): (bool, Range<usize>)| PathAttribute {
        hash: hash.range().start,
        line: hash.line(),
        direct,
        cooked,
        target: source[content].to_owned(),
    };
    let held = direct_entries(tokens, Some(group));
    if let Some(value) = path_value(source, &held) {
        return (vec![attribute(true, value)], false);
    }
    let mut lists = match held.as_slice() {
        [(_, name), (list, entry)]
            if ident(source, name) == Some("cfg_attr")
                && bracket(entry) == Some(Bracket::Parenthesis) =>
        {
            vec![*list]
        }
        _ => return (Vec::new(), is_path(source, &held)),
    };
    let (mut values, mut unread) = (Vec::new(), false);
    while let Some(list) = lists.pop() {
        let held = direct_entries(tokens, Some(list));
        let Some(comma) = held.iter().position(|(_, entry)| sign(source, entry, ",")) else {
            continue;
        };
        for chunk in held[comma + 1..].split(|(_, entry)| sign(source, entry, ",")) {
            if let Some(value) = path_value(source, chunk) {
                values.push(value);
            } else if let [(_, name), (nested, entry)] = chunk
                && ident(source, name) == Some("cfg_attr")
                && bracket(entry) == Some(Bracket::Parenthesis)
            {
                lists.push(*nested);
            } else {
                unread |= is_path(source, chunk);
            }
        }
    }
    values.sort_by_key(|(_, content)| content.start);
    let values = values.into_iter().map(|value| attribute(false, value));
    (values.collect(), unread)
}

/// `installed_paths` returns the path attributes that `attribute` gives its item, in order, or
/// `None` where it applies a `path` with a value of another form than one plain string literal: a
/// literal with a suffix, no value or a macro's call. `attribute` is the text of one attribute from
/// its `#` to its `]`, with no comment ahead of the `#`. A `path` in the predicate of a `cfg_attr`,
/// or in the arguments of another attribute, is none.
///
/// # Errors
///
/// `installed_paths` returns the refusal of [`rust_tokens::read`] on `attribute`.
pub(crate) fn installed_paths(
    attribute: &str,
) -> Result<Option<Vec<PathAttribute>>, rust_tokens::Refusal> {
    let tokens = rust_tokens::read(attribute)?;
    let (paths, unread) = match direct_entries(&tokens, None)[..] {
        [(_, hash), (group, _)] => held_paths(attribute, &tokens, hash, group),
        _ => (Vec::new(), false),
    };
    Ok((!unread).then_some(paths))
}

fn declaration_at(
    source: &str,
    tokens: &Tokens,
    items: &[(usize, &Entry)],
    at: usize,
    prefix: &[String],
    scoped: bool,
) -> Option<Declaration> {
    if !keyword(source, items[at].1, "mod") {
        return None;
    }
    let name = ident(source, items.get(at + 1)?.1)?.to_owned();
    let (index, last) = *items.get(at + 2)?;
    let body = match bracket(last) {
        Some(Bracket::Brace) => Some(index),
        None if sign(source, last, ";") => None,
        _ => return None,
    };
    let entry = |at: usize| items[at].1;
    let mut start = at;
    if start >= 1 && keyword(source, entry(start - 1), "pub") {
        start -= 1;
    } else if start >= 2
        && bracket(entry(start - 1)) == Some(Bracket::Parenthesis)
        && keyword(source, entry(start - 2), "pub")
    {
        start -= 2;
    }
    let mut attributes = Vec::new();
    loop {
        if start >= 1 && matches!(entry(start - 1).kind(), Token::DocComment) {
            start -= 1;
        } else if start >= 2
            && bracket(entry(start - 1)) == Some(Bracket::Square)
            && sign(source, entry(start - 2), "#")
        {
            attributes.push((entry(start - 2), items[start - 1].0));
            start -= 2;
        } else {
            break;
        }
    }
    let unusable = |group: usize| {
        let held = direct_entries(tokens, Some(group));
        held.first()
            .is_some_and(|(_, name)| ident(source, name) == Some("path"))
            && path_value(source, &held).is_none()
    };
    let outer = attributes.iter().any(|&(_, group)| unusable(group));
    let paths: Vec<PathAttribute> = attributes
        .into_iter()
        .rev()
        .flat_map(|(hash, group)| held_paths(source, tokens, hash, group).0)
        .collect();
    let held = body.map_or_else(Vec::new, |body| direct_entries(tokens, Some(body)));
    let inner = !paths.iter().any(|path| path.direct)
        && held.windows(3).any(|at| {
            sign(source, at[0].1, "#") && sign(source, at[1].1, "!") && unusable(at[2].0)
        });
    Some(Declaration {
        start: entry(start).range().start,
        end: last.range().end,
        prefix: prefix.to_vec(),
        name,
        keyword: items[at].1.range().start,
        body,
        paths,
        malformed: outer || inner,
        scoped,
        wrapped: false,
    })
}

/// The declaration that the call of [`WRAPPER`] at `at` of `items`, the entries of a module's items,
/// holds, where [`wrapper_call`] reads the call.
fn declaration_in(
    source: &str,
    tokens: &Tokens,
    items: &[(usize, &Entry)],
    at: usize,
    prefix: &[String],
) -> Option<Declaration> {
    let call = wrapper_call(tokens, source, items, at)?;
    Some(Declaration {
        start: items[at - 2].1.range().start,
        end: items[at + 2].1.range().end,
        prefix: prefix.to_vec(),
        name: call.name.strip_prefix("r#").unwrap_or(call.name).to_owned(),
        keyword: call.keyword,
        body: None,
        paths: Vec::new(),
        malformed: false,
        scoped: true,
        wrapped: true,
    })
}

/// Each thread keeps the results of [`rust_tokens::read`] for at most `KEPT` texts.
const KEPT: usize = 16;

type Kept = (String, Result<Rc<Tokens>, rust_tokens::Refusal>);

thread_local! {
    static KEPT_TABLES: RefCell<VecDeque<Kept>> = const { RefCell::new(VecDeque::new()) };
}

fn kept_tokens(source: &str) -> Result<Rc<Tokens>, rust_tokens::Refusal> {
    KEPT_TABLES.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((_, found)) = kept.iter().find(|(text, _)| text == source) {
            return found.clone();
        }
        let found = rust_tokens::read(source).map(Rc::new);
        if kept.len() == KEPT {
            kept.pop_front();
        }
        kept.push_back((source.to_owned(), found.clone()));
        found
    })
}

/// The [`Declarations`] of `source`, or of its text that `production` keeps. With `wraps`, the caller
/// holds [`WRAPPER`] to be defined once in the crate: a call that [`declaration_in`] reads gives its
/// declaration and is no macro, and neither is a definition that [`wrapper_definitions`] holds.
fn declarations(
    source: &str,
    production: Option<&str>,
    wraps: bool,
) -> Result<Declarations, rust_tokens::Refusal> {
    let tokens = kept_tokens(source)?;
    let entries = tokens.entries();
    let (assigned, _) = assigned(source, &tokens);
    let mut sites: BTreeSet<usize> = wrapper_definitions(&tokens, source)
        .into_iter()
        .filter_map(|(name, held)| (wraps && held).then_some(name))
        .collect();
    let live =
        |entry: &Entry| production.is_none_or(|text| in_production(text, entry.range().start));
    let path_attribute = |items: &[(usize, &Entry)], at: usize| {
        let inner = items
            .get(at + 1)
            .is_some_and(|(_, entry)| sign(source, entry, "!"));
        let group = items.get(at + 1 + usize::from(inner))?.0;
        let named = sign(source, items[at].1, "#")
            && bracket(&entries[group]) == Some(Bracket::Square)
            && names_path(source, &tokens, &assigned, group);
        named.then_some((inner, group))
    };
    let mut found = Declarations::default();
    let mut groups: Vec<(Option<usize>, Vec<String>, Reach)> =
        vec![(None, Vec::new(), Reach::Items)];
    while let Some((group, prefix, reach)) = groups.pop() {
        let mut items = direct_entries(&tokens, group);
        items.retain(|(_, entry)| live(entry));
        let mut hidden = BTreeSet::new();
        let mut bodies = BTreeMap::new();
        let mut arguments = BTreeSet::new();
        for at in 0..items.len() {
            found.functions |= group.is_none()
                && keyword(source, items[at].1, "fn")
                && items
                    .get(at + 1)
                    .is_some_and(|(_, next)| ident(source, next).is_some());
            if let Some(held) = macro_tokens(source, &items, at) {
                hidden.insert(held);
                let line = items[at].1.line();
                if held == at + 3 && sites.contains(&items[at + 2].1.range().start) {
                    found.definitions.push((line, items[held].1.range()));
                    continue;
                }
                if wraps
                    && reach == Reach::Items
                    && let Some(declaration) = declaration_in(source, &tokens, &items, at, &prefix)
                {
                    found.calls.push(line);
                    found.items.push(declaration);
                    sites.insert(items[at].1.range().start);
                    continue;
                }
                if let Token::Group { open, close, .. } = items[held].1.kind() {
                    let inside: Vec<usize> = (items[held].0 + 1..entries.len())
                        .take_while(|&index| entries[index].range().start < *close)
                        .filter(|&index| live(&entries[index]))
                        .collect();
                    if held == at + 2
                        && reach == Reach::Items
                        && let Some(path) = item_path(source, &items, at)
                    {
                        let mods: Vec<usize> = inside
                            .iter()
                            .copied()
                            .filter(|&index| keyword(source, &entries[index], "mod"))
                            .collect();
                        let named = |index: usize| {
                            let level = entries[index].group();
                            let beside = |at: usize| {
                                entries
                                    .get(index + at)
                                    .filter(|entry| entry.group() == level)
                            };
                            let name = beside(1)
                                .filter(|entry| {
                                    !KEYWORDS.iter().any(|word| keyword(source, entry, word))
                                })
                                .and_then(|entry| ident(source, entry))?;
                            let body =
                                beside(2).filter(|entry| bracket(entry) == Some(Bracket::Brace));
                            Some((name, body.map(Entry::range)))
                        };
                        let loose: Vec<usize> = mods
                            .iter()
                            .filter(|&&index| named(index).and_then(|(_, body)| body).is_none())
                            .map(|&index| entries[index].range().start)
                            .collect();
                        let unnamed = mods.iter().any(|&index| named(index).is_none());
                        let forms: Forms = mods
                            .iter()
                            .filter_map(|&index| {
                                let (name, body) = named(index)?;
                                let braced = body.is_some_and(|body| {
                                    let next = loose.partition_point(|&start| start < body.start);
                                    loose.get(next).is_none_or(|&start| start >= body.end)
                                });
                                let outer = entries[index].group() == Some(items[held].0);
                                Some((name.to_owned(), braced && !unnamed, outer))
                            })
                            .collect();
                        if !mods.is_empty() || !CLEARED.contains(&path.as_str()) {
                            let module = found.opaque.entry(prefix.join("::")).or_default();
                            module.push(forms);
                        }
                        let spliced = prefix.is_empty()
                            && path == "::core::include"
                            && bracket(items[held].1) == Some(Bracket::Parenthesis)
                            && matches!(inside.as_slice(), [only]
                                if source[entries[*only].range()] == *"\"mod.rs\"")
                            && items
                                .get(held + 1)
                                .is_some_and(|(_, next)| sign(source, next, ";"));
                        if spliced {
                            found.splices.push(items[at].1.range().start);
                        }
                    }
                    let marked = inside.iter().any(|&index| {
                        let entry = &entries[index];
                        if keyword(source, entry, "mod") {
                            return true;
                        }
                        if !sign(source, entry, "#") {
                            return false;
                        }
                        let siblings: Vec<(usize, &Entry)> = (index..entries.len().min(index + 3))
                            .take_while(|&next| entries[next].group() == entry.group())
                            .map(|next| (next, &entries[next]))
                            .collect();
                        path_attribute(&siblings, 0).is_some()
                    });
                    found.macros.push((line, open + 1..*close, marked));
                }
            }
            if sign(source, items[at].1, "#") {
                let inner = items
                    .get(at + 1)
                    .is_some_and(|(_, entry)| sign(source, entry, "!"));
                arguments.insert(at + 1 + usize::from(inner));
                if let Some(&(index, entry)) = items.get(at + 1 + usize::from(inner))
                    && bracket(entry) == Some(Bracket::Square)
                    && (names_path(source, &tokens, &assigned, index) || assigned.any[index])
                {
                    let hash = items[at].1;
                    found.named.push((hash.range().start, hash.line()));
                }
            }
            if let Some((inner, index)) = path_attribute(&items, at) {
                found.attributes += 1;
                if inner && !held_paths(source, &tokens, items[at].1, index).0.is_empty() {
                    found.inner.insert(group);
                }
            }
            let declaration = (reach != Reach::Arguments)
                .then(|| {
                    declaration_at(source, &tokens, &items, at, &prefix, reach == Reach::Items)
                })
                .flatten();
            if let Some(declaration) = declaration {
                if let Some(body) = declaration.body {
                    bodies.insert(body, declaration.name.clone());
                }
                found.items.push(declaration);
            }
        }
        for (at, &(index, entry)) in items.iter().enumerate() {
            if bracket(entry).is_some() && !hidden.contains(&at) {
                let mut inside = prefix.clone();
                inside.extend(bodies.get(&index).cloned());
                let attributed = arguments.contains(&at) && bracket(entry) == Some(Bracket::Square);
                let within = if reach == Reach::Arguments || attributed {
                    Reach::Arguments
                } else if bodies.contains_key(&index) {
                    reach
                } else {
                    Reach::Code
                };
                groups.push((Some(index), inside, within));
            }
        }
    }
    found.items.sort_by_key(|declaration| declaration.start);
    found.macros.sort_by_key(|(_, tokens, _)| tokens.start);
    found.assigned = assigned;
    if production.is_none() && source.contains(WRAPPER) {
        let named = |entry: &&Entry| ident(source, entry) == Some(WRAPPER);
        let strays = entries.iter().filter(named);
        let strays = strays.filter(|entry| !sites.contains(&entry.range().start));
        found.strays = strays.map(Entry::line).collect();
    }
    Ok(found)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    Full,
    Live,
    Lookup,
}

#[derive(Default)]
struct Modules {
    /// Whether the module file holds a call that [`declaration_in`] reads.
    called: bool,
    loads: Loads,
    inline: BTreeMap<String, bool>,
    undecided: BTreeSet<String>,
    names: BTreeSet<String>,
    moved: bool,
    opaque: BTreeMap<String, Vec<Forms>>,
    recorded: BTreeMap<String, String>,
    bare: BTreeSet<String>,
    kin: BTreeMap<String, Vec<Spelling>>,
}

/// How [`modules`] interprets the calls that [`declaration_in`] reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Calls {
    /// Each call is its enclosed declaration.
    Declared,
    /// [`modules`] treats each call as opaque.
    Stopped,
    /// [`modules`] treats each call as opaque and refuses it.
    Refused,
}

/// Whether the scope rule reads the names of `declaration` and of the inline modules around it:
/// each holds letters, numbers and `_` alone, and no U+212A.
fn readable(declaration: &Declaration) -> bool {
    let words = |name: &String| name.chars().all(|c| is_word(c) && c != '\u{212a}');
    declaration
        .prefix
        .iter()
        .chain([&declaration.name])
        .all(words)
}

/// Whether the path attribute at `index` of `declaration` pairs with it in `text`: it is the
/// declaration's first direct path attribute with a cooked literal, [`DECLARED`] matches from its
/// `#` to the declaration's end, and `starts`, the starts of the matches of [`DECLARED`] over the
/// whole of `text`, holds that `#`.
fn pairs(text: &str, starts: &BTreeSet<usize>, declaration: &Declaration, index: usize) -> bool {
    let first = declaration
        .paths
        .iter()
        .position(|attribute| attribute.direct && attribute.cooked);
    let span = declaration.paths[index].hash..declaration.end;
    Some(index) == first
        && starts.contains(&span.start)
        && DECLARED
            .find(&text[span.clone()])
            .is_some_and(|whole| whole.start() == 0 && whole.end() == span.len())
}

/// What [`placed`] returns for `target`, a path attribute's literal on line `line` of `module`,
/// joined to the directory `base`. The refusal names the attribute's place, its target's lexical
/// normal form and the literal.
fn aimed(
    root: &Path,
    module: &str,
    line: usize,
    base: &str,
    target: &str,
) -> Result<Option<String>, Outside> {
    let recorded = under(base, target);
    placed(root, &recorded).map_err(|outside| {
        outside.named(format!(
            "{module}:{line}: the target {} of the path attribute {}",
            normpath(&recorded),
            Text::from(target).repr()
        ))
    })
}

fn modules(
    root: &Path,
    module: &str,
    child: &str,
    source: &str,
    reading: Reading,
    calls: Calls,
) -> Result<Modules, SourceRefusal> {
    let live = reading == Reading::Live;
    let lookup = reading == Reading::Lookup;
    let (text, mut view): (Cow<'_, str>, String) = if live {
        let (text, view) = blanked(source);
        (Cow::Owned(text), view)
    } else {
        (Cow::Borrowed(source), code(source))
    };
    let mut read = declarations(source, live.then_some(&*text), calls != Calls::Refused)
        .map_err(SourceRefusal::Tokens)?;
    if calls == Calls::Stopped {
        read.items.retain(|declaration| !declaration.wrapped);
    }
    if live {
        let tokens = kept_tokens(source).map_err(SourceRefusal::Tokens)?;
        lexed_alike(source, &tokens).map_err(|line| SourceRefusal::Apart { line })?;
    }
    let mut found = Modules {
        called: !read.calls.is_empty(),
        moved: read.inner.contains(&None),
        ..Modules::default()
    };
    for (line, tokens, marked) in &read.macros {
        let held = &view[tokens.clone()];
        if *marked || mod_keywords(held).next().is_some() || !applied_paths(held).is_empty() {
            found.loads.refusals.push(Refusal::scope(format!(
                "{module}:{line}: a module declaration inside a macro's tokens, which the scope rule \
                 cannot read"
            )));
        }
        let blanked = blank(held);
        view.replace_range(tokens.clone(), &blanked);
    }
    let starts: BTreeSet<usize> = DECLARED
        .find_iter(&text)
        .map(|whole| whole.start())
        .filter(|&start| view.as_bytes()[start] == b'#')
        .collect();
    let mut paired = 0;
    let mut forms: BTreeMap<String, bool> = BTreeMap::new();
    for declaration in &read.items {
        if lookup && !declaration.scoped {
            continue;
        }
        if !lookup && !readable(declaration) {
            let refusal = Refusal::scope(format!(
                "{module}:{}: a module declaration whose name the scope rule cannot read",
                line_of(source, declaration.start)
            ));
            if !found.loads.refusals.contains(&refusal) {
                found.loads.refusals.push(refusal);
            }
            continue;
        }
        let inside = &declaration.prefix;
        let nested = inside.join("/");
        let base = if inside.is_empty() {
            parent(module)
        } else {
            joined(child, &nested)
        };
        let spelled = if inside.is_empty() {
            directory(module)
        } else {
            under(child, &nested)
        };
        let mut names = inside.clone();
        names.push(declaration.name.clone());
        let name = names.join("::");
        if lookup {
            found.names.insert(name.clone());
        }
        if declaration.malformed {
            found.undecided.insert(name.clone());
        }
        let first = forms.insert(name.clone(), declaration.wrapped);
        if first.is_some_and(|wrapped| wrapped != declaration.wrapped) {
            found.undecided.insert(name.clone());
        }
        if let Some(body) = declaration.body {
            let pathed = found.inline.entry(name).or_default();
            *pathed |= !declaration.paths.is_empty() || read.inner.contains(&Some(body));
            continue;
        }
        if let Some(at) = declaration
            .paths
            .iter()
            .position(|attribute| attribute.direct)
        {
            let target = &declaration.paths[at].target;
            let spelling = under(&spelled, target);
            let differs = found
                .recorded
                .insert(name.clone(), spelling.clone())
                .is_some_and(|first| first != spelling);
            if differs
                || declaration.paths[..at]
                    .iter()
                    .any(|attribute| attribute.target != *target)
            {
                found.undecided.insert(name.clone());
            }
        } else {
            found.bare.insert(name.clone());
            let home = joined(child, &nested);
            let file = &declaration.name;
            for candidate in [format!("{file}.rs"), format!("{file}/mod.rs")] {
                let candidate = joined(&home, &candidate);
                if !lookup {
                    found.loads.led[0].extend(led(root, &candidate));
                }
                found.loads.bare.insert(candidate);
            }
        }
        for (index, attribute) in declaration.paths.iter().enumerate() {
            let pair = pairs(&text, &starts, declaration, index);
            paired += usize::from(pair);
            let target = attribute.target.as_str();
            if attribute.cooked && target.contains('\\') {
                found.loads.refusals.push(Refusal::scope(format!(
                    "{module}:{}: the path attribute holds an escape the scope rule cannot read",
                    attribute.line
                )));
                found.undecided.insert(name.clone());
                continue;
            }
            let place = aimed(root, module, attribute.line, &base, target);
            match &place {
                Ok(Some(place)) if pair && !lookup => {
                    found.loads.led[1].extend(led(root, place));
                    let declared = found.loads.attributed.entry(place.clone()).or_default();
                    declared.insert(name.clone());
                }
                Err(outside) if pair && !lookup => {
                    found.loads.outside.get_or_insert_with(|| outside.clone());
                }
                _ => {}
            }
            let spelling = (under(&spelled, target), place);
            let kin = found.kin.entry(folded(&name)).or_default();
            kin.push(spelling.clone());
            let spellings = found.loads.written.entry(name.clone()).or_default();
            spellings.push(spelling);
        }
    }
    if !lookup && (applied_paths(&view).len() != paired || read.attributes != paired) {
        found.loads.refusals.push(Refusal::scope(format!(
            "{module} holds a path attribute the scope rule cannot read"
        )));
    }
    found.opaque = read.opaque;
    Ok(found)
}

fn no_rust(file: &str, refusal: &SourceRefusal) -> Unread {
    Unread::NoRust {
        file: file.to_owned(),
        line: refusal.line(),
        reason: refusal.to_string(),
    }
}

fn refused(module: &str, refusal: &SourceRefusal) -> Loads {
    Loads {
        refusals: vec![Refusal::scope(no_rust(module, refusal).to_string())],
        ..Loads::default()
    }
}

#[cfg(test)]
fn loads(root: &Path, module: &str, child: &str, source: &str, live: bool) -> Loads {
    let reading = if live { Reading::Live } else { Reading::Full };
    modules(root, module, child, source, reading, Calls::Declared)
        .map_or_else(|refusal| refused(module, &refusal), |found| found.loads)
}

/// Whether each file of [`WRAPPERS`] that `text_at` reads holds `::core::include!("mod.rs");` as
/// its sole top-level opaque item invocation. With `like`, every top-level module declaration has a
/// name that `like` rejects. Without it, for a test named at the crate root, a top-level `fn` before
/// a name makes `wrapped` return `Ok(false)`. `wrapped` also returns `Ok(false)` when `text_at`
/// returns `Ok(None)` for a wrapper.
///
/// # Errors
///
/// The refusal of `text_at`, and [`Unread::NoRust`] when the token reader refuses a wrapper.
fn wrapped(
    text_at: impl Fn(&str) -> Result<Option<String>, Unread>,
    like: Option<&dyn Fn(&str) -> bool>,
) -> Result<bool, Unread> {
    for wrapper in WRAPPERS {
        let file = under(CRATE, wrapper);
        let Some(text) = text_at(&file)? else {
            return Ok(false);
        };
        let held = declarations(&text, None, false)
            .map_err(|refusal| no_rust(&file, &SourceRefusal::Tokens(refusal)))?;
        let vetoed = like.map_or(held.functions, |like| {
            let named = |declaration: &Declaration| {
                declaration.scoped && declaration.prefix.is_empty() && like(&declaration.name)
            };
            held.items.iter().any(named)
        });
        if held.opaque.get("").map_or(0, Vec::len) != 1 || held.splices.len() != 1 || vetoed {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The module file that holds loom test `test`, with its text, or `None` where the tokens of the
/// module files on the test's path leave that file undecided.
///
/// The walk starts at the crate's `mod.rs` and seeks each module of the test's path among the items
/// at file scope or in the current inline module. The walk follows a unique match when the
/// containing module has no opaque macro invocations among its items. A module that nothing
/// declares under an entered inline module ends the walk in the enclosing file when the inline
/// module has no opaque invocation, or when the undeclared module is last in the path and the inline
/// module's one opaque invocation meets three conditions. Among the direct entries of its group,
/// `mod` precedes a name whose [`folded`] value equals the undeclared module's and a brace group. At
/// every depth of its tokens, each `mod` precedes a name. At every depth, each `mod` before a name
/// [`folded`] equal to the module's or, for a module's name outside ASCII, before a name outside
/// ASCII, precedes that name and a brace group in which each `mod` precedes a name and a brace
/// group. All other combinations of matching declarations and opaque invocations yield `None`. The
/// walk uses tokens as written, including `cfg` attributes and macro invocations. The walk returns a
/// newly reached file before reading its declarations if the path is exhausted on entry. At the
/// crate root the walk follows a unique match when each file of [`WRAPPERS`] is readable and holds
/// `::core::include!("mod.rs");` as the one opaque item invocation at its top. [`wrapped`] vetoes a
/// wrapper whose top declares a module with a name equal to the match's once U+212A reads as `K`, or
/// outside ASCII where the match's is. For a test named at the crate root the walk returns `mod.rs`
/// when every wrapper is readable and has that include as its sole opaque top-level item invocation,
/// and `None` when any wrapper has `fn` before a name among its top-level entries. The walk enters
/// the first of a bare declaration's two candidate files that it can read, and the first candidate
/// when both reads fail. A read of `mod.rs`, of a wrapper or of the file the walk enters that fails
/// without one of the errors below yields `None`. The walk also returns `None` where [`placed`]
/// returns `Ok(None)`, or where a module name the walk examines contains `/`.
///
/// A call of [`WRAPPER`] that [`declaration_in`] reads counts as the declaration it holds where
/// [`Survey::wraps`] is true for the checkout, and as an opaque invocation everywhere else. A name that one
/// scope declares both plain and in such a call yields `None`.
///
/// # Errors
///
/// [`Unread::Outside`] when the walk cannot establish that a path or a path attribute's target stays
/// within the checkout, and [`Unread::NoRust`] when the token reader refuses a module file whose
/// declarations the walk reads or a file the walk reads holds a lone `\r`.
pub fn module_file(
    test: &str,
    root: &Path,
    read: Reader<'_>,
) -> Result<Option<(String, String)>, Unread> {
    module_file_under(test, root, read, None)
}

/// [`module_file`] with `wraps` as the value of [`Scope::wraps`] for the same checkout and reader. With
/// `None`, the walk surveys `root` itself.
///
/// # Errors
///
/// The errors of [`module_file`].
pub(super) fn module_file_under(
    test: &str,
    root: &Path,
    read: Reader<'_>,
    mut wraps: Option<bool>,
) -> Result<Option<(String, String)>, Unread> {
    let walked = RefCell::new(BTreeMap::<String, String>::new());
    let text_at = |path: &str| {
        let Some(placed) = placed(root, path).map_err(Unread::Outside)? else {
            return Ok(None);
        };
        match confined_text(root, &placed, read) {
            Ok(text) => {
                walked.borrow_mut().insert(placed, text.clone());
                Ok(Some(text))
            }
            Err(error) => match SourceRefusal::of(&error) {
                Some(refusal) => Err(no_rust(path, refusal)),
                None => Outside::from_error(error)
                    .map_or(Ok(None), |outside| Err(Unread::Outside(outside))),
            },
        }
    };
    let survey = || {
        let read = |path: &str| {
            let walked = walked.borrow().get(path).cloned();
            walked.map_or_else(|| read_decoded(root, path), Ok)
        };
        surveyed(root, root, &read, workers()).is_ok_and(|survey| survey.wraps)
    };
    let mut names: Vec<&str> = test.split("::").collect();
    names.pop();
    let mut names = names.as_slice();
    let mut home = CRATE.to_owned();
    let mut path = under(&home, "mod.rs");
    let mut by_path = false;
    let mut at_root = true;
    loop {
        let Some(text) = text_at(&path)? else {
            return Ok(None);
        };
        if names.is_empty() {
            let held = !at_root || wrapped(text_at, None)?;
            return Ok(held.then_some((path, text)));
        }
        let read = |calls: Calls| {
            modules(root, &path, &home, &text, Reading::Lookup, calls)
                .map_err(|refusal| no_rust(&path, &refusal))
        };
        let mut declared = read(Calls::Declared)?;
        if declared.called && !*wraps.get_or_insert_with(survey) {
            declared = read(Calls::Refused)?;
        }
        let mut pathed = declared.moved && !by_path;
        let mut prefix: Vec<&str> = Vec::new();
        let (chosen, next, moved_here) = loop {
            let Some((&first, rest)) = names.split_first() else {
                return Ok(Some((path, text)));
            };
            let first = first.strip_prefix("r#").unwrap_or(first);
            if first.contains('/') {
                return Ok(None);
            }
            let mut within = prefix.clone();
            within.push(first);
            let key = within.join("::");
            let head = prefix
                .iter()
                .map(|name| format!("{name}::"))
                .collect::<String>();
            let spellings = declared
                .loads
                .written
                .get(&key)
                .map_or(&[][..], Vec::as_slice);
            let inline = declared.inline.get(&key).copied();
            if pathed && !spellings.is_empty() {
                for (recorded, place) in declared.kin.get(&folded(&key)).into_iter().flatten() {
                    if let Err(outside) = place
                        && recorded.starts_with('/')
                    {
                        return Err(Unread::Outside(outside.clone()));
                    }
                }
                return Ok(None);
            }
            let mut places = BTreeSet::new();
            for (_, place) in spellings {
                places.insert(place.clone().map_err(Unread::Outside)?);
            }
            let sought = folded(first);
            let alike = |name: &str| {
                !name.contains("::")
                    && (folded(name) == sought || (!name.is_ascii() && !first.is_ascii()))
            };
            let spelled_otherwise = declared
                .names
                .range(head.clone()..)
                .map_while(|name| name.strip_prefix(&head))
                .any(|name| name != first && alike(name));
            if spelled_otherwise {
                for (recorded, place) in declared.kin.get(&folded(&key)).into_iter().flatten() {
                    if let Err(outside) = place
                        && (!pathed || recorded.starts_with('/'))
                    {
                        return Err(Unread::Outside(outside.clone()));
                    }
                }
                return Ok(None);
            }
            if declared.undecided.contains(&key) {
                return Ok(None);
            }
            let bare = declared.bare.contains(&key);
            let opaque = declared
                .opaque
                .get(&prefix.join("::"))
                .map_or(&[][..], Vec::as_slice);
            let emitted = || {
                let [forms] = opaque else {
                    return false;
                };
                rest.is_empty()
                    && forms
                        .iter()
                        .any(|(name, _, outer)| *outer && folded(name) == sought)
                    && forms
                        .iter()
                        .all(|(name, braced, _)| *braced || !alike(name))
            };
            match places.len() + usize::from(bare) + usize::from(inline.is_some()) {
                0 if !prefix.is_empty() && (opaque.is_empty() || emitted()) => {
                    return Ok(Some((path, text)));
                }
                1 if opaque.is_empty() => {}
                _ => return Ok(None),
            }
            if at_root && prefix.is_empty() && !wrapped(text_at, Some(&alike))? {
                return Ok(None);
            }
            names = rest;
            if let Some(on) = inline {
                pathed |= on;
                prefix = within;
                continue;
            }
            if pathed {
                return Ok(None);
            }
            let base = if prefix.is_empty() {
                home.clone()
            } else {
                under(&home, &prefix.join("/"))
            };
            let files: Vec<String> = match spellings.first() {
                None => vec![
                    under(&base, &format!("{first}.rs")),
                    under(&base, &format!("{first}/mod.rs")),
                ],
                Some((recorded, _)) => vec![recorded.clone()],
            };
            let mut chosen = None;
            for file in &files {
                if text_at(file)?.is_some() {
                    chosen = Some(file.clone());
                    break;
                }
            }
            let chosen = chosen.unwrap_or_else(|| files[0].clone());
            let next = if spellings.is_empty() {
                under(&base, first)
            } else {
                directory(&chosen)
            };
            break (chosen, next, !spellings.is_empty());
        };
        home = next;
        path = chosen;
        by_path = moved_here;
        at_root = false;
    }
}

/// The text of the model source [`module_file`] finds for loom test `test`.
///
/// # Errors
///
/// The refusal of [`module_file`].
pub fn module_source(test: &str, root: &Path, read: Reader<'_>) -> Result<Option<String>, Unread> {
    Ok(module_file(test, root, read)?.map(|(_, text)| text))
}

fn message_commas(name: &str) -> Option<usize> {
    match name {
        "assert" | "debug_assert" => Some(1),
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => Some(2),
        "panic" | "unreachable" => Some(0),
        _ => None,
    }
}

/// The message literals of `text`, each with the line of its assertion, panic or `expect`, in the
/// order of their literals.
///
/// # Errors
///
/// `diagnostic_sites` returns the token reader's error if the reader rejects `text`.
pub fn diagnostic_sites(text: &str) -> Result<Vec<(String, usize)>, rust_tokens::Refusal> {
    Ok(message_literals(text)?.0)
}

fn string(entry: &Entry) -> Option<Range<usize>> {
    match entry.kind() {
        Token::Literal {
            kind:
                LiteralKind::Str
                | LiteralKind::RawStr
                | LiteralKind::ByteStr
                | LiteralKind::RawByteStr
                | LiteralKind::CStr
                | LiteralKind::RawCStr,
            content: Some(content),
        } => Some(content.clone()),
        _ => None,
    }
}

/// The message literals of a text, each with the line of its assertion, panic or `expect`, and the
/// text's candidate literals: the contents of the string literals that stand in a group which
/// yields no message, directly or in the body of a macro repetition there. A candidate may be the
/// message of its group: the group holds a [`Members::fragment`], a fragment or the operator of a
/// repetition stands in the place of its macro's or its callee's name, or it is the group of an
/// `expect` call that holds a [`Members::attribute`]. The matcher of a `macro_rules!` arm matches
/// input tokens, so `message_literals` skips a group inside it when collecting candidates.
pub type Messages = (Vec<(String, usize)>, Vec<String>);

/// `message_literals` tokenizes `text` once. A message is the one-entry string literal at the
/// message argument of `assert!`, `debug_assert!` and their `_eq` and `_ne` forms, of `panic!` and
/// `unreachable!`, and of a `.expect(..)` call, where [`Members::split`] gives that argument.
///
/// # Errors
///
/// `message_literals` returns the token reader's error if the reader rejects `text`.
pub fn message_literals(text: &str) -> Result<Messages, rust_tokens::Refusal> {
    let tokens = rust_tokens::read(text)?;
    let groups = tokens
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches!(entry.kind(), Token::Group { .. }))
        .map(|(index, _)| Some(index));
    let (mut found, mut unsplit) = (Vec::new(), Vec::new());
    for holder in std::iter::once(None).chain(groups) {
        let around = Members::new(text, direct_entries(&tokens, holder));
        for at in 0..around.len() {
            let Some(Token::Group { bracket, .. }) = around.entry(at).map(|entry| entry.kind())
            else {
                continue;
            };
            let bang = at
                .checked_sub(1)
                .filter(|&bang| around.sign(bang) == Some("!"));
            let (Some(name), Some(group)) = (bang.unwrap_or(at).checked_sub(1), around.index(at))
            else {
                continue;
            };
            let fragment = around.expands(name);
            let call = bang.is_none() && *bracket == Bracket::Parenthesis;
            let method = call
                && name
                    .checked_sub(1)
                    .is_some_and(|dot| around.sign(dot) == Some("."));
            let commas = match (bang, around.ident(name)) {
                (Some(_), _) if fragment => None,
                (Some(_), Some(name)) => match message_commas(name) {
                    Some(commas) => Some(commas),
                    None => continue,
                },
                (None, _) if call && fragment => None,
                (None, Some("expect")) if method => Some(0),
                _ => continue,
            };
            let members = Members::new(text, direct_entries(&tokens, Some(group)));
            let message = commas.and_then(|commas| {
                let arguments = members.split();
                let argument = arguments.get(commas).filter(|range| range.len() == 1)?;
                string(members.entry(argument.start)?)
            });
            let dropped = bang.is_none() && members.attribute().is_some();
            let unsure = commas.is_none() || dropped || members.fragment().is_some();
            match (message, around.entry(name)) {
                (Some(content), Some(entry)) => {
                    found.push((content.start, text[content].to_owned(), entry.line()));
                }
                _ if unsure && !in_matcher(text, &tokens, group) => {
                    let mut bodies = vec![members];
                    while let Some(body) = bodies.pop() {
                        for at in 0..body.len() {
                            let Some(entry) = body.entry(at) else {
                                continue;
                            };
                            if let Some(content) = string(entry) {
                                unsplit.push(text[content].to_owned());
                            }
                            let repeated = self::bracket(entry) == Some(Bracket::Parenthesis)
                                && at.checked_sub(1).and_then(|dollar| body.sign(dollar))
                                    == Some("$");
                            if let (true, Some(index)) = (repeated, body.index(at)) {
                                let held = direct_entries(&tokens, Some(index));
                                bodies.push(Members::new(text, held));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    found.sort_by_key(|&(start, ..)| start);
    let found = found
        .into_iter()
        .map(|(_, content, line)| (content, line))
        .collect();
    Ok((found, unsplit))
}

/// (path, line) of the one assertion, panic or `expect` in the model source of loom test `test` whose
/// message literal holds `failure`, or `None` when no model source or other than one such literal
/// stands there, or when a candidate literal of [`message_literals`] holds `failure` too.
///
/// # Errors
///
/// The refusal of [`module_file`]. A model source the token reader refuses gives [`Unread::NoRust`]
/// with the source's path, the refusal's line and its reason.
pub fn loom_site(
    test: &str,
    failure: &str,
    root: &Path,
    read: Reader<'_>,
) -> Result<Option<(String, usize)>, Unread> {
    let Some((path, text)) = module_file(test, root, read)? else {
        return Ok(None);
    };
    let (sites, unsplit) = message_literals(&text).map_err(|refusal| Unread::NoRust {
        file: path.clone(),
        line: refusal.line(),
        reason: refusal.reason().to_string(),
    })?;
    let lines: Vec<usize> = sites
        .into_iter()
        .filter(|(content, _)| content.contains(failure))
        .map(|(_, line)| line)
        .collect();
    Ok(match lines.as_slice() {
        [line] if !unsplit.iter().any(|content| content.contains(failure)) => Some((path, *line)),
        _ => None,
    })
}

/// The contents of the `c"..."` literals of `text` that are the last argument of a `check!` call, its
/// message, as [`check_sites`] finds them.
pub fn c_literals(text: &str) -> Vec<String> {
    check_sites(text)
        .into_iter()
        .map(|(content, _)| content)
        .collect()
}

/// Whether `c` can be part of a name that ends where a `check` or a `c` prefix starts: an ASCII
/// letter, digit or `_`, and every character outside ASCII that is no white space of
/// [`LEXER_SPACE`]. The rule reads no table of letters, so it gives one answer wherever it is held.
fn joins_a_name(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        !LEXER_SPACE.contains(c)
    }
}

/// `text` as the check scan reads it, each offset kept: a comment of `lexemes` is spaces, and a
/// string or char literal is quote marks, one for each byte, so a literal is neither white space nor
/// a bracket.
fn marked(text: &str, lexemes: &[(Lexeme, usize, usize)]) -> String {
    let mut view = String::with_capacity(text.len());
    let mut index = 0;
    for &(kind, start, end) in lexemes {
        view.push_str(&text[index..start]);
        if matches!(kind, Lexeme::String | Lexeme::Char) {
            view.push_str(&"\"".repeat(end - start));
        } else {
            view.push_str(&blank(&text[start..end]));
        }
        index = end;
    }
    view.push_str(&text[index..]);
    view
}

/// The offset of the name of the `check!` call whose bracket opens at `open` in `view`, a text that
/// [`marked`] gives: the bracket is `(`, `[` or `{`, only white space of [`LEXER_SPACE`] and comments
/// stand between it, the `!` and the name `check`, and no character that [`joins_a_name`] stands
/// before the name.
fn check_name(view: &str, open: usize) -> Option<usize> {
    let spaced = |text: &str| -> usize { text.trim_end_matches(|c| LEXER_SPACE.contains(c)).len() };
    if !matches!(view.as_bytes()[open], b'(' | b'[' | b'{') {
        return None;
    }
    let bang = view[..spaced(&view[..open])].strip_suffix('!')?;
    let name = bang[..spaced(bang)].strip_suffix(CHECK)?;
    (!name.chars().next_back().is_some_and(joins_a_name)).then_some(name.len())
}

/// (content, line) of each `c"..."` literal of `text` that is the last argument of a `check!` call
/// outside comments and literals, its message: the `c` stands right before the quote with no character
/// that [`joins_a_name`] before it, the literal's innermost open bracket is the `(`, `[` or `{` of a
/// `check!`, as [`check_name`] reads it, and between the literal and the bracket that closes the call,
/// `)`, `]` or `}` as it opened, stand only white space, comments and at most one comma. White space is the lexer's, [`LEXER_SPACE`], and a string or char literal is
/// none, wherever it stands. The line is that of the macro's name, counted by the line feeds before
/// it, where a failed check reports its location.
pub fn check_sites(text: &str) -> Vec<(String, usize)> {
    let lexemes = lexemes(text);
    let view = marked(text, &lexemes);
    let mut found = Vec::new();
    for &(kind, start, end) in &lexemes {
        let prefixed = kind == Lexeme::String
            && text.as_bytes()[start] == b'"'
            && start > 0
            && text.as_bytes()[start - 1] == b'c'
            && !text[..start - 1]
                .chars()
                .next_back()
                .is_some_and(joins_a_name);
        if !prefixed {
            continue;
        }
        let Some(open) = opener(&view, start) else {
            continue;
        };
        let Some(name) = check_name(&view, open) else {
            continue;
        };
        let closer = match view.as_bytes()[open] {
            b'(' => ')',
            b'[' => ']',
            _ => '}',
        };
        let closed = LAST_ARGUMENT.find(&view[end..]);
        if closed.is_some_and(|closed| closed.as_str().ends_with(closer)) {
            found.push((text[start + 1..end - 1].to_owned(), line_of(text, name)));
        }
    }
    found
}

/// The line of each `check`, `!` and opening bracket of `text` outside comments and literals: the name
/// with no character that [`joins_a_name`] before it, then `!`, then `(`, `[` or `{`, with only white
/// space of [`LEXER_SPACE`] and comments between the three.
fn check_heads(text: &str) -> Vec<usize> {
    let view = marked(text, &lexemes(text));
    let spaced = |rest: &'_ str| -> usize {
        rest.len() - rest.trim_start_matches(|c| LEXER_SPACE.contains(c)).len()
    };
    let mut found = Vec::new();
    for (at, _) in view.match_indices(CHECK) {
        let rest = &view[at + CHECK.len()..];
        let Some(rest) = rest[spaced(rest)..].strip_prefix('!') else {
            continue;
        };
        let edged = !view[..at].chars().next_back().is_some_and(joins_a_name);
        if edged && rest[spaced(rest)..].starts_with(['(', '[', '{']) {
            found.push(line_of(text, at));
        }
    }
    found
}

/// The line of the first place where `text` gives `check` another name, outside comments and
/// literals: the name `check` with no character that [`joins_a_name`] before it, then `as`, then a
/// name other than `_`, with white space of [`LEXER_SPACE`] or comments between the three. An import
/// such as `use crate::check::check as verify;` is one, alone or in a braced list.
fn renamed(text: &str) -> Option<usize> {
    let view = marked(text, &lexemes(text));
    let spaced = |rest: &'_ str| -> Option<usize> {
        let space = rest.len() - rest.trim_start_matches(|c| LEXER_SPACE.contains(c)).len();
        (space > 0).then_some(space)
    };
    let named = |at: usize| -> Option<()> {
        if view[..at].chars().next_back().is_some_and(joins_a_name) {
            return None;
        }
        let rest = &view[at + CHECK.len()..];
        let rest = rest[spaced(rest)?..].strip_prefix("as")?;
        let rest = &rest[spaced(rest)?..];
        let name: String = rest.chars().take_while(|&c| joins_a_name(c)).collect();
        (!name.is_empty() && name != "_").then_some(())
    };
    view.match_indices(CHECK)
        .find(|&(at, _)| named(at).is_some())
        .map(|(at, _)| line_of(text, at))
}

/// Why a kernel text gives a `check!` message no line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsited {
    /// The text starts, behind a byte order mark or none, with `#!` and not with `#![`. The compiler
    /// drops such a first line, which this scan reads as code, unless white space or comments that
    /// are no doc comments lead from the `#!` to a `[`; that spelling of an inner attribute is
    /// refused with the rest.
    Interpreter,
    /// The text gives `check` another name with `as` on this line, as [`renamed`] reads it, so a
    /// call of the macro can stand under a name this scan does not read.
    Renamed(usize),
    /// Other than one invocation carries the message: their count.
    Count(usize),
    /// The one invocation that carries the message stands on this line with another `check`, `!` and
    /// opening bracket, so a failure at the line names no one check.
    Shared(usize),
}

/// The line of the one `check!` invocation of `text` that carries `message`, as [`check_sites`] finds
/// it, where that line holds no other `check`, `!` and opening bracket outside comments and literals.
/// A message of `None`, one with no form as UTF-8, is carried by no invocation.
///
/// # Errors
///
/// Why the message has no such line, as [`Unsited`] says: the first line and then another name of
/// `check` are tested ahead of the count, for every message.
pub fn check_site(text: &str, message: Option<&str>) -> Result<usize, Unsited> {
    let code = text.strip_prefix('\u{feff}').unwrap_or(text);
    if code.starts_with("#!") && !code.starts_with("#![") {
        return Err(Unsited::Interpreter);
    }
    if let Some(line) = renamed(text) {
        return Err(Unsited::Renamed(line));
    }
    let lines: Vec<usize> = check_sites(text)
        .into_iter()
        .filter(|(content, _)| Some(content.as_str()) == message)
        .map(|(_, line)| line)
        .collect();
    let &[line] = lines.as_slice() else {
        return Err(Unsited::Count(lines.len()));
    };
    if check_heads(text).iter().filter(|&&at| at == line).count() > 1 {
        return Err(Unsited::Shared(line));
    }
    Ok(line)
}

/// The text of each Rust source of the kernel package at `package`, keyed by its path relative to
/// `package`, as [`kernel_sources`] reads it, with `\r\n` and a lone `\r` read as `\n`.
///
/// # Errors
///
/// The errors of [`kernel_sources`].
pub fn kernel_texts(package: &Path, root: &Path) -> io::Result<BTreeMap<String, String>> {
    Ok(kernel_sources(package, root)?
        .into_iter()
        .map(|(path, text)| (path, newlines(text)))
        .collect())
}

/// The text of each Rust source of the kernel package at `package` as its bytes decode, keyed by its
/// path relative to `package`: each regular file, or link to one, under it named `*.rs`, with build
/// state under a `target` component aside. A directory named like a source is passed over, as is a link
/// that loops.
///
/// The package and each source stand under the checkout `root`, as [`within`] decides it: the package
/// is asked before it is listed, and each source, in the order of its path, before any source is read
/// and whatever stands where a link leads. Build state is not asked.
///
/// # Errors
///
/// `kernel_sources` returns an error of [`walk`] or [`is_file`], the error of [`Outside::into_error`]
/// for the package or the first source that [`within`] refuses, the error of reading a source, of kind
/// [`io::ErrorKind::InvalidData`] for one that is no UTF-8, and an error of that kind for a path that
/// is no UTF-8.
pub fn kernel_sources(package: &Path, root: &Path) -> io::Result<BTreeMap<String, String>> {
    within(root, package).map_err(Outside::into_error)?;
    let mut listed: Vec<PathBuf> = walk(package)?
        .into_iter()
        .filter(|path| named_rs(path))
        .collect();
    listed.sort();
    let mut sources = Vec::new();
    for path in listed {
        if under_target(&path, package) {
            is_file(&path)?;
            continue;
        }
        within(root, &path).map_err(Outside::into_error)?;
        if is_file(&path)? {
            sources.push(path);
        }
    }
    let mut texts = BTreeMap::new();
    for path in sources {
        let relative = path.strip_prefix(package).unwrap_or(&path);
        texts.insert(text_of(relative)?, std::fs::read_to_string(&path)?);
    }
    Ok(texts)
}

/// The `scope file` refusals of what makes the `#[path]` includes of each kernel source in `kernels`
/// differ from what [`INCLUDED`] reads, the sources in the order of their paths as text, each named as
/// `<package name>/<path>`: the name `include` in its code, a path attribute in its code that the
/// scanner misses, a scanner match outside its code, an include path that holds a backslash, and an
/// include that resolves inside `package` to no source of `kernels`.
///
/// # Errors
///
/// `include_defects` returns the error of [`resolve`] for `package` or for an include path, which
/// refuses one whose lookup meets a link loop.
pub fn include_defects(
    package: &Path,
    kernels: &BTreeMap<String, String>,
) -> io::Result<Vec<Refusal>> {
    let mut defects = Vec::new();
    let package_name = match package.components().next_back() {
        Some(Component::Normal(name)) => name.to_string_lossy().into_owned(),
        Some(Component::ParentDir) => "..".to_owned(),
        _ => String::new(),
    };
    for (path, text) in kernels {
        let view = code(text);
        let live: BTreeSet<usize> = path_attributes(&view)
            .into_iter()
            .map(|(start, _)| start)
            .collect();
        let mut read = BTreeMap::new();
        for found in INCLUDED.captures_iter(text) {
            let whole = found.get_match();
            let hash = whole.start() + whole.as_str().find('#').expect("INCLUDED holds `#`");
            read.insert(hash, found.get(1).expect("INCLUDED has group 1").as_str());
        }
        let place = |offset: usize| format!("{package_name}/{path}:{}", line_of(text, offset));
        for found in bounded_iter(&INCLUDE, &view) {
            defects.push(Refusal::scope(format!(
                "{}: an include! macro, whose source the scope rule does not read",
                place(found.get_match().start())
            )));
        }
        for offset in live.iter().filter(|offset| !read.contains_key(offset)) {
            defects.push(Refusal::scope(format!(
                "{}: a path attribute the include scanner misses",
                place(*offset)
            )));
        }
        for offset in read.keys().filter(|offset| !live.contains(offset)) {
            defects.push(Refusal::scope(format!(
                "{}: the include scanner reads a path attribute outside live code",
                place(*offset)
            )));
        }
        let source_dir = package.join(path);
        let source_dir = source_dir.parent().unwrap_or(package);
        for (&offset, &target) in &read {
            let resolved = resolve(&source_dir.join(no_nul(target)?))?;
            let repr = Text::from(target).repr();
            if target.contains('\\') {
                defects.push(Refusal::scope(format!(
                    "{}: the include path {repr} holds an escape",
                    place(offset)
                )));
                continue;
            }
            let home = resolve(package)?;
            if let Ok(relative) = resolved.strip_prefix(&home)
                && !relative
                    .to_str()
                    .is_some_and(|relative| kernels.contains_key(&pure(relative)))
            {
                defects.push(Refusal::scope(format!(
                    "{}: the include {repr} is no Rust source of the package the scan reads",
                    place(offset)
                )));
            }
        }
    }
    Ok(defects)
}

/// `HELD` keeps the [`Held`] value of each text [`judged`] reads in this process under the text's
/// SHA-256. It holds one entry for each distinct text, so its size is bounded by the count of
/// distinct crate sources the process reads.
static HELD: LazyLock<Mutex<HashMap<[u8; 32], Arc<Held>>>> = LazyLock::new(Mutex::default);

/// Whether [`HELD`] keeps the value of the text whose SHA-256 is `key` and no later step of a
/// survey reads that text. [`surveyed`] reads a text that the token reader refuses once more, with
/// [`may_define`].
fn settled(key: &[u8; 32]) -> bool {
    let kept = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    kept.get(key)
        .is_some_and(|held| !matches!(held.stop, Some((_, REFUSED))))
}

/// `judged` returns the [`Held`] value of each text of `pending` in order, each text paired with
/// its SHA-256, or its SHA-256 alone where the text is [`settled`]. It takes a value [`HELD`] keeps
/// and computes each other one with [`held`], on the calling thread and on up to `workers - 1`
/// further threads, then keeps it. A value depends on its text alone, so the result is the same
/// for every count of workers and every order in which they finish. A thread that cannot be
/// started leaves its share to the others.
fn judged(pending: &[([u8; 32], Option<String>)], workers: usize) -> Vec<Arc<Held>> {
    let mut kept = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    let missing: Vec<(&[u8; 32], &str)> = pending
        .iter()
        .filter(|(key, _)| !kept.contains_key(key))
        .map(|(key, text)| (key, text.as_deref().expect("HELD drops no value")))
        .collect();
    let next = AtomicUsize::new(0);
    let read = || {
        let mut found = Vec::new();
        while let Some((key, text)) = missing.get(next.fetch_add(1, atomic::Ordering::Relaxed)) {
            found.push((**key, held(text)));
        }
        found
    };
    let found = thread::scope(|scope| {
        let spawned: Vec<_> = (1..workers.min(missing.len()))
            .filter_map(|_| thread::Builder::new().spawn_scoped(scope, read).ok())
            .collect();
        let mut found = read();
        for worker in spawned {
            found.extend(worker.join().unwrap_or_else(|panic| resume_unwind(panic)));
        }
        found
    });
    kept.extend(found.into_iter().map(|(key, held)| (key, Arc::new(held))));
    pending
        .iter()
        .map(|(key, _)| Arc::clone(&kept[key]))
        .collect()
}

/// What one walk of the crate's sources gives the classification.
#[derive(Default)]
struct Survey {
    /// The crate sources whose text holds a path attribute, relative to the tree and in component
    /// order.
    holders: Vec<String>,
    /// The stop's line: the place and the name of the first construct in component order that the
    /// classification does not judge.
    stop: Option<String>,
    /// The refusal of the first judged path attribute, in component order, whose target
    /// [`placed`] refuses.
    outside: Option<Outside>,
    /// Whether a source other than the crate's `mod.rs` holds a definition of [`WRAPPER`] in the
    /// form [`wrapper_definitions`] holds.
    shadowed: bool,
    /// Whether the crate's sources hold the one definition of [`WRAPPER`], in `mod.rs`, with its name
    /// nowhere but at that definition and its calls, and leave no source unread that could define it
    /// again.
    wraps: bool,
}

/// `may_define` is false for a text of `module` that can bring in no second definition of [`WRAPPER`], though
/// the survey judges none of its tokens: one with no such name, with no [`LOADS`], and with no path attribute
/// but those that name a `.rs` file under [`CRATE`] by a literal with no escape.
fn may_define(module: &Path, text: &str) -> bool {
    let directory = module.strip_prefix(CRATE).ok().and_then(Path::parent);
    let depth = directory.map_or(0, |directory| directory.components().count());
    let below = |target: &str| {
        let mut parts = target.split('/').filter(|part| !matches!(*part, "" | "."));
        let deep = parts.try_fold(depth, |depth, part| match part {
            ".." => depth.checked_sub(1),
            _ => Some(depth + 1),
        });
        deep.is_some() && !target.starts_with('/') && !target.contains('\\')
    };
    let judged = |(_, end): (usize, usize)| {
        let literal = text[end..].trim_start_matches(['=', ' ']).strip_prefix('"');
        let target = literal.and_then(|literal| literal.split_once('"'));
        target.is_some_and(|(target, _)| named_rs(Path::new(target)) && below(target))
    };
    text.contains(WRAPPER) || LOADS.is_match(text) || !path_attributes(text).into_iter().all(judged)
}

fn workers() -> usize {
    thread::available_parallelism().map_or(1, NonZero::get)
}

/// `surveyed` lists the crate's source directory under `tree` once with [`seen`] and reads each
/// regular file whose name ends in `.rs` once: it calls `read` with the path relative to `tree`, or
/// [`read_regular`] on the source path when the relative path contains invalid UTF-8.
/// `surveyed` checks a symbolic link whose name ends in `.rs` for confinement to `tree` and skips
/// the read through it. It reads a target the walk lists separately as a regular `.rs` file. A source
/// whose text holds a path attribute is a path holder. [`judged`] gives each source's [`Held`]
/// value using at most `workers.max(1)` threads, including the calling thread, and [`aimed`] places
/// each judged path attribute under the checkout `root` from the directory its declaration loads
/// from. For an attribute inside an inline module that is the file's directory and the file's
/// stem directory, each extended by the inline modules' names.
///
/// The stop's line names the first construct by path in component order and then by line. Beside
/// the constructs of [`Held::stop`], they are: a symbolic link under the source directory,
/// whatever it leads to; a link at the source directory or at a directory between it and `tree`,
/// which leaves the source directory unlisted; a directory whose listing returns
/// `PermissionDenied`, that holds an entry whose type cannot be read, or that refuses the lookup
/// of a `.rs` entry it lists; the crate's source directory when its metadata lookup fails with an
/// error other than `NotFound`; a `.rs` entry that is neither a link nor a regular file; a source whose
/// read fails with an error that `Outside::of` does
/// not recognize, or that holds a lone `\r`; a judged path attribute that stands inside an inline
/// module, whose target's name does not end in `.rs`, or whose target [`aimed`] places outside
/// the crate's source directory; an `include!` that is neither a splice of [`Declarations::splices`]
/// in a file directly in the source directory nor names, by one escape-free cooked literal of
/// plain components from its file's directory, a judged source whose [`Held::declares`] is
/// false; each line of [`Held::wrapping`], unless the one such definition of [`WRAPPER`] in the
/// sources stands in the crate's `mod.rs`; and, for a source under
/// `bin` of the source directory, the line of [`Held::loads`].
///
/// # Errors
///
/// `surveyed` returns an error of [`seen`] or [`is_file`], the error of [`Outside::into_error`] for
/// the source directory or a source that leaves `tree`, the error of a read that `read` refuses as
/// outside the checkout, and an error of kind [`io::ErrorKind::InvalidData`] for a path holder
/// whose tree-relative path contains invalid UTF-8.
fn surveyed(tree: &Path, root: &Path, read: Reader<'_>, workers: usize) -> io::Result<Survey> {
    let directory = confined(tree, Path::new(CRATE)).map_err(Outside::into_error)?;
    let (mut found, mut hidden) = (Vec::new(), BTreeSet::new());
    let mut stops: Vec<(PathBuf, usize, &str)> = Path::new(CRATE)
        .ancestors()
        .filter(|above| !above.as_os_str().is_empty())
        .map(|above| tree.join(above))
        .filter(|above| fs::symlink_metadata(above).is_ok_and(|status| status.is_symlink()))
        .map(|above| (above, 0, LINK))
        .collect();
    match fs::metadata(&directory).map(|status| status.is_dir()) {
        Ok(true) if stops.is_empty() => seen(&directory, &mut found, &mut hidden, 0)?,
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => drop(hidden.insert(directory.clone())),
    }
    found.sort();
    stops.extend(hidden.into_iter().map(|path| (path, 0, HIDDEN)));
    let mut survey = Survey::default();
    let (mut sources, mut pending) = (Vec::new(), Vec::new());
    // `open` records a source that can define [`WRAPPER`] again outside the survey's count.
    let mut open = !stops.is_empty();
    for (path, link) in found {
        if link {
            open = true;
            stops.push((path.clone(), 0, LINK));
        }
        if !named_rs(&path) {
            continue;
        }
        let refused = fs::symlink_metadata(&path)
            .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied);
        if refused {
            let above = path.parent().unwrap_or(&path).to_owned();
            open = true;
            stops.push((above, 0, UNSEARCHED));
            continue;
        }
        within(tree, &path).map_err(Outside::into_error)?;
        if link {
            continue;
        }
        if !is_file(&path)? {
            open = true;
            stops.push((path, 0, SPECIAL));
            continue;
        }
        let relative = path.strip_prefix(tree).unwrap_or(&path);
        let text = match relative.to_str() {
            Some(relative) => read(relative),
            None => read_regular(&path),
        };
        let text = match text {
            Ok(text) => text,
            Err(error) if Outside::of(&error).is_some() => return Err(error),
            Err(_) => {
                open |= read_regular(&path).map_or(true, |text| may_define(relative, &text));
                stops.push((path, 0, UNREAD));
                continue;
            }
        };
        if !path_attributes(&text).is_empty() {
            survey.holders.push(text_of(relative)?);
        }
        if let Some(line) = lone_return(&text) {
            open |= may_define(relative, &text);
            stops.push((path, line, RETURN));
            continue;
        }
        let text = newlines(text);
        let key = Sha256::digest(text.as_bytes()).into();
        // The walk holds no text that it is done with: the crate's sources take over 100 MB.
        pending.push((key, (!settled(&key)).then_some(text)));
        sources.push(path);
    }
    let results = judged(&pending, workers);
    let texts = sources.iter().zip(&pending).zip(&results);
    open |= texts.into_iter().any(|((path, (_, text)), held)| {
        let refused = matches!(held.stop, Some((_, REFUSED)));
        let module = path.strip_prefix(tree).unwrap_or(path);
        let defines = || text.as_deref().is_none_or(|text| may_define(module, text));
        held.open || held.renamed.is_some() || refused && defines()
    });
    let read: BTreeMap<&Path, &Held> = sources
        .iter()
        .map(PathBuf::as_path)
        .zip(results.iter().map(|held| &**held))
        .collect();
    let defining: Vec<&PathBuf> = sources
        .iter()
        .zip(&results)
        .flat_map(|(path, held)| std::iter::repeat_n(path, held.definitions))
        .collect();
    let own = directory.join("mod.rs");
    let counted = defining == [&own];
    survey.shadowed = defining.iter().any(|path| **path != own);
    for (path, held) in sources.iter().zip(&results) {
        let relative = path.strip_prefix(tree).unwrap_or(path).to_string_lossy();
        let module = relative.as_ref();
        let child = if matches!(name(module), "mod.rs" | "lib.rs" | "main.rs") {
            parent(module)
        } else {
            joined(&parent(module), stem(module))
        };
        let mut first = held.stop;
        if !counted {
            let made = held.wrapping.map(|line| (line, MADE));
            first = first.into_iter().chain(made).min();
        } else if let Some(line) = held.renamed {
            first = first.into_iter().chain([(line, INCLUDES)]).min();
        }
        for (line, nested, target) in &held.paths {
            let base = if nested.is_empty() {
                parent(module)
            } else {
                joined(&child, nested)
            };
            let away = |place: &Option<String>| {
                let inside = |place: &String| place.starts_with(&format!("{CRATE}/"));
                !place.as_ref().is_none_or(inside)
            };
            let placed = aimed(root, module, *line, &base, target).and_then(|found| {
                open |= !name(target).ends_with(".rs") || away(&found);
                if nested.is_empty() {
                    return Ok(found);
                }
                let beside = joined(&parent(module), nested);
                let beside = aimed(root, module, *line, &beside, target)?;
                open |= away(&beside);
                Ok(found)
            });
            let construct = match placed {
                Err(refused) => {
                    survey.outside.get_or_insert(refused);
                    continue;
                }
                Ok(_) if !nested.is_empty() => NESTED,
                Ok(_) if !name(target).ends_with(".rs") => SUFFIX,
                Ok(place) if away(&place) => AWAY,
                Ok(_) => continue,
            };
            first = first.into_iter().chain([(*line, construct)]).min();
        }
        for (line, splice, target) in &held.includes {
            if *splice && path.parent() == Some(directory.as_path()) {
                continue;
            }
            let named = target.as_deref().and_then(|target| {
                let mut file = path.parent()?.to_owned();
                for part in Path::new(target).components() {
                    match part {
                        Component::Normal(name) => file.push(name),
                        Component::CurDir => {}
                        _ => return None,
                    }
                }
                read.get(file.as_path()).copied()
            });
            open |= named.is_none();
            if named.is_none_or(|named| named.declares) {
                first = first.into_iter().chain([(*line, INCLUDES)]).min();
            }
        }
        if module.starts_with(&format!("{CRATE}/bin/"))
            && let Some(line) = held.loads
        {
            first = first.into_iter().chain([(line, BINARY)]).min();
        }
        stops.extend(first.map(|(line, construct)| (path.clone(), line, construct)));
    }
    survey.wraps = counted && !open && survey.outside.is_none();
    survey.stop = stops.into_iter().min().map(|(path, line, construct)| {
        let place = path.strip_prefix(tree).unwrap_or(&path).display();
        let line = if line == 0 {
            String::new()
        } else {
            format!(":{line}")
        };
        format!(
            "{place}{line}: {construct}; no file is excluded, and each file the declarations \
             would exclude counts as production"
        )
    });
    Ok(survey)
}

/// `seen` appends each non-directory entry under `directory` to `found` as `(path, is_symlink)`
/// and recurses into entries whose `file_type()` returns a directory type. It takes each entry's
/// path and type and closes the directory before it descends, so one directory is open at a time.
/// When listing a directory yields `PermissionDenied` or reading an entry's type fails, `seen`
/// inserts the directory into `hidden`, and the entry whose type failed stays out of `found`.
///
/// # Errors
///
/// `seen` returns every other error of a listing, and an error for directories nested more than
/// [`WALK_DEPTH`] deep.
fn seen(
    directory: &Path,
    found: &mut Vec<(PathBuf, bool)>,
    hidden: &mut BTreeSet<PathBuf>,
    depth: usize,
) -> io::Result<()> {
    if depth > WALK_DEPTH {
        return Err(io::Error::other(format!(
            "{} nests directories more than {WALK_DEPTH} deep",
            directory.display()
        )));
    }
    let listed = fs::read_dir(directory).and_then(|entries| {
        entries
            .map(|entry| entry.map(|entry| (entry.path(), entry.file_type())))
            .collect::<io::Result<Vec<_>>>()
    });
    let entries = match listed {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            hidden.insert(directory.to_owned());
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    for (path, kind) in entries {
        match kind {
            Ok(kind) if kind.is_dir() => seen(&path, found, hidden, depth + 1)?,
            Ok(kind) => found.push((path, kind.is_symlink())),
            Err(_) => drop(hidden.insert(directory.to_owned())),
        }
    }
    Ok(())
}

/// The stop's line names a symbolic link under the crate's source directory as `LINK`.
const LINK: &str = "a symbolic link";
const HIDDEN: &str = "a directory that cannot be listed";
const UNSEARCHED: &str = "a directory that cannot be searched";
const UNREAD: &str = "a source that cannot be read";
const SPECIAL: &str = "a source that is no regular file";
const RETURN: &str = "a source that holds a carriage return with no line feed behind it";
const REFUSED: &str = "a source that the token reader refuses";
const MADE: &str = "a macro whose tokens hold `mod` or a path attribute";
const NAMED: &str = "the name `test_module` elsewhere than at the head of the macro's one definition and of its calls";
const INCLUDES: &str = "an `include!` whose file may hold a module";
const MACRO_ITEM: &str = "a `macro` item";
const BINARY: &str = "a binary root that declares a module file";
const LOOSE: &str = "a `mod` keyword that the reading takes for no module";
const FOREIGN: &str = "a module whose name holds a character outside ASCII";
const UNJUDGED: &str = "a path attribute of another form than `#[path = \"...\"] mod name;`";
const NESTED: &str = "a path attribute inside an inline module";
const SUFFIX: &str = "a path attribute whose target's name does not end in `.rs`";
const AWAY: &str = "a path attribute whose target stands outside crates/kestrike/src";

/// A crate source's text alone determines its `Held` value.
struct Held {
    /// `stop` records the line and the name of the first of these, with `refusal.line()` and
    /// `REFUSED` when `kept_tokens` or `declarations` returns an error: a macro whose tokens hold
    /// `mod` or an attribute that names `path`, the word `macro`, a `mod` keyword outside macro
    /// tokens that starts no module declaration, a module declaration whose name holds a
    /// character outside ASCII, the name [`WRAPPER`] at one of [`Declarations::strays`], or an
    /// attribute with `path` directly before `=`, at any depth,
    /// that is no judged path attribute.
    stop: Option<(usize, &'static str)>,
    /// The first line of a definition of [`WRAPPER`] that [`wrapper_definitions`] holds or of a call
    /// that [`declaration_in`] reads. `stop` counts neither: the text alone does not tell whether
    /// the crate defines the macro once.
    wrapping: Option<usize>,
    /// The count of those definitions.
    definitions: usize,
    /// Whether the tokens leave a second definition of [`WRAPPER`] open. Where the token reader rejects the
    /// text, [`may_define`] tells it.
    open: bool,
    /// The line of the first `include as`. It is a stop beside the one held definition alone.
    renamed: Option<usize>,
    /// Each judged path attribute, one that [`pairs`] with a declaration the scope rule reads and
    /// holds no escape: its line, the inline modules around its declaration joined by `/`, and its
    /// target as written.
    paths: Vec<(usize, String, String)>,
    /// Each `include!`: its line, whether it is a splice [`Declarations::splices`] holds, and the
    /// file its argument names where that is one cooked literal with no escape.
    includes: Vec<(usize, bool, Option<String>)>,
    /// True when the tokens hold a `mod` keyword or an attribute with `path` directly before
    /// `=`, or when `kept_tokens` or `declarations` returns an error.
    declares: bool,
    /// The line of the first module declaration with no body, attribute with `path` directly
    /// before `=`, or `include!` among the tokens.
    loads: Option<usize>,
}

/// [`Held`] of `text`, a crate source with each `\r\n` as `\n` and no lone `\r`.
fn held(text: &str) -> Held {
    let read = kept_tokens(text).and_then(|tokens| Ok((declarations(text, None, true)?, tokens)));
    let (read, tokens) = match read {
        Ok(read) => read,
        Err(refusal) => {
            return Held {
                stop: Some((refusal.line(), REFUSED)),
                wrapping: None,
                definitions: 0,
                open: false,
                renamed: None,
                paths: Vec::new(),
                includes: Vec::new(),
                declares: true,
                loads: None,
            };
        }
    };
    // `pairs` reads `starts` only for a declaration that holds a path attribute, so the pattern
    // runs over `text` where one does.
    let pathed = read.items.iter().any(|item| !item.paths.is_empty());
    let starts: BTreeSet<usize> = if pathed {
        DECLARED
            .find_iter(text)
            .map(|whole| whole.start())
            .collect()
    } else {
        BTreeSet::new()
    };
    let mut judged = BTreeSet::new();
    let mut paths = Vec::new();
    for declaration in read.items.iter().filter(|item| readable(item)) {
        for (index, attribute) in declaration.paths.iter().enumerate() {
            if pairs(text, &starts, declaration, index) && !attribute.target.contains('\\') {
                judged.insert(attribute.hash);
                let nested = declaration.prefix.join("/");
                paths.push((attribute.line, nested, attribute.target.clone()));
            }
        }
    }
    let made = read.macros.iter().filter(|(.., marked)| *marked);
    let made = made.map(|(line, ..)| (*line, MADE));
    let unjudged = read.named.iter().filter(|(hash, _)| !judged.contains(hash));
    let unjudged = unjudged.map(|&(_, line)| (line, UNJUDGED));
    let entries = tokens.entries();
    let names: BTreeMap<usize, &Declaration> =
        read.items.iter().map(|item| (item.keyword, item)).collect();
    let defined = read.definitions.iter().map(|(line, _)| line);
    let mut found = Held {
        stop: None,
        wrapping: read.calls.iter().chain(defined).min().copied(),
        definitions: read.definitions.len(),
        open: !read.strays.is_empty(),
        renamed: None,
        paths,
        includes: Vec::new(),
        declares: false,
        loads: None,
    };
    let strays = read.strays.iter().map(|&line| (line, NAMED));
    let mut stops: Vec<(usize, &'static str)> = made.chain(unjudged).chain(strays).collect();
    for (at, entry) in entries.iter().enumerate() {
        let start = entry.range().start;
        let beside = |step: usize| {
            let next = entries.get(at + step);
            next.filter(|next| next.group() == entry.group())
        };
        let banged = || beside(1).is_some_and(|next| sign(text, next, "!"));
        if keyword(text, entry, "mod") {
            found.declares = true;
            match names.get(&start) {
                Some(item) => {
                    if item.body.is_none() {
                        found.loads.get_or_insert(entry.line());
                    }
                    if !item.name.is_ascii() {
                        stops.push((entry.line(), FOREIGN));
                    }
                }
                None if read.macros.iter().any(|(_, held, _)| held.contains(&start)) => {}
                None if read
                    .definitions
                    .iter()
                    .any(|(_, held)| held.contains(&start)) => {}
                None => stops.push((entry.line(), LOOSE)),
            }
        } else if keyword(text, entry, "macro") {
            stops.push((entry.line(), MACRO_ITEM));
        } else if sign(text, entry, "#") {
            let step = 1 + usize::from(banged());
            let square = beside(step).is_some_and(|next| bracket(next) == Some(Bracket::Square));
            if square && read.assigned.any[at + step] {
                found.declares = true;
                found.loads.get_or_insert(entry.line());
                if !judged.contains(&start) {
                    let (targets, _) = held_paths(text, &tokens, entry, at + step);
                    let read = |path: &PathAttribute| {
                        let target = Path::new(&path.target);
                        path.cooked && named_rs(target) && plain(target).is_ok()
                    };
                    found.open |= targets.is_empty() || !targets.iter().all(read);
                    stops.push((entry.line(), UNJUDGED));
                }
            }
        } else if ident(text, entry) == Some("include")
            && beside(1).is_some_and(|next| text[next.range()] == *"as")
        {
            found.renamed.get_or_insert(entry.line());
        } else if ident(text, entry) == Some("include")
            && banged()
            && beside(2).is_some_and(|next| bracket(next).is_some())
        {
            let target = match direct_entries(&tokens, Some(at + 2)).as_slice() {
                [(_, only)] if text[only.range()].ends_with('"') => match only.kind() {
                    Token::Literal {
                        kind: LiteralKind::Str,
                        content: Some(content),
                    } => Some(&text[content.clone()]),
                    _ => None,
                },
                _ => None,
            };
            let target = target.filter(|target| !target.contains('\\'));
            let splice = read.splices.contains(&start);
            found.loads.get_or_insert(entry.line());
            found
                .includes
                .push((entry.line(), splice, target.map(str::to_owned)));
        }
    }
    found.stop = stops.into_iter().min();
    found
}

/// The most searches of module files that the classification holds open at once, each for a file
/// the next declares. A kept standing ends a chain where a lookup reads it, so the bound counts
/// only searches that remain open in that chain.
pub const CHAIN: usize = 400;

/// The most partial searches of one classification, as [`Classifier::place`] counts them over
/// every file the package includes. Module files that declare each other give a partial search
/// for each order in which the declarations reach them, a search of a file below them is partial
/// too, and a classification past this count ends with an error.
pub const PARTIAL: usize = 10_000;

/// The standing a declaration gives an included file, in rank order: a file with several standings
/// takes the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Standing {
    Production,
    /// Declared by a path attribute of a file whose place in the crate the rules do not read.
    Elsewhere,
    Excluded,
    /// A module file that would declare it cannot be read.
    Unreadable,
}

/// The standings a bare declaration and a path attribute give a file, in that order.
type Standings = [Option<Standing>; 2];

/// The first of `left` and `right` in rank order, or `None` when both are.
fn first(left: Option<Standing>, right: Option<Standing>) -> Option<Standing> {
    left.into_iter().chain(right).min()
}

/// The file names the path attributes of `text` declare.
fn declared_names(text: &str) -> impl Iterator<Item = String> + '_ {
    DECLARED
        .captures_iter(text)
        .map(|declared| name(declared.name("path").expect("DECLARED has path").as_str()).to_owned())
}

/// The text a module file holds for the classification.
#[derive(Clone)]
enum Source {
    /// The file's text with each `\r\n` as `\n`, and the refusal of its first lone `\r`, which stays
    /// in the text. A reading of the text's tokens gives that refusal in their place.
    Text(String, Option<SourceRefusal>),
    Absent,
    Failed(String),
}

/// The production and excluded files the kernel package includes from outside itself, and the
/// refusals of their classification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    included: Vec<String>,
    excluded: Vec<String>,
    refusals: Vec<Refusal>,
    unread: BTreeSet<String>,
    stop: Option<String>,
    wraps: bool,
}

impl Scope {
    /// The included files that stand as production, relative to the checkout, in the order of the
    /// package's sources.
    pub fn included(&self) -> &[String] {
        &self.included
    }

    /// The included files that every chain of declarations loads through a test-only item.
    pub fn excluded(&self) -> &[String] {
        &self.excluded
    }

    /// The refusals: an include outside the repository, a file declared only by a path attribute
    /// elsewhere, one no module file declares, a module file that cannot be read, and the declaration
    /// refusals of the reading of module declarations, each distinct sentence once.
    pub fn refusals(&self) -> &[Refusal] {
        &self.refusals
    }

    pub fn unread(&self) -> &BTreeSet<String> {
        &self.unread
    }

    /// The stop's line where the crate's sources hold a construct the classification does not
    /// judge: the construct's place, its name, and the sentence that no file is excluded. While
    /// it stands, [`Scope::excluded`] is empty.
    pub fn stop(&self) -> Option<&str> {
        self.stop.as_deref()
    }

    /// The value of [`Survey::wraps`]: where it is false a call of [`WRAPPER`] declares nothing.
    pub(super) fn wraps(&self) -> bool {
        self.wraps
    }
}

/// The state of one classification: the texts read, the readings made and the standings found.
struct Classifier<'r> {
    root: &'r Path,
    read: Reader<'r>,
    roots: [String; 3],
    texts: BTreeMap<String, Source>,
    parsed: BTreeMap<(String, String, bool), Loads>,
    places: BTreeMap<String, Standings>,
    holders: Vec<String>,
    pathed: BTreeMap<String, BTreeSet<String>>,
    lexed: BTreeMap<String, bool>,
    /// The included file being classified, which a declaration through a link can load.
    included: String,
    scope: Scope,
    /// The module files whose standing is being found.
    open: BTreeSet<String>,
    /// Whether the search in progress has read the empty standing of a file in `open`.
    read_open: bool,
    /// `partial` counts the searches that read the empty standing of a file in `open`.
    partial: usize,
    /// What [`Classifier::bind`] found.
    calls: Calls,
}

impl Classifier<'_> {
    fn bind(&mut self, shadowed: bool) -> io::Result<()> {
        let own = self.roots[0].clone();
        let once = match self.source(&own)? {
            Source::Text(text, None) => kept_tokens(&text).map_or(true, |tokens| {
                matches!(wrapper_definitions(&tokens, &text)[..], [(_, true)])
            }),
            Source::Text(..) => true,
            Source::Absent | Source::Failed(_) => false,
        };
        self.calls = match once && !shadowed {
            _ if self.scope.wraps => Calls::Declared,
            true => Calls::Stopped,
            false => Calls::Refused,
        };
        Ok(())
    }

    fn once(&mut self, message: String) {
        if !self
            .scope
            .refusals
            .iter()
            .any(|refusal| refusal.message == message)
        {
            self.scope.refusals.push(Refusal::scope(message));
        }
    }

    /// `source` reads `module` once and keeps its text with each `\r\n` as `\n`. A lone `\r` stays in
    /// the text, and its refusal stands beside the text in [`Source::Text`].
    ///
    /// # Errors
    ///
    /// The error of a read the reader refuses as outside the checkout, which ends the classification.
    fn source(&mut self, module: &str) -> io::Result<Source> {
        if !self.texts.contains_key(module) {
            let source = match (self.read)(module) {
                Ok(text) => match lone_return(&text) {
                    Some(line) => {
                        let refusal = SourceRefusal::Return { line };
                        Source::Text(text.replace("\r\n", "\n"), Some(refusal))
                    }
                    None => Source::Text(newlines(text), None),
                },
                Err(error) if error.kind() == io::ErrorKind::NotFound => Source::Absent,
                Err(error) if Outside::of(&error).is_some() => return Err(error),
                Err(error) => Source::Failed(error.to_string()),
            };
            self.texts.insert(module.to_owned(), source);
        }
        Ok(self.texts[module].clone())
    }

    /// `loads` of `module`, its bare declarations loading from `child`: of its live declarations, or
    /// of all of them with comments and literals passed over. The module's text has been read.
    fn parse(&mut self, module: &str, child: &str, live: bool) -> &Loads {
        let key = (module.to_owned(), child.to_owned(), live);
        if !self.parsed.contains_key(&key) {
            let Some(Source::Text(text, lone)) = self.texts.get(module) else {
                unreachable!("a module file is parsed after its text is read");
            };
            let reading = if live { Reading::Live } else { Reading::Full };
            let read = match lone {
                Some(refusal) => Err(refusal.clone()),
                None => modules(self.root, module, child, text, reading, self.calls),
            };
            let found = match read {
                Ok(found) => found.loads,
                Err(refusal) => {
                    self.scope.unread.insert(module.to_owned());
                    refused(module, &refusal)
                }
            };
            for refusal in found.refusals.clone() {
                self.once(refusal.message);
            }
            self.parsed.insert(key.clone(), found);
        }
        &self.parsed[&key]
    }

    /// The standing a bare declaration gives crate source `file` and the standing a path attribute
    /// gives it. A file whose standing is being found has none, and a search that reads that empty
    /// answer, directly or through a search it starts, is partial. `place` keeps the standing of
    /// a search that is not partial and computes every other standing again at the next request.
    ///
    /// # Errors
    ///
    /// `place` returns an error when [`CHAIN`] files are open ahead of `file`, an error when
    /// `file`'s search and [`PARTIAL`] searches before it are partial, and the errors of
    /// [`Classifier::declared`].
    fn place(&mut self, file: &str) -> io::Result<Standings> {
        if let Some(&found) = self.places.get(file) {
            return Ok(found);
        }
        if self.open.contains(file) {
            self.read_open = true;
            return Ok([None, None]);
        }
        if self.open.len() == CHAIN {
            return Err(io::Error::other(format!(
                "module files chain more than {CHAIN} deep at {file}"
            )));
        }
        self.open.insert(file.to_owned());
        let outer = mem::replace(&mut self.read_open, false);
        let found = if self.roots.iter().any(|root| root == file) {
            Ok([Some(Standing::Production); 2])
        } else {
            self.declared(file, true).map(|(standings, _)| standings)
        };
        self.open.remove(file);
        let partial = self.read_open;
        self.read_open |= outer;
        let found = found?;
        if !partial {
            self.places.insert(file.to_owned(), found);
        } else if self.partial == PARTIAL {
            return Err(io::Error::other(format!(
                "module files declare each other in more than {PARTIAL} searches at {file}"
            )));
        } else {
            self.partial += 1;
        }
        Ok(found)
    }

    /// The module files whose bare declarations load from `directory`, a directory searched for the
    /// declaration of `file`. For a subdirectory `D` of `CRATE`, `searched` starts with `D/mod.rs`
    /// and its sibling `D.rs`. For `CRATE` itself, it starts with the crate roots. Outside `CRATE`,
    /// it starts with the path-attribute candidates in component order, including `mod.rs` if a
    /// path attribute names it:
    /// each file of the directory that a path attribute of a path holder or of those module files names.
    fn searched(
        &mut self,
        file: &str,
        directory: &str,
    ) -> io::Result<(Vec<String>, BTreeSet<String>)> {
        let named: Vec<String> =
            if directory != CRATE && !directory.starts_with(&format!("{CRATE}/")) {
                Vec::new()
            } else if directory == CRATE {
                self.roots.to_vec()
            } else {
                vec![joined(directory, "mod.rs"), sibling(directory)?]
            };
        let mut names = BTreeSet::new();
        for module in &named {
            if let Source::Text(text, None) = self.source(module)?
                && kept_tokens(&text).is_ok()
            {
                names.extend(declared_names(&text));
            }
        }
        let lent: BTreeSet<String> = self
            .pathed
            .keys()
            .filter(|name| !names.contains(*name))
            .cloned()
            .collect();
        names.extend(lent.iter().cloned());
        let conventional = directory == CRATE || directory.starts_with(&format!("{CRATE}/"));
        let mut others: Vec<String> = names
            .iter()
            .filter(|name| (*name != "mod.rs" || !conventional) && single(name.as_ref()))
            .map(|name| joined(directory, name))
            .filter(|module| module != file && !named.contains(module))
            .collect();
        others.sort_by(|left, right| parts(left).cmp(&parts(right)));
        let lent = others
            .iter()
            .filter(|module| lent.contains(name(module)))
            .cloned()
            .collect();
        Ok((named.into_iter().chain(others).collect(), lent))
    }

    fn vouched(&mut self, name: &str) -> bool {
        let holders = self.pathed.get(name).cloned().unwrap_or_default();
        let mut vouched = false;
        for holder in holders {
            if !self.lexed.contains_key(&holder) {
                let refusal = match self.texts.get(&holder) {
                    Some(Source::Text(text, lone)) => lone
                        .clone()
                        .or_else(|| kept_tokens(text).err().map(SourceRefusal::Tokens)),
                    _ => None,
                };
                if let Some(refusal) = &refusal {
                    self.scope.unread.insert(holder.clone());
                    self.once(no_rust(&holder, refusal).to_string());
                }
                self.lexed.insert(holder.clone(), refusal.is_none());
            }
            vouched |= self.lexed[&holder];
        }
        vouched
    }

    /// The standings of [`Classifier::place`] for `file`, and the module files searched for its
    /// declaration, which a refusal names. The first search directory is `parent(parent(file))` for a
    /// `mod.rs` and `parent(file)` for other files, and that search reads the roots and the path
    /// holders too. Until `found` holds `Standing::Production`, in its bare slot when `bare` is set,
    /// each further search
    /// starts one level above the preceding search directory. The ascent stops at production or at
    /// the checkout's top, `.`. A further search reads the declarations inside inline modules, which
    /// load `file` from a directory above its own, and adds to the list the module files it read as
    /// text. [`Classifier::place`] sets `bare`: a declaration can read a module file's bare standing
    /// alone.
    fn declared(&mut self, file: &str, bare: bool) -> io::Result<(Standings, Vec<String>)> {
        let directory = if name(file) == "mod.rs" {
            parent(&parent(file))
        } else {
            parent(file)
        };
        let (mut found, mut searched) = self.loaded(file, &directory, true)?;
        let mut above = directory;
        let reached = |found: &Standings| first(found[0], found[1].filter(|_| !bare));
        while reached(&found) != Some(Standing::Production) && above != "." {
            above = parent(&above);
            let (standings, modules) = self.loaded(file, &above, false)?;
            for (slot, standing) in found.iter_mut().zip(standings) {
                *slot = first(*slot, standing);
            }
            let read = |module: &String| matches!(self.texts.get(module), Some(Source::Text(..)));
            searched.extend(modules.into_iter().filter(read));
        }
        Ok((found, searched))
    }

    /// The standings the module files whose bare declarations load from `directory` give `file`,
    /// and those module files. With `own` set, `directory` is the one `file` is declared from, the
    /// search also reads the roots and path holders, and a path attribute gives a standing: that of
    /// its module file in a root or a module file of `directory`, and `Standing::Elsewhere` in
    /// another path holder. A bare declaration in such a holder gives `Standing::Elsewhere` too,
    /// unless the holder is the `mod.rs` or the sibling of a directory under the crate's source
    /// directory, which the search of that directory reads with its own load base. When
    /// `own` is false, `loaded` visits the module files of `directory` alone: a bare declaration
    /// gives its module file's standing, and a path attribute outside a root gives
    /// `Standing::Elsewhere`.
    ///
    /// # Errors
    ///
    /// `loaded` returns the error from [`Outside::into_error`] for the first paired path attribute
    /// of a parsed module file whose target [`placed`] refuses, and the errors of
    /// [`Classifier::source`], [`Classifier::place`] and [`sibling`].
    fn loaded(
        &mut self,
        file: &str,
        directory: &str,
        own: bool,
    ) -> io::Result<(Standings, Vec<String>)> {
        let (mut modules, lent) = self.searched(file, directory)?;
        let listed: BTreeSet<&String> = modules.iter().collect();
        let extra: Vec<String> = self
            .roots
            .iter()
            .chain(&self.holders)
            .filter(|module| own && !listed.contains(module))
            .cloned()
            .collect();
        let file_name = name(file).to_owned();
        let included = file == self.included;
        let conventional = directory == CRATE || directory.starts_with(&format!("{CRATE}/"));
        let mut found: Standings = [None, None];
        let mut dropped = BTreeSet::new();
        for (at, module) in modules.iter().chain(&extra).enumerate() {
            let home = at < modules.len();
            let read = self.source(module);
            if lent.contains(module)
                && !matches!(read, Ok(Source::Absent))
                && !self.vouched(name(module))
            {
                dropped.insert(module.clone());
                continue;
            }
            let source = read?;
            if let (Source::Failed(error), true) = (&source, home) {
                self.once(format!(
                    "{module} cannot be read to classify {file}: {error}"
                ));
                found[0] = first(found[0], Some(Standing::Unreadable));
            }
            let is_root = self.roots.contains(module);
            let Source::Text(text, _) = source else {
                continue;
            };
            if !(home || is_root || text.contains(&file_name)) {
                continue;
            }
            let child = if home {
                directory.to_owned()
            } else if matches!(name(module), "mod.rs" | "lib.rs" | "main.rs") {
                parent(module)
            } else {
                joined(&parent(module), stem(module))
            };
            let anywhere = self.parse(module, &child, false);
            if let Some(outside) = anywhere.outside.clone() {
                return Err(outside.into_error());
            }
            let loaded = [false, true].map(|attribute| anywhere.holds(file, attribute, included));
            if self.scope.unread.contains(module.as_str()) {
                found[0] = first(found[0], Some(Standing::Unreadable));
                continue;
            }
            for attribute in [false, true] {
                if !loaded[usize::from(attribute)] {
                    continue;
                }
                let standing = if attribute && !own {
                    if is_root {
                        continue;
                    }
                    Some(Standing::Elsewhere)
                } else if !home && !is_root {
                    let above = child == CRATE || child.starts_with(&format!("{CRATE}/"));
                    let named = name(module) == "mod.rs" || *module == sibling(&child)?;
                    if !attribute && above && named {
                        continue;
                    }
                    Some(Standing::Elsewhere)
                } else if attribute || is_root || name(module) == "mod.rs" {
                    let [bare, attributed] = self.place(module)?;
                    first(bare, attributed)
                } else {
                    let sibling = (own || conventional) && *module == sibling(directory)?;
                    self.place(module)?[usize::from(!sibling)]
                };
                let tested = standing == Some(Standing::Production)
                    && !self
                        .parse(module, &child, true)
                        .holds(file, attribute, included);
                let state = if tested {
                    Some(Standing::Excluded)
                } else {
                    standing
                };
                let slot = &mut found[usize::from(attribute)];
                *slot = first(*slot, state);
            }
        }
        modules.retain(|module| !dropped.contains(module));
        Ok((found, modules))
    }
}

/// `TEXTS` finds the copy of a source's text that the classifications under way in this process
/// share, by the text's SHA-256. The text leaves memory with the last classification that holds it.
static TEXTS: LazyLock<Mutex<HashMap<[u8; 32], Weak<String>>>> = LazyLock::new(Mutex::default);

/// The one copy of `text` in [`TEXTS`].
fn shared(text: &str) -> Arc<String> {
    let key = Sha256::digest(text.as_bytes()).into();
    let mut texts = TEXTS.lock().unwrap_or_else(PoisonError::into_inner);
    texts.get(&key).and_then(Weak::upgrade).unwrap_or_else(|| {
        let copy = Arc::new(text.to_owned());
        texts.insert(key, Arc::downgrade(&copy));
        copy
    })
}

/// The files outside the kernel package at `package` that it includes by `#[path]`, as `package_walk`
/// lists them, classified by the declarations that load each one, relative to the checkout `root`.
///
/// `package_walk` lists the sources that the scope rule classifies. The path holders are the crate
/// sources under `tree` whose text holds a path attribute. Each crate source is listed under `tree`
/// and read through `read` by its path relative to `tree`, and each module file is read through
/// `read`, both where [`confined`] finds the path under `root` and with the line ends `read` returns:
/// the classifier reads each `\r\n` as `\n` itself. `scope_files` calls `read` for a path after
/// [`confined`] accepts the path. After `read` succeeds, `scope_files` serves later requests for
/// that path from the text it kept, so the stop and the declarations of a source whose read
/// succeeded come from one text. When a crate source's path
/// contains invalid UTF-8, the scan reads the file directly under `tree`. A source of the package
/// that resolves inside it is passed over, one outside `root` is refused, and each other is
/// production, excluded, refused as declared only by a path attribute elsewhere, refused as declared
/// by no module file. The classifier first searches the module files that load from the file's
/// directory, the roots and the path holders. The classifier then searches the module files that
/// load from each ancestor directory for a declaration inside inline modules, for an included
/// file until either standing is production and for a module file until its bare standing is.
/// The classifier lists files that declarations exclude as production when [`surveyed`] reports
/// a stop line, which [`Scope::stop`] returns. The classifier refuses each unreadable module file
/// in a searched directory by name, and the
/// file takes the standing its other declarations give it, in neither list when they give none.
/// Unless the read reports a path outside the checkout, the classifier treats an unreadable crate
/// source as having no path attributes. A read refused as outside the checkout ends the
/// classification at once, as does a crate source, a module file or a holder that leaves `tree` or
/// the checkout through a link, a judged path attribute of any crate source whose tokens the
/// survey reads and whose target [`placed`] refuses, from either directory for one inside an
/// inline module, and a paired path attribute of a parsed module file whose target
/// [`placed`] refuses. One read is exempt: a candidate module file that path holders alone
/// name is read before the classifier validates its holders. If the classifier rejects every holder
/// through the token reader or for a lone `\r`, the classifier skips the candidate and ignores
/// its read, a refusal as outside the checkout included. Where the classification reads the tokens of a
/// root, a module file or
/// a path holder that holds a lone `\r`, it refuses that file with the line of the `\r`.
///
/// # Errors
///
/// `scope_files` returns an error of `package_walk`, of the walk of the crate's sources, of [`resolve`]
/// for a source, the package or `root`, an error of kind [`io::ErrorKind::InvalidData`] for a path that is no
/// UTF-8, an error for an included file at the top of the checkout whose standing depends on a
/// sibling named after the top's own empty name, and the error of [`Outside::into_error`] for the first
/// source outside the checkout, including any crate source that [`confined`] or `read` refuses
/// as outside and the first paired path attribute whose target leaves the checkout, the exempt
/// candidate above aside. `scope_files` also returns an error when a lookup needs to open
/// another search with [`CHAIN`] searches open, and when a search is partial after [`PARTIAL`]
/// earlier partial searches.
pub fn scope_files(
    package: &Path,
    root: &Path,
    read: Reader<'_>,
    tree: &Path,
    package_walk: PackageWalk<'_>,
) -> io::Result<Scope> {
    let kept = RefCell::new(BTreeMap::<String, Arc<String>>::new());
    let confining = |path: &str| {
        if let Some(text) = kept.borrow().get(path) {
            return Ok(String::clone(text));
        }
        confined(root, Path::new(path)).map_err(Outside::into_error)?;
        let text = read(path)?;
        kept.borrow_mut().insert(path.to_owned(), shared(&text));
        Ok(text)
    };
    let mut classifier = Classifier {
        root,
        read: &confining,
        roots: ["mod.rs", "lib.rs", "main.rs"].map(|name| joined(CRATE, name)),
        texts: BTreeMap::new(),
        parsed: BTreeMap::new(),
        places: BTreeMap::new(),
        holders: Vec::new(),
        pathed: BTreeMap::new(),
        lexed: BTreeMap::new(),
        included: String::new(),
        scope: Scope::default(),
        open: BTreeSet::new(),
        read_open: false,
        partial: 0,
        calls: Calls::Refused,
    };
    let survey = surveyed(tree, root, &confining, workers())?;
    if let Some(outside) = survey.outside {
        return Err(outside.into_error());
    }
    classifier.scope.stop = survey.stop;
    classifier.scope.wraps = survey.wraps;
    for holder in survey.holders {
        if let Source::Text(text, _) = classifier.source(&holder)? {
            for name in declared_names(&text) {
                let holders = classifier.pathed.entry(name).or_default();
                holders.insert(holder.clone());
            }
            classifier.holders.push(holder);
        }
    }
    for path in package_walk(package, root)? {
        let resolved = resolve(&path)?;
        if resolved.starts_with(resolve(package)?) {
            continue;
        }
        let Ok(relative) = resolved.strip_prefix(resolve(root)?) else {
            classifier.once(format!(
                "the kernel package includes {}, outside the repository",
                path.display()
            ));
            continue;
        };
        let relative = pure(&text_of(relative)?);
        classifier.included.clone_from(&relative);
        classifier.bind(survey.shadowed)?;
        let ([bare, attributed], searched) = classifier.declared(&relative, false)?;
        match first(bare, attributed) {
            Some(Standing::Production) => classifier.scope.included.push(relative),
            Some(Standing::Elsewhere) => classifier.once(format!(
                "{relative} is declared only by a path attribute outside its module files and the \
                 crate root, in a file whose place in the crate the scope rule does not read"
            )),
            Some(Standing::Excluded) => {
                let listed = if classifier.scope.stop.is_some() {
                    &mut classifier.scope.included
                } else {
                    &mut classifier.scope.excluded
                };
                listed.push(relative);
            }
            Some(Standing::Unreadable) => {}
            None => {
                let listed: Vec<String> = searched
                    .iter()
                    .map(|module| Text::from(module.as_str()).repr())
                    .collect();
                classifier.once(format!(
                    "the kernel package includes {relative} and no module file declares it through \
                     declarations that reach the crate root; searched [{}] and the crate's path \
                     attributes",
                    listed.join(", ")
                ));
            }
        }
    }
    Ok(classifier.scope)
}

/// Why [`references`] read no references.
#[derive(Debug)]
pub enum ReferenceError {
    /// A declaration lacks a member the references are read from, or holds one of another shape.
    Shape(String),
    /// The kernel package's texts cannot be read, as [`kernel_texts`] returns it.
    Kernel(io::Error),
    /// The declared package names no directory under the checkout root.
    Outside(Outside),
}

impl ReferenceError {
    /// Whether the error refuses a path as outside the checkout: the declared package, or a source of
    /// the package that leaves the checkout through a link.
    pub fn is_outside(&self) -> bool {
        match self {
            Self::Shape(_) => false,
            Self::Kernel(error) => Outside::of(error).is_some(),
            Self::Outside(_) => true,
        }
    }
}

impl std::fmt::Display for ReferenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shape(reason) => f.write_str(reason),
            Self::Kernel(error) => write!(f, "{error}"),
            Self::Outside(outside) => write!(f, "{outside}"),
        }
    }
}

impl std::error::Error for ReferenceError {}

fn shape(reason: String) -> ReferenceError {
    ReferenceError::Shape(reason)
}

/// One member of an iteration over a JSON value: an element of an array, a key of an object, or one
/// code point of a string.
enum Member<'v> {
    Value(&'v Value),
    Text(Text),
}

/// `members` is the members [`crate::python::iterated`] gives for `value`, an array's borrowed; `what`
/// names `value` in a refusal of a number, a boolean or null.
fn members<'v>(value: &'v Value, what: &str) -> Result<Vec<Member<'v>>, ReferenceError> {
    match crate::python::iterated(value) {
        Some(std::borrow::Cow::Borrowed(items)) => Ok(items.iter().map(Member::Value).collect()),
        Some(std::borrow::Cow::Owned(texts)) => Ok(texts
            .into_iter()
            .filter_map(|text| match text {
                Value::String(text) => Some(Member::Text(text)),
                _ => None,
            })
            .collect()),
        None => Err(shape(format!("{what} is no array"))),
    }
}

/// The member `key` of `member`, which must be an object that holds it.
fn subscript<'v>(member: &Member<'v>, key: &str, what: &str) -> Result<&'v Value, ReferenceError> {
    lookup(member, key, what)?.ok_or_else(|| shape(format!("{what} has no member {key}")))
}

/// The member `key` of `member` when it is an object, `None` when the object lacks it.
fn lookup<'v>(
    member: &Member<'v>,
    key: &str,
    what: &str,
) -> Result<Option<&'v Value>, ReferenceError> {
    match member {
        Member::Value(Value::Object(object)) => Ok(object.get(key)),
        _ => Err(shape(format!("{what} is no object"))),
    }
}

/// The text a set of names keeps of `member`: a string or a key; a number, a boolean or null names no
/// test. An array or an object cannot stand in a set.
fn name_of(member: &Member<'_>, what: &str) -> Result<Option<Text>, ReferenceError> {
    match member {
        Member::Text(text) | Member::Value(Value::String(text)) => Ok(Some(text.clone())),
        Member::Value(Value::Array(_) | Value::Object(_)) => {
            Err(shape(format!("{what} is an array or an object")))
        }
        Member::Value(_) => Ok(None),
    }
}

/// The members of an object, by name and value.
fn items<'v>(value: &'v Value, what: &str) -> Result<Vec<(&'v Text, &'v Value)>, ReferenceError> {
    match value {
        Value::Object(object) => Ok(object.iter().map(|(key, value)| (key, value)).collect()),
        _ => Err(shape(format!("{what} is no object"))),
    }
}

/// The tests a disposition entry may name and the twins a row may cite, each by lane, the bindings of
/// the GenMC declaration by id, and the kernel package's texts.
#[derive(Debug)]
pub struct References {
    positive: [BTreeSet<Text>; 2],
    twins: [BTreeSet<Text>; 3],
    bindings: BTreeMap<Text, Value>,
    kernels: BTreeMap<String, String>,
    messages: BTreeMap<String, Vec<String>>,
    /// The kernel package's texts as [`kernel_sources`] returns them.
    pub(super) sources: BTreeMap<String, String>,
    pub(super) unproven: Vec<(Text, Option<Value>)>,
}

impl References {
    /// The positive tests of `lane` (`loom` or `genmc`): for `loom` each test a loom record lists under
    /// `tests` and no loom record lists under `controls`, for `genmc` each case declared `positive`.
    pub fn positive(&self, lane: &str) -> Option<&BTreeSet<Text>> {
        match lane {
            "loom" => Some(&self.positive[0]),
            "genmc" => Some(&self.positive[1]),
            _ => None,
        }
    }

    /// The twins of `lane`: a loom control of a loom record, a GenMC case declared `violation`, and an
    /// RC11 litmus test whose outcome is `Sometimes`.
    pub fn twins(&self, lane: &str) -> Option<&BTreeSet<Text>> {
        match lane {
            "loom" => Some(&self.twins[0]),
            "genmc" => Some(&self.twins[1]),
            "rc11" => Some(&self.twins[2]),
            _ => None,
        }
    }

    /// The last binding entry whose id is the string `id`.
    pub fn binding(&self, id: &Text) -> Option<&Value> {
        self.bindings.get(id)
    }

    /// The kernel package's texts, as [`kernel_texts`] returns them.
    pub fn kernels(&self) -> &BTreeMap<String, String> {
        &self.kernels
    }

    /// The `check!` messages of the kernel source at `path`, a key of [`References::kernels`], that
    /// [`check_site`] gives a line in the source's text as its bytes decode, the text and the rule
    /// [`check_line`](crate::genmc::case::check_line) reads.
    pub fn messages(&self, path: &str) -> &[String] {
        self.messages.get(path).map_or(&[], Vec::as_slice)
    }
}

/// The references of the GenMC declaration `declared`, the litmus list `litmus` and the obligation
/// records `records`, with the kernel package `declared` names read under the checkout `root`. The
/// declaration's case names, those of its profiles included, each have the shape of
/// [`check_names`], and its package is a path [`confined`] finds under `root`.
///
/// # Errors
///
/// `references` returns [`ReferenceError::Shape`] for a declaration whose members are absent or of
/// another shape than the references are read from and for the refusal of [`check_names`],
/// [`ReferenceError::Outside`] for a package that is absolute, holds a `..` component or leaves `root`
/// through a link, and [`ReferenceError::Kernel`] for the error of [`kernel_texts`].
pub fn references(
    declared: &Value,
    litmus: &Value,
    records: &Value,
    root: &Path,
) -> Result<References, ReferenceError> {
    let records = subscript(&Member::Value(records), "records", "the obligation records")?;
    let mut loom = Vec::new();
    for record in members(records, "the obligation records' records")? {
        let job = lookup(&record, "job", "an obligation record")?;
        if job.is_some_and(|job| matches!(job, Value::String(text) if *text == "loom")) {
            loom.push(record);
        }
    }
    let mut controls = BTreeSet::new();
    for record in &loom {
        let Some(listed) = lookup(record, "controls", "a loom record")? else {
            continue;
        };
        for control in members(listed, "a loom record's controls")? {
            let test = subscript(&control, "test", "a loom control")?;
            controls.extend(name_of(&Member::Value(test), "a loom control's test")?);
        }
    }
    let mut tested = BTreeSet::new();
    for record in &loom {
        let tests = subscript(record, "tests", "a loom record")?;
        for test in members(tests, "a loom record's tests")? {
            tested.extend(name_of(&test, "a loom record's test")?);
        }
    }
    let declared_member = Member::Value(declared);
    let cases = items(
        subscript(&declared_member, "cases", "the GenMC declaration")?,
        "the GenMC declaration's cases",
    )?;
    check_names(declared).map_err(shape)?;
    let expecting = |expect: &str| -> Result<BTreeSet<Text>, ReferenceError> {
        let mut found = BTreeSet::new();
        for &(name, case) in &cases {
            let value = subscript(&Member::Value(case), "expect", "a GenMC case")?;
            if matches!(value, Value::String(text) if *text == expect) {
                found.insert(name.clone());
            }
        }
        Ok(found)
    };
    let positive = [&tested - &controls, expecting("positive")?];
    let violations = expecting("violation")?;
    let mut sometimes = BTreeSet::new();
    let litmus_tests = subscript(&Member::Value(litmus), "tests", "the litmus list")?;
    for (name, test) in items(litmus_tests, "the litmus list's tests")? {
        let outcome = subscript(&Member::Value(test), "outcome", "a litmus test")?;
        if matches!(outcome, Value::String(text) if *text == "Sometimes") {
            sometimes.insert(name.clone());
        }
    }
    let mut bindings = BTreeMap::new();
    let listed = subscript(&declared_member, "bindings", "the GenMC declaration")?;
    for entry in members(listed, "the GenMC declaration's bindings")? {
        let id = subscript(&entry, "id", "a binding")?;
        if matches!(id, Value::Array(_) | Value::Object(_)) {
            return Err(shape("a binding's id is an array or an object".to_owned()));
        }
        let Member::Value(value) = entry else {
            unreachable!("an entry with an id is an object");
        };
        if let Value::String(id) = id {
            bindings.insert(id.clone(), value.clone());
        }
    }
    let Value::String(declared_package) =
        subscript(&declared_member, "package", "the GenMC declaration")?
    else {
        return Err(shape(
            "the GenMC declaration's package is no string".to_owned(),
        ));
    };
    let refused = |outside: Outside| {
        ReferenceError::Outside(outside.named(format!(
            "the GenMC declaration's package {}",
            declared_package.repr()
        )))
    };
    // A lone surrogate of the declared text has no form as a path, and `/` and `.` keep theirs, so the
    // text's own spelling decides whether it is absolute or holds `..`.
    plain(Path::new(&declared_package.to_string())).map_err(refused)?;
    let sources = match declared_package.to_os() {
        Some(package) => {
            let directory = confined(root, Path::new(&package)).map_err(refused)?;
            kernel_sources(&directory, root).map_err(ReferenceError::Kernel)?
        }
        None => BTreeMap::new(),
    };
    let messages = sources
        .iter()
        .map(|(path, text)| {
            let mut sited = c_literals(text);
            sited.retain(|message| check_site(text, Some(message)).is_ok());
            (path.clone(), sited)
        })
        .collect();
    let kernels = sources
        .iter()
        .map(|(path, text)| (path.clone(), newlines(text.clone())))
        .collect();
    let unproven = cases
        .iter()
        .filter(|(name, _)| !positive[1].contains(*name))
        .map(|&(name, case)| {
            let file = lookup(&Member::Value(case), "file", "a GenMC case")?.cloned();
            Ok((name.clone(), file))
        })
        .collect::<Result<_, ReferenceError>>()?;
    Ok(References {
        positive,
        twins: [controls, violations, sometimes],
        bindings,
        kernels,
        messages,
        sources,
        unproven,
    })
}

#[cfg(test)]
#[path = "sources_tests.rs"]
pub(crate) mod tests;
