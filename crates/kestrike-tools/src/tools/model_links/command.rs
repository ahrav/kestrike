//! The tool's entry: the command word `check` and its option `--root`.

use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};

use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Word, any};
use crate::links::{Outcome, check};
use crate::paths::{resolve, walks_whole};
use crate::process::{INTERRUPT, Interrupted, install_handlers};
use crate::stream::{SLICE, catch_file_size_signal, emit, writable};
use crate::tla_check::{REFUSED_PAUSE, second_open};

const USAGE: &str = "usage: model-links [-h] {check} ...";
const CHECK_USAGE: &str = "usage: model-links check [-h] [--root ROOT]";
const PREFIX: &str = "model-links: ";
const PASS: &str =
    "model-links: verification/models/links.json maps every action of its enrolled models\n";

/// `written` returns this status where a write or a flush fails while no signal is recorded.
const UNWRITTEN: u8 = 120;

const HELP: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const CHECK: [Opt; 2] = [
    HELP,
    Opt {
        names: &["--root"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
];

/// `run` reads the command word and `--root` from `args`, then checks the root `--root` names, or `top`
/// where it names none. A refusal of the arguments returns the reader's code.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        return written(
            io::stderr().as_fd(),
            [format!("{PREFIX}SIGXFSZ cannot be caught: {error}\n")],
            2,
        );
    }
    let help = format!(
        "{USAGE}\n\n{}\npositional arguments:\n  {{check}}\n    check     check the registry against \
         the models, the runner and the code\n\noptional arguments:\n  -h, --help  show this help \
         message and exit\n",
        include_str!("help.md")
    );
    let check_help = format!(
        "{CHECK_USAGE}\n\noptional arguments:\n  -h, --help   show this help message and exit\n  \
         --root ROOT\n"
    );
    let words = [Word {
        word: "check",
        reader: Reader::new(
            "model-links check",
            CHECK_USAGE,
            &check_help,
            Prefixes::Select,
            &CHECK,
        ),
    }];
    let commands = Commands::new(super::NAME, USAGE, &help, &words);
    match commands.parse(args) {
        Parsed::Help(text) => written(io::stdout().as_fd(), [text], 0),
        Parsed::Refused { code, text } => written(io::stderr().as_fd(), [text], code),
        Parsed::Run((_, values)) => {
            let root = values
                .get("--root")
                .map_or_else(|| top.to_owned(), PathBuf::from);
            checked(&root)
        }
    }
}

/// `checked` installs the handlers ahead of the check, whose probe reads [`INTERRUPT`]. A signal recorded
/// by the time `check` returns gives its status in place of the outcome's lines. `checked` refuses a root
/// whose walk stops at a looping link.
fn checked(root: &Path) -> u8 {
    if let Err(error) = install_handlers() {
        return refused(&format!("the signal handlers cannot be installed: {error}"));
    }
    let walk = walks_whole(root.as_os_str().as_encoded_bytes());
    let named = crate::text::Text::from_os(root.as_os_str());
    let root = match resolve(root).and_then(|root| Ok((root, walk?))) {
        Ok((root, true)) => root,
        Ok((_, false)) => {
            return refused(&format!(
                "the walk of the root {named} stops at a looping link"
            ));
        }
        Err(error) => return refused(&format!("the root cannot be resolved: {error}")),
    };
    let outcome = check(&root, &crate::tla_check::cases(), &mut || {
        INTERRUPT.recorded().is_some()
    });
    let lines = match (INTERRUPT.recorded(), outcome) {
        (Some(signal), _) => return signalled(signal),
        (None, Outcome::Refused(lines)) if lines.is_empty() => {
            return written(io::stdout().as_fd(), [PASS.to_owned()], 0);
        }
        (None, Outcome::Refused(lines)) => lines,
        (None, Outcome::Ended(line)) => vec![line],
        (None, Outcome::Stopped) => return refused("the check stopped with no signal recorded"),
    };
    let lines = lines.iter().map(framed);
    written(io::stderr().as_fd(), lines, 2)
}

fn refused(line: &str) -> u8 {
    written(io::stderr().as_fd(), [framed(&line)], 2)
}

/// A registry name or a path in `line` can hold a carriage return, a line feed or another code
/// point that [`crate::text::escaped`] counts as nonprintable, such as an escape character.
/// `framed` writes each as that function does, a carriage return as `\r`, a line feed as `\n`
/// and an escape character as `\x1b`, so the stream holds one line for each refusal and each
/// ending and no control character of a name. A backslash stays as it stands: the line is no
/// reversible spelling of a name.
fn framed(line: &impl std::fmt::Display) -> String {
    let line = crate::text::escaped(&line.to_string());
    format!("{PREFIX}{line}\n")
}

/// `written` writes `lines` in order to `stream`, so a descriptor opened read-only fails
/// the write, and returns `code`. Each slice of at most [`SLICE`] bytes waits in [`writable`] until the
/// stream becomes writable, and `emit` then writes it. A pipe is written through a [`second_open`] of it
/// that does not block and takes a slice whole or not at all: where another writer fills it between the
/// two, the slice waits again behind a pause. Where no second open is made, that write can wait until the
/// stream's reader takes data, and a signal recorded during it is read at the next look at the record. A
/// signal observed during the wait or behind a full pipe, after a line
/// or at the final check returns its status; a write that fails returns that status or [`UNWRITTEN`].
fn written(stream: BorrowedFd<'_>, lines: impl IntoIterator<Item = String>, code: u8) -> u8 {
    let second = second_open(stream);
    let stream = second.as_ref().map_or(stream, AsFd::as_fd);
    for line in lines {
        let mut rest = line.as_str();
        while !rest.is_empty() {
            if let Err(Interrupted(signal)) = writable(stream, || INTERRUPT.check()) {
                return signalled(signal);
            }
            let mut end = rest.len().min(SLICE);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            let (slice, after) = rest.split_at(end);
            match emit(stream, slice) {
                Ok(()) => rest = after,
                Err(error) if second.is_some() && error.kind() == io::ErrorKind::WouldBlock => {
                    if let Some(signal) = INTERRUPT.recorded() {
                        return signalled(signal);
                    }
                    std::thread::sleep(REFUSED_PAUSE);
                }
                Err(_) => return INTERRUPT.recorded().map_or(UNWRITTEN, signalled),
            }
        }
        if let Some(signal) = INTERRUPT.recorded() {
            return signalled(signal);
        }
    }
    INTERRUPT.recorded().map_or(code, signalled)
}

/// `signalled` is 128 plus `signal`, which fits a `u8` for SIGINT, SIGTERM and SIGHUP, the signals the
/// handlers record.
fn signalled(signal: i32) -> u8 {
    u8::try_from(signal.saturating_add(128)).unwrap_or(u8::MAX)
}
