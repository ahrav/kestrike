//! A GenMC case build compiles the kernel package's files and the production files they include by
//! `#[path]`; [`package_sources`] lists them. A transcription check compares Rust texts in their
//! [`normalized`] form and finds an item's body by its header with [`bodies`]. A word character of
//! both is a member of [`WORD`]: a letter, a number or `_` that Unicode had assigned by version 13.0.
//!
//! Offsets are byte offsets. [`read_text`] decodes a file as UTF-8 and reads `\r\n` and a lone `\r` as
//! `\n`. [`walk`] lists all entries under a directory, including hidden entries and symbolic links, and
//! recurses only into entries of type directory.
//! [`walk`] trusts the directory its caller names, with every link in it. [`package_sources`] holds
//! each file of the package to the checkout root: a file that leaves it through a link is refused
//! before any file of the package is read.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, compiled};
use crate::ownership::{Opened, PathError, ignored, open_regular, status};
use crate::paths::{Outside, resolve, within};
use crate::production_text::closing;
use crate::python::{self, WORD};
use crate::rust_text::{Lexeme, lexemes};
use crate::text::{newlines, strip_str};

/// A `#[path = "..."]` attribute at the start of a line, in the one spelling a case build's include scan
/// reads; group 1 is the path.
pub static INCLUDED: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r#"(?m)^{SPACE}*#\[path = "([^"]+)"\]"#)));

static SPACES: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("{SPACE}+")));

static PUNCTUATION: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(" ?([^{w} ]) ?", w = *WORD)));

/// The text that stands for a lexeme of `kind` in [`code`].
pub fn lexeme_text(kind: Lexeme) -> &'static str {
    match kind {
        Lexeme::Comment | Lexeme::Unclosed => " ",
        Lexeme::String => "\"\"",
        Lexeme::Char => "''",
    }
}

/// `text` with each comment, a nested block comment whole, as one space, each string literal as `""` after
/// any `b` or `c` prefix and each char literal as `''`, so a delimiter inside a literal never closes a
/// scope or an argument list. A lifetime stays in the code, and a block comment that never closes runs to
/// the end of `text`. The result keeps no offsets of `text`.
pub fn code(text: &str) -> String {
    let mut pieces = String::with_capacity(text.len());
    let mut index = 0;
    for (kind, start, end) in lexemes(text) {
        pieces.push_str(&text[index..start]);
        pieces.push_str(lexeme_text(kind));
        index = end;
    }
    pieces.push_str(&text[index..]);
    pieces
}

/// [`code`] of `text` with each run of white space as one space, kept only where a word character stands
/// on both sides of it.
pub fn normalized(text: &str) -> String {
    let code = code(text);
    let spaced = SPACES.replace_all(&code, " ");
    strip_str(&PUNCTUATION.replace_all(&spaced, "$1")).to_owned()
}

/// The `{...}` bodies, in order, of the items in `text` whose header is `header`. For Rust source the
/// caller passes the [`normalized`] text and header: the header matches literally, and every brace and
/// `;` counts as syntax. A header counts where
/// neither a word character nor `.` stands before it and no word character after it. Its body is the
/// brace block that opens at the first `{` after it; a `;` before that brace, or a block that never
/// closes, gives it none.
pub fn bodies(text: &str, header: &str) -> Vec<String> {
    body_spans(text, header)
        .into_iter()
        .map(|(open, close)| text[open..close].to_owned())
        .collect()
}

/// The half-open byte range in `text` of each body [`bodies`] returns, in the same order: `start` is
/// the offset of the body's opening `{` and `end` the offset just past its closing `}`.
pub fn body_spans(text: &str, header: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at <= text.len() {
        let Some(offset) = text[at..].find(header) else {
            break;
        };
        let start = at + offset;
        let end = start + header.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        if before.is_some_and(|c| python::is_word(c) || c == '.')
            || after.is_some_and(python::is_word)
        {
            at = start + text[start..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        at = if header.is_empty() {
            end + after.map_or(1, char::len_utf8)
        } else {
            end
        };
        found.extend(body_after(text, end));
    }
    found
}

fn body_after(text: &str, end: usize) -> Option<(usize, usize)> {
    let open = end + text[end..].find(['{', ';'])?;
    if text.as_bytes()[open] == b';' {
        return None;
    }
    closing(text, open).map(|close| (open, close))
}

/// The text of the file at `path`, decoded as UTF-8, with `\r\n` and a lone `\r` read as `\n`.
///
/// # Errors
///
/// `read_text` returns the error of opening or reading the file, and an error of kind
/// [`io::ErrorKind::InvalidData`] for bytes that are no UTF-8.
pub fn read_text(path: &Path) -> io::Result<String> {
    fs::read_to_string(path).map(newlines)
}

/// The text of `path`, relative to the checkout's top `top`, decoded as UTF-8 with the file's own line
/// endings; empty and `.` components of `path` name nothing.
///
/// # Errors
///
/// `read_decoded` propagates open and read errors. `read_decoded` returns
/// [`io::ErrorKind::InvalidData`] for invalid UTF-8 and [`io::ErrorKind::Other`] for a FIFO, a socket or a
/// device, which it does not wait on. A directory gives the error of a read of it.
pub fn read_decoded(top: &Path, path: &str) -> io::Result<String> {
    let relative: PathBuf = Path::new(path)
        .components()
        .filter(|component| *component != Component::CurDir)
        .collect();
    read_regular(&top.join(relative))
}

pub(crate) fn read_regular(path: &Path) -> io::Result<String> {
    match open_regular(path).map_err(PathError::into_error)? {
        Opened::File(file) => io::read_to_string(file),
        Opened::Other => Err(match fs::metadata(path) {
            Ok(found) if found.is_dir() => io::Error::from_raw_os_error(libc::EISDIR),
            _ => io::Error::other("the entry is no regular file"),
        }),
        Opened::Absent => {
            let missing = || io::ErrorKind::NotFound.into();
            Err(fs::metadata(path).err().unwrap_or_else(missing))
        }
    }
}

/// The metadata of `path` with links followed, or `None` for a path that names no file.
fn stat(path: &Path) -> io::Result<Option<fs::Metadata>> {
    status(path).map_err(|error| io::Error::new(error.error().kind(), error))
}

/// Whether `path`, with links followed, is a regular file; a path that names no file is none: a missing
/// component, a component that is no directory, a link loop or a NUL byte.
///
/// # Errors
///
/// `is_file` returns every other error of the lookup.
pub fn is_file(path: &Path) -> io::Result<bool> {
    Ok(stat(path)?.is_some_and(|metadata| metadata.is_file()))
}

/// Adds every entry under the directory `directory` to `found`, entering each subdirectory that is no
/// link.
fn entries_under(directory: &Path, found: &mut Vec<PathBuf>, depth: usize) -> io::Result<()> {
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
    for (path, kind) in listed? {
        found.push(path.clone());
        if descends(kind)? {
            entries_under(&path, found, depth + 1)?;
        }
    }
    Ok(())
}

/// The deepest directory under its root that [`walk`] enters.
pub const WALK_DEPTH: usize = 900;

/// Whether the walk enters an entry of type `kind`, which a lookup without following links gave: a
/// directory, and no link. A lookup that names no file, or one refused permission, is a leaf.
///
/// # Errors
///
/// `descends` returns every other error of the lookup.
fn descends(kind: io::Result<fs::FileType>) -> io::Result<bool> {
    match kind {
        Ok(kind) => Ok(kind.is_dir()),
        Err(error) if ignored(&error) || error.kind() == io::ErrorKind::PermissionDenied => {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Every entry under the directory `root` (files, directories and links), each once, in no stated order.
/// A `root` that is no directory has none.
///
/// # Errors
///
/// If a directory listing fails, `walk` returns the listing error.
pub fn walk(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    if stat(root)?.is_some_and(|metadata| metadata.is_dir()) {
        entries_under(root, &mut found, 0)?;
    }
    Ok(found)
}

/// Whether a component of `path` below `root` is named `target`, where build state stands.
pub fn under_target(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root)
        .is_ok_and(|relative| relative.iter().any(|part| part == "target"))
}

/// `target` when it holds no NUL byte.
///
/// # Errors
///
/// `no_nul` refuses an include path that holds a NUL byte, which names no file.
pub fn no_nul(target: &str) -> io::Result<&str> {
    if target.contains('\0') {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "the include path {} holds a NUL byte",
                crate::text::Text::from(target).repr()
            ),
        ))
    } else {
        Ok(target)
    }
}

/// The files a case build compiles: the regular files under `package`, links to one included, with
/// build state under a `target` component aside, in component order; then, each once and in component
/// order, the resolved paths of the `#[path]` attributes [`INCLUDED`] reads in the package's `.rs` files
/// that are none of those files. The package and each entry under it stand under the checkout `root`,
/// as [`within`] decides it: the package is asked before it is listed, and each entry, in component
/// order, before any file is read and whatever stands where a link leads. Build state under a `target`
/// component is set aside and not asked. An included path is resolved and listed, and is not read.
///
/// # Errors
///
/// `package_sources` returns an error of [`walk`] or [`is_file`], the error of
/// [`Outside::into_error`] for the package or the first entry of it that leaves `root` through a link,
/// named relative to `root`, an error of reading a `.rs` file of the package ([`io::ErrorKind::InvalidData`] for one
/// that is no UTF-8), and of [`resolve`], which refuses an included path whose lookup meets a link loop.
pub fn package_sources(package: &Path, root: &Path) -> io::Result<Vec<PathBuf>> {
    within(root, package).map_err(Outside::into_error)?;
    let mut listed = walk(package)?;
    listed.sort_by_cached_key(|path| decoded(path));
    let mut files = Vec::new();
    for path in listed {
        if under_target(&path, package) {
            is_file(&path)?;
            continue;
        }
        within(root, &path).map_err(Outside::into_error)?;
        if is_file(&path)? {
            files.push(path);
        }
    }
    let mut included = BTreeSet::new();
    for path in &files {
        if path.extension() != Some(OsStr::new("rs")) {
            continue;
        }
        let text = read_text(path)?;
        let parent = path.parent().unwrap_or(Path::new(""));
        for found in INCLUDED.captures_iter(&text) {
            let target = found.get(1).expect("INCLUDED has group 1").as_str();
            included.insert(resolve(&parent.join(no_nul(target)?))?);
        }
    }
    let listed: BTreeSet<&PathBuf> = files.iter().collect();
    let mut extra: Vec<PathBuf> = included
        .into_iter()
        .filter(|path| !listed.contains(path))
        .collect();
    extra.sort_by_cached_key(|path| decoded(path));
    files.extend(extra);
    Ok(files)
}

/// `decoded` is the sort key of `path` as Python orders `pathlib` paths: each component as text, a byte
/// outside UTF-8 standing as its surrogate escape.
fn decoded(path: &Path) -> Vec<crate::text::Text> {
    path.components()
        .map(|part| crate::text::Text::from_os(part.as_os_str()))
        .collect()
}

#[cfg(test)]
#[path = "../genmc_tests.rs"]
mod tests;
