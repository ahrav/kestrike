//! `resolve` follows symbolic links and returns an absolute path even when components are missing.
//!
//! `resolve` reads components left to right, a relative path from the working directory. It skips `.` and
//! empty components and drops the last resolved component at `..`. It follows each link it meets, a
//! relative target from the link's directory and an absolute one from `/`, and keeps every other component
//! as written. When a link's target leads back to a link still being resolved, `resolve` keeps that link
//! and everything after it unresolved, and the final path is normalized lexically. `resolve` refuses a
//! final path whose own lookup fails with a loop error, and links that nest more than [`DEPTH`] deep.
//! `realpath` follows links by the same walk over the path's components as written and returns the path
//! without that final lookup.
//!
//! The walk records each link it is resolving under the path that reached it. [`resolve`], [`realpath`],
//! `walks_whole`, [`within`], [`reached`] and [`confined`] key that record by the
//! path's bytes, so paths with identical bytes share a key. [`resolve_spelled`], [`realpath_spelled`] and
//! `walks_whole_spelled` key it by the path's [`Text`]. A text that spells valid UTF-8 bytes by
//! surrogate escapes is a different key from the decoded text, and the decoded text is the spelling the
//! walk gives a link's target read from the file system. Python's `os.path.realpath` keys a `bytes` path
//! by its bytes, as the byte entries do, and a `str` path by its code points, as the spelled entries do.
//!
//! `joined`, `parent`, `name` and `pure` read a path's text alone, as a pure POSIX path: a root of
//! `//` stays, empty and `.` components drop, and `..` stays.
//!
//! [`confined`] and [`within`] answer whether a path names a file under a root. They read names and
//! link targets and never open the file they are asked about. A path they cannot follow is refused.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{CString, OsStr, OsString};
use std::fmt;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::text::Text;

/// The deepest chain of links whose targets `resolve` and `realpath` follow, one link inside the target of
/// the next.
pub const DEPTH: usize = 993;

pub(crate) fn executable(path: &Path) -> bool {
    let Ok(status) = fs::metadata(path) else {
        return false;
    };
    let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: access reads the NUL-terminated name for this call and keeps no pointer.
    (unsafe { libc::access(name.as_ptr(), libc::X_OK) }) == 0 && !status.is_dir()
}

/// `resolve` walks a path as `Path.resolve()` of Python 3.9.23 and of each later release of Python
/// 3.9 walks it: with the steps of `os.path.realpath` and one lookup of the result. Up to Python
/// 3.9.22 that method walks with another resolver, whose results can differ. The walk takes a
/// component whose lookup fails as a plain name, one that holds a NUL included, where Python raises
/// for the NUL; a caller that needs such a path refused refuses it itself. Links nest [`DEPTH`] deep
/// here and as deep as the interpreter's recursion limit allows there.
///
/// # Errors
///
/// `resolve` returns an error when reading the working directory fails for a relative `path`, when a link
/// that `lstat` reports cannot be read, when links nest more than [`DEPTH`] deep, and when the lookup of
/// the final path meets a link loop. The loop error message writes the final path as [`Text::from_os`]
/// decodes it, each byte outside UTF-8 as its `\udcXX` escape.
pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    let resolved = walked(&parsed(path.as_os_str().as_bytes()), Mode::Lenient)?;
    unlooped(resolved, |path| Text::from_os(path.as_os_str()))
}

/// Like [`resolve`], `resolve_spelled` resolves `path`, and it keys each link in progress by the text
/// that reached it. The walk leaves a link unresolved where it reaches a key that is still in
/// progress: the whole joined text, equal code point for code point. A link reached again under
/// another spelling of the same bytes is a new key, so the walk follows its target under that key.
/// The walk treats a component containing NUL as an ordinary name.
///
/// # Errors
///
/// `resolve_spelled` returns the errors of [`resolve`]; the loop error message uses the walk's
/// spelling of the final path. It returns an error of kind [`io::ErrorKind::InvalidInput`] if a
/// component the walk inspects, or the final path, holds a surrogate outside U+DC80 to U+DCFF, for
/// which [`Text::to_os`] has no bytes.
pub fn resolve_spelled(path: &Text) -> io::Result<PathBuf> {
    let text = resolve_spelled_text(path)?;
    Ok(PathBuf::from(text.to_os().ok_or_else(unencodable)?))
}

/// `resolve_spelled_text` returns the text [`resolve_spelled`] encodes as its result: each component
/// retains its spelling from `path` or from a decoded link target.
///
/// # Errors
///
/// `resolve_spelled_text` returns the errors of [`resolve_spelled`], in its order.
pub(crate) fn resolve_spelled_text(path: &Text) -> io::Result<Text> {
    let spelled = walked_in(&parsed(path.as_bytes()), Mode::Lenient, TEXT)?;
    let text = text_of(&spelled).ok_or_else(unencodable)?;
    let resolved = PathBuf::from(text.to_os().ok_or_else(unencodable)?);
    unlooped(resolved, |_| text.clone())?;
    Ok(text)
}

/// `resolve_naming` resolves `path` as [`resolve`] does, with `links` in the place of [`DEPTH`].
///
/// # Errors
///
/// `resolve_naming` returns the errors of [`resolve`]. Where the walk cannot read a link that
/// `lstat` reports, the error comes with the bytes the failed `readlink` call was given, the name
/// Python's `os.readlink` puts in its exception. A [`Loop`] comes with the bytes of the resolved
/// path whose lookup met the loop. Links that nest more than `links` deep give a [`Nested`].
pub(crate) fn resolve_naming(
    path: &Path,
    links: usize,
) -> Result<PathBuf, (io::Error, Option<Vec<u8>>)> {
    let mut naming = Naming {
        links,
        unread: None,
    };
    let parsed = parsed(path.as_os_str().as_bytes());
    let seen = &mut HashMap::new();
    let walked = walk_naming(
        Vec::new(),
        &parsed,
        seen,
        0,
        Mode::Lenient,
        BYTES,
        &mut naming,
    );
    let (joined, _) = match walked {
        Ok(walked) => walked,
        Err(error) => return Err((error, naming.unread)),
    };
    let absolute = if joined.starts_with(b"/") {
        joined
    } else {
        let base = std::env::current_dir().map_err(|error| (error, None))?;
        join(base.as_os_str().as_bytes(), &joined)
    };
    let looped = normalize(&absolute);
    let resolved = PathBuf::from(OsString::from_vec(looped.clone()));
    unlooped(resolved, |path| Text::from_os(path.as_os_str()))
        .map_err(|error| (error, Some(looped)))
}

/// `parsed` drops empty and `.` components, joins the rest with `/`, and preserves one leading `/`.
fn parsed(raw: &[u8]) -> Vec<u8> {
    let mut parsed: Vec<u8> = if raw.starts_with(b"/") {
        b"/".to_vec()
    } else {
        Vec::new()
    };
    for name in raw
        .split(|&byte| byte == b'/')
        .filter(|name| !name.is_empty() && *name != b".")
    {
        if !parsed.is_empty() && !parsed.ends_with(b"/") {
            parsed.push(b'/');
        }
        parsed.extend_from_slice(name);
    }
    parsed
}

/// The error of a path lookup that meets a link loop, which a caller tells from the other errors of
/// kind `Other` by its type.
#[derive(Debug)]
pub(crate) struct Loop(String);

impl fmt::Display for Loop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Loop {}

/// The error of a walk whose links nest past its limit, which a caller tells from the other errors
/// of kind `Other` by its type.
#[derive(Debug)]
pub(crate) struct Nested(String);

impl fmt::Display for Nested {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Nested {}

/// The limit [`walk_naming`] is given and the name it gives beside its result.
struct Naming {
    /// `links` limits how deeply the walk may nest link targets.
    links: usize,
    /// The bytes a failed `readlink` call was given.
    unread: Option<Vec<u8>>,
}

/// `unlooped` returns `path` unless its metadata lookup reports `ELOOP`. The error names `path` as
/// `text` writes it.
fn unlooped(path: PathBuf, text: impl FnOnce(&Path) -> Text) -> io::Result<PathBuf> {
    match std::fs::metadata(&path) {
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => Err(io::Error::other(Loop(
            format!("symlink loop from {}", text(&path)),
        ))),
        _ => Ok(path),
    }
}

/// `realpath` resolves a path of bytes as Python's `os.path.realpath` resolves a `bytes` path and returns
/// the absolute, lexically
/// normalized result. It reads the components of `path` as written: after a link whose target leads back
/// to a link still being resolved, an unread rest that opens with `/`, as a repeated separator leaves it,
/// replaces the path resolved so far. The result may name a path whose own lookup reports `ELOOP`.
/// A component that holds a NUL is walked as a name that is no link, so a caller that needs such a path
/// refused refuses it before the call.
///
/// # Errors
///
/// `realpath` returns an error when reading the working directory fails for a result that is relative,
/// when a link that `lstat` reports cannot be read, and when links nest more than [`DEPTH`] deep.
pub fn realpath(path: &Path) -> io::Result<PathBuf> {
    walked(path.as_os_str().as_bytes(), Mode::Lenient)
}

/// `realpath_spelled` walks `path` in lenient mode and keys each link in progress by the text that
/// reached it, as [`resolve_spelled`] does. [`Text::to_os`] encodes the result once to form the
/// returned path.
///
/// # Errors
///
/// `realpath_spelled` returns the errors of [`realpath`], and an error of kind
/// [`io::ErrorKind::InvalidInput`] if a component the walk inspects, or the result, holds a surrogate
/// outside U+DC80 to U+DCFF.
pub fn realpath_spelled(path: &Text) -> io::Result<PathBuf> {
    let spelled = walked_in(path.as_bytes(), Mode::Lenient, TEXT)?;
    let encoded = (TEXT.os)(&spelled)?.into_owned();
    Ok(PathBuf::from(OsString::from_vec(encoded)))
}

/// Why a path names no file under its root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaves {
    /// The path is absolute.
    Absolute,
    /// The path holds a `..` component.
    Parent,
    /// The path, with each link followed, stands outside the root.
    Link,
    /// A component of the path or of the root cannot be inspected, so where the path leads is unknown.
    Unknown,
}

/// The refusal of a path that names no file under its root: what names the path, and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outside {
    named: String,
    leaves: Leaves,
}

impl Outside {
    /// The refusal of the path `named` whose place under its root has no form as text, so no
    /// repository path names where it leads.
    #[must_use]
    pub fn textless(named: String) -> Self {
        Self {
            named,
            leaves: Leaves::Unknown,
        }
    }

    /// The refusal with `named` in place of the path's own text, for a caller that names the place a
    /// tracked file wrote the path.
    #[must_use]
    pub fn named(self, named: String) -> Self {
        Self { named, ..self }
    }

    /// The refusal as an error of a read, of kind [`io::ErrorKind::InvalidInput`], which [`Outside::of`]
    /// finds again.
    pub fn into_error(self) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, self)
    }

    /// The refusal `error` carries, when [`Outside::into_error`] made it.
    pub fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref().and_then(|inner| inner.downcast_ref())
    }

    /// The refusal `error` carries, when [`Outside::into_error`] made it, or else `error`.
    ///
    /// # Errors
    ///
    /// `error`, where it carries no refusal.
    pub fn from_error(error: io::Error) -> Result<Self, io::Error> {
        error.downcast()
    }
}

impl fmt::Display for Outside {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.leaves {
            Leaves::Absolute => "is absolute",
            Leaves::Parent => "holds a .. component",
            Leaves::Link => "leaves the checkout through a link",
            Leaves::Unknown => "cannot be followed to a place under the checkout",
        };
        write!(f, "{} {reason}", self.named)
    }
}

impl std::error::Error for Outside {}

/// Refuses a `path` that is absolute or holds a `..` component, by its text alone.
///
/// # Errors
///
/// The refusal names `path` as [`Path::display`] writes it.
pub fn plain(path: &Path) -> Result<(), Outside> {
    let raw = path.as_os_str().as_bytes();
    let leaves = if raw.starts_with(b"/") {
        Leaves::Absolute
    } else if raw.split(|&byte| byte == b'/').any(|name| name == b"..") {
        Leaves::Parent
    } else {
        return Ok(());
    };
    Err(Outside {
        named: path.display().to_string(),
        leaves,
    })
}

/// Refuses a `path` that, with each link followed, stands outside `root`, a checkout's top level,
/// followed the same way. Links are followed as [`resolve`] follows them, each component inspected
/// without following it, and `..` taken after the links before it.
///
/// A component that does not exist, or whose parent is no directory, is no link, so a path whose
/// components are missing is judged by its text. A component that cannot be inspected for another
/// cause, such as a path past the system's length limit or a directory that may not be searched, leaves
/// unknown where the path leads, and the path is refused. A link loop, or links nested past [`DEPTH`],
/// pass where the lookup of `path` itself reports a loop, since no read by that name succeeds, and are
/// refused otherwise.
///
/// A pass says that the file the path names stood under `root` by the names and link targets read
/// during the call. It does not hold a later read to that file: a writer with the caller's authority
/// that replaces a component afterwards is outside what the call decides. A link whose target passes
/// through a directory outside `root` and ends under it passes, since the file it names stands under
/// `root`.
///
/// # Errors
///
/// The refusal names `path` as [`Path::display`] writes it, relative to `root` where `root` leads it.
pub fn within(root: &Path, path: &Path) -> Result<(), Outside> {
    let refused = |leaves| Outside {
        named: path
            .strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string(),
        leaves,
    };
    let Ok((resolved_root, true)) = followed(root, Mode::Strict) else {
        return Err(refused(Leaves::Unknown));
    };
    match followed(path, Mode::Strict) {
        Ok((resolved, true)) if resolved.starts_with(&resolved_root) => Ok(()),
        Ok((_, true)) => Err(refused(Leaves::Link)),
        _ => match std::fs::metadata(path) {
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => Ok(()),
            _ => Err(refused(Leaves::Unknown)),
        },
    }
}

/// `followed` resolves a relative `path` against the working directory and applies [`walk`]'s `mode`
/// to the absolute path, returning whether the walk ran to its end.
fn followed(path: &Path, mode: Mode) -> io::Result<(PathBuf, bool)> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    let (walked, complete) = walk(
        Vec::new(),
        absolute.as_os_str().as_bytes(),
        &mut HashMap::new(),
        0,
        mode,
        BYTES,
    )?;
    Ok((
        PathBuf::from(OsStr::from_bytes(&normalize(&walked))),
        complete,
    ))
}

/// The place `path` reaches under `root`, relative to it, with each link followed and each `..` taken
/// after the links before it, where [`within`] admits `path`. A path with no link in it reaches itself
/// with its `..` components taken by its text.
///
/// # Errors
///
/// The refusal of [`within`].
pub fn reached(root: &Path, path: &Path) -> Result<PathBuf, Outside> {
    within(root, path)?;
    match (followed(root, Mode::Strict), followed(path, Mode::Strict)) {
        (Ok((resolved_root, true)), Ok((resolved, true))) => Ok(resolved
            .strip_prefix(&resolved_root)
            .map_or_else(|_| resolved.clone(), Path::to_owned)),
        _ => Ok(path.strip_prefix(root).unwrap_or(path).to_owned()),
    }
}

/// Whether `name` is one plain file-name component: it is not empty, `.` or `..` and holds neither a
/// `/` nor a NUL byte. A path built by joining it to a directory names an entry of that directory; the
/// directory is the caller's to vouch for.
pub fn single(name: &OsStr) -> bool {
    let raw = name.as_bytes();
    !raw.is_empty() && raw != b"." && raw != b".." && !raw.contains(&b'/') && !raw.contains(&0)
}

/// `root` joined with `path` where `path` names a file under `root`: it is relative, holds no `..`
/// component and, with each link followed, stands under `root`, as [`plain`] and [`within`] decide.
/// The call reads names and link targets alone, so a file it refuses is neither opened nor read.
///
/// # Errors
///
/// The refusal of [`plain`] or [`within`], which names `path`.
pub fn confined(root: &Path, path: &Path) -> Result<PathBuf, Outside> {
    plain(path)?;
    let joined = root.join(path);
    within(root, &joined)?;
    Ok(joined)
}

fn walked(path: &[u8], mode: Mode) -> io::Result<PathBuf> {
    walked_in(path, mode, BYTES).map(|walked| PathBuf::from(OsString::from_vec(walked)))
}

/// The walk's result for `path`, absolute and lexically normalized, in `spelling`: a relative result
/// stands under the working directory as `spelling` reads it.
fn walked_in(path: &[u8], mode: Mode, spelling: Spelling) -> io::Result<Vec<u8>> {
    let (joined, _) = walk(Vec::new(), path, &mut HashMap::new(), 0, mode, spelling)?;
    let absolute = if joined.starts_with(b"/") {
        joined
    } else {
        let base = (spelling.spelled)(std::env::current_dir()?.into_os_string());
        join(&base, &joined)
    };
    Ok(normalize(&absolute))
}

/// `join` appends `name` to `path` with one `/` between them; an absolute `name` replaces `path`.
pub(crate) fn join(path: &[u8], name: &[u8]) -> Vec<u8> {
    if name.starts_with(b"/") || path.is_empty() {
        return name.to_vec();
    }
    let mut joined = path.to_vec();
    if !joined.ends_with(b"/") {
        joined.push(b'/');
    }
    joined.extend_from_slice(name);
    joined
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// [`walk`] takes each component whose `lstat` fails as a plain name.
    Lenient,
    /// [`walk`] takes a missing component, or one below a file, as a plain name and returns every other
    /// `lstat` error.
    Strict,
}

impl Mode {
    fn refuses(self, error: &io::Error) -> bool {
        match self {
            Self::Lenient => false,
            Self::Strict => !matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)),
        }
    }
}

/// The two conversions between the spelling in which [`walk`] holds and keys its paths and the bytes
/// of the file system.
#[derive(Clone, Copy)]
struct Spelling {
    /// The bytes a file system call takes for a path in the walk's spelling.
    os: fn(&[u8]) -> io::Result<Cow<'_, [u8]>>,
    /// A path read from the file system, a link's target or the working directory, in the walk's
    /// spelling.
    spelled: fn(OsString) -> Vec<u8>,
}

const BYTES: Spelling = Spelling {
    os: |path| Ok(Cow::Borrowed(path)),
    spelled: OsString::into_vec,
};

/// A walk in this spelling holds each path as the bytes of [`Text::as_bytes`], so two texts that
/// [`Text::to_os`] encodes to the same bytes are two keys.
const TEXT: Spelling = Spelling {
    os: |path| {
        let encoded = text_of(path).and_then(|text| text.to_os());
        Ok(Cow::Owned(encoded.ok_or_else(unencodable)?.into_vec()))
    },
    spelled: |path| Text::from_os(&path).as_bytes().to_vec(),
};

/// The [`Text`] whose encoding `spelled` is, or `None` for bytes that are no text's encoding. Valid
/// UTF-8 holds scalar values, and each other code point of a text is a surrogate in three bytes:
/// `0xED`, a byte from `0xA0` to `0xBF` and a continuation byte.
fn text_of(spelled: &[u8]) -> Option<Text> {
    let mut text = Text::new();
    let mut rest = spelled;
    loop {
        let valid = match std::str::from_utf8(rest) {
            Ok(valid) => {
                text.push_str(valid);
                return Some(text);
            }
            Err(error) => error.valid_up_to(),
        };
        text.push_str(std::str::from_utf8(&rest[..valid]).ok()?);
        let [0xed, second @ 0xa0..=0xbf, third @ 0x80..=0xbf, after @ ..] = &rest[valid..] else {
            return None;
        };
        text.push_code_point(0xd000 | (u32::from(second & 0x3f) << 6) | u32::from(third & 0x3f))?;
        rest = after;
    }
}

fn unencodable() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "the path holds a surrogate that names no file",
    )
}

/// `walk` delegates to [`walk_naming`] and returns the underlying I/O error when `readlink` fails.
fn walk(
    path: Vec<u8>,
    rest: &[u8],
    seen: &mut HashMap<Vec<u8>, Option<Vec<u8>>>,
    depth: usize,
    mode: Mode,
    spelling: Spelling,
) -> io::Result<(Vec<u8>, bool)> {
    walk_naming(
        path,
        rest,
        seen,
        depth,
        mode,
        spelling,
        &mut Naming {
            links: DEPTH,
            unread: None,
        },
    )
}

/// One text the walk of [`walk_naming`] reads component by component: the path it was given, or
/// the target of `link`, the key of the link under resolution.
struct Level {
    text: Vec<u8>,
    at: usize,
    link: Option<Vec<u8>>,
}

impl Level {
    /// `entered` resets `path` to `/` so an absolute link target resolves from the filesystem
    /// root.
    fn entered(text: Vec<u8>, link: Option<Vec<u8>>, path: &mut Vec<u8>) -> Self {
        let at = usize::from(text.starts_with(b"/"));
        if at == 1 {
            *path = b"/".to_vec();
        }
        Self { text, at, link }
    }

    fn rest(&self) -> &[u8] {
        &self.text[self.at..]
    }

    /// `name` gives the bounds of the next component and moves past it and the `/` behind it, or
    /// gives `None` at the text's end.
    fn name(&mut self) -> Option<(usize, usize)> {
        let rest = self.rest();
        if rest.is_empty() {
            return None;
        }
        let start = self.at;
        let length = rest.iter().position(|&byte| byte == b'/');
        let end = start + length.unwrap_or(rest.len());
        self.at = end + usize::from(length.is_some());
        Some((start, end))
    }
}

/// `walk_naming` resolves `rest` from `path` and returns the result with `true`, or, after meeting a link that is
/// still being resolved, the path with that link and the unread components appended and `false`. `seen`
/// maps each link met so far to its resolved path, or to `None` while that link is being resolved.
/// `path`, `rest`, the keys of `seen` and the result are in `spelling`, whose `os` gives the bytes of each
/// `lstat` and `readlink` call and whose `spelled` converts the target returned by `read_link`. The
/// nesting error, a [`Nested`], names the bytes of the `lstat` call that met a link with
/// `naming.links` links entered. Where a `readlink` call fails, `naming.unread` takes the bytes the
/// call was given.
///
/// The walk keeps the active [`Level`] in `level` and suspended levels in `outer`, so link nesting
/// does not increase call-stack depth.
fn walk_naming(
    mut path: Vec<u8>,
    rest: &[u8],
    seen: &mut HashMap<Vec<u8>, Option<Vec<u8>>>,
    depth: usize,
    mode: Mode,
    spelling: Spelling,
    naming: &mut Naming,
) -> io::Result<(Vec<u8>, bool)> {
    let mut outer: Vec<Level> = Vec::new();
    let mut level = Level::entered(rest.to_vec(), None, &mut path);
    loop {
        let Some((start, end)) = level.name() else {
            if let Some(link) = level.link.take() {
                seen.insert(link, Some(path.clone()));
            }
            match outer.pop() {
                Some(above) => level = above,
                None => return Ok((path, true)),
            }
            continue;
        };
        let name = &level.text[start..end];
        if name.is_empty() || name == b"." {
            continue;
        }
        if name == b".." {
            if path.is_empty() {
                path = b"..".to_vec();
            } else {
                let (head, last) = split(&path);
                path = if last == b".." {
                    join(&join(&head, b".."), b"..")
                } else {
                    head
                };
            }
            continue;
        }
        let next = join(&path, name);
        let named = (spelling.os)(&next)?;
        let link = match std::fs::symlink_metadata(OsStr::from_bytes(&named)) {
            Ok(metadata) => metadata.file_type().is_symlink(),
            Err(error) if mode.refuses(&error) => return Err(error),
            Err(_) => false,
        };
        if !link {
            path = next;
            continue;
        }
        match seen.get(&next) {
            Some(Some(target)) => {
                path = target.clone();
                continue;
            }
            Some(None) => {
                let mut unread = join(&next, level.rest());
                while let Some(above) = outer.pop() {
                    unread = join(&unread, above.rest());
                }
                return Ok((unread, false));
            }
            None => {}
        }
        if depth.saturating_add(outer.len()) >= naming.links {
            return Err(io::Error::other(Nested(format!(
                "links nest more than {} deep at {}",
                naming.links,
                String::from_utf8_lossy(&named)
            ))));
        }
        let target = match std::fs::read_link(OsStr::from_bytes(&named)) {
            Ok(target) => target,
            Err(error) => {
                naming.unread = Some(named.into_owned());
                return Err(error);
            }
        };
        let target = (spelling.spelled)(target.into_os_string());
        seen.insert(next.clone(), None);
        let entered = Level::entered(target, Some(next), &mut path);
        outer.push(std::mem::replace(&mut level, entered));
    }
}

/// Whether the walk of [`resolve`] and [`realpath`] reads every component of `path`. It is `false`
/// where a link's target leads back to a link still being resolved: the walk ends at that link and
/// keeps the components after it as written, without a lookup.
///
/// # Errors
///
/// `walks_whole` returns an error when a link that `lstat` reports cannot be read and when links nest
/// more than [`DEPTH`] deep.
pub(crate) fn walks_whole(path: &[u8]) -> io::Result<bool> {
    Ok(walk(
        Vec::new(),
        path,
        &mut HashMap::new(),
        0,
        Mode::Lenient,
        BYTES,
    )?
    .1)
}

/// Whether the walk of [`resolve_spelled`] and [`realpath_spelled`] reads every component of `path`,
/// with each link in progress keyed by the text that reached it.
///
/// # Errors
///
/// `walks_whole_spelled` returns the errors of [`walks_whole`], and an error of kind
/// [`io::ErrorKind::InvalidInput`] if a component the walk inspects holds a surrogate outside U+DC80
/// to U+DCFF.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn walks_whole_spelled(path: &Text) -> io::Result<bool> {
    let seen = &mut HashMap::new();
    Ok(walk(Vec::new(), path.as_bytes(), seen, 0, Mode::Lenient, TEXT)?.1)
}

/// `split` returns the part of `path` before its last `/`, without trailing slashes unless it is all
/// slashes, and the part after it.
pub(crate) fn split(path: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let at = path
        .iter()
        .rposition(|&byte| byte == b'/')
        .map_or(0, |at| at + 1);
    let (mut head, tail) = (path[..at].to_vec(), path[at..].to_vec());
    if head.iter().any(|&byte| byte != b'/') {
        while head.ends_with(b"/") {
            head.pop();
        }
    }
    (head, tail)
}

/// `normalize` removes empty and `.` components and each `..` with the component before it, keeps a
/// leading `//` and folds three or more leading slashes into one.
pub(crate) fn normalize(path: &[u8]) -> Vec<u8> {
    let slashes = root(path).len();
    let mut names: Vec<&[u8]> = Vec::new();
    for name in path.split(|&byte| byte == b'/') {
        if name.is_empty() || name == b"." {
            continue;
        }
        if name != b".." || (slashes == 0 && names.is_empty()) || names.last() == Some(&&b".."[..])
        {
            names.push(name);
        } else {
            names.pop();
        }
    }
    let mut normalized = vec![b'/'; slashes];
    normalized.extend_from_slice(&names.join(&b'/'));
    if normalized.is_empty() {
        normalized.push(b'.');
    }
    normalized
}

/// The root of `path`: `//` when exactly two slashes lead it, `/` for one or three or more, else none.
pub(crate) fn root(path: &[u8]) -> &'static str {
    if path.starts_with(b"//") && !path.starts_with(b"///") {
        "//"
    } else if path.starts_with(b"/") {
        "/"
    } else {
        ""
    }
}

/// The root of a repository path's text and its other components, with empty and `.` components
/// dropped.
pub(crate) fn parts(path: &str) -> (&str, Vec<&str>) {
    let root = root(path.as_bytes());
    let names = path
        .split('/')
        .filter(|name| !name.is_empty() && *name != ".")
        .collect();
    (root, names)
}

pub(crate) fn assembled(root: &str, names: &[&str]) -> String {
    if names.is_empty() && root.is_empty() {
        ".".to_owned()
    } else {
        format!("{root}{}", names.join("/"))
    }
}

/// The text of `path` in the form of [`pure_bytes`].
pub(crate) fn pure(path: &str) -> String {
    String::from_utf8(pure_bytes(path.as_bytes()))
        .expect("UTF-8 split at `/` and joined again stays UTF-8")
}

/// `pure_bytes` is `path` with empty and `.` components dropped and `..` kept, each remaining component
/// byte for byte: exactly two leading slashes stay as `//`, one or three or more stand as `/`, and a
/// relative path with no component left is `.`.
pub(crate) fn pure_bytes(path: &[u8]) -> Vec<u8> {
    let root = root(path).as_bytes();
    let names: Vec<&[u8]> = path
        .split(|&byte| byte == b'/')
        .filter(|name| !name.is_empty() && *name != b".")
        .collect();
    if names.is_empty() && root.is_empty() {
        return b".".to_vec();
    }
    let mut pure = root.to_vec();
    pure.extend_from_slice(&names.join(&b'/'));
    pure
}

/// `name` joined to `base`; an absolute `name` replaces `base`.
pub(crate) fn joined(base: &str, name: &str) -> String {
    if name.starts_with('/') {
        return pure(name);
    }
    let (root, mut names) = parts(base);
    names.extend(parts(name).1);
    assembled(root, &names)
}

pub(crate) fn parent(path: &str) -> String {
    String::from_utf8(parent_os(path.as_bytes())).expect("the parent of UTF-8 text is UTF-8")
}

/// The parent of `path`'s bytes as a pure POSIX path: the root `//` when exactly two slashes lead it and
/// `/` for one or three or more, the components with empty and `.` ones dropped and the last removed, and
/// `.` where neither a root nor a component is left.
pub(crate) fn parent_os(path: &[u8]) -> Vec<u8> {
    let (root, mut names) = parts_os(path);
    names.pop();
    assembled_os(root, &names)
}

/// `pure_os` applies the same POSIX normalization as [`parent_os`] but retains the final component.
pub(crate) fn pure_os(path: &[u8]) -> Vec<u8> {
    let (root, names) = parts_os(path);
    assembled_os(root, &names)
}

pub(crate) fn parts_os(path: &[u8]) -> (&'static [u8], Vec<&[u8]>) {
    let names = path
        .split(|&byte| byte == b'/')
        .filter(|name| !name.is_empty() && *name != b".")
        .collect();
    (root(path).as_bytes(), names)
}

fn assembled_os(root: &[u8], names: &[&[u8]]) -> Vec<u8> {
    if names.is_empty() && root.is_empty() {
        return b".".to_vec();
    }
    [root, &names.join(&b'/')].concat()
}

pub(crate) fn name(path: &str) -> &str {
    parts(path).1.last().copied().unwrap_or("")
}

#[cfg(test)]
#[path = "paths_tests.rs"]
pub(crate) mod tests;
