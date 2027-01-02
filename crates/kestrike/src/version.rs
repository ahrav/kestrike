//! For `--version` and `-V`, a binary that calls [`answer`] writes its name, the source revision its build
//! recorded and one line for each format it declares, the [`Format`]s it hands the call, to standard output,
//! where the process reached the call and that write succeeds. [`answer`] holds the ends of a write that
//! fails, each at status 1. `kestrike-bind`,
//! `kestrike-soak`, `kestrike-inspect`, `kestrike-client`, `kestrike-record`, `kestrike-reconciler` and
//! `kestrike-end-to-end`, the end-to-end benchmark's program, call [`answer`]. A build of `kestrike-owner`
//! under the lab cfg calls it as well, with no format, where one of the two options is its one word; a
//! default build of `kestrike-owner` answers both options with its refusal.
//!
//! REVISION-FORM: a recorded revision is a commit's full name, 40 or 64 lowercase hexadecimal digits, with
//! `-dirty` behind it where the built tree's tracked files differ from that commit. [`revision`] reads an
//! absent value and the empty one as an unrecorded revision. A build that gives any other value fails to
//! compile, because each of the eight programs that call [`answer`], the lab build of `kestrike-owner`
//! among them, evaluates [`revision`] in a constant.
//!
//! Each of the eight reads [`VARIABLE`] through `option_env!` in its own source, so a build with another
//! value compiles those sources again and reuses this library.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::fd::AsFd as _;

use crate::bind::{Host, canonical_number};
use crate::failover::rollout::{Family, FormatRefusal, FormatSet, Versions};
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
    /// A format the binary names itself, with the versions it reads and writes.
    Own(&'static str, Versions, Access),
}

impl Format {
    pub fn line(&self) -> String {
        let (name, versions, access) = match *self {
            Self::Family(family, access) => {
                let declared = FormatSet::current().versions(family);
                (format!("{family:?}"), declared, access)
            }
            Self::Own(name, versions, access) => (name.to_owned(), versions, access),
        };
        let Versions { reads, writes } = versions;
        match access {
            Access::Both => family_row(&name, versions),
            Access::Reads => format!("family={name} reads={}-{}", reads.0, reads.1),
            Access::Writes => format!("family={name} writes={}-{}", writes.0, writes.1),
        }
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

pub const SET_FORM: u32 = 1;

pub const SET_BYTES: u64 = 64 * 1024;

pub(crate) const DIGEST: &str = "executable-sha256=";

/// The first line of a set of form [`SET_FORM`], with no line feed.
pub(crate) fn form_line() -> String {
    format!("format-set={SET_FORM}")
}

/// The family row of `family` with `versions`, with no line feed: `family=<name> reads=<low>-<high>
/// writes=<low>-<high>`, the row of a printed set and of a file of sets. The name is written as given and
/// not checked.
pub fn family_row(family: &str, versions: Versions) -> String {
    let Versions { reads, writes } = versions;
    format!(
        "family={family} reads={}-{} writes={}-{}",
        reads.0, reads.1, writes.0, writes.1
    )
}

pub fn set_text(digest: &[u8; 32]) -> String {
    let mut text = format!("{}\n{DIGEST}", form_line());
    for byte in digest {
        let _ = write!(text, "{byte:02x}");
    }
    text.push('\n');
    for family in Family::ALL {
        text.push_str(&Format::Family(family, Access::Both).line());
        text.push('\n');
    }
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Declared {
    pub digest: [u8; 32],
    pub set: FormatSet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetRefusal {
    Cut,
    Form(String),
    Digest,
    Line(usize),
    Unknown(String),
    Twice(Family),
    Missing(Family),
    Rows(FormatRefusal),
}

impl std::fmt::Display for SetRefusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cut => write!(out, "the text does not end in a line feed"),
            Self::Form(line) => write!(
                out,
                "the first line is {line:?}, where a set of form {SET_FORM} opens with format-set={SET_FORM}"
            ),
            Self::Digest => write!(
                out,
                "the second line is no {DIGEST} with 64 lowercase hexadecimal digits"
            ),
            Self::Line(number) => write!(
                out,
                "line {number} is no family=<name> reads=<low>-<high> writes=<low>-<high>"
            ),
            Self::Unknown(name) => write!(out, "the family {name:?} is none of this build's"),
            Self::Twice(family) => write!(out, "the family {family:?} stands twice"),
            Self::Missing(family) => write!(out, "the family {family:?} is missing"),
            // `FormatSet::new` refuses a set's rows by `Range` alone; the other two refusals are `compatible`'s.
            Self::Rows(FormatRefusal::Range(family)) => write!(
                out,
                "the family {family:?} is no row of a set: a row's ranges run low to high, and its reads hold every \
                 version it writes"
            ),
            Self::Rows(refusal) => write!(out, "the rows are no format set: {refusal:?}"),
        }
    }
}

fn range(text: &str) -> Option<(u32, u32)> {
    let (low, high) = text.split_once('-')?;
    let bound = |text: &str| canonical_number(text.as_bytes());
    Some((bound(low)?, bound(high)?))
}

pub(crate) fn row(line: &str) -> Option<(&str, Versions)> {
    let (name, ranges) = line.strip_prefix("family=")?.split_once(" reads=")?;
    let (reads, writes) = ranges.split_once(" writes=")?;
    let versions = Versions {
        reads: range(reads)?,
        writes: range(writes)?,
    };
    Some((name, versions))
}

pub(crate) fn digest(text: &str) -> Option<[u8; 32]> {
    let mut digest = [0; 32];
    if text.len() != 2 * digest.len() {
        return None;
    }
    let nibble = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    for (byte, [high, low]) in digest.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *byte = nibble(*high)? << 4 | nibble(*low)?;
    }
    Some(digest)
}

impl Declared {
    pub fn text(source: impl std::io::Read) -> std::io::Result<Option<String>> {
        Host::fitting(source, SET_BYTES)
    }

    pub fn read(text: &str) -> Result<Self, SetRefusal> {
        let lines = text.strip_suffix('\n').ok_or(SetRefusal::Cut)?.split('\n');
        let mut lines = (1usize..).zip(lines);
        let form = lines.next().map_or("", |(_, line)| line);
        if form != form_line() {
            return Err(SetRefusal::Form(form.to_owned()));
        }
        let digest = (lines.next())
            .and_then(|(_, line)| digest(line.strip_prefix(DIGEST)?))
            .ok_or(SetRefusal::Digest)?;
        let mut named = [None; Family::COUNT];
        for (number, line) in lines {
            let (name, versions) = row(line).ok_or(SetRefusal::Line(number))?;
            let family = (Family::ALL.into_iter())
                .find(|family| format!("{family:?}") == name)
                .ok_or_else(|| SetRefusal::Unknown(name.to_owned()))?;
            if named[family.position()].replace(versions).is_some() {
                return Err(SetRefusal::Twice(family));
            }
        }
        let mut rows = [Versions::one(0); Family::COUNT];
        for family in Family::ALL {
            rows[family.position()] =
                named[family.position()].ok_or(SetRefusal::Missing(family))?;
        }
        let set = FormatSet::new(rows).map_err(SetRefusal::Rows)?;
        Ok(Self { digest, set })
    }
}
