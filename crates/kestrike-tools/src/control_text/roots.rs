//! A crate's roots share a module directory. Only a root expands sibling includes.

use std::cell::LazyCell;
#[cfg(target_os = "linux")]
use std::ffi::CString;
use std::fs::{File, Metadata};
use std::io::{self, Read};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
#[cfg(not(target_os = "linux"))]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::classes::compiled;
use crate::fixtures::close;
use crate::ownership::{self, PathError};
use crate::rust_text::{Lexeme, code, lexemes};
use crate::text::{LONE_RETURN, lone_return, newlines};
#[cfg(target_os = "linux")]
use crate::verify_receipts::{DESCRIPTORS, open_followed, reopened};

use super::declarations::{balanced, enclosed, module_braces, module_depth, outermost};
use super::generated;
use super::walk::Walk;

pub(super) const LIMIT: u64 = 8 << 20;
/// The byte order mark, which Rust drops from the start of a source file.
const MARK: char = '\u{feff}';
static INCLUDE: LazyLock<regex::Regex> =
    LazyLock::new(|| compiled(r#"(?m)^[ \t]*(?:::)?(?:core::|std::)?include!\("([^"/]+)"\);"#));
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

#[cfg(target_os = "linux")]
fn included(path: &Path, under: &Path, step: impl FnOnce()) -> Option<File> {
    let held = held(path).ok()?;
    step();
    let entry = held.metadata().ok()?;
    if !entry.is_file() || entry.nlink() == 0 {
        return None;
    }
    let resolved = Path::new(DESCRIPTORS).join(held.as_raw_fd().to_string());
    let resolved = std::fs::read_link(resolved).ok()?;
    if !resolved.starts_with(under.canonicalize().ok()?) {
        return None;
    }
    let named = std::fs::symlink_metadata(&resolved).ok()?;
    if (named.dev(), named.ino()) != (entry.dev(), entry.ino()) {
        return None;
    }
    readable(held, &entry).ok()
}

#[cfg(not(target_os = "linux"))]
fn included(path: &Path, under: &Path, step: impl FnOnce()) -> Option<File> {
    let resolved = path.canonicalize().ok()?;
    if !resolved.starts_with(under.canonicalize().ok()?) {
        return None;
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(resolved)
        .ok()?;
    step();
    Some(file)
}

fn sibling(path: &Path, under: &Path) -> Option<String> {
    sibling_with(path, under, || {})
}

pub(super) fn sibling_with(path: &Path, under: &Path, step: impl FnOnce()) -> Option<String> {
    sibling_text(included(path, under, step)?)
}

/// `sibling_text` returns the text of the regular file `file` with its own line ends and one
/// leading U+FEFF dropped. It returns `None` for any other entry, a failed read or close, more
/// than [`LIMIT`] bytes, and bytes outside UTF-8.
pub(super) fn sibling_text(mut file: File) -> Option<String> {
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    (&mut file).take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    close(file).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let text = std::str::from_utf8(&bytes).ok()?;
    Some(text.strip_prefix(MARK).unwrap_or(text).to_owned())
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

/// `source_text` reads at most [`LIMIT`] + 1 bytes from `file`, so a root or module file costs a
/// bounded allocation. A close error takes precedence over a read error.
///
/// # Errors
///
/// `source_text` returns `FileTooLarge` before decoding if the read exceeds [`LIMIT`] bytes. It
/// returns `InvalidData` if UTF-8 decoding fails.
pub(super) fn source_text(file: File, path: &Path) -> Result<String, PathError> {
    decoded(file, path).map(newlines)
}

/// The bytes of `file` as [`source_text`] reads them, decoded and with the file's own line
/// endings.
fn decoded(mut file: File, path: &Path) -> Result<String, PathError> {
    let mut bytes = Vec::new();
    let read = (&mut file).take(LIMIT + 1).read_to_end(&mut bytes);
    close(file).and(read).map_err(|e| PathError::new(path, e))?;
    if bytes.len() as u64 > LIMIT {
        let words = format!("the file holds more than {LIMIT} bytes");
        let error = io::Error::new(io::ErrorKind::FileTooLarge, words);
        return Err(PathError::new(path, error));
    }
    String::from_utf8(bytes).map_err(|_| {
        let words = "stream did not contain valid UTF-8";
        PathError::new(path, io::Error::new(io::ErrorKind::InvalidData, words))
    })
}

/// `strict_text` uses [`source_text`] semantics with two exceptions for a strict [`Walk`]. It
/// drops one U+FEFF at the file's start, as Rust drops a byte order mark, and keeps a later one
/// as text. It rejects a lone carriage return because Rust treats it as part of a line comment;
/// treating it as a newline would expose the rest of the comment as code.
///
/// # Errors
///
/// The errors of [`source_text`], and `InvalidData` with the line of the first such carriage
/// return.
fn strict_text(file: File, path: &Path) -> Result<String, PathError> {
    let mut text = decoded(file, path)?;
    if text.starts_with(MARK) {
        text.drain(..MARK.len_utf8());
    }
    match lone_return(&text) {
        Some(line) => Err(returned(path, line)),
        None => Ok(newlines(text)),
    }
}

fn returned(path: &Path, line: usize) -> PathError {
    let words = format!("line {line}: {LONE_RETURN}");
    PathError::new(path, io::Error::new(io::ErrorKind::InvalidData, words))
}

/// The text of the regular file at `path` with each line ending read as `\n`, and with the
/// declarations of [`generated::spliced`] where the file includes a module list of the tools
/// crate's build script; `None` for a path that names no regular file.
#[cfg(test)]
pub(super) fn read_source(path: &Path) -> Result<Option<String>, PathError> {
    read_with(path, Walk::Roots)
}

fn read_with(path: &Path, walk: Walk) -> Result<Option<String>, PathError> {
    open_source(path)?
        .map(|file| spliced_text(file, path, walk))
        .transpose()
}

/// The text of `file`, the regular file opened at `path`, as [`source_text`] reads it, or for a
/// strict `walk` as [`strict_text`] reads it, with the declarations of [`generated::spliced`]
/// where the file includes a module list of the tools crate's build script.
///
/// # Errors
///
/// Propagates errors from the selected reader ([`source_text`] or [`strict_text`]) and from
/// [`generated::spliced`].
pub(super) fn spliced_text(file: File, path: &Path, walk: Walk) -> Result<String, PathError> {
    let text = if walk.strict() {
        strict_text(file, path)?
    } else {
        source_text(file, path)?
    };
    generated::spliced(text, path)
}

/// The root of the integration target `target` of `package`, `tests/<target>.rs`, read as a
/// placed test's source with its path; `None` where no regular file stands there.
pub(super) fn target_root(
    package: &Path,
    target: &str,
) -> Result<Option<(PathBuf, String)>, PathError> {
    let source = package.join("tests").join(format!("{target}.rs"));
    Ok(read_with(&source, Walk::Placed)?.map(|text| (source, text)))
}

pub(crate) fn crate_roots(package: &Path) -> Result<Vec<(&'static str, String)>, PathError> {
    let source = package.join("src");
    let mut roots = Vec::new();
    for name in ["lib.rs", "main.rs"] {
        let root = source.join(name);
        if let Some(text) = read_with(&root, Walk::Roots)? {
            roots.push((name, spliced(&text, &source, package, &root, Walk::Roots)?));
        }
    }
    Ok(roots)
}

/// The one root of `package` that a placed test of its library, or with `binary` of a target at
/// its binary's root, is read from: `lib.rs`, or `main.rs`, with its sibling includes, and no
/// fallback from one to the other. It is read as a placed test's source: the
/// root, or a sibling file it includes, that holds a carriage return with no line feed behind it
/// is refused. The crate's other root is not read. `None` where no regular file stands at the
/// root asked for.
pub(crate) fn placed_root(
    package: &Path,
    binary: bool,
) -> Result<Option<(&'static str, String)>, PathError> {
    let source = package.join("src");
    let name = if binary { "main.rs" } else { "lib.rs" };
    let root = source.join(name);
    let Some(text) = read_with(&root, Walk::Placed)? else {
        return Ok(None);
    };
    let text = spliced(&text, &source, package, &root, Walk::Placed)?;
    Ok(Some((name, text)))
}

/// The root of a target of `package` whose manifest path is the file `name` directly in `src`,
/// read as a placed test's source with its sibling includes, as [`placed_root`] reads a crate's
/// root; `None` where no regular file stands there. The crate's other roots are not read.
///
/// # Errors
///
/// The errors of [`placed_root`].
pub(crate) fn source_root(package: &Path, name: &str) -> Result<Option<String>, PathError> {
    let source = package.join("src");
    let root = source.join(name);
    let Some(text) = read_with(&root, Walk::Placed)? else {
        return Ok(None);
    };
    spliced(&text, &source, package, &root, Walk::Placed).map(Some)
}

/// `text`, the root at `root`, with each sibling include that stands in code and names a readable
/// file of `source` replaced by that file's text, within [`LIMIT`] bytes in all.
///
/// A strict `walk` imports a sibling where the build puts its items in a module the reader
/// follows: at the root's own scope, or directly inside a chain of inline modules, where every
/// delimiter open at the include is the brace of an inline module ([`module_depth`]). Every
/// other token tree stays opaque, and no file is opened for an include inside it: the
/// parentheses, brackets or braces of a macro's input, the braces of a macro's definition, and
/// a function's body. Inside an inline module a strict walk leaves an include as written where
/// the sibling's masked text holds the token `mod`: spliced text has no file of its own, so a
/// module it declares would be resolved under the inline module's directory and not beside
/// the sibling. At the root's own scope a sibling's module declarations are read, as the
/// shared module tree of a crate's roots needs. A strict walk also leaves an include whose
/// literal holds a backslash as written: Rust decodes the escape, so the written spelling can
/// name another file.
///
/// The walk over a package's roots splices an include inside any brace, and on every walk an
/// include that carries an outer attribute inside a group of [`enclosed`], the parentheses and
/// brackets of a macro's input and the braces of a `macro_rules!` definition, stays as
/// written.
///
/// An include stays as written where its file is absent or no regular file, resolves outside
/// `package`, fails to open or to read, holds more than [`LIMIT`] bytes or bytes outside
/// UTF-8, or leaves a block comment open at its end.
///
/// # Errors
///
/// `FileTooLarge` when the root's text with the accepted siblings in place passes [`LIMIT`]
/// bytes. `spliced` returns `InvalidData` when an outer attribute immediately precedes an
/// accepted sibling include. A `cfg` or `cfg_attr` there gates the whole expansion, and Rust
/// ignores any other attribute on a macro call. In the spliced text, the attribute would apply
/// only to the first expanded item, so `spliced` refuses every outer attribute. If a strict
/// `walk` finds a lone carriage return in an included file, it returns `InvalidData` with the
/// sibling's path and the line containing the carriage return. A strict `walk` returns
/// `InvalidData` with the sibling's path for an included file whose masked code fails the
/// count of [`balanced`]: Rust reads an included file as token trees of its own, so a file
/// that closes a scope it did not open, or leaves one open at its end, compiles in no build,
/// and spliced as text it would move the items around it into another scope.
fn spliced(
    text: &str,
    source: &Path,
    package: &Path,
    root: &Path,
    walk: Walk,
) -> Result<String, PathError> {
    let masked = code(text);
    let groups = LazyCell::new(|| enclosed(&masked));
    let modules = LazyCell::new(|| module_braces(&masked));
    let mut whole = String::new();
    let mut copied = 0;
    let mut bytes = text.len() as u64;
    for found in INCLUDE.captures_iter(text) {
        let call = found.get_match();
        if masked.as_bytes()[call.end() - 1] != b';' {
            continue;
        }
        let inline = if walk.strict() {
            if found[1].contains('\\') {
                continue;
            }
            let Some(depth) = module_depth(&masked, &modules, call.start()) else {
                continue;
            };
            depth > 0
        } else {
            false
        };
        let file = source.join(&found[1]);
        let Some(body) = sibling(&file, package) else {
            continue;
        };
        if walk.strict()
            && let Some(line) = lone_return(&body)
        {
            return Err(returned(&file, line));
        }
        let Some(body) = closed(&body) else {
            continue;
        };
        if walk.strict() {
            let coded = code(&body);
            if !balanced(&coded) {
                let words = "the included file closes a delimiter it does not open or leaves \
                             one open at its end, and Rust reads an included file as whole \
                             token trees";
                let error = io::Error::new(io::ErrorKind::InvalidData, words);
                return Err(PathError::new(&file, error));
            }
            if inline && MODULE.is_match(&coded) {
                continue;
            }
        }
        if generated::attributed(&masked[..call.start()]) {
            if !outermost(&groups, call.start()) {
                continue;
            }
            let words = "an outer attribute on the include of a sibling file: a cfg or cfg_attr \
                         gates the whole expansion and Rust ignores any other attribute on a \
                         macro call, and the reader can restate neither";
            let error = io::Error::new(io::ErrorKind::InvalidData, words);
            return Err(PathError::new(root, error));
        }
        bytes = bytes
            .saturating_sub(call.len() as u64)
            .saturating_add(body.len() as u64);
        if bytes > LIMIT {
            let words = format!("the root holds more than {LIMIT} bytes with its includes");
            let error = io::Error::new(io::ErrorKind::FileTooLarge, words);
            return Err(PathError::new(root, error));
        }
        whole.push_str(&text[copied..call.start()]);
        whole.push_str(&body);
        copied = call.end();
    }
    whole.push_str(&text[copied..]);
    Ok(whole)
}
