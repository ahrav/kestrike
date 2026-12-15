//! A crate's roots share a module directory. Only a root expands sibling includes.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::classes::compiled;
use crate::fixtures::close;
use crate::ownership::{self, PathError};
use crate::rust_text::{Lexeme, code, lexemes};
use crate::text::newlines;

use super::generated;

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
    if !ownership::is_file(path)? {
        return Ok(None);
    }
    let file = File::open(path).map_err(|e| PathError::new(path, e))?;
    let regular = file
        .metadata()
        .map_err(|e| PathError::new(path, e))?
        .is_file();
    Ok(regular.then_some(file))
}

/// The text of the regular file at `path` with each line ending read as `\n`, and with the
/// declarations of [`generated::spliced`] where the file includes a module list of the tools
/// crate's build script; `None` for a path that names no regular file.
pub(super) fn read_source(path: &Path) -> Result<Option<String>, PathError> {
    let Some(mut file) = open_source(path)? else {
        return Ok(None);
    };
    let mut text = String::new();
    let read = file.read_to_string(&mut text);
    close(file).and(read).map_err(|e| PathError::new(path, e))?;
    generated::spliced(newlines(text), path).map(Some)
}

/// The root of the integration target `target` of `package`, `tests/<target>.rs`, as
/// [`read_source`] reads it, with the file's path; `None` where no regular file stands there.
pub(super) fn target_root(
    package: &Path,
    target: &str,
) -> Result<Option<(PathBuf, String)>, PathError> {
    let source = package.join("tests").join(format!("{target}.rs"));
    Ok(read_source(&source)?.map(|text| (source, text)))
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
