//! What the catalog's check knows of files before it reads a row: the kernel package's texts and the
//! defects of their includes, the files each module declaration of the crate loads, the standing of each
//! file the package includes from the crate, a loom test's model source and its message literals, the
//! `check!` messages of a kernel text, and the tests and bindings a row may cite.
//!
//! A loom test is named by its whole module path. Its model source is the one module file that path
//! reaches from `crates/kestrike/src/mod.rs`: each module the path names is loaded by a declaration
//! the reading of a parent's module declarations finds in its parent, a `#[path]` one or a bare `mod name;`, and the last file reached
//! declares the remaining module inline. A module that its parent declares more than once, inline or
//! by two files, has none.
//!
//! An included file stands as production when a chain of live declarations from a crate root (`mod.rs`,
//! `lib.rs` or `main.rs` of the crate's source directory) loads it, and as excluded when every chain
//! that loads it passes a test-only item. A bare `mod name;` loads `name.rs` or `name/mod.rs` from the
//! directory its module file's declarations load from: the crate's source directory for a root, `D` for
//! `D/mod.rs` and for the sibling `D.rs`, and its own directory for a file a path attribute loads. A
//! `#[path = "..."]` on a `mod` item loads that path from the module file's own directory, and inside
//! inline `mod` blocks both load from the declaring directory extended by the blocks' names. A path
//! attribute counts in a root, in a module file whose bare declarations load from the included file's
//! directory, and nowhere else. Among a macro's tokens a path attribute or a `mod` keyword loads
//! nothing and is refused.
//!
//! Repository paths are texts relative to the checkout's top. A path joins with `/`, drops empty and
//! `.` components and keeps `..`, and a root of exactly two slashes stays. A path attribute's target
//! names its file by the place its walk reaches, each link followed before the `..` after it, as the
//! compiler opens it, and a model source is named by the path the compiler records, the target joined
//! to its module file's directory with each `..`, each `.` and each empty component as written.
//! Paths sort component by component, and the include defects by their file's path as text. A
//! refusal is the catalog check's `scope file` refusal with its sentence, in the order the rules meet it; the classification gives each
//! distinct sentence once. Offsets are byte offsets of the source, which its scanned texts share. A
//! word edge of a pattern stands
//! where [`is_word`] holds on one side only, a letter, a number or `_` of any script.
//!
//! Each function trusts the directories its caller names, the kernel package, the checkout root and
//! the crate tree. A source it reads stands under the checkout root: [`kernel_texts`], the walk of the
//! crate's path holders and the declared package ask [`crate::paths::within`] or
//! [`crate::paths::confined`] before a read, and the model source lookup and the classification ask
//! [`confined_text`] before each read through their [`Reader`]. Build state under a `target` component
//! of the kernel package is set aside and neither read nor held to the root. A [`Reader`] that itself
//! refuses a path outside the checkout gives the error of [`Outside::into_error`], which no function
//! here reads as a missing file.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::sites::{MACRO, Members, call_end, closed_end, direct_entries, line_of, opener};
use crate::classes::{SPACE, WORD, bounded_iter, compiled, is_word};
use crate::genmc::{INCLUDED, check_names, is_file, no_nul, read_text, under_target, walk};
use crate::json::{Text, Value};
use crate::paths::{
    Outside, confined, joined, name, normalize, parent, parts, plain, pure, reached, resolve,
    single, within,
};
use crate::production_text::blanked;
use crate::rust_text::{Lexeme, blank, code, lexemes};
use crate::rust_tokens::{self, Bracket, Entry, Kind as Token, LiteralKind};
use crate::text::{is_space, newlines};

/// The crate whose module tree holds the model sources and the included production files.
const CRATE: &str = "crates/kestrike/src";

/// The name of every refusal this module gives.
const SCOPE_FILE: &str = "scope file";

/// A reader of repository paths: the text at a path relative to the checkout's top, or the error of
/// reading it, [`io::ErrorKind::NotFound`] for a file that does not exist and the error of
/// [`Outside::into_error`] for a path it refuses, unread, as outside the checkout.
pub type Reader<'r> = &'r dyn Fn(&str) -> io::Result<String>;

/// A walk of the kernel package: the sources at a package's path under a checkout root, as
/// [`package_sources`](crate::genmc::package_sources) lists them, or the error that stops the walk.
pub type PackageWalk<'w> = &'w dyn Fn(&Path, &Path) -> io::Result<Vec<PathBuf>>;

/// The text `read` gives for the repository path `path` once [`confined`] finds it under the checkout
/// `root`; a path it refuses is not read.
///
/// # Errors
///
/// The error of [`Outside::into_error`] for a refused path, which names `path`, and the error of `read`.
pub fn confined_text(root: &Path, path: &str, read: Reader<'_>) -> io::Result<String> {
    confined(root, Path::new(path)).map_err(Outside::into_error)?;
    read(path)
}

/// The text `read` gives for the repository path `path` once [`confined`] finds it under `root`, `None`
/// for a read that fails.
///
/// # Errors
///
/// The refusal of a path outside the checkout, by [`confined`] or by the reader.
fn text_or_none(root: &Path, path: &str, read: Reader<'_>) -> Result<Option<String>, Outside> {
    match confined_text(root, path, read) {
        Ok(text) => Ok(Some(text)),
        Err(error) => Outside::from_error(error).map_or(Ok(None), Err),
    }
}

/// The repository path of the place that `path` reaches under the checkout `root`, where `path` is a
/// module file's path as the compiler records it, each `..` kept.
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
fn placed(root: &Path, path: &str) -> Result<String, Outside> {
    if path.starts_with('/') {
        plain(Path::new(path))?;
    }
    within(root, &root.join(path))
        .map_err(|walked| plain(Path::new(&normpath(path))).err().unwrap_or(walked))?;
    // A path that ends in `..` names a directory, which is walked whole and read as no file.
    let file = Some(name(path)).filter(|&file| file != "..");
    let directory = file.map_or_else(|| path.to_owned(), |_| parent(path));
    let home = reached(root, &root.join(directory))?;
    let home = home
        .to_str()
        .ok_or_else(|| Outside::textless(path.to_owned()))?;
    Ok(joined(home, file.unwrap_or("")))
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    Outside(Outside),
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

/// `path` with the suffix of its name replaced by `suffix`.
///
/// # Errors
///
/// `with_suffix` refuses a path with an empty name, such as `.`.
fn with_suffix(path: &str, suffix: &str) -> io::Result<String> {
    if name(path).is_empty() {
        return Err(io::Error::other(format!("{path} has an empty name")));
    }
    Ok(joined(&parent(path), &format!("{}{suffix}", stem(path))))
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

static INLINE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"mod{SPACE}+(?:r#)?({WORD}+){SPACE}*\{{")));

static BARE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"mod{SPACE}+(?:r#)?({WORD}+){SPACE}*;")));

pub(super) static INCLUDE: LazyLock<Regex> = LazyLock::new(|| compiled("include"));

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
    let mut found = Vec::new();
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
            cfg_path(text, head_end)
        };
        match end {
            Some(end) => {
                found.push((start, end));
                at = end;
            }
            None => at = start + 1,
        }
    }
    found
}

/// The end of the `=` after the last `path` between `from` and the first `]` after it that no word
/// character precedes and white space and `=` follow.
fn cfg_path(text: &str, from: usize) -> Option<usize> {
    let close = text[from..]
        .find(']')
        .map_or(text.len(), |offset| from + offset);
    let region = &text[from..close];
    region
        .match_indices("path")
        .filter(|&(offset, _)| {
            !text[..from + offset]
                .chars()
                .next_back()
                .is_some_and(is_word)
        })
        .filter_map(|(offset, _)| {
            let after = from + offset + "path".len();
            ASSIGNED
                .find(&text[after..])
                .map(|assigned| after + assigned.end())
        })
        .last()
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
/// and the place of that path or its refusal.
type Spelling = (String, Result<String, Outside>);

/// What the module declarations of one module file load.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Loads {
    bare: BTreeSet<String>,
    /// Each file a path attribute loads, by the place [`placed`] gives its target, with the names it
    /// is declared under.
    attributed: BTreeMap<String, BTreeSet<String>>,
    /// Under each declared name, each path attribute in the module file's order.
    written: BTreeMap<String, Vec<Spelling>>,
    refusals: Vec<Refusal>,
}

impl Loads {
    /// Whether a path attribute loads `path`, when `attribute`, or else a bare declaration.
    fn holds(&self, path: &str, attribute: bool) -> bool {
        if attribute {
            self.attributed.contains_key(path)
        } else {
            self.bare.contains(path)
        }
    }
}

/// What the module declarations of the module file `module`, whose text is `source` and whose bare
/// declarations load from the directory `child`, load: when `live`, the declarations outside test-only
/// items, else every declaration outside comments and literals. `bare` holds `name.rs` and `name/mod.rs`
/// of each bare `mod name;`; `attributed` holds each file a path attribute loads with the names it is
/// declared under, a name inside inline modules prefixed by theirs and
/// `::`; `refusals` holds a declaration among a macro's tokens, a path attribute that holds an escape,
/// and a path attribute the reading cannot pair with a declaration.
///
/// A path attribute's file is the place its target reaches under the checkout `root`, as [`placed`]
/// follows it from the directory the attribute loads from. An attribute whose target [`placed`]
/// refuses loads no file of `attributed`, and `written` keeps its refusal, named by the module file,
/// the attribute's line, the target's lexical normal form and its text as written.
///
/// Among a macro's tokens a path attribute or a `mod` keyword is refused and loads nothing: a
/// definition's body declares only where it is invoked, and an invocation may drop its tokens or turn
/// them into a declaration. A macro found among the tokens of an earlier one has no tokens of its own.
/// A macro's tokens are those between its brackets, which both stay in the reading, so an inline
/// module that holds a macro call closes where it is written; a bracket that never closes takes the
/// rest of the text as its tokens.
fn loads(root: &Path, module: &str, child: &str, source: &str, live: bool) -> Loads {
    let (text, scanned) = if live {
        blanked(source)
    } else {
        (source.to_owned(), code(source))
    };
    let (text, scanned) = (text.as_str(), scanned.as_str());
    let mut found = Loads::default();
    let mut view = scanned.to_owned();
    for head in bounded_iter(&MACRO, scanned) {
        let whole = head.get_match();
        let open = whole.end() - 1;
        if !matches!(view.as_bytes()[open], b'(' | b'[' | b'{') {
            continue;
        }
        let end = closed_end(&view, open).map_or(view.len(), |past| past - 1);
        let tokens = &view[whole.end()..end];
        if mod_keywords(tokens).next().is_some() || !path_attributes(tokens).is_empty() {
            found.refusals.push(Refusal::scope(format!(
                "{module}:{}: a module declaration inside a macro's tokens, which the scope rule \
                 cannot read",
                line_of(&view, whole.start())
            )));
        }
        let hidden = blank(tokens);
        view.replace_range(whole.end()..end, &hidden);
    }
    let inline: Vec<(String, usize, usize)> = bounded_iter(&INLINE, &view)
        .map(|block| {
            let open = block.get_match().end() - 1;
            let name = block
                .get(1)
                .expect("INLINE has group 1")
                .as_str()
                .to_owned();
            (name, open, call_end(&view, open))
        })
        .collect();
    let enclosing = |offset: usize| -> Vec<&str> {
        inline
            .iter()
            .filter(|&&(_, low, high)| low < offset && offset < high)
            .map(|(name, _, _)| name.as_str())
            .collect()
    };
    let mut marked = BTreeSet::new();
    for declared in DECLARED.captures_iter(text) {
        let start = declared.get_match().start();
        if view.as_bytes()[start] != b'#' {
            continue;
        }
        marked.insert(declared.name("mod").expect("DECLARED has mod").start());
        let inside = enclosing(start);
        let target = declared.name("path").expect("DECLARED has path").as_str();
        if target.contains('\\') {
            found.refusals.push(Refusal::scope(format!(
                "{module}:{}: the path attribute holds an escape the scope rule cannot read",
                line_of(text, start)
            )));
            continue;
        }
        let base = if inside.is_empty() {
            parent(module)
        } else {
            joined(child, &inside.join("/"))
        };
        let recorded = joined(&base, target);
        let place = placed(root, &recorded).map_err(|outside| {
            outside.named(format!(
                "{module}:{}: the target {} of the path attribute {}",
                line_of(text, start),
                normpath(&recorded),
                Text::from(target).repr()
            ))
        });
        let mut names = inside.clone();
        names.push(declared.name("name").expect("DECLARED has name").as_str());
        let name = names.join("::");
        if let Ok(place) = &place {
            let declared = found.attributed.entry(place.clone()).or_default();
            declared.insert(name.clone());
        }
        let spelled = if inside.is_empty() {
            directory(module)
        } else {
            under(child, &inside.join("/"))
        };
        let spellings = found.written.entry(name).or_default();
        spellings.push((under(&spelled, target), place));
    }
    if path_attributes(&view).len() != marked.len() {
        found.refusals.push(Refusal::scope(format!(
            "{module} holds a path attribute the scope rule cannot read"
        )));
    }
    for declaration in bounded_iter(&BARE, &view) {
        let start = declaration.get_match().start();
        if marked.contains(&start) {
            continue;
        }
        let name = declaration.get(1).expect("BARE has group 1").as_str();
        let home = joined(child, &enclosing(start).join("/"));
        found.bare.insert(joined(&home, &format!("{name}.rs")));
        found.bare.insert(joined(&home, &format!("{name}/mod.rs")));
    }
    found
}

/// (the name, the text) of the model source of loom test `test`, read down from the crate's
/// `mod.rs` through `read`: each module the path names is loaded by a declaration the reading of module declarations finds in its
/// parent with comments and literals passed over, and the last file reached declares the remaining
/// module inline. `None` when a declaration or the file it loads is missing, or when a parent declares
/// one module more than once, inline, by two files or by path attributes that reach two places, which
/// only a `cfg` this lookup does not evaluate tells apart. A read error counts as a missing file, so
/// `name/mod.rs` stands for a `name.rs` that cannot be read.
///
/// The name is the path the compiler records for the file, which a panic in it reports: a module
/// file's directory joined with a path attribute's target as written or with a bare declaration's file
/// name, each `..`, each `.` and each empty component of the target kept. A module file's directory
/// is its name up to the last component, as [`Path::parent`] gives it. Where several path
/// attributes of one module reach one place, the first names it. Each file is read at the place
/// [`placed`] gives its name under the checkout `root`, and a module's children load from the
/// directory of its name.
///
/// # Errors
///
/// A module file outside the checkout, which is not read: the refusal of [`placed`] for the file's
/// name, or the refusal that `loads` names by a path attribute. Every path attribute that declares a
/// module of the test's path is held, under whatever `cfg` it stands.
pub fn module_file(
    test: &str,
    root: &Path,
    read: Reader<'_>,
) -> Result<Option<(String, String)>, Unread> {
    let text_at = |path: &str| {
        placed(root, path)
            .and_then(|placed| text_or_none(root, &placed, read))
            .map_err(Unread::Outside)
    };
    let mut names: Vec<&str> = test.split("::").collect();
    names.pop();
    let mut names = names.as_slice();
    let mut home = CRATE.to_owned();
    let mut path = under(&home, "mod.rs");
    let mut text = text_at(&path)?;
    while let (Some(current), Some((&first, rest))) = (&text, names.split_first()) {
        let scanned = code(current);
        let declared = loads(root, &path, &home, current, false);
        let mut places = BTreeSet::new();
        let spellings = declared.written.get(first).map_or(&[][..], Vec::as_slice);
        for (_, place) in spellings {
            places.insert(place.clone().map_err(Unread::Outside)?);
        }
        let inline = opens_inline(&scanned, first);
        let bare = declared
            .bare
            .contains(&joined(&home, &format!("{first}.rs")));
        if places.len() + usize::from(bare) + usize::from(inline) != 1 {
            return Ok(None);
        }
        if inline {
            break;
        }
        let files: Vec<String> = match spellings.first() {
            None => vec![
                under(&home, &format!("{first}.rs")),
                under(&home, &format!("{first}/mod.rs")),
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
        home = if !spellings.is_empty() || name(&chosen) == "mod.rs" {
            directory(&chosen)
        } else {
            under(&directory(&chosen), stem(&chosen))
        };
        text = text_at(&chosen)?;
        path = chosen;
        names = rest;
    }
    Ok(text.map(|text| (path, text)))
}

/// Whether `scanned` opens an inline module named `name`: `mod` with no word character before it, white
/// space, an optional `r#`, `name` as written, optional white space and `{`. The white space after `mod`
/// may end inside `name` when `name` opens with white space.
fn opens_inline(scanned: &str, name: &str) -> bool {
    scanned.match_indices("mod").any(|(at, _)| {
        if scanned[..at].chars().next_back().is_some_and(is_word) {
            return false;
        }
        let rest = &scanned[at + 3..];
        let spaces: Vec<usize> = rest
            .char_indices()
            .take_while(|&(_, c)| is_space(u32::from(c)))
            .map(|(offset, c)| offset + c.len_utf8())
            .collect();
        spaces.iter().any(|&after| {
            let tail = &rest[after..];
            [tail.strip_prefix("r#"), Some(tail)]
                .into_iter()
                .flatten()
                .filter_map(|tail| tail.strip_prefix(name))
                .any(|tail| {
                    tail.trim_start_matches(|c: char| is_space(u32::from(c)))
                        .starts_with('{')
                })
        })
    })
}

/// The text of the model source [`module_file`] finds for loom test `test`.
///
/// # Errors
///
/// The refusal of [`module_file`].
pub fn module_source(test: &str, root: &Path, read: Reader<'_>) -> Result<Option<String>, Unread> {
    Ok(module_file(test, root, read)?.map(|(_, text)| text))
}

/// The contents of the string literals of `text` passed to an assertion, a panic or an `expect`.
pub fn diagnostics(text: &str) -> Result<Vec<String>, rust_tokens::Refusal> {
    Ok(diagnostic_sites(text)?
        .into_iter()
        .map(|(content, _)| content)
        .collect())
}

fn message_commas(name: &str) -> Option<usize> {
    match name {
        "assert" | "debug_assert" => Some(1),
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => Some(2),
        "panic" | "unreachable" => Some(0),
        _ => None,
    }
}

pub fn diagnostic_sites(text: &str) -> Result<Vec<(String, usize)>, rust_tokens::Refusal> {
    let tokens = rust_tokens::read(text)?;
    let groups = tokens
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches!(entry.kind(), Token::Group { .. }))
        .map(|(index, _)| Some(index));
    let mut found = Vec::new();
    for holder in std::iter::once(None).chain(groups) {
        let around = Members::new(text, direct_entries(&tokens, holder));
        for at in 0..around.len() {
            let Some(Token::Group { bracket, .. }) = around.entry(at).map(|entry| entry.kind())
            else {
                continue;
            };
            let named = match at.checked_sub(1).and_then(|before| around.sign(before)) {
                Some("!") => at
                    .checked_sub(2)
                    .filter(|&name| {
                        name.checked_sub(1).and_then(|dollar| around.sign(dollar)) != Some("$")
                    })
                    .and_then(|name| Some((name, message_commas(around.ident(name)?)?))),
                _ if *bracket == Bracket::Parenthesis
                    && around.ident(at.wrapping_sub(1)) == Some("expect") =>
                {
                    at.checked_sub(2)
                        .filter(|&dot| around.sign(dot) == Some("."))
                        .map(|dot| (dot + 1, 0))
                }
                _ => None,
            };
            let (Some((name, commas)), Some(group)) = (named, around.index(at)) else {
                continue;
            };
            let members = Members::new(text, direct_entries(&tokens, Some(group)));
            let (arguments, _) = members.split();
            let message = arguments
                .get(commas)
                .filter(|argument| argument.len() == 1)
                .and_then(|argument| members.entry(argument.start));
            let content = match message.map(Entry::kind) {
                Some(Token::Literal {
                    kind:
                        LiteralKind::Str
                        | LiteralKind::RawStr
                        | LiteralKind::ByteStr
                        | LiteralKind::RawByteStr
                        | LiteralKind::CStr
                        | LiteralKind::RawCStr,
                    content: Some(content),
                }) => content.clone(),
                _ => continue,
            };
            if let Some(entry) = around.entry(name) {
                found.push((content.start, text[content].to_owned(), entry.line()));
            }
        }
    }
    found.sort_by_key(|&(start, ..)| start);
    Ok(found
        .into_iter()
        .map(|(_, content, line)| (content, line))
        .collect())
}

/// (path, line) of the one assertion, panic or `expect` in the model source of loom test `test` whose
/// message literal holds `failure`, or `None` when no model source or other than one such literal
/// stands there.
///
/// # Errors
///
/// The refusal of [`module_file`].
pub fn loom_site(
    test: &str,
    failure: &str,
    root: &Path,
    read: Reader<'_>,
) -> Result<Option<(String, usize)>, Unread> {
    let Some((path, text)) = module_file(test, root, read)? else {
        return Ok(None);
    };
    let sites = diagnostic_sites(&text).map_err(|refusal| Unread::NoRust {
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
        [line] => Some((path, *line)),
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

/// The crate sources under the tree `tree`, relative to it and in component order, whose text holds a
/// path attribute. `read` gives each source's text by its path relative to `tree`, the path a holder
/// is listed and read again under, so a reader that keeps each path's first result reads each source
/// once; a source whose path is no UTF-8, which `read` cannot name, is read where it stands. A source
/// that cannot be read holds none.
///
/// The crate's source directory and each source stand under `tree`, as [`confined`] and [`within`]
/// decide it: the directory is asked before it is listed, and each source before it is read and
/// whatever stands where a link leads.
///
/// # Errors
///
/// `path_holders` returns an error of [`walk`] or [`is_file`], the error of [`Outside::into_error`] for
/// the source directory or a source that leaves `tree`, the error of a read that `read` refuses as
/// outside the checkout, and an error of kind [`io::ErrorKind::InvalidData`] for a path that is no
/// UTF-8.
fn path_holders(tree: &Path, read: Reader<'_>) -> io::Result<Vec<String>> {
    let directory = confined(tree, Path::new(CRATE)).map_err(Outside::into_error)?;
    let mut sources: Vec<PathBuf> = walk(&directory)?
        .into_iter()
        .filter(|path| named_rs(path))
        .collect();
    sources.sort();
    let mut holders = Vec::new();
    for path in sources {
        within(tree, &path).map_err(Outside::into_error)?;
        if !is_file(&path)? {
            continue;
        }
        let relative = path.strip_prefix(tree).unwrap_or(&path);
        let text = match relative.to_str() {
            Some(relative) => read(relative),
            None => read_text(&path),
        };
        let text = match text {
            Err(error) if Outside::of(&error).is_some() => return Err(error),
            text => text.unwrap_or_default(),
        };
        if !path_attributes(&text).is_empty() {
            holders.push(text_of(relative)?);
        }
    }
    Ok(holders)
}

/// The longest chain of module files, each declared by the next, that the classification follows.
pub const CHAIN: usize = 400;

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
    Text(String),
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
    pathed: BTreeSet<String>,
    scope: Scope,
    /// The module files whose standings are being found, one inside the next.
    depth: usize,
}

impl Classifier<'_> {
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

    /// The text of `module` through the reader, read once.
    ///
    /// # Errors
    ///
    /// The error of a read the reader refuses as outside the checkout, which ends the classification.
    fn source(&mut self, module: &str) -> io::Result<Source> {
        if !self.texts.contains_key(module) {
            let source = match (self.read)(module) {
                Ok(text) => Source::Text(text),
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
            let Some(Source::Text(text)) = self.texts.get(module) else {
                unreachable!("a module file is parsed after its text is read");
            };
            let found = loads(self.root, module, child, text, live);
            for refusal in found.refusals.clone() {
                self.once(refusal.message);
            }
            self.parsed.insert(key.clone(), found);
        }
        &self.parsed[&key]
    }

    /// The standing a bare declaration gives crate source `file` and the standing a path attribute
    /// gives it. A file whose standing is being found has none.
    fn place(&mut self, file: &str) -> io::Result<Standings> {
        if let Some(&found) = self.places.get(file) {
            return Ok(found);
        }
        if self.depth == CHAIN {
            return Err(io::Error::other(format!(
                "module files chain more than {CHAIN} deep at {file}"
            )));
        }
        self.places.insert(file.to_owned(), [None, None]);
        self.depth += 1;
        let found = if self.roots.iter().any(|root| root == file) {
            Ok([Some(Standing::Production); 2])
        } else {
            self.declared(file).map(|(standings, _)| standings)
        };
        self.depth -= 1;
        let found = found?;
        self.places.insert(file.to_owned(), found);
        Ok(found)
    }

    /// The module files whose bare declarations load from `directory`, the directory of `file`: its
    /// `mod.rs` and sibling `D.rs` (the roots for the crate's source directory), then in component order
    /// each file of the directory that a path attribute of a path holder or of those module files names.
    fn searched(&mut self, file: &str, directory: &str) -> io::Result<Vec<String>> {
        let named: Vec<String> =
            if directory != CRATE && !directory.starts_with(&format!("{CRATE}/")) {
                Vec::new()
            } else if directory == CRATE {
                self.roots.to_vec()
            } else {
                vec![joined(directory, "mod.rs"), with_suffix(directory, ".rs")?]
            };
        let mut names = self.pathed.clone();
        for module in &named {
            if let Source::Text(text) = self.source(module)? {
                names.extend(declared_names(&text));
            }
        }
        let mut others: Vec<String> = names
            .iter()
            .filter(|name| *name != "mod.rs" && single(name.as_ref()))
            .map(|name| joined(directory, name))
            .filter(|module| module != file && !named.contains(module))
            .collect();
        others.sort_by(|left, right| parts(left).cmp(&parts(right)));
        Ok(named.into_iter().chain(others).collect())
    }

    /// The standings of [`Classifier::place`] for `file`, and the module files whose bare declarations
    /// load from its directory, which a refusal names as searched.
    fn declared(&mut self, file: &str) -> io::Result<(Standings, Vec<String>)> {
        let directory = if name(file) == "mod.rs" {
            parent(&parent(file))
        } else {
            parent(file)
        };
        let modules = self.searched(file, &directory)?;
        let extra: Vec<String> = self
            .roots
            .iter()
            .chain(&self.holders)
            .filter(|module| !modules.contains(module))
            .cloned()
            .collect();
        let file_name = name(file).to_owned();
        let mut found: Standings = [None, None];
        for module in modules.iter().chain(&extra) {
            let home = modules.contains(module);
            let source = self.source(module)?;
            if let (Source::Failed(error), true) = (&source, home) {
                self.once(format!(
                    "{module} cannot be read to classify {file}: {error}"
                ));
                found[0] = first(found[0], Some(Standing::Unreadable));
            }
            let is_root = self.roots.contains(module);
            let Source::Text(text) = source else {
                continue;
            };
            if !(home || is_root || text.contains(&file_name)) {
                continue;
            }
            let child = if home {
                directory.clone()
            } else if matches!(name(module), "mod.rs" | "lib.rs" | "main.rs") {
                parent(module)
            } else {
                joined(&parent(module), stem(module))
            };
            let anywhere = self.parse(module, &child, false);
            let loaded = [anywhere.holds(file, false), anywhere.holds(file, true)];
            for attribute in [false, true] {
                if !loaded[usize::from(attribute)] {
                    continue;
                }
                let standing = if !home && !is_root {
                    Some(Standing::Elsewhere)
                } else if attribute || is_root || name(module) == "mod.rs" {
                    let [bare, attributed] = self.place(module)?;
                    first(bare, attributed)
                } else {
                    let sibling = *module == with_suffix(&directory, ".rs")?;
                    self.place(module)?[usize::from(!sibling)]
                };
                let tested = standing == Some(Standing::Production)
                    && !self.parse(module, &child, true).holds(file, attribute);
                let state = if tested {
                    Some(Standing::Excluded)
                } else {
                    standing
                };
                let slot = &mut found[usize::from(attribute)];
                *slot = first(*slot, state);
            }
        }
        Ok((found, modules))
    }
}

/// The files outside the kernel package at `package` that it includes by `#[path]`, as `package_walk`
/// lists them, classified by the declarations that load each one, relative to the checkout `root`.
///
/// `package_walk` lists the sources that the scope rule classifies. The path holders are the crate
/// sources under `tree` whose text holds a path attribute. Each crate source is listed under `tree`
/// and read through `read` by its path relative to `tree`, and each module file is read through
/// `read`, both where [`confined_text`] finds the path under `root`. When a crate source's path
/// contains invalid UTF-8, the scan reads the file directly under `tree`. A source of the package
/// that resolves inside it is passed over, one outside `root` is refused, and each other is
/// production, excluded, refused as declared only by a path attribute elsewhere, refused as declared
/// by no module file. A module file of its directory that cannot be read is refused by name, and the
/// file takes the standing its other declarations give it, in neither list when they give none.
/// Unless the read reports a path outside the checkout, the classifier treats an unreadable crate
/// source as having no path attributes. A read refused as outside the checkout ends the
/// classification at once, as does a crate source, a module file or a holder that leaves `tree` or
/// the checkout through a link.
///
/// # Errors
///
/// `scope_files` returns an error of `package_walk`, of the walk of the crate's sources, of [`resolve`]
/// for a source, the package or `root`, an error of kind [`io::ErrorKind::InvalidData`] for a path that is no
/// UTF-8, an error for an included file at the top of the checkout whose standing depends on a
/// sibling named after the top's own empty name, and the error of [`Outside::into_error`] for the first
/// source outside the checkout, including any crate source that [`confined_text`] or `read` refuses
/// as outside.
pub fn scope_files(
    package: &Path,
    root: &Path,
    read: Reader<'_>,
    tree: &Path,
    package_walk: PackageWalk<'_>,
) -> io::Result<Scope> {
    let confining = |path: &str| confined_text(root, path, read);
    let mut classifier = Classifier {
        root,
        read: &confining,
        roots: ["mod.rs", "lib.rs", "main.rs"].map(|name| joined(CRATE, name)),
        texts: BTreeMap::new(),
        parsed: BTreeMap::new(),
        places: BTreeMap::new(),
        holders: Vec::new(),
        pathed: BTreeSet::new(),
        scope: Scope::default(),
        depth: 0,
    };
    for holder in path_holders(tree, &confining)? {
        if let Source::Text(text) = classifier.source(&holder)? {
            classifier.pathed.extend(declared_names(&text));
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
        let ([bare, attributed], searched) = classifier.declared(&relative)?;
        match first(bare, attributed) {
            Some(Standing::Production) => classifier.scope.included.push(relative),
            Some(Standing::Elsewhere) => classifier.once(format!(
                "{relative} is declared only by a path attribute outside its module files and the \
                 crate root, in a file whose place in the crate the scope rule does not read"
            )),
            Some(Standing::Excluded) => classifier.scope.excluded.push(relative),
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
