//! The roots of a package under `src` share a module directory. Only a root expands sibling includes.

use std::cell::RefCell;
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::ffi::CString;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::ops::Range;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
#[cfg(not(target_os = "linux"))]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

use unicode_ident::is_xid_continue;

use crate::classes::{compiled, is_word};
use crate::fixtures::close;
use crate::ownership::{self, PathError};
use crate::rust_text::{Lexeme, code, lexemes};
use crate::rust_tokens::shebang_end;
use crate::text::{LONE_RETURN, lone_return, newlines};
#[cfg(target_os = "linux")]
use crate::verify_receipts::{DESCRIPTORS, open_followed, reopened};

use super::declarations::{Depths, balanced, blank, opens_with_inner};
use super::generated;

pub(super) const LIMIT: u64 = 8 << 20;
/// The byte order mark, which Rust drops from the start of a source file.
const MARK: char = '\u{feff}';
static INCLUDE: LazyLock<regex::Regex> =
    LazyLock::new(|| compiled(r#"(?m)^[ \t]*(?:::)?(?:core::|std::)?include!\("([^"/]+)"\);"#));
/// The path of the one call that the splice takes. A file that the root does not spell, as
/// a module's that exports a macro, can give the name of every other call of [`INCLUDE`] to
/// another macro than the standard library's.
const ROOTED: &str = "::core::include!";
/// An `extern crate` item that gives a crate the name `core`, which [`ROOTED`] then names.
/// Between its tokens stand the lexer's blanks. Every such item of a build stands in the
/// root's own text: the compiler refuses a macro-expanded `extern crate` that takes a name of
/// the extern prelude, as `core` is, and one that an included file holds, so neither a
/// macro's input nor a sibling makes the alias in a text that builds.
pub(super) static ALIASING: LazyLock<regex::Regex> = LazyLock::new(|| {
    let gap = blank();
    compiled(&format!(
        r"\bextern{gap}+crate\b[^;]*\bas{gap}+(?:r#)?core{gap}*;"
    ))
});
/// The token `mod` in masked code.
static MODULE: LazyLock<regex::Regex> = LazyLock::new(|| compiled(r"\bmod\b"));

/// `held` follows symbolic links and opens `path` with `O_PATH`, so a caller reads the entry's type
/// before any data open.
#[cfg(target_os = "linux")]
fn held(path: &Path) -> io::Result<File> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    open_followed(None, &name, libc::O_PATH)
}

#[cfg(not(target_os = "linux"))]
fn held(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

#[cfg(target_os = "linux")]
fn readable(held: File, entry: &Metadata) -> io::Result<File> {
    reopened(&held, entry).map_err(io::Error::from)
}

#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the signature is the one the Linux form needs"
)]
fn readable(held: File, _: &Metadata) -> io::Result<File> {
    Ok(held)
}

/// `spelled` accepts the kernel's path for `held` only if its device and inode numbers match
/// `entry`, the status of `held`: the kernel writes ` (deleted)` behind the path of a held entry
/// whose name is removed.
#[cfg(target_os = "linux")]
fn spelled(held: &File, entry: &Metadata) -> Option<PathBuf> {
    let link = Path::new(DESCRIPTORS).join(held.as_raw_fd().to_string());
    let spelled = std::fs::read_link(link).ok()?;
    let named = std::fs::symlink_metadata(&spelled).ok()?;
    ((named.dev(), named.ino()) == (entry.dev(), entry.ino())).then_some(spelled)
}

/// The two sentences of [`contained`] that name the directory a file is held to.
struct Held {
    /// For a directory whose name no longer names the directory held for it.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(
            dead_code,
            reason = "the Linux form alone asks the kernel for the name"
        )
    )]
    renamed: &'static str,
    /// For a file that resolves outside the directory.
    outside: &'static str,
}

/// A sibling file is held to the package of the root that includes it.
const PACKAGE: Held = Held {
    renamed: "the package's name no longer names the directory held for it",
    outside: "the file resolves outside the package of its root",
};

/// A root and a module file that a lookup selects are held to the checkout it reads.
const CHECKOUT: Held = Held {
    renamed: "the checkout's name no longer names the directory held for it",
    outside: "the file resolves outside the checkout",
};

/// The descriptor of `under` anchors the containment check to the directory opened there, and
/// the kernel spells both paths. A directory the caller spells otherwise than the kernel does,
/// as in a case-folding directory, therefore contains its files. If another directory replaces
/// the held one at `under`, `included` rejects files from the replacement. `under` is the
/// package of a root for a sibling file the root includes; `words` gives the sentences that
/// name it. The check itself is [`contained`]'s, which a lookup asks for a root and a module
/// file with its checkout's top ([`in_checkout`]).
///
/// # Errors
///
/// The system's error for a file that is absent and for a hold, a status or an open that
/// fails, and the errors of [`contained`].
#[cfg(target_os = "linux")]
fn included(path: &Path, under: &Path, words: &Held, step: impl FnOnce()) -> io::Result<File> {
    let within = held(under)?;
    let held = held(path)?;
    step();
    let entry = held.metadata()?;
    contained(&held, &entry, &within, words)?;
    // Dropping `within` frees a descriptor slot for `readable`.
    drop(within);
    readable(held, &entry)
}

/// Whether the kernel spells `file`, an open entry whose status is `entry`, inside the
/// directory it spells for `within`, which the caller holds: the one containment check, of
/// a sibling file in its package and of a root and a module file in their checkout. It
/// opens nothing: the entry is the one `file` holds, whatever its path names by now.
///
/// # Errors
///
/// The system's error for a status that fails, and the reader's words for an entry that is
/// no regular file, an entry with no link left, a resolved name that names another entry
/// than the one held, a directory whose held entry its name no longer names, and a file
/// that resolves outside that directory.
#[cfg(target_os = "linux")]
fn contained(file: &File, entry: &Metadata, within: &File, words: &Held) -> io::Result<()> {
    if !entry.is_file() {
        return Err(io::Error::other("the entry is no regular file"));
    }
    if entry.nlink() == 0 {
        return Err(io::Error::other("the entry has no link left"));
    }
    let resolved = spelled(file, entry).ok_or_else(|| {
        io::Error::other("the resolved name names another entry than the one held")
    })?;
    let spelling =
        spelled(within, &within.metadata()?).ok_or_else(|| io::Error::other(words.renamed))?;
    if !resolved.starts_with(spelling) {
        return Err(io::Error::other(words.outside));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn included(path: &Path, under: &Path, words: &Held, step: impl FnOnce()) -> io::Result<File> {
    let resolved = path.canonicalize()?;
    if !resolved.starts_with(under.canonicalize()?) {
        return Err(io::Error::other(words.outside));
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(resolved)?;
    step();
    Ok(file)
}

/// The checkout's hold on `file`, the entry that a lookup has open for the root or the
/// module file at `path`. On Linux it is the containment check of [`contained`] with the
/// checkout's `top`, through whatever links either path holds: the check is of the
/// descriptor the lookup reads through and opens no entry at `path` anew, so the file it
/// holds to the checkout is the file the lookup reads. That guarantee is Linux's. On
/// another host the check resolves `path` anew and is of the file that the name stands for
/// then, which a rename behind the lookup's open makes another file than the one read. A
/// holder of declarations asks the check once for a file. A sibling
/// file that a root includes is not asked here: the
/// splice holds it to its root's package, and the package is not held to the checkout.
///
/// # Errors
///
/// `InvalidData` with `path` and the reason of [`contained`], or of a hold of `top` that
/// fails: a lookup takes no root and no module file that resolves outside its checkout.
pub(super) fn in_checkout(file: &File, path: &Path, top: &Path) -> Result<(), PathError> {
    in_top(file, path, top).map_err(|reason| unheld(path, &reason))
}

#[cfg(target_os = "linux")]
fn in_top(file: &File, _: &Path, top: &Path) -> io::Result<()> {
    let within = held(top)?;
    contained(file, &file.metadata()?, &within, &CHECKOUT)
}

#[cfg(not(target_os = "linux"))]
fn in_top(_: &File, path: &Path, top: &Path) -> io::Result<()> {
    if path.canonicalize()?.starts_with(top.canonicalize()?) {
        return Ok(());
    }
    Err(io::Error::other(CHECKOUT.outside))
}

/// The refusal of a root or a module file at `path` that its checkout does not hold.
fn unheld(path: &Path, reason: &io::Error) -> PathError {
    let words = format!("a lookup holds each file it selects to its checkout: {reason}");
    PathError::new(path, io::Error::new(io::ErrorKind::InvalidData, words))
}

/// [`in_checkout`] for the root at `path`, which its reader has read by that path: the
/// entry is held here for the check alone.
///
/// # Errors
///
/// The errors of [`in_checkout`], and `InvalidData` with `path` for a hold of the root
/// that fails.
pub(crate) fn root_in_checkout(path: &Path, top: &Path) -> Result<(), PathError> {
    let root = held(path).map_err(|reason| unheld(path, &reason))?;
    in_checkout(&root, path, top)
}

fn sibling(path: &Path, under: &Path, read: &mut u64) -> io::Result<String> {
    sibling_with(path, under, read, || {})
}

/// The text of the sibling file at `path` of the package at `under`, as [`sibling_text`]
/// reads the file that [`included`] opens, with `step` called between the hold and the
/// status. The bytes read are added to `read`.
///
/// # Errors
///
/// The errors of [`included`] and of [`sibling_text`]: why the file is not read.
pub(super) fn sibling_with(
    path: &Path,
    under: &Path,
    read: &mut u64,
    step: impl FnOnce(),
) -> io::Result<String> {
    sibling_text(included(path, under, &PACKAGE, step)?, read)
}

/// `sibling_text` returns the text of the regular file `file` with its own line ends and one
/// leading U+FEFF dropped. It adds the count of the bytes it reads to `read`, ahead of its
/// answer on them, so a caller charges a file it refuses for its encoding as one it takes.
/// The file's length is the one its status gives: a file above [`LIMIT`] is not read.
///
/// # Errors
///
/// The system's error for a failed status, read or close, and the reader's words for an
/// entry that is no regular file, for more than [`LIMIT`] bytes and for bytes outside UTF-8.
pub(super) fn sibling_text(mut file: File, read: &mut u64) -> io::Result<String> {
    let entry = file.metadata()?;
    if !entry.is_file() {
        return Err(io::Error::other("the entry is no regular file"));
    }
    let over = || io::Error::other(format!("the file holds more than {LIMIT} bytes"));
    if entry.len() > LIMIT {
        return Err(over());
    }
    let mut bytes = Vec::new();
    // A file that grew behind its status is read to one byte above the limit at most.
    let taken = (&mut file).take(LIMIT + 1).read_to_end(&mut bytes);
    *read = read.saturating_add(bytes.len() as u64);
    close(file).and(taken)?;
    if bytes.len() as u64 > LIMIT {
        return Err(over());
    }
    let text = std::str::from_utf8(&bytes);
    let text = text.map_err(|_| io::Error::other("the file holds bytes outside UTF-8"))?;
    Ok(text.strip_prefix(MARK).unwrap_or(text).to_owned())
}

/// Whether `text` ends in a line comment with no line feed behind it. In the place of its
/// include, such a comment runs on through the rest of the include's line, where the build
/// reads the tokens of that line.
fn trails_a_line_comment(text: &str) -> bool {
    let last = lexemes(text).pop();
    last.is_some_and(|(kind, start, end)| {
        kind == Lexeme::Comment && end == text.len() && text[start..].starts_with("//")
    })
}

/// `closed` replaces each `\r\n` with `\n` and returns the resulting text, or `None` if a block
/// comment stays open at the text's end.
fn closed(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n");
    lexemes(&text)
        .iter()
        .all(|item| item.0 != Lexeme::Unclosed)
        .then_some(text)
}

pub(super) fn open_source(path: &Path) -> Result<Option<File>, PathError> {
    open_source_with(path, || {})
}

pub(super) fn open_source_with(
    path: &Path,
    step: impl FnOnce(),
) -> Result<Option<File>, PathError> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Ok(None);
    }
    let fault = |error: io::Error| PathError::new(path, error);
    let held = match held(path) {
        Ok(held) => held,
        Err(error) if ownership::ignored(&error) => return Ok(None),
        Err(error) => return Err(fault(error)),
    };
    step();
    let entry = held.metadata().map_err(fault)?;
    if !entry.is_file() {
        return Ok(None);
    }
    readable(held, &entry).map(Some).map_err(fault)
}

/// `decoded` reads at most [`LIMIT`] + 1 bytes from `file`, so a root or module file costs a
/// bounded allocation, and gives them with the file's own line endings. A close error takes
/// precedence over a read error.
///
/// # Errors
///
/// `decoded` returns `FileTooLarge` before decoding if the read exceeds [`LIMIT`] bytes. It
/// returns `InvalidData` if UTF-8 decoding fails.
fn decoded(mut file: File, path: &Path) -> Result<String, PathError> {
    let mut bytes = Vec::new();
    let read = (&mut file).take(LIMIT + 1).read_to_end(&mut bytes);
    close(file).and(read).map_err(|e| PathError::new(path, e))?;
    if bytes.len() as u64 > LIMIT {
        let words = format!("the file holds more than {LIMIT} bytes");
        return Err(generated::too_large(path, words));
    }
    String::from_utf8(bytes).map_err(|_| {
        let words = "stream did not contain valid UTF-8";
        PathError::new(path, io::Error::new(io::ErrorKind::InvalidData, words))
    })
}

/// `source_text` gives the text of `file`, the regular file opened at `path`, with each line ending
/// read as `\n`. It drops one U+FEFF at the file's start, as Rust drops a byte order mark, and
/// keeps a later one as text. It rejects a lone carriage return because Rust treats it as part of a
/// line comment; treating it as a newline would expose the rest of the comment as code. And it gives
/// the text as [`lexed`] does.
///
/// # Errors
///
/// The errors of [`decoded`] and of [`lexed`], and `InvalidData` with the line of the first
/// such carriage return.
pub(super) fn source_text(file: File, path: &Path) -> Result<String, PathError> {
    let mut text = decoded(file, path)?;
    if text.starts_with(MARK) {
        text.drain(..MARK.len_utf8());
    }
    match lone_return(&text) {
        Some(line) => Err(returned(path, line)),
        None => lexed(newlines(text), path),
    }
}

/// `text`, a file's source, with its interpreter line blank, which the compiler discards ahead of
/// its lexer: no mask of the answer opens a comment or a literal on that line, reads an attribute
/// there or takes a `#!` for the head of an inner attribute. Each offset stays.
fn unlined(mut text: String) -> String {
    let line = shebang_end(&text);
    let start = text[..line].find('#').unwrap_or(line);
    text.replace_range(start..line, &" ".repeat(line - start));
    text
}

/// The source `text` of the file at `path` as the readers mask it: [`unlined`], in a file
/// whose literals the mask opens where the compiler does.
///
/// # Errors
///
/// `InvalidData` with `path` for a file that [`parted`] names.
pub(crate) fn lexed(text: String, path: &Path) -> Result<String, PathError> {
    let text = unlined(text);
    if parted(&text) {
        let words = "the file holds an `r` ahead of a quote that the compiler reads into the token \
                     ahead of it, and the reader does not read what follows as the compiler does";
        let error = io::Error::new(io::ErrorKind::InvalidData, words);
        return Err(PathError::new(path, error));
    }
    Ok(text)
}

/// The text behind a token's end in which the compiler and the mask part, where the compiler
/// reads a first `r`, with a `b` or a `c` ahead of it, into that token and the mask does not. In
/// `r"` the compiler then opens a plain literal and the mask a raw one. In `r#r"` the compiler
/// opens a raw literal at the second `r`, and the mask reads the name `r#r` and a plain one. Each
/// further `r#` moves both by one, so they part behind any count of them.
const PARTED: &str = r##"(?:r#)*[bc]?r#*""##;
static PARTED_HERE: LazyLock<regex::Regex> = LazyLock::new(|| compiled(&format!(r"\A{PARTED}")));
/// [`PARTED`] behind what can end a literal, or behind a character outside ASCII: each text that
/// [`parted`] names holds it.
static PARTED_NEAR: LazyLock<regex::Regex> =
    LazyLock::new(|| compiled(&format!(r#"(?:["'\#]|[^\x00-\x7f]){PARTED}"#)));

/// Whether [`PARTED`] stands in `text` behind a string or a character literal, whose suffix the
/// first `r` is to the compiler, or behind a character such as U+0301, with which a name or a
/// suffix goes on and which the mask takes for no part of a word. A macro's input can hold such
/// tokens.
fn parted(text: &str) -> bool {
    if !PARTED_NEAR.is_match(text) {
        return false;
    }
    let here = |at: usize| PARTED_HERE.is_match(&text[at..]);
    let literal = |kind| matches!(kind, Lexeme::String | Lexeme::Char);
    let mut spans = lexemes(text).into_iter();
    spans.any(|(kind, _, end)| literal(kind) && here(end))
        || !text.is_ascii()
            && code(text).char_indices().any(|(at, letter)| {
                is_xid_continue(letter) && !is_word(letter) && here(at + letter.len_utf8())
            })
}

fn returned(path: &Path, line: usize) -> PathError {
    let words = format!("line {line}: {LONE_RETURN}");
    PathError::new(path, io::Error::new(io::ErrorKind::InvalidData, words))
}

/// The answer of [`spliced_text`] for the regular file at `path`; `None` for a path that names no
/// regular file.
pub(super) fn read_source(path: &Path) -> Result<Option<String>, PathError> {
    open_source(path)?
        .map(|file| spliced_text(file, path))
        .transpose()
}

/// The text of `file`, the regular file opened at `path`, as [`source_text`] reads it, with the
/// declarations of [`generated::spliced`]
/// where the file includes a module list of the tools crate's build script.
///
/// # Errors
///
/// Propagates errors from [`source_text`] and from [`generated::spliced`].
pub(super) fn spliced_text(file: File, path: &Path) -> Result<String, PathError> {
    generated::spliced(source_text(file, path)?, path)
}

/// The root of the integration target `target` of `package`, `tests/<target>.rs`, read as a
/// placed test's source with its path; `None` where no regular file stands there.
pub(super) fn target_root(
    package: &Path,
    target: &str,
) -> Result<Option<(PathBuf, String)>, PathError> {
    let source = package.join("tests").join(format!("{target}.rs"));
    Ok(read_source(&source)?.map(|text| (source, text)))
}

/// Each span of a spliced text that holds a sibling file's text, in the text's order, with
/// that file's path.
type Inserted = Vec<(Range<usize>, PathBuf)>;

/// A root of a target under `src`: its text with the sibling files
/// it includes at its own scope in the place of their includes.
#[derive(Clone, Debug)]
pub(crate) struct Root {
    pub text: String,
    /// Each span of `text` that holds a sibling file's text, in the text's order, with that
    /// file's path: a declaration inside such a span stands in the sibling file, and a
    /// refusal of it names that file and not the root that includes it.
    pub inserted: Vec<(Range<usize>, PathBuf)>,
    /// The sibling files of the root, from which a walk splices the includes of an inline
    /// module of the root's own text once it selects that module; `None` for a root that
    /// expands no sibling include.
    pub siblings: Option<Siblings>,
    /// The top of the checkout the root was read in, to which a walk from the root holds
    /// each module file it opens ([`in_checkout`]); `None` for a root that its reader places
    /// in no checkout, whose walk holds no file.
    pub within: Option<PathBuf>,
}

impl Root {
    /// A root of `text` alone, which expands no sibling include.
    pub(crate) fn plain(text: String) -> Self {
        Self {
            text,
            inserted: Vec::new(),
            siblings: None,
            within: None,
        }
    }

    /// The sibling file whose text holds offset `at` of the root's text, or `None` for an
    /// offset of the root's own text.
    pub(crate) fn sibling(inserted: &[(Range<usize>, PathBuf)], at: usize) -> Option<&Path> {
        let behind = inserted.partition_point(|(span, _)| span.end <= at);
        let (span, file) = inserted.get(behind)?;
        span.contains(&at).then_some(file)
    }
}

/// The one root of `package` that a placed test of its library, or with `binary` of a target at
/// its binary's root, is read from: `lib.rs`, or `main.rs`, with the sibling includes of its
/// own scope, and no
/// fallback from one to the other. It is read as a placed test's source: the
/// root, or a sibling file it includes, that holds a carriage return with no line feed behind it
/// is refused. The crate's other root is not read. `None` where no regular file stands at the
/// root asked for. An include inside an inline module of the root stays as written in the
/// answer: a walk splices it from the answer's [`Siblings`] where it selects the module.
///
/// # Errors
///
/// The errors of [`source_root`].
pub(crate) fn placed_root(
    package: &Path,
    binary: bool,
) -> Result<Option<(&'static str, Root)>, PathError> {
    let name = if binary { "main.rs" } else { "lib.rs" };
    Ok(source_root(package, name)?.map(|root| (name, root)))
}

/// The root of a target of `package` whose manifest path is the file `name` directly in `src`,
/// read as a placed test's source with its sibling includes, as [`placed_root`] reads a crate's
/// root; `None` where no regular file stands there. The crate's other roots are not read.
///
/// # Errors
///
/// The errors of [`read_source`] and of [`spliced`].
pub(crate) fn source_root(package: &Path, name: &str) -> Result<Option<Root>, PathError> {
    let source = package.join("src");
    let root = source.join(name);
    let Some(text) = read_source(&root)? else {
        return Ok(None);
    };
    spliced(&text, &source, package, &root).map(Some)
}

/// `text`, the root at `root`, with each sibling include that stands in code at the root's own
/// scope replaced by the text of the file of `source` that it names, within [`LIMIT`] bytes in all.
///
/// The splice imports a sibling where the build puts its items in a module the reader
/// follows. Here it splices the includes at the root's own scope, where no delimiter is open
/// ([`Depths::at`]). An include directly inside a chain of inline modules, where every
/// delimiter open at the include is the brace of an inline module, stays as written in the
/// answer and is neither opened nor charged here: the walk splices it from the answer's
/// [`Siblings`] when it selects the module that holds it ([`Siblings::module_spliced`]), so a
/// sibling of a module the walk's build leaves out is never opened. Every
/// other token tree stays opaque, and no file is opened for an include inside it: the
/// parentheses, brackets or braces of a macro's input, the braces of a macro's definition, and
/// a function's body. Inside an inline module the splice leaves an include as written where
/// the sibling's masked text holds the token `mod`: spliced text has no file of its own, so a
/// module it declares would be resolved under the inline module's directory and not beside
/// the sibling. At the root's own scope a sibling's module declarations are read, as the
/// shared module tree of a crate's roots needs. An include
/// whose sibling leaves a block comment open at its end stays as written. The
/// splice takes a call of the path [`ROOTED`] alone, in a root whose masked code
/// does not match [`ALIASING`]: every other name can be another macro's. It takes no literal that
/// holds a backslash: Rust decodes the escape, so the written spelling can name another file. A call
/// of another name and one with such a literal refuse the root where they could give the scope an
/// item, since a build in which they do would hold what no reader sees. A call where no item may
/// start is an expression, of whose file the build reads the first expression alone: it stays as
/// written.
///
/// # Errors
///
/// `FileTooLarge` when the root's text with the accepted siblings in place passes [`LIMIT`]
/// bytes. `spliced` returns `InvalidData` when an outer attribute immediately precedes an
/// accepted sibling include. A `cfg` or `cfg_attr` there gates the whole expansion, and Rust
/// ignores any other attribute on a macro call. In the spliced text, the attribute would apply
/// only to the first expanded item, so `spliced` refuses every outer attribute. It
/// returns `InvalidData` with the root's path for an item include that is no call of
/// [`ROOTED`], that stands in a root with an alias of [`ALIASING`] or whose literal holds a
/// backslash, with the sibling's path
/// for an included file that [`lexed`] refuses, and with the
/// sibling's path and the line for one that holds a lone carriage return. It returns
/// `InvalidData` with the sibling's path for an included file whose masked code fails the
/// count of [`balanced`]: Rust reads an included file as token trees of its own, so a file
/// that closes a scope it did not open, or leaves one open at its end, compiles in no build,
/// and spliced as text it would move the items around it into another scope. It
/// returns `InvalidData` with the sibling's path, naming the root and the reason, for an
/// include it takes whose file it cannot read: one that is absent or no regular file,
/// resolves outside `package`, fails to open or to read, holds more than [`LIMIT`] bytes or
/// bytes outside UTF-8. An include inside a scope the splice does not take, a module the
/// walk's build leaves out among them, is not opened and refuses nothing. `spliced`
/// refuses the same way a sibling that ends in a line comment with no line feed behind it:
/// in the place of its include the comment would run on through the rest of the include's
/// line, and hide from the reader what the build reads there. And it refuses the same way a
/// sibling that opens with an inner attribute, `#!` and a bracket or an inner doc comment,
/// read behind the interpreter line that [`lexed`] blanks: the compiler refuses one in an
/// included file, and spliced as text it would stand behind the root's items, where no
/// read of a scope's head finds the gate it can be.
///
/// The read is bound in its work as in its result. A sibling file is opened and read once,
/// whatever the count of its includes and whether its text is spliced or left as written,
/// and the bytes of the files read stay within [`LIMIT`] in all: `FileTooLarge` with the
/// root's path where a file read passes that sum, and behind it for each sibling not yet
/// read, which is not opened. The delimiters ahead of the includes
/// are read in one pass over the root, for the includes inside an opaque token tree as for
/// the ones that are spliced, and the code ahead of an include is searched for an attribute and for
/// an item's place back to the include before it alone.
///
/// The answer holds each span of the spliced text that a sibling's text fills, with the
/// sibling's path.
fn spliced(text: &str, source: &Path, package: &Path, root: &Path) -> Result<Root, PathError> {
    spliced_with(text, source, package, root, &mut |_| {})
}

/// [`spliced`], with `opened` called with the path of each sibling file ahead of its open.
pub(super) fn spliced_with(
    text: &str,
    source: &Path,
    package: &Path,
    root: &Path,
    opened: &mut dyn FnMut(&Path),
) -> Result<Root, PathError> {
    let masked = code(text);
    let mut siblings = Siblings {
        source: source.to_owned(),
        package: package.to_owned(),
        root: root.to_owned(),
        aliased: ALIASING.is_match(&masked),
        reads: Rc::default(),
    };
    let (text, inserted) = siblings.expanded(text, &masked, false, opened)?;
    Ok(Root {
        text,
        inserted,
        siblings: Some(siblings),
        within: None,
    })
}

/// One sibling file as a splice has read it, kept for each later include of the file.
#[derive(Debug)]
struct Sibling {
    /// The file's text with each `\r\n` read as `\n`, or `None` where a block comment stays
    /// open at the text's end.
    text: Option<String>,

    /// Whether the masked code passes the count of [`balanced`].
    balanced: bool,
    /// Whether the masked code holds the token `mod`.
    declares: bool,
}

/// The sibling files of one root: where its includes are looked up, each file a splice has
/// asked for by the name its include writes, read once, and the bytes charged for the files
/// read. The splice of the root's own scope and each later splice of one of its inline
/// modules share the files read and the charge, and so does each copy of these siblings:
/// every lookup that one holder of the root makes, as the receipt verifier's `LaneRoot`
/// does across its lookups, reads a sibling once, and the charge is that holder's over all
/// of them. A reader that reads the root anew for a lookup starts a record of its own.
#[derive(Clone, Debug)]
pub(crate) struct Siblings {
    /// The directory the root stands in, where an include's file is looked up.
    source: PathBuf,
    package: PathBuf,
    /// The root's file, which a refusal of the root's own names.
    root: PathBuf,
    /// Whether the root's own code matches [`ALIASING`], for its includes and those of its inline
    /// modules.
    aliased: bool,
    reads: Rc<RefCell<Reads>>,
}

/// The path, the kind and the words of a refusal that the record of a root's reads keeps.
type Refused = (PathBuf, io::ErrorKind, String);

/// What the splices of one root have read, which every copy of its [`Siblings`] holds.
#[derive(Debug, Default)]
struct Reads {
    /// Each file a splice has asked for, by the name its include writes, with the answer
    /// of the read: the file, or its refusal.
    files: HashMap<String, Result<Rc<Sibling>, Refused>>,
    /// The bytes read from those files.
    charged: u64,
    /// How many files the splices have opened.
    #[cfg(test)]
    opened: usize,
}

impl Siblings {
    /// How many sibling files the splices of this root have opened, over every copy of
    /// these siblings.
    #[cfg(test)]
    pub(crate) fn opened(&self) -> usize {
        self.reads.borrow().opened
    }

    /// The sibling file an include names as `name`. The first
    /// call for a name opens the file, behind a call of `opened` with its path, and charges
    /// the bytes it reads, those of a file it then refuses for its encoding among
    /// them; a file above the limit is not read and costs nothing. Every later call gives the
    /// same answer, a refusal among them, and opens nothing.
    ///
    /// # Errors
    ///
    /// `FileTooLarge` with the root's path where the bytes of the files read pass [`LIMIT`]
    /// in all; behind that, each name not yet asked for gets the same refusal and no file
    /// is opened. [`Self::unspliced`] for a file that is absent or no regular file, resolves
    /// outside the package, fails to open or to read, holds more than [`LIMIT`] bytes or
    /// bytes outside UTF-8, and for one that opens with an inner attribute, behind its
    /// interpreter line where it has one; and the error of [`lexed`]. The splice asks for the
    /// sibling of each include it would take, at a scope it takes, ahead of the include's
    /// own attributes, so it refuses a file it cannot read under a `cfg` that leaves the
    /// include out of the build as well: a file it cannot read stands for items no reader
    /// holds, and no test of the root is certified beside them.
    fn sibling(
        &mut self,
        name: &str,
        opened: &mut dyn FnMut(&Path),
    ) -> Result<Rc<Sibling>, PathError> {
        let mut reads = self.reads.borrow_mut();
        if let Some(known) = reads.files.get(name) {
            let refused =
                |(path, kind, words): Refused| PathError::new(&path, io::Error::new(kind, words));
            return known.clone().map_err(refused);
        }
        // The charge never falls, so a read behind the limit could only be refused.
        if reads.charged > LIMIT {
            return Err(self.over_total());
        }
        let file = self.source.join(name);
        opened(&file);
        #[cfg(test)]
        {
            reads.opened += 1;
        }
        let read = self.read(&file, &mut reads.charged);
        let kept = read.as_ref().map(Clone::clone).map_err(|refused| {
            let error = refused.error();
            (refused.path().to_owned(), error.kind(), error.to_string())
        });
        reads.files.insert(name.to_owned(), kept);
        read
    }

    /// The answer of [`Self::sibling`] for the file at `file`, which no splice of the root
    /// has asked for, with the bytes read from it added to `charged`.
    fn read(&self, file: &Path, charged: &mut u64) -> Result<Rc<Sibling>, PathError> {
        // Every byte read is charged, ahead of the answer on the file's text.
        let found = sibling(file, &self.package, charged);
        if *charged > LIMIT {
            return Err(self.over_total());
        }
        let body = found.map_err(|reason| self.unspliced(file, &reason))?;
        // A carriage return on the interpreter line counts, so it is looked for ahead of the blanks.
        if let Some(line) = lone_return(&body) {
            return Err(returned(file, line));
        }
        let body = lexed(body, file)?;
        if opens_with_inner(&body) {
            let words = "the file opens with an inner attribute, which the compiler refuses in \
                         an included file";
            return Err(self.unspliced(file, &words));
        }
        if trails_a_line_comment(&body) {
            let words = "the file ends in a line comment with no line feed behind it, which \
                         would run on through the rest of its include's line";
            return Err(self.unspliced(file, &words));
        }
        let text = closed(&body);
        let coded = text.as_deref().map(code);
        Ok(Rc::new(Sibling {
            balanced: coded.as_deref().is_none_or(balanced),
            declares: coded.as_deref().is_some_and(|coded| MODULE.is_match(coded)),
            text,
        }))
    }

    /// `body`, the text of an inline module of the root's own text that a walk has
    /// selected, with each sibling include at the module's own scope replaced by the sibling's
    /// text, by the rules of [`spliced`] for an include inside an inline module; `None` for a
    /// text in which no include is replaced. The walk calls this once it has weighed the
    /// module's gates, so the file of an include inside a module that the walk's build leaves
    /// out is neither opened nor charged, and a fault of such a file refuses no test.
    ///
    /// # Errors
    ///
    /// The errors of [`spliced`], with the bound of [`LIMIT`] on the module's text with its
    /// siblings in place.
    pub(super) fn module_spliced(
        &mut self,
        body: &str,
        opened: &mut dyn FnMut(&Path),
    ) -> Result<Option<String>, PathError> {
        if !body.contains("include!") {
            return Ok(None);
        }
        let masked = code(body);
        let (text, inserted) = self.expanded(body, &masked, true, opened)?;
        Ok((!inserted.is_empty()).then_some(text))
    }

    /// `text`, whose masked code is `masked`, with each sibling include it holds at its own outer
    /// depth replaced by
    /// the sibling's text, and each span of the answer that a sibling fills with the
    /// sibling's path. With `module`, for the text of an inline module, a sibling that declares
    /// a module stays as written.
    fn expanded(
        &mut self,
        text: &str,
        masked: &str,
        module: bool,
        opened: &mut dyn FnMut(&Path),
    ) -> Result<(String, Inserted), PathError> {
        let mut depths = Depths::new(masked);
        let mut whole = String::new();
        let mut inserted = Vec::new();
        let mut copied = 0;
        // Each call at the outer depth ends with `;`, so the scans behind it look no further back.
        let mut item = 0;
        for found in INCLUDE.captures_iter(text) {
            let call = found.get_match();
            if masked.as_bytes()[call.end() - 1] != b';' {
                continue;
            }
            if depths.at(call.start()) != Some(0) {
                continue;
            }
            let ahead = &masked[item..call.start()];
            item = call.end();
            let attributed = generated::attributed(ahead);
            // A call in the place of an expression gives the text no item.
            if !attributed && !generated::starts_item(ahead) {
                continue;
            }
            if self.aliased || !call.as_str().trim_start().starts_with(ROOTED) {
                return Err(self.unread(
                    "the root includes a file by another call than `::core::include!`, or gives the \
                     name `core` to another crate, and the reader cannot tell which macro the \
                     call names",
                ));
            }
            if found[1].contains('\\') {
                return Err(self.unread(
                    "the root includes a file by a name that holds a backslash, whose escape Rust \
                     decodes and the reader does not",
                ));
            }
            let sibling = self.sibling(&found[1], opened)?;
            let file = self.source.join(&found[1]);
            let Some(body) = &sibling.text else {
                continue;
            };
            if !sibling.balanced {
                let words = "the included file closes a delimiter it does not open or leaves \
                             one open at its end, and Rust reads an included file as whole \
                             token trees";
                let error = io::Error::new(io::ErrorKind::InvalidData, words);
                return Err(PathError::new(&file, error));
            }
            if module && sibling.declares {
                continue;
            }
            if attributed {
                let words = "an outer attribute on the include of a sibling file: a cfg or \
                             cfg_attr gates the whole expansion and Rust ignores any other \
                             attribute on a macro call, and the reader can restate neither";
                let error = io::Error::new(io::ErrorKind::InvalidData, words);
                return Err(PathError::new(&self.root, error));
            }
            let gap = &text[copied..call.start()];
            let built = whole.len().saturating_add(gap.len());
            if built.saturating_add(body.len()) as u64 > LIMIT {
                return Err(self.over_limit());
            }
            whole.push_str(gap);
            inserted.push((whole.len()..whole.len() + body.len(), file));
            whole.push_str(body);
            copied = call.end();
        }
        let tail = &text[copied..];
        if whole.len().saturating_add(tail.len()) as u64 > LIMIT {
            return Err(self.over_limit());
        }
        whole.push_str(tail);
        Ok((whole, inserted))
    }

    /// The refusal of the splice for an item include whose macro or whose file it cannot tell, for
    /// the reason in `words`: `InvalidData` with the root's path.
    fn unread(&self, words: &str) -> PathError {
        PathError::new(
            &self.root,
            io::Error::new(io::ErrorKind::InvalidData, words),
        )
    }

    fn over_limit(&self) -> PathError {
        let words = format!("the root holds more than {LIMIT} bytes with its includes");
        generated::too_large(&self.root, words)
    }

    /// The refusal for the root's sibling files, whose bytes read pass [`LIMIT`] in all:
    /// `FileTooLarge` with the root's path.
    fn over_total(&self) -> PathError {
        let words = format!("the root includes sibling files of more than {LIMIT} bytes in all");
        generated::too_large(&self.root, words)
    }

    /// The refusal of the splice for the sibling at `file`, which the root includes at
    /// a scope the splice takes and whose text it does not hold: `InvalidData` with the
    /// sibling's path, and in its words the root and `reason`.
    fn unspliced(&self, file: &Path, reason: &dyn std::fmt::Display) -> PathError {
        let words = format!(
            "{} includes this file, and a strict read takes no sibling it cannot read: {reason}",
            self.root.display()
        );
        PathError::new(file, io::Error::new(io::ErrorKind::InvalidData, words))
    }
}
