//! For each anchor of a row, the module checks its path, the one location of its quote in code, and
//! the digest of the item the quote opens.
//!
//! Every offset, slice and count is in code points, and a slice that reaches past a text's end stops
//! at that end. The module uses the same code-point offsets for the comment-blanked and the
//! literal-masked text, whatever their lengths. A cited path that ends in `.rs` is a Rust file: the
//! judge gives its two texts through the child, once for each cited path of a check, and [`Across`]
//! keeps that answer for the path's later anchors. The module reads every other cited file itself
//! and uses its text as both texts.
//!
//! The module trusts the tree it is given: a Rust file passes the regular-file test here by its
//! resolved name and the child opens it by that name again, so a party that can write the tree
//! between the two steps could change what the judge reads.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::check::{Asker, End, raised};
use super::registry::decoded;
use super::{Failed, Half};
use crate::json::{Object, Value};
use crate::text::{Text, is_space, text};

/// The two texts of each Rust file a check has asked the judge for, by cited path.
#[derive(Default)]
pub(super) struct Across {
    sources: BTreeMap<Text, Points>,
}

/// A cited file's comment-blanked text and its literal-masked text, as code points.
struct Points {
    code: Vec<u32>,
    masked: Vec<u32>,
}

/// `anchor` checks a registry-admitted anchor under `label` and pushes its one refusal, if any, to
/// `refusals`.
///
/// # Errors
///
/// A cited file that cannot be read, a failed step of the judge or a result of another type from it,
/// a digest over text that UTF-8 cannot encode, and every [`End`] of [`Asker::ask`].
pub(super) fn anchor(
    asker: &mut Asker<'_>,
    across: &mut Across,
    root: &Path,
    label: &Text,
    anchor: &Object,
    refusals: &mut Vec<Text>,
) -> Result<(), End> {
    let (Some(Value::String(cited)), Some(Value::String(quote))) =
        (anchor.get("path"), anchor.get("quote"))
    else {
        unreachable!("the registry admits an anchor only with a path text and a quote text");
    };
    if !spelled(cited) {
        refusals.push(text!(
            label,
            ": ",
            cited,
            " is no tree-relative path spelled without '.', '..' or empty parts"
        ));
        return Ok(());
    }
    let no_file = || text!(label, ": ", cited, " is no file of the tree");
    let Some(resolved) = within(root, cited) else {
        refusals.push(no_file());
        return Ok(());
    };
    let rust = cited.ends_with(&Text::from(".rs"));
    let read;
    let points = if rust {
        if !std::fs::metadata(&resolved).is_ok_and(|meta| meta.is_file()) {
            refusals.push(no_file());
            return Ok(());
        }
        judged(asker, across, label, cited, &resolved)?
    } else {
        read = match opened(&resolved) {
            Opened::NoFile => {
                refusals.push(no_file());
                return Ok(());
            }
            Opened::Failed(reason) => {
                return Err(End::Line(text!(
                    label,
                    ": ",
                    cited,
                    " cannot be read: ",
                    reason
                )));
            }
            Opened::Text(text) => {
                let code: Vec<u32> = text.chars().map(u32::from).collect();
                let masked = code.clone();
                Points { code, masked }
            }
        };
        &read
    };
    let wanted: Vec<u32> = quote.code_points().collect();
    let (code, masked) = (&points.code, &points.masked);
    let mut places = Vec::new();
    let mut at = find(code, &wanted, 0);
    while let Some(found) = at {
        let end = found.saturating_add(wanted.len());
        if cut(masked, found, end)
            .iter()
            .any(|&point| !is_space(point))
        {
            places.push(found);
        }
        at = find(code, &wanted, found + 1);
    }
    if places.len() != 1 {
        refusals.push(text!(
            label,
            ": the quote ",
            quote.repr(),
            " occurs ",
            places.len(),
            " times in ",
            cited
        ));
        return Ok(());
    }
    let Some(digest) = anchor.get("digest") else {
        return Ok(());
    };
    if !rust {
        refusals.push(text!(
            label,
            ": a digest needs a Rust item, and ",
            cited,
            " is no Rust file"
        ));
        return Ok(());
    }
    let start = places[0];
    match item(code, masked, start, start + wanted.len()) {
        Err(reason) => refusals.push(text!(
            label,
            ": the quote ",
            quote.repr(),
            " carries a digest but has no item body: ",
            reason
        )),
        Ok(body) => {
            let current = crate::python::hexdigest(encoded(&body)?.as_bytes());
            if !matches!(digest, Value::String(recorded) if *recorded == current.as_str()) {
                refusals.push(text!(
                    label,
                    ": the item at ",
                    cited,
                    " ",
                    quote.repr(),
                    " changed; read it and the row, then record its current digest ",
                    current
                ));
            }
        }
    }
    Ok(())
}

/// `spelled` holds when `path` is relative and equals its normal form as a pure POSIX path, with no
/// `..` part: an empty path, `./x`, `x//y` and `x/` fail it, and `.` passes it.
pub(super) fn spelled(path: &Text) -> bool {
    let bytes = path.as_bytes();
    crate::paths::root(bytes).is_empty()
        && crate::paths::pure_bytes(bytes) == bytes
        && !bytes.split(|&byte| byte == b'/').any(|part| part == b"..")
}

fn within(root: &Path, cited: &Text) -> Option<PathBuf> {
    let file = cited.to_os().filter(|file| !file.as_bytes().contains(&0))?;
    let resolved = crate::paths::resolve(&root.join(file)).ok()?;
    let same_root = crate::paths::root(resolved.as_os_str().as_bytes())
        == crate::paths::root(root.as_os_str().as_bytes());
    (same_root && resolved.starts_with(root)).then_some(resolved)
}

/// `judged` asks the judge for `cited` at the path's first anchor and caches the answer in `across`
/// for the path's later anchors.
fn judged<'a>(
    asker: &mut Asker<'_>,
    across: &'a mut Across,
    label: &Text,
    cited: &Text,
    resolved: &Path,
) -> Result<&'a Points, End> {
    if !across.sources.contains_key(cited) {
        let source = asker
            .ask(|links| links.file(cited, resolved))?
            .map_err(|(half, failed)| End::Line(unjudged(label, cited, half, failed)))?;
        let points = Points {
            code: source.code.code_points().collect(),
            masked: source.masked.code_points().collect(),
        };
        across.sources.insert(cited.clone(), points);
    }
    Ok(&across.sources[cited])
}

/// `unjudged` is the line that ends the check at a failed step of the judge: an `Exception` of the
/// read or of the mask gives that step's line, a result of another type a `TypeError` that names the
/// step, and every other failure the class and text of the outer handler.
fn unjudged(label: &Text, cited: &Text, half: Half, failed: Failed) -> Text {
    match (half, failed) {
        (Half::Read, Failed::Exception { text, .. }) => {
            text!(label, ": ", cited, " cannot be read: ", text)
        }
        (Half::Mask, Failed::Exception { text, .. }) => text!(
            label,
            ": the literals of ",
            cited,
            " cannot be masked: ",
            text
        ),
        (
            _,
            Failed::Exit { class, text }
            | Failed::Rendering { class, text }
            | Failed::Reading { class, text },
        ) => raised(&class, &text),
        (half, Failed::Type { class }) => {
            let step = match half {
                Half::Read => "code_text",
                Half::Mask => "masked_literals",
            };
            text!(
                "the check stopped on TypeError: ",
                step,
                " of scripts/judge-verus.py gives a ",
                class
            )
        }
    }
}

enum Opened {
    NoFile,
    Failed(String),
    Text(String),
}

/// `opened` opens `resolved` once, tests the opened file and reads it through that descriptor with
/// the registry's decoder. `O_NONBLOCK` lets `opened` open a FIFO without waiting for a writer, and
/// the test then returns `Opened::NoFile` for it. If the open fails, `opened` returns
/// `Opened::Failed` where the path's metadata names a regular file and `Opened::NoFile` otherwise.
fn opened(resolved: &Path) -> Opened {
    let open = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(resolved);
    let mut file = match open {
        Ok(file) => file,
        Err(error) if std::fs::metadata(resolved).is_ok_and(|meta| meta.is_file()) => {
            return Opened::Failed(error.to_string());
        }
        Err(_) => return Opened::NoFile,
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Opened::NoFile;
    }
    let mut bytes = Vec::new();
    if let Err(error) = file.read_to_end(&mut bytes) {
        return Opened::Failed(error.to_string());
    }
    match decoded(bytes) {
        Ok(text) => Opened::Text(text),
        Err(reason) => Opened::Failed(reason),
    }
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

fn depth_of(point: u32) -> isize {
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

fn item(code: &[u32], masked: &[u32], start: usize, end: usize) -> Result<Vec<u32>, String> {
    let quoted = cut(masked, start, end);
    let (mut braces, mut depth) = (0_isize, 0_isize);
    for &point in quoted {
        braces += braces_of(point);
        depth += depth_of(point);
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
        depth += depth_of(point);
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
        .filter(|pair| *pair == [u32::from('='), u32::from('>')])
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
            if after.starts_with(&[u32::from('='), u32::from('>')]) {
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
            return Ok(collapsed(cut(code, start, close + 1)));
        }
    }
    Err("the braces after the quote never balance".to_owned())
}

/// `else_word` returns true when `text` starts with `else` followed by the end of input or a nonword
/// code point, matching Python's `re.match(r"else\b", text)`.
fn else_word(text: &[u32]) -> bool {
    let word = "else".chars().map(u32::from);
    text.len() >= 4
        && text[..4].iter().copied().eq(word)
        && text
            .get(4)
            .is_none_or(|&point| !char::from_u32(point).is_some_and(crate::classes::is_word))
}

fn collapsed(text: &[u32]) -> Vec<u32> {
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

/// `encoded` returns the UTF-8 text of `body`. A surrogate produces the `UnicodeEncodeError` line
/// that `str.encode("utf-8")` raises, which reports the positions of the first surrogate run.
fn encoded(body: &[u32]) -> Result<String, End> {
    let Some(first) = body
        .iter()
        .position(|&point| char::from_u32(point).is_none())
    else {
        return Ok(body
            .iter()
            .filter_map(|&point| char::from_u32(point))
            .collect());
    };
    let run = body[first..]
        .iter()
        .take_while(|&&point| char::from_u32(point).is_none())
        .count();
    let reason = if run == 1 {
        format!(
            "'utf-8' codec can't encode character '\\u{:04x}' in position {first}: surrogates not allowed",
            body[first]
        )
    } else {
        format!(
            "'utf-8' codec can't encode characters in position {first}-{}: surrogates not allowed",
            first + run - 1
        )
    };
    Err(End::Line(raised(
        &Text::from("UnicodeEncodeError"),
        &Text::from(reason),
    )))
}
