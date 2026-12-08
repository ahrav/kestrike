//! For each anchor of a row, the module checks its path, the one location of its quote in code, and
//! the digest of the item the quote opens.
//!
//! Every offset, slice and count is in code points, and a slice that reaches past a text's end stops
//! at that end. The module uses the same code-point offsets for the comment-blanked and the
//! literal-masked text. [`Across`] caches both texts for each cited path that ends in `.rs`.
//! Every other cited file uses its text as both texts.
//!
//! The module trusts the tree it is given. It checks the final path component itself, opens it with
//! `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY` and checks the opened descriptor for a regular file before
//! reading it. The directory path to the open must stay stable while the check runs.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::check::End;
use super::registry::decoded;
use crate::json::{Object, Value};
use crate::ownership::PathError;
use crate::rust_text::{code_text, masked_literals, source_file};
use crate::text::{Text, is_space, text};

/// `Across` caches code text and literal-masked text by cited path.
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
/// Returns [`End::Line`] for a failed read or an unclosed Rust block comment, and [`End::Stopped`]
/// when the probe requests a stop before reading a Rust source or during a write-lease wait.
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
    let Some(resolved) = resolved_under(root, cited) else {
        return no_file();
    };
    let rust = cited.ends_with(&Text::from(".rs"));
    let read: Vec<u32>;
    let (code, masked) = if rust {
        if !resolved.is_file() {
            return no_file();
        }
        let Some(points) = judged(stop, across, label, cited, &resolved)? else {
            return no_file();
        };
        (&points.code[..], &points.masked[..])
    } else {
        let Some(source) = opened(&resolved, stop, &mut |_, _| {}).text(label, cited)? else {
            return no_file();
        };
        read = source.chars().map(u32::from).collect();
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
    let body: String = body
        .into_iter()
        .map(|point| char::from_u32(point).expect("item text comes from decoded Rust source"))
        .collect();
    let current = crate::python::hexdigest(body.as_bytes());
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

/// `resolved_under` resolves `cited` under `root`, the caller's resolved root, and returns the
/// resolved path where its components stand under `root` with the same root spelling. A NUL, a
/// surrogate that no file name encodes and a resolve that fails give `None`. So does a walk that
/// stops at a symlink cycle: the walk leaves the remaining components as written, and a remaining
/// symlink can lead outside `root`. The walk follows every symlink that `lstat` reports and keeps
/// a component whose `lstat` fails as written.
pub(super) fn resolved_under(root: &Path, cited: &Text) -> Option<PathBuf> {
    let file = cited.to_os().filter(|file| !file.as_bytes().contains(&0))?;
    let joined = root.join(file);
    if !crate::paths::walks_whole(joined.as_os_str().as_bytes()).ok()? {
        return None;
    }
    let resolved = crate::paths::resolve(&joined).ok()?;
    let same_root = crate::paths::root(resolved.as_os_str().as_bytes())
        == crate::paths::root(root.as_os_str().as_bytes());
    (same_root && resolved.starts_with(root)).then_some(resolved)
}

fn judged<'a>(
    stop: &mut dyn FnMut() -> bool,
    across: &'a mut Across,
    label: &Text,
    cited: &Text,
    resolved: &Path,
) -> Result<Option<&'a Points>, End> {
    if !across.sources.contains_key(cited) {
        if stop() {
            return Err(End::Stopped);
        }
        let source = read_opened(
            resolved,
            stop,
            &mut |_, _| {},
            |error| PathError::new(resolved, error).to_string(),
            |file| source_file(resolved, file).map_err(|error| error.to_string()),
        );
        let Some(source) = source.text(label, cited)? else {
            return Ok(None);
        };
        let name = cited.to_os().expect("a resolved citation has a file name");
        let code = code_text(&source, Path::new(&name))
            .map_err(|error| unreadable(label, cited, error.to_string()))?;
        let points = Points {
            masked: masked_literals(&code).chars().map(u32::from).collect(),
            code: code.chars().map(u32::from).collect(),
        };
        across.sources.insert(cited.clone(), points);
    }
    Ok(Some(&across.sources[cited]))
}

fn unreadable(label: &Text, cited: &Text, reason: String) -> End {
    End::Line(text!(label, ": ", cited, " cannot be read: ", reason))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Opened {
    NoFile,
    Failed(String),
    Stopped,
    Text(String),
}

impl Opened {
    fn text(self, label: &Text, cited: &Text) -> Result<Option<String>, End> {
        match self {
            Self::NoFile => Ok(None),
            Self::Stopped => Err(End::Stopped),
            Self::Failed(reason) => Err(unreadable(label, cited, reason)),
            Self::Text(text) => Ok(Some(text)),
        }
    }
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

/// `opened` reads the regular file at `resolved` as UTF-8 with universal newlines.
pub(super) fn opened(
    resolved: &Path,
    stop: &mut dyn FnMut() -> bool,
    step: &mut dyn FnMut(Step, Option<&File>),
) -> Opened {
    read_opened(
        resolved,
        stop,
        step,
        |error| error.to_string(),
        |mut file| {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
            decoded(bytes)
        },
    )
}

/// `read_opened` passes a verified regular file to `read`.
///
/// Ahead of each open, `opened` tests the name's own status and follows no link there: any entry
/// other than a regular file is [`Opened::NoFile`] and gets no open. It then calls `step` with
/// [`Step::Named`] and opens the name for reading with [`OPEN_FLAGS`], so the open returns
/// at once for a FIFO that has taken the name and fails at a link. It calls `step` with
/// [`Step::Opened`] and tests the opened file: `opened` returns
/// [`Opened::NoFile`] for a nonregular opened file. Only the descriptor check establishes the type
/// of the file read. `opened` then clears `O_NONBLOCK` on the descriptor, calls `step` with
/// `Step::Tested` and the opened file, and reads through the same descriptor, so the bytes are the
/// tested file's even where the name now names another. The caller in [`anchor`] supplies a step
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
/// A failed open is [`Opened::NoFile`] where the name is missing, stands below a file, is a link
/// or is too long. For remaining open errors, `opened` returns [`Opened::NoFile`] if `resolved` no
/// longer names a regular file or its status lookup fails. For a regular file, `opened` retries
/// `EWOULDBLOCK` and returns [`Opened::Failed`] for other errors. A failed status of the
/// descriptor, a failed change of its status flags, a failed read and a failed decode are
/// [`Opened::Failed`].
fn read_opened(
    resolved: &Path,
    stop: &mut dyn FnMut() -> bool,
    step: &mut dyn FnMut(Step, Option<&File>),
    reason: impl Fn(std::io::Error) -> String,
    read: impl FnOnce(File) -> Result<String, String>,
) -> Opened {
    let regular_by_name =
        || std::fs::symlink_metadata(resolved).is_ok_and(|status| status.is_file());
    let file = loop {
        if !regular_by_name() {
            return Opened::NoFile;
        }
        step(Step::Named, None);
        let open = OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_FLAGS)
            .open(resolved);
        match open {
            Ok(file) => break file,
            Err(error) => match error.raw_os_error() {
                Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::ENAMETOOLONG) => {
                    return Opened::NoFile;
                }
                _ if !regular_by_name() => return Opened::NoFile,
                Some(libc::EWOULDBLOCK) if stop() => return Opened::Stopped,
                Some(libc::EWOULDBLOCK) => std::thread::sleep(LEASE_PAUSE),
                _ => return Opened::Failed(reason(error)),
            },
        }
    };
    step(Step::Opened, Some(&file));
    match file.metadata() {
        Ok(status) if status.is_file() => {}
        Ok(_) => return Opened::NoFile,
        Err(error) => return Opened::Failed(reason(error)),
    }
    if let Err(error) = blocking(&file) {
        return Opened::Failed(reason(error));
    }
    step(Step::Tested, Some(&file));
    match read(file) {
        Ok(text) => Opened::Text(text),
        Err(reason) => Opened::Failed(reason),
    }
}

/// `blocking` clears `O_NONBLOCK` in the status flags of `file` and keeps its other flags.
fn blocking(file: &File) -> std::io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: `file` keeps `fd` open across both calls, and `fcntl` with `F_GETFL` or `F_SETFL`
    // takes integer arguments and touches no memory of the process.
    let set = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags == -1 {
            return Err(std::io::Error::last_os_error());
        }
        libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK)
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
