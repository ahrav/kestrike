//! For each anchor of a row on a code site, the module checks its path, the one location of its quote in
//! code, and the digest of the item the quote opens. An action's own anchor, on the model of its row, stays
//! outside this module: `check` compares it.
//!
//! Every offset, slice and count is in code points, and a slice that reaches past a text's end stops
//! at that end. A cited path that ends in `.rs` is a Rust file: the module decodes it with
//! [`rust_text::source_decoded`], blanks its comments with [`rust_text::code_text`] and masks its
//! literals with [`rust_text::masked_literals`], once for each cited path of a check, and [`Across`]
//! keeps the two texts for the path's later anchors. The text of every other cited file serves as
//! both texts, and the module reads it at each anchor.
//!
//! The module trusts the tree it is given: a party that can write the tree while the check runs can
//! change what the check reads. For each cited file the module tests the resolved name's own
//! status, follows no link there, and opens the name only where it is a regular file, with
//! `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY`. It retries after
//! `LEASE_PAUSE` on `EWOULDBLOCK` while the name identifies a regular file, tests the opened file
//! for a regular file and reads through that descriptor. The first test is of the name and the
//! second of the opened file, and only the second proves what is read: the bytes are the tested
//! file's, whatever takes the name behind the open. Ahead of that open, a writer of the tree can
//! still replace a directory above the name.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::registry::decoded;
use super::registry::{End, lease::live};
use crate::json::{Object, Value};
use crate::rust_text;
use crate::text::{Text, is_space, text};

/// The two texts of each Rust file a check has read, by cited path.
#[derive(Default)]
pub(super) struct Across {
    sources: BTreeMap<Text, Points>,
}

/// A cited file's comment-blanked text and its literal-masked text, as code points.
struct Points {
    code: Vec<u32>,
    masked: Vec<u32>,
}

/// `anchor` checks a registry-admitted anchor under `label` and returns its one refusal, if any.
///
/// # Errors
///
/// [`End::Line`] for a cited file that cannot be read or is no UTF-8, and for a cited Rust file
/// with a block comment that never closes. [`End::Stopped`] where `stop` returns `true` ahead of the
/// read of a cited Rust file or while a cited file is under a write lease.
pub(super) fn anchor(
    stop: &mut dyn FnMut() -> bool,
    across: &mut Across,
    root: &Path,
    label: &Text,
    anchor: &Object,
) -> Result<Option<Text>, End> {
    let (Some(Value::String(cited)), Some(Value::String(quote))) =
        (anchor.get("path"), anchor.get("quote"))
    else {
        unreachable!("the registry admits an anchor only with a path text and a quote text");
    };
    if !spelled(cited) {
        return Ok(Some(text!(
            label,
            ": ",
            cited,
            " is no tree-relative path spelled without '.', '..' or empty parts"
        )));
    }
    let no_file = || Ok(Some(text!(label, ": ", cited, " is no file of the tree")));
    let Some(resolved) =
        resolved_under(root, cited).map_err(|error| unread(label, cited, &error.to_string()))?
    else {
        return no_file();
    };
    let Some(joined) = cited.to_os().map(|path| root.join(path)) else {
        return no_file();
    };
    match joined.canonicalize() {
        Ok(found) if found == resolved => {}
        Ok(_) => return no_file(),
        Err(error) if absent(&error) => return no_file(),
        Err(error) => return Err(unread(label, cited, &error.to_string())),
    }
    let rust = cited.ends_with(&Text::from(".rs"));
    let read: Vec<u32>;
    let (code, masked) = if rust {
        let Some(points) = source(stop, across, label, cited, &resolved)? else {
            return no_file();
        };
        (&points.code[..], &points.masked[..])
    } else {
        let Some(bytes) = bytes_of(stop, label, cited, &resolved)? else {
            return no_file();
        };
        let text = decoded(bytes).map_err(|reason| unread(label, cited, &reason))?;
        read = code_points(&text);
        (&read[..], &read[..])
    };
    let wanted: Vec<u32> = quote.code_points().collect();
    let places = places(code, masked, &wanted);
    if places.len() != 1 {
        return Ok(Some(text!(
            label,
            ": the quote ",
            quote.repr(),
            " occurs ",
            places.len(),
            " times in ",
            cited
        )));
    }
    let digest = match anchor.get("digest") {
        None => return Ok(None),
        Some(Value::String(digest)) => digest,
        Some(_) => unreachable!("the registry admits a digest only as 64 lowercase hex digits"),
    };
    if !rust {
        return Ok(Some(text!(
            label,
            ": a digest needs a Rust item, and ",
            cited,
            " is no Rust file"
        )));
    }
    let start = places[0];
    let body = match item(code, masked, start, start + wanted.len()) {
        Ok(body) => body,
        Err(reason) => {
            return Ok(Some(text!(
                label,
                ": the quote ",
                quote.repr(),
                " carries a digest but has no item body: ",
                reason
            )));
        }
    };
    let current = crate::python::hexdigest(encoded(&body).as_bytes());
    Ok((*digest != current.as_str()).then(|| {
        text!(
            label,
            ": the item at ",
            cited,
            " ",
            quote.repr(),
            " changed; read it and the row, then record its current digest ",
            current
        )
    }))
}

/// `places` returns each offset of `wanted`, a non-empty quote, in `code` whose span in `masked`
/// holds a non-whitespace code point. The next search starts at `found + 1`, so matches can overlap.
pub(super) fn places(code: &[u32], masked: &[u32], wanted: &[u32]) -> Vec<usize> {
    let mut places = Vec::new();
    let mut at = find(code, wanted, 0);
    while let Some(found) = at {
        if cut(masked, found, found + wanted.len())
            .iter()
            .any(|&point| !is_space(point))
        {
            places.push(found);
        }
        at = find(code, wanted, found + 1);
    }
    places
}

/// `spelled` holds when `path` is relative and equals its normal form as a pure POSIX path, with no
/// `..` part: an empty path, `./x`, `x//y` and `x/` fail it, and `.` passes it.
pub(super) fn spelled(path: &Text) -> bool {
    let bytes = path.as_bytes();
    crate::paths::root(bytes).is_empty()
        && crate::paths::pure_bytes(bytes) == bytes
        && !bytes.split(|&byte| byte == b'/').any(|part| part == b"..")
}

/// `resolved_under` resolves `cited` under `root` with each link followed and returns
/// `Ok(Some(path))` when the resolved `path` lies under `root`. The walk keeps a component whose
/// lookup fails as a plain name, so `path` is a candidate under `root` and can name no file;
/// [`anchor`] looks the cited name up itself before it opens `path`.
///
/// It returns `Ok(None)`, which [`anchor`] refuses as no file of the tree, when:
///
/// - `cited` holds a surrogate that [`Text::to_os`] has no bytes for, or a NUL;
/// - the walk stops at a link whose target leads back to a link still being resolved;
/// - [`crate::paths::walks_whole`] or [`crate::paths::resolve`] returns an error of `ENOENT`,
///   `ENOTDIR`, `ELOOP` or `ENAMETOOLONG`, or the [`crate::paths::Loop`] that `resolve` returns
///   where the status lookup of the resolved path fails with `ELOOP`;
/// - the resolved path lies outside `root`, or exactly two slashes lead one of the two paths and
///   not the other.
///
/// # Errors
///
/// `resolved_under` returns every other error of those two calls, among them a link that `lstat`
/// reports and `readlink` fails to read with another error number, and links that nest more than
/// [`crate::paths::DEPTH`] deep. [`anchor`] ends the check at each of them.
pub(super) fn resolved_under(root: &Path, cited: &Text) -> io::Result<Option<PathBuf>> {
    let Some(file) = cited.to_os().filter(|file| !file.as_bytes().contains(&0)) else {
        return Ok(None);
    };
    let joined = root.join(file);
    let result = crate::paths::walks_whole(joined.as_os_str().as_bytes()).and_then(|whole| {
        if whole {
            crate::paths::resolve(&joined).map(Some)
        } else {
            Ok(None)
        }
    });
    let resolved = match result {
        Ok(Some(path)) => path,
        Ok(None) => return Ok(None),
        Err(error)
            if absent(&error)
                || matches!(error.get_ref(), Some(reason) if reason.is::<crate::paths::Loop>()) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let same_root = crate::paths::root(resolved.as_os_str().as_bytes())
        == crate::paths::root(root.as_os_str().as_bytes());
    Ok((same_root && resolved.starts_with(root)).then_some(resolved))
}

/// `source` reads the Rust file `cited` at the path's first anchor and keeps its two texts in
/// `across` for later anchors. On a cache miss, `source` checks `stop` before calling `bytes_of`;
/// `opened` can check `stop` again on `EWOULDBLOCK`. `source` returns `Ok(None)` for a path that
/// names no regular file at the read.
fn source<'a>(
    stop: &mut dyn FnMut() -> bool,
    across: &'a mut Across,
    label: &Text,
    cited: &Text,
    resolved: &Path,
) -> Result<Option<&'a Points>, End> {
    if !across.sources.contains_key(cited) {
        live(stop)?;
        let Some(bytes) = bytes_of(stop, label, cited, resolved)? else {
            return Ok(None);
        };
        let text = rust_text::source_decoded(resolved, bytes).map_err(|refusal| {
            let words = refusal.error().to_string();
            unread(
                label,
                cited,
                &text!(refusal.path(), " is not UTF-8: ", words),
            )
        })?;
        let code = rust_text::code_text(&text, resolved).map_err(|open| {
            unread(
                label,
                cited,
                &text!(
                    cited,
                    ":",
                    open.line(),
                    " opens a block comment that never closes"
                ),
            )
        })?;
        let points = Points {
            masked: code_points(&rust_text::masked_literals(&code)),
            code: code_points(&code),
        };
        across.sources.insert(cited.clone(), points);
    }
    Ok(Some(&across.sources[cited]))
}

fn code_points(text: &str) -> Vec<u32> {
    text.chars().map(u32::from).collect()
}

fn bytes_of(
    stop: &mut dyn FnMut() -> bool,
    label: &Text,
    cited: &Text,
    resolved: &Path,
) -> Result<Option<Vec<u8>>, End> {
    match opened(resolved, stop, &mut |_, _| {}) {
        Opened::NoFile => Ok(None),
        Opened::Stopped => Err(End::Stopped),
        Opened::Failed(reason) => Err(unread(label, cited, &reason)),
        Opened::Bytes(bytes) => Ok(Some(bytes)),
    }
}

/// `unread` is the line that ends the check at a cited file whose bytes or text the check cannot
/// take.
fn unread(label: &Text, cited: &Text, reason: &(impl crate::text::Piece + ?Sized)) -> End {
    End::Line(text!(label, ": ", cited, " cannot be read: ", reason))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Opened {
    NoFile,
    Failed(String),
    Stopped,
    Bytes(Vec<u8>),
}

/// How long [`opened`] pauses before it opens a leased file again.
const LEASE_PAUSE: Duration = Duration::from_millis(10);

/// `O_NONBLOCK` keeps [`opened`] from blocking if a FIFO replaces the regular file after the name
/// check. `O_NOFOLLOW` fails the open at a link that replaces the file after that check, and
/// `O_NOCTTY` keeps a terminal that replaces it from becoming the process's controlling terminal.
pub(super) const OPEN_FLAGS: libc::c_int = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;

/// Where [`opened`] stands when it calls its caller's step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Behind the test of the name, ahead of the open.
    Named,
    /// Behind the open, ahead of the test of the opened file.
    Opened,
    /// Behind the test of the opened file and the change of its flags, ahead of the read.
    Tested,
}

/// `opened` reads the bytes of the regular file that `resolved` names.
///
/// Ahead of each open, `opened` tests the name's own status and follows no link there: any entry
/// other than a regular file is [`Opened::NoFile`] and gets no open. It then calls `step` with
/// [`Step::Named`] and opens the name for reading with [`OPEN_FLAGS`], so the open returns
/// at once for a FIFO that has taken the name and fails at a link. It calls `step` with
/// [`Step::Opened`] and tests the opened file: `opened` returns
/// [`Opened::NoFile`] for a nonregular opened file. Only the descriptor check establishes the type
/// of the file read. `opened` then clears `O_NONBLOCK` on the descriptor, calls `step` with
/// `Step::Tested` and the opened file, and reads through the same descriptor, so the bytes are the
/// tested file's even where the name now names another. Each caller in this module supplies a step
/// that does nothing.
///
/// While another process holds a write lease on the file, the open fails with `EWOULDBLOCK` and
/// begins the lease break. If `resolved` still names a regular file, `opened` calls `stop` and
/// returns [`Opened::Stopped`] when `stop` returns `true`. Otherwise, `opened` waits
/// [`LEASE_PAUSE`] and retries the open. A retry can open a replacement file while the original
/// lease remains in force. The lease stops blocking opens of the original file when the holder
/// gives the lease up or the kernel removes it at the system's lease-break time. The retry has no
/// bound of its own: where a holder takes its write lease again inside each pause, `opened` retries
/// until `stop` returns `true`.
///
/// A status lookup of the name, or an open, that fails with `ENOENT`, `ENOTDIR`, `ELOOP` or
/// `ENAMETOOLONG` is [`Opened::NoFile`]. A status lookup of the name that fails with any other
/// error is [`Opened::Failed`] with that error, as where a directory above the name may not be
/// searched. After an open that fails with any other error, `EWOULDBLOCK` included, `opened`
/// looks the name up again, and that lookup decides first: a name that is no regular file, or
/// that fails with one of the four errors, is [`Opened::NoFile`], and a lookup that fails
/// otherwise is [`Opened::Failed`] with the lookup's error. The open's own error decides only
/// while the name still identifies a regular file: `EWOULDBLOCK` takes the lease rule above, and
/// every other error is [`Opened::Failed`] with it. For the opened file, a nonregular status is
/// [`Opened::NoFile`], and a failed status lookup, flag change or read is [`Opened::Failed`].
pub(super) fn opened(
    resolved: &Path,
    stop: &mut dyn FnMut() -> bool,
    step: &mut dyn FnMut(Step, Option<&File>),
) -> Opened {
    let mut file = loop {
        if let Err(outcome) = regular_by_name(resolved) {
            return outcome;
        }
        step(Step::Named, None);
        let open = OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_FLAGS)
            .open(resolved);
        match open {
            Ok(file) => break file,
            Err(error) if absent(&error) => return Opened::NoFile,
            Err(error) => {
                if let Err(outcome) = regular_by_name(resolved) {
                    return outcome;
                }
                match error.raw_os_error() {
                    Some(libc::EWOULDBLOCK) if stop() => return Opened::Stopped,
                    Some(libc::EWOULDBLOCK) => std::thread::sleep(LEASE_PAUSE),
                    _ => return Opened::Failed(error.to_string()),
                }
            }
        }
    };
    step(Step::Opened, Some(&file));
    match file.metadata() {
        Ok(status) if status.is_file() => {}
        Ok(_) => return Opened::NoFile,
        Err(error) => return Opened::Failed(error.to_string()),
    }
    if let Err(error) = blocking(&file) {
        return Opened::Failed(error.to_string());
    }
    step(Step::Tested, Some(&file));
    let mut bytes = Vec::new();
    match file.read_to_end(&mut bytes) {
        Ok(_) => Opened::Bytes(bytes),
        Err(error) => Opened::Failed(error.to_string()),
    }
}

fn absent(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::ENAMETOOLONG)
    )
}

fn regular_by_name(path: &Path) -> Result<(), Opened> {
    match std::fs::symlink_metadata(path) {
        Ok(status) if status.is_file() => Ok(()),
        Ok(_) => Err(Opened::NoFile),
        Err(error) if absent(&error) => Err(Opened::NoFile),
        Err(error) => Err(Opened::Failed(error.to_string())),
    }
}

/// `blocking` clears `O_NONBLOCK` in the status flags of `file` and keeps its other flags.
fn blocking(file: &File) -> std::io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: `file` keeps `fd` open across both calls, and `fcntl` with `F_GETFL` or `F_SETFL`
    // takes integer arguments and touches no memory of the process.
    let set = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0 as libc::c_ulong);
        if flags == -1 {
            return Err(std::io::Error::last_os_error());
        }
        let blocking = libc::c_ulong::from((flags & !libc::O_NONBLOCK).cast_unsigned());
        libc::fcntl(fd, libc::F_SETFL, blocking)
    };
    if set == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Like Python's `str.find`, `find` returns the first offset at or after `from` where `needle`
/// matches in `text`.
fn find(text: &[u32], needle: &[u32], from: usize) -> Option<usize> {
    if from > text.len() {
        return None;
    }
    if needle.is_empty() {
        return Some(from);
    }
    text[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

/// `cut` is `text[start:end]` as Python slices it: each bound stops at the text's end, and a start at
/// or past the end gives an empty slice.
fn cut(text: &[u32], start: usize, end: usize) -> &[u32] {
    let end = end.min(text.len());
    &text[start.min(end)..end]
}

const OPEN: u32 = '{' as u32;
const CLOSE: u32 = '}' as u32;
const ARROW: [u32; 2] = ['=' as u32, '>' as u32];
const ELSE: [u32; 4] = ['e' as u32, 'l' as u32, 's' as u32, 'e' as u32];

fn brackets_of(point: u32) -> isize {
    match char::from_u32(point) {
        Some('(' | '[') => 1,
        Some(')' | ']') => -1,
        _ => 0,
    }
}

fn braces_of(point: u32) -> isize {
    match point {
        OPEN => 1,
        CLOSE => -1,
        _ => 0,
    }
}

fn repr_of(point: u32) -> String {
    Text::from_code_points([point])
        .expect("a code point of a text is at most U+10FFFF")
        .repr()
}

/// `item` returns the text of `code` from `start` through the brace that closes the first `{` at or
/// after `end`, with its white space runs collapsed, or the reason that span breaks a rule. Every
/// brace, bracket and `=>` it counts is read in `masked`.
fn item(code: &[u32], masked: &[u32], start: usize, end: usize) -> Result<Vec<u32>, String> {
    let quoted = cut(masked, start, end);
    let (mut braces, mut depth) = (0_isize, 0_isize);
    for &point in quoted {
        braces += braces_of(point);
        depth += brackets_of(point);
        if braces < 0 || depth < 0 {
            return Err("the quote closes a brace or bracket it does not open".to_owned());
        }
    }
    if braces != 0 {
        return Err("the braces inside the quote do not balance".to_owned());
    }
    if quoted.iter().rev().find(|&&point| !is_space(point)) == Some(&CLOSE) {
        return Err("the quote ends with a closed block".to_owned());
    }
    let mut first = None;
    for (at, &point) in masked.iter().enumerate().skip(end) {
        if point == OPEN {
            if depth > 0 {
                return Err("the first '{' after the quote lies inside brackets".to_owned());
            }
            first = Some(at);
            break;
        }
        depth += brackets_of(point);
        if depth < 0 {
            return Err(format!(
                "a {} after the quote closes a bracket the quote does not open",
                repr_of(point)
            ));
        }
        if depth == 0 && (point == u32::from(';') || point == CLOSE) {
            return Err(format!(
                "a {} at bracket depth zero lies between the quote and the first '{{'",
                repr_of(point)
            ));
        }
    }
    let Some(at) = first else {
        return Err("no '{' follows the quote".to_owned());
    };
    let arms = cut(masked, start, at)
        .windows(2)
        .filter(|pair| *pair == ARROW)
        .count();
    if arms > 1 {
        return Err("a second match arm lies between the quote and the first '{'".to_owned());
    }
    let mut braces = 0_isize;
    for (close, &point) in masked.iter().enumerate().skip(at) {
        braces += braces_of(point);
        if braces == 0 {
            let after = &masked[close + 1..];
            let after = &after[after.iter().take_while(|&&point| is_space(point)).count()..];
            if after.starts_with(&ARROW) {
                return Err(
                    "the span closes inside a match pattern or guard, before its '=>'".to_owned(),
                );
            }
            if after
                .first()
                .is_some_and(|&point| point == u32::from('.') || point == u32::from('?'))
                || else_word(after)
            {
                return Err("the expression continues after the span's closing brace".to_owned());
            }
            return Ok(spaced_runs(cut(code, start, close + 1)));
        }
    }
    Err("the braces after the quote never balance".to_owned())
}

fn else_word(text: &[u32]) -> bool {
    text.starts_with(&ELSE)
        && text
            .get(4)
            .is_none_or(|&point| !char::from_u32(point).is_some_and(crate::classes::is_word))
}

fn spaced_runs(text: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(text.len());
    let mut spaced = false;
    for &point in text {
        let space = is_space(point);
        if !space {
            out.push(point);
        } else if !spaced {
            out.push(u32::from(' '));
        }
        spaced = space;
    }
    out
}

/// `encoded` returns the UTF-8 text of `body`, a span of a decoded file's text, so each of its code
/// points is a scalar value.
fn encoded(body: &[u32]) -> String {
    body.iter()
        .map(|&point| char::from_u32(point).expect("a decoded text holds scalar values"))
        .collect()
}
