//! A crate's roots share a module directory. Only a root expands sibling includes.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::LazyLock;

use crate::classes::compiled;
use crate::fixtures::close;
use crate::ownership::{self, PathError};
use crate::rust_text::{Lexeme, code, lexemes};
use crate::text::newlines;

const LIMIT: u64 = 8 << 20;
static INCLUDE: LazyLock<regex::Regex> =
    LazyLock::new(|| compiled(r#"(?m)^[ \t]*(?:::)?(?:core::|std::)?include!\("([^"/]+)"\);"#));

fn sibling(path: &Path, under: &Path) -> Option<String> {
    let resolved = path.canonicalize().ok()?;
    if !resolved.starts_with(under.canonicalize().ok()?) {
        return None;
    }
    sibling_text(open_sibling(&resolved).ok()?)
}

pub(super) fn open_sibling(resolved: &Path) -> std::io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(resolved)
}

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
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n");
    lexemes(&text)
        .iter()
        .all(|item| item.0 != Lexeme::Unclosed)
        .then_some(text)
}

pub(super) fn open_source(path: &Path) -> Result<Option<File>, PathError> {
    open_source_with(path, || {})
}

/// `open_source_with` follows symbolic links, opens `path` once and checks the type through the
/// descriptor it returns, so the file a caller reads is the file the check saw. `O_NONBLOCK` makes
/// the open of a FIFO return at once, and `O_NOCTTY` keeps a terminal from becoming the process's
/// controlling terminal. A path replacement during `step` leaves the subsequent type check bound
/// to the opened file.
///
/// # Errors
///
/// The open fails with `EACCES` for an entry this process may not read, a directory included. On
/// Linux, `O_NONBLOCK` makes the open fail with `EWOULDBLOCK` if a conflicting write lease would
/// make it wait.
pub(super) fn open_source_with(
    path: &Path,
    step: impl FnOnce(),
) -> Result<Option<File>, PathError> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Ok(None);
    }
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if ownership::ignored(&error) => return Ok(None),
        Err(error) => return Err(PathError::new(path, error)),
    };
    step();
    let regular = file
        .metadata()
        .map_err(|e| PathError::new(path, e))?
        .is_file();
    Ok(regular.then_some(file))
}

/// `source_text` reads at most [`LIMIT`] + 1 bytes from `file`, so a root or module file costs a
/// bounded allocation. A close error takes precedence over a read error.
///
/// # Errors
///
/// `source_text` returns `FileTooLarge` before decoding if the read exceeds [`LIMIT`] bytes. It
/// returns `InvalidData` if UTF-8 decoding fails.
pub(super) fn source_text(mut file: File, path: &Path) -> Result<String, PathError> {
    let mut bytes = Vec::new();
    let read = (&mut file).take(LIMIT + 1).read_to_end(&mut bytes);
    close(file).and(read).map_err(|e| PathError::new(path, e))?;
    if bytes.len() as u64 > LIMIT {
        let words = format!("the file holds more than {LIMIT} bytes");
        let error = io::Error::new(io::ErrorKind::FileTooLarge, words);
        return Err(PathError::new(path, error));
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        let words = "stream did not contain valid UTF-8";
        PathError::new(path, io::Error::new(io::ErrorKind::InvalidData, words))
    })?;
    Ok(newlines(text))
}

pub(super) fn read_source(path: &Path) -> Result<Option<String>, PathError> {
    open_source(path)?
        .map(|file| source_text(file, path))
        .transpose()
}

pub(crate) fn crate_roots(package: &Path) -> Result<Vec<(&'static str, String)>, PathError> {
    let source = package.join("src");
    let mut roots = Vec::new();
    for name in ["lib.rs", "main.rs"] {
        if let Some(text) = read_source(&source.join(name))? {
            let masked = code(&text);
            let spliced = INCLUDE.replace_all(&text, |c: &regex::Captures<'_>| {
                let whole = c.get_match();
                (masked.as_bytes()[whole.end() - 1] == b';')
                    .then(|| sibling(&source.join(&c[1]), package))
                    .flatten()
                    .unwrap_or_else(|| whole.as_str().to_owned())
            });
            roots.push((name, spliced.into_owned()));
        }
    }
    Ok(roots)
}
