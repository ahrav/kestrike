//! A crate's roots share a module directory. Only a root expands sibling includes.

#[cfg(target_os = "linux")]
use std::ffi::CString;
use std::fs::{File, Metadata};
use std::io::{self, Read};
#[cfg(target_os = "linux")]
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::LazyLock;

#[cfg(target_os = "linux")]
use crate::chaos_replay::opened_at;
use crate::classes::compiled;
use crate::fixtures::close;
use crate::ownership::{self, PathError};
use crate::rust_text::{Lexeme, code, lexemes};
use crate::text::newlines;

const LIMIT: u64 = 8 << 20;
static INCLUDE: LazyLock<regex::Regex> =
    LazyLock::new(|| compiled(r#"(?m)^[ \t]*(?:::)?(?:core::|std::)?include!\("([^"/]+)"\);"#));

#[cfg(target_os = "linux")]
const DESCRIPTORS: &str = "/proc/self/fd";

/// `held` follows symbolic links and opens `path` with `O_PATH`, so a caller reads the entry's type
/// before any data open.
#[cfg(target_os = "linux")]
fn held(path: &Path) -> io::Result<File> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    loop {
        // SAFETY: `name` is a NUL-terminated string live for the call, and the flags open an
        // existing entry, so `open` reads its two named arguments alone.
        let descriptor = unsafe { libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
        if descriptor >= 0 {
            // SAFETY: `descriptor` is a new open descriptor that this call alone owns.
            return Ok(unsafe { File::from_raw_fd(descriptor) });
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn held(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

#[cfg(target_os = "linux")]
fn on_procfs(directory: &File) -> io::Result<bool> {
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `found` is writable for one `statfs`, and the descriptor is open for the borrow of
    // `directory`.
    let read = unsafe { libc::fstatfs(directory.as_raw_fd(), found.as_mut_ptr()) };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstatfs` returned zero and initialized `found`.
    let found = unsafe { found.assume_init() };
    Ok(i128::from(found.f_type) == i128::from(libc::PROC_SUPER_MAGIC))
}

/// `readable` requires a procfs at [`DESCRIPTORS`] and opens the entry of `held` there for
/// reading, so the open reaches the inode `held` names whatever entry its path then holds.
///
/// # Errors
///
/// `readable` returns an error of kind `Other` for a [`DESCRIPTORS`] that fails the procfs check
/// and for an opened file whose device or inode number differs from that of `entry`, and the
/// system's error for a failed open of the entry.
#[cfg(target_os = "linux")]
pub(crate) fn readable(held: File, entry: &Metadata) -> io::Result<File> {
    let needed =
        |words: String| io::Error::other(format!("{DESCRIPTORS} {words}, which the read needs"));
    let directory = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(DESCRIPTORS)
        .map_err(|error| needed(format!("does not open as a directory ({error})")))?;
    match on_procfs(&directory) {
        Ok(true) => {}
        Ok(false) => return Err(needed("is no directory of a procfs".to_owned())),
        Err(error) => {
            return Err(needed(format!(
                "did not give its filesystem's type ({error})"
            )));
        }
    }
    let number = CString::new(held.as_raw_fd().to_string()).expect("a number holds no NUL byte");
    let same = |found: &Metadata| (found.dev(), found.ino()) == (entry.dev(), entry.ino());
    let another = || {
        io::Error::other(format!(
            "the entry of its descriptor in {DESCRIPTORS} names another file"
        ))
    };
    let named = File::from(opened_at(directory.as_fd(), &number, libc::O_PATH)?);
    if !same(&named.metadata()?) {
        return Err(another());
    }
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY;
    let file = File::from(opened_at(directory.as_fd(), &number, flags)?);
    if !same(&file.metadata()?) {
        return Err(another());
    }
    Ok(file)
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
fn included(path: &Path, under: &Path) -> Option<File> {
    let held = held(path).ok()?;
    let resolved = Path::new(DESCRIPTORS).join(held.as_raw_fd().to_string());
    let resolved = std::fs::read_link(resolved).ok()?;
    if !resolved.starts_with(under.canonicalize().ok()?) {
        return None;
    }
    let entry = held.metadata().ok()?;
    if !entry.is_file() {
        return None;
    }
    readable(held, &entry).ok()
}

#[cfg(not(target_os = "linux"))]
fn included(path: &Path, under: &Path) -> Option<File> {
    let resolved = path.canonicalize().ok()?;
    if !resolved.starts_with(under.canonicalize().ok()?) {
        return None;
    }
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(resolved)
        .ok()
}

fn sibling(path: &Path, under: &Path) -> Option<String> {
    sibling_text(included(path, under)?)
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
