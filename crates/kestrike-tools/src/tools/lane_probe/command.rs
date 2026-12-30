//! `run` starts the command of `lane-probe`, copies its standard error and states the verdict.

use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};

use super::NAME;
use super::first::{First, Found, Wanted};
use crate::stream::Unbuffered;
use crate::text::Text;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "usage: lane-probe [pair] STATUS PREFIX LINE COMMAND [ARGUMENT ...]";

/// What a fault says of the pair that stands behind an opening: the form the reader holds it to, in
/// words. The reader's pattern (`PAIR` of `first.rs`) is the form, and no case holds these words to it.
const PAIRED: &str = "with a pair of digests as the rest of the line, {\"install\":H,\"commit\":H}, each H 64 \
                      lowercase hexadecimal digits in double quotes or null in the install's place";

/// `status` reads an exit status as a command gives one: decimal digits alone, at most 255.
fn status(word: &OsStr) -> Option<u8> {
    let digits = word.to_str()?;
    let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    plain.then(|| digits.parse().ok()).flatten()
}

/// `Ending` is a copy that remembers where it ends: `open` says whether the last byte the copy took
/// is another byte than a line feed, and is `false` while it has taken none. A write that takes
/// nothing, or fails, leaves it as it was.
struct Ending<W> {
    copy: W,
    open: bool,
}

impl<W: Write> Write for Ending<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let taken = self.copy.write(bytes)?;
        if let Some(last) = bytes.get(..taken).and_then(<[u8]>::last) {
            self.open = *last != b'\n';
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.copy.flush()
    }
}

/// `relay` reads `stream` to its end, hands each piece to `first` and writes it to `copy`. It
/// returns the first error of the read, the first of the writes, and whether the copy ends inside
/// a line: whether the last byte that `copy` took is another byte than a line feed ([`Ending`]),
/// a byte of a write that then failed among them. Behind a failed write it reads on and writes
/// nothing more, so the writer of `stream` meets no full pipe; a failed read ends it.
fn relay(
    mut stream: impl Read,
    copy: impl Write,
    first: &mut First<'_>,
) -> (Option<io::Error>, Option<io::Error>, bool) {
    let mut copy = Ending { copy, open: false };
    let mut unwritten = None;
    let mut bytes = [0; 8192];
    loop {
        let piece = match stream.read(&mut bytes) {
            Ok(0) => return (None, unwritten, copy.open),
            Ok(count) => &bytes[..count],
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return (Some(error), unwritten, copy.open),
        };
        first.take(piece);
        if unwritten.is_none() {
            unwritten = copy.write_all(piece).err();
        }
    }
}

/// `ending` is the fault of a command that ended otherwise than by an exit with `expected`.
fn ending(ended: ExitStatus, expected: u8) -> Option<String> {
    match (ended.code(), ended.signal()) {
        (Some(code), _) if code == i32::from(expected) => None,
        (Some(code), _) => Some(format!(
            "the command exited {code}, where it exits {expected}"
        )),
        (None, Some(signal)) => Some(format!(
            "signal {signal} ended the command, where it exits {expected}"
        )),
        (None, None) => Some(format!(
            "the command ended with no exit status, where it exits {expected}"
        )),
    }
}

/// `line` is the fault of a standard error whose first line that starts with `prefix` is not
/// the `wanted` one. The texts stand in the fault as [`Text::repr`] writes them, and a pair's
/// fault names the opening and states the form of the pair behind it ([`PAIRED`]).
fn line(found: Found, prefix: &OsStr, wanted: Wanted<'_>) -> Option<String> {
    let repr = |bytes: &[u8]| Text::from_os(OsStr::from_bytes(bytes)).repr();
    let expected = match wanted {
        Wanted::Line(line) => repr(line),
        Wanted::Pair(opening) => format!("{} {PAIRED}", repr(opening)),
    };
    let starts = if prefix.is_empty() {
        String::new()
    } else {
        format!(" that starts with {}", Text::from_os(prefix).repr())
    };
    match found {
        Found::Line => None,
        Found::Other => Some(format!(
            "the first line of its standard error{starts} is not {expected}"
        )),
        Found::None => Some(format!(
            "its standard error holds no line{starts}, where the first is {expected}"
        )),
    }
}

/// `probe` runs the command behind the leading words of `args`, the word `pair` where it stands
/// first and the three behind it, and returns its faults in one refusal: an ending other than
/// the given status, a first line other than the expected one, a failed read of the command's
/// standard error and a failed write of its copy. A command whose exit cannot be read is a
/// refusal of its own. Where the copy ends inside a line, each of the two refusals opens with a
/// line feed, so its one text puts it on a line of its own behind the copy. [`finish`] hands that
/// text to the stream as it hands every refusal: the stream may take it in more than one write,
/// and nothing here keeps another writer of the stream from standing between its bytes. The usage
/// and the refusal of a command that does not start stand ahead of any copy.
fn probe(args: &[OsString]) -> Result<String, Stop> {
    let (pair, args) = match args.split_first() {
        Some((word, rest)) if word == "pair" => (true, rest),
        _ => (false, args),
    };
    let [expected, prefix, stated, command, arguments @ ..] = args else {
        return Err(Stop::exit(2, USAGE));
    };
    let Some(expected) = status(expected) else {
        return Err(Stop::exit(2, USAGE));
    };
    let mut child = Command::new(command)
        .args(arguments)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Stop::refused(format!("the command is not started: {error}")))?;
    let stream = child.stderr.take();
    let wanted = match pair {
        true => Wanted::Pair(stated.as_bytes()),
        false => Wanted::Line(stated.as_bytes()),
    };
    let mut first = First::new(prefix.as_bytes(), wanted);
    let stderr = io::stderr();
    let (unread, unwritten, open) = match stream {
        Some(stream) => relay(stream, Unbuffered(stderr.as_fd()), &mut first),
        None => (None, None, false),
    };
    let refusal = |reason: String| match open {
        true => Stop::exit(1, &format!("\n{NAME}: {reason}")),
        false => Stop::refused(reason),
    };
    let ended = child
        .wait()
        .map_err(|error| refusal(format!("the command's exit was not read: {error}")))?;
    let faults: Vec<String> = [
        ending(ended, expected),
        line(first.end(), prefix, wanted),
        unread.map(|error| format!("the read of its standard error failed: {error}")),
        unwritten.map(|error| format!("the copy of its standard error failed: {error}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if faults.is_empty() {
        return Ok(String::new());
    }
    Err(refusal(faults.join(", and ")))
}

/// `run` ends as [`finish`] ends the probe of `args`: 0 for a command that ended as given, 1 with
/// one line that names each fault, 2 with the usage, and 120 where a line of the tool's, the usage
/// among them, cannot be written. Where SIGXFSZ cannot be caught, [`finish`] runs no probe and
/// writes a line of its own with the signal neither caught nor blocked: 2 behind that line, 120
/// where its write fails, and the signal's own end where the write passes a file size limit under
/// the signal's default action.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || probe(args))
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
