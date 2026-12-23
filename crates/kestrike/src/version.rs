//! For `--version` and `-V`, a binary that calls [`answer`] prints its name, the source revision its build
//! recorded and one line for each format it reads or writes. `kestrike-bind`, `kestrike-soak`,
//! `kestrike-inspect`, `kestrike-client`, `kestrike-record` and `kestrike-reconciler` call it.
//! `kestrike-owner` answers both options with its refusal.
//!
//! REVISION-FORM: a recorded revision is a commit's full name, 40 or 64 lowercase hexadecimal digits, with
//! `-dirty` behind it where the built tree's tracked files differ from that commit. [`revision`] reads an
//! absent value and the empty one as an unrecorded revision. A build that gives any other value fails to
//! compile, because each of the six evaluates [`revision`] in a constant.
//!
//! Each of the six reads [`VARIABLE`] through `option_env!` in its own source, so a build with another value
//! compiles those sources again and reuses this library.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::fd::AsFd as _;

use crate::failover::rollout::{Family, FormatSet};
use crate::storage::device::connect::file_size_signal_blocked;

/// The variable a build command sets to the source revision.
pub const VARIABLE: &str = "KESTRIKE_SOURCE_REVISION";

pub const UNRECORDED: &str = "unrecorded";

const DIRTY: &[u8] = b"-dirty";

pub const fn is_revision(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = match bytes.len() {
        40 | 64 => bytes.len(),
        46 | 70 => bytes.len() - DIRTY.len(),
        _ => return false,
    };
    let mut at = 0;
    while at < bytes.len() {
        let admitted = if at < digits {
            matches!(bytes[at], b'0'..=b'9' | b'a'..=b'f')
        } else {
            bytes[at] == DIRTY[at - digits]
        };
        if !admitted {
            return false;
        }
        at += 1;
    }
    true
}

/// [`revision`] returns `None` for an absent or empty value.
///
/// # Panics
///
/// [`revision`] panics for a nonempty string outside REVISION-FORM. During constant evaluation, the panic
/// causes a compile error:
///
/// ```compile_fail,E0080
/// const REVISION: Option<&str> = kestrike::version::revision(Some("v1.2.3"));
/// assert!(REVISION.is_some());
/// ```
pub const fn revision(value: Option<&'static str>) -> Option<&'static str> {
    match value {
        Some(text) if !text.is_empty() => {
            assert!(
                is_revision(text),
                "KESTRIKE_SOURCE_REVISION takes the empty value or 40 or 64 lowercase hexadecimal digits with an optional -dirty behind them"
            );
            Some(text)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Reads,
    Writes,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// A family of the declared set, printed under its name with this build's versions.
    Family(Family, Access),
    /// A format the binary names itself, with its one version.
    Own(&'static str, u32, Access),
}

fn versions((low, high): (u32, u32)) -> String {
    if low == high {
        low.to_string()
    } else {
        format!("{low}-{high}")
    }
}

impl Format {
    pub fn line(&self) -> String {
        let (name, reads, writes, access) = match *self {
            Self::Family(family, access) => {
                let declared = FormatSet::current().versions(family);
                (
                    format!("{family:?}"),
                    declared.reads,
                    declared.writes,
                    access,
                )
            }
            Self::Own(name, version, access) => {
                let one = (version, version);
                (name.to_owned(), one, one, access)
            }
        };
        let mut line = format!("format {name}");
        if access != Access::Writes {
            let _ = write!(line, " reads {}", versions(reads));
        }
        if access != Access::Reads {
            let _ = write!(line, " writes {}", versions(writes));
        }
        line
    }
}

pub fn asked<W: AsRef<OsStr>>(words: &[W]) -> bool {
    words.iter().any(|word| {
        let word = word.as_ref();
        word == "--version" || word == "-V"
    })
}

pub fn text(name: &str, revision: Option<&str>, formats: &[Format]) -> String {
    let mut text = format!("{name} {}\n", revision.unwrap_or(UNRECORDED));
    for format in formats {
        text.push_str(&format.line());
        text.push('\n');
    }
    text
}

pub fn answer(name: &str, revision: Option<&str>, formats: &[Format]) -> u8 {
    let complain = |cause: std::fmt::Arguments<'_>| {
        let _ = writeln!(std::io::stderr().lock(), "{name}: {cause}");
        1
    };
    if !file_size_signal_blocked() {
        return 1;
    }
    let written = (std::io::stdout().as_fd().try_clone_to_owned())
        .map(std::fs::File::from)
        .and_then(|mut out| out.write_all(text(name, revision, formats).as_bytes()));
    match (written, revision) {
        (Err(error), _) => complain(format_args!("the version text: {error}")),
        (Ok(()), None) => complain(format_args!(
            "this build recorded no source revision: its build command gave no {VARIABLE}"
        )),
        (Ok(()), Some(_)) => 0,
    }
}
