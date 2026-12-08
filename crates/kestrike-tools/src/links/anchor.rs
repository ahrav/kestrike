//! For each anchor of a row, the module checks its path, the one location of its quote in code, and
//! the digest of the item the quote opens.
//!
//! Citation resolution follows links within the tree. A Rust citation checks the resolved path's
//! file type before looking up its cached views. A cache hit reuses both views by cited spelling.
//! On a read, the opener checks the final entry and the descriptor separately. The reader uses
//! that descriptor. Directories above the final entry must stay stable through the open.
//!
//! Every offset and slice is in code points. Both Rust views have the same code-point length.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::check::End;
use super::registry::decoded;
use crate::json::{Object, Value};
use crate::rust_text::{Unreadable, code_text, masked_literals, source_file};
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
        let Some(points) = rust_points(stop, across, label, cited, &resolved)? else {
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
/// holds a non-whitespace code point. The two views have equal code-point lengths. Starting the
/// next search at `found + 1` allows overlapping matches.
pub(super) fn places(code: &[u32], masked: &[u32], wanted: &[u32]) -> Vec<usize> {
    let mut places = Vec::new();
    let mut at = find(code, wanted, 0);
    while let Some(found) = at {
        if masked[found..found + wanted.len()]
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

/// Returns cached or freshly read views, `None` for an unusable file, and `End::Stopped` at a stop.
fn rust_points<'a>(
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
        let Some(source) = opened_rust(resolved, stop, &mut |_, _| {}).text(label, cited)? else {
            return Ok(None);
        };
        let code = code_text(&source, resolved)
            .map_err(|error| unreadable(label, cited, &error.at_name(cited)))?;
        let points = Points {
            masked: masked_literals(&code).chars().map(u32::from).collect(),
            code: code.chars().map(u32::from).collect(),
        };
        debug_assert_eq!(points.code.len(), points.masked.len());
        across.sources.insert(cited.clone(), points);
    }
    Ok(Some(&across.sources[cited]))
}

fn unreadable(label: &Text, cited: &Text, reason: &Text) -> End {
    End::Line(text!(label, ": ", cited, " cannot be read: ", reason))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Opened {
    NoFile,
    Failed(Text),
    Stopped,
    Text(String),
}

impl Opened {
    fn text(self, label: &Text, cited: &Text) -> Result<Option<String>, End> {
        match self {
            Self::NoFile => Ok(None),
            Self::Stopped => Err(End::Stopped),
            Self::Failed(reason) => Err(unreadable(label, cited, &reason)),
            Self::Text(text) => Ok(Some(text)),
        }
    }
}

/// How long [`open_regular`] pauses before it opens a leased file again.
const LEASE_PAUSE: Duration = Duration::from_millis(10);

/// `O_NONBLOCK` keeps [`open_regular`] from blocking if a FIFO replaces the regular file after the name
/// check. `O_NOFOLLOW` fails the open at a link that replaces the file after that check, and
/// `O_NOCTTY` keeps a terminal that replaces it from becoming the process's controlling terminal.
pub(super) const OPEN_FLAGS: libc::c_int = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;

/// Where [`open_regular`] stands when it calls its caller's step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Behind the test of the name, ahead of the open.
    Named,
    /// Behind the open, ahead of the test of the opened file.
    Opened,
    /// Behind the test of the opened file and the change of its flags, ahead of the read.
    Tested,
}

pub(super) fn opened(
    resolved: &Path,
    stop: &mut dyn FnMut() -> bool,
    step: &mut dyn FnMut(Step, Option<&File>),
) -> Opened {
    match open_regular(resolved, stop, step) {
        Ok(Verified::File(mut file)) => {
            let mut bytes = Vec::new();
            match file
                .read_to_end(&mut bytes)
                .map_err(|error| error.to_string())
                .and_then(|_| decoded(bytes))
            {
                Ok(text) => Opened::Text(text),
                Err(error) => Opened::Failed(error.into()),
            }
        }
        Ok(Verified::NoFile) => Opened::NoFile,
        Ok(Verified::Stopped) => Opened::Stopped,
        Err(error) => Opened::Failed(error.to_string().into()),
    }
}

pub(super) fn opened_rust(
    resolved: &Path,
    stop: &mut dyn FnMut() -> bool,
    step: &mut dyn FnMut(Step, Option<&File>),
) -> Opened {
    match open_regular(resolved, stop, step) {
        Ok(Verified::File(file)) => match source_file(resolved, file) {
            Ok(text) => Opened::Text(text),
            Err(Unreadable::Io(error)) => Opened::Failed(rust_io(resolved, error.error())),
            Err(Unreadable::NotUtf8(error)) => Opened::Failed(text!(
                Text::from_os(resolved.as_os_str()),
                " is not UTF-8: ",
                error.error().to_string()
            )),
        },
        Ok(Verified::NoFile) => Opened::NoFile,
        Ok(Verified::Stopped) => Opened::Stopped,
        Err(error) => Opened::Failed(rust_io(resolved, &error)),
    }
}

fn rust_io(resolved: &Path, error: &io::Error) -> Text {
    let path = Text::from_os(resolved.as_os_str())
        .replace(&Text::from("\r"), &Text::from("\\r"))
        .replace(&Text::from("\n"), &Text::from("\\n"));
    text!(path, ": ", error.to_string())
}

enum Verified {
    NoFile,
    Stopped,
    File(File),
}

/// Verifies the final name before the open and the descriptor after it. `step` observes the name,
/// open and verified descriptor. Readers use the descriptor after its nonblocking flag is cleared.
/// A conflicting write lease starts a break. A stopped probe ends the retry; otherwise a later
/// attempt may open a replacement or proceed once the holder or kernel releases or downgrades the
/// lease. The retry has no deadline of its own.
fn open_regular(
    resolved: &Path,
    stop: &mut dyn FnMut() -> bool,
    step: &mut dyn FnMut(Step, Option<&File>),
) -> io::Result<Verified> {
    let regular_by_name =
        || std::fs::symlink_metadata(resolved).is_ok_and(|status| status.is_file());
    let file = loop {
        if !regular_by_name() {
            return Ok(Verified::NoFile);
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
                    return Ok(Verified::NoFile);
                }
                _ if !regular_by_name() => return Ok(Verified::NoFile),
                Some(libc::EWOULDBLOCK) if stop() => return Ok(Verified::Stopped),
                Some(libc::EWOULDBLOCK) => std::thread::sleep(LEASE_PAUSE),
                _ => return Err(error),
            },
        }
    };
    step(Step::Opened, Some(&file));
    match file.metadata() {
        Ok(status) if status.is_file() => {}
        Ok(_) => return Ok(Verified::NoFile),
        Err(error) => return Err(error),
    }
    blocking(&file)?;
    step(Step::Tested, Some(&file));
    Ok(Verified::File(file))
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
    let quoted = &masked[start..end];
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
    let arms = masked[start..at]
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
            return Ok(spaced_runs(&code[start..=close]));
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
