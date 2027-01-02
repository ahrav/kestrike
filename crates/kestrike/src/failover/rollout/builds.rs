//! The entry a build leaves of itself in the zone's table, and the origin of a table's list of such entries,
//! each as the `pk` and the `val` of its item.
//!
//! A start of the zone's service that may write to the table creates its entry ahead of its first write and
//! reads it back (`kestrike-reconciler`'s `builds`). This module holds the two codecs and sends nothing.
//! Neither `pk` is a key of the store client (`storage::store::Key`): that client reads and writes neither
//! item, and a caller hands the `pk` to an `Exchange` as text.
//!
//! ENTRY-KEY: an entry's `pk` is `build#<zone>#<kind>#<digest>`: the zone's number in decimal with no leading
//! zero, as the census key writes it; the kind of the program, one to 32 lowercase ASCII letters, digits and
//! hyphens; and the SHA-256 of the program's executable in 64 lowercase hexadecimal digits. Two builds whose
//! executables differ in one byte have two keys, and so have one executable in two zones and two kinds of
//! program. [`Key::read`] takes a `pk` of this form alone.
//!
//! ENTRY-VALUE: an entry's `val` is text, each line ended by a line feed: `build-entry=1`, `kind=<kind>`,
//! `zone=<zone>`, `revision=<revision>` and then one set in the form a program's word `format-set` prints
//! ([`set_text`](crate::version::set_text)), the form line, the digest line and the family rows, with nothing
//! behind the last row. The revision is the build's source revision in REVISION-FORM of [`crate::version`],
//! or `unrecorded`. [`Entry::decode`] takes these lines alone, in this order, holds the kind, the zone and
//! the set's digest to the key, and reads the set through [`entries`](super::print::entries), which knows no
//! family: an entry of a build with other families than this build's decodes. A value whose first line is
//! another one is of a form this build does not know ([`Refusal::Form`]). The value holds no time, no host
//! name and no path.
//!
//! ORIGIN: the item at [`ORIGIN`] says that its table held no record of a shard, a volume or a standby when
//! the item was made, so every build that wrote a record the table holds started behind it. Its `val` is
//! `build-origin=1` and `table-id=<TableId>`, the TableId of the table it was made in, as DynamoDB writes
//! one: 36 characters, lowercase hexadecimal digits in groups of 8, 4, 4, 4 and 12 with a hyphen between two
//! groups. A table restored from a backup holds the origin of the table the backup was taken of, under
//! another TableId than its own.

use std::fmt;

use super::print::{self, RowRefusal};
use crate::bind::canonical_number;
use crate::failover::standbys::Zone;
use crate::version;

/// The text each `pk` of this module opens with.
pub const PREFIX: &str = "build#";

/// The `pk` of a table's origin (ORIGIN). It is no key of an entry.
pub const ORIGIN: &str = "build#origin";

/// The kind the zone's reconciler service writes.
pub const RECONCILER: &str = "reconciler";

const ENTRY_FORM: &str = "build-entry=1";
const ORIGIN_FORM: &str = "build-origin=1";
const KIND_MAX: usize = 32;
/// The lines of an entry's value ahead of its set.
const HEAD_LINES: usize = 4;

fn is_kind(kind: &str) -> bool {
    let word = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    (1..=KIND_MAX).contains(&kind.len()) && kind.bytes().all(word)
}

/// Whether `text` has the form of a TableId (ORIGIN).
pub fn is_table_id(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// What an entry's `pk` names (ENTRY-KEY).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    zone: Zone,
    kind: String,
    digest: [u8; 32],
}

impl Key {
    /// The key of the program of `kind` whose executable has `digest`, in `zone`; `None` for a kind outside
    /// ENTRY-KEY.
    pub fn new(zone: Zone, kind: &str, digest: [u8; 32]) -> Option<Self> {
        is_kind(kind).then(|| Self {
            zone,
            kind: kind.to_owned(),
            digest,
        })
    }

    /// The key `pk` spells, `None` for a text of another form, [`ORIGIN`] among them.
    pub fn read(pk: &str) -> Option<Self> {
        let mut parts = pk.strip_prefix(PREFIX)?.split('#');
        let zone = Zone(canonical_number(parts.next()?.as_bytes())?);
        let kind = parts.next()?;
        let digest = version::digest(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Self::new(zone, kind, digest)
    }

    pub fn zone(&self) -> Zone {
        self.zone
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

impl fmt::Display for Key {
    /// The item's `pk`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{PREFIX}{}#{}#", self.zone.0, self.kind)?;
        self.digest
            .iter()
            .try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Why a `pk` with its `val` is no entry, or a `val` no origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The `pk` is no key of an entry.
    Key,
    /// The value's first line is not the one this build writes: the value is of another form, or no text.
    Form,
    /// The line of this number, counted from 1, is not the line of its place, or the value ends ahead of it
    /// or without its line feed.
    Line(usize),
    /// The set behind the head is no set as [`entries`](print::entries) reads one; the refusal names its line
    /// of the value.
    Set(RowRefusal),
    /// The value holds this many sets where an entry holds one.
    Sets(usize),
    /// The value names another kind, zone or digest than its key.
    Names,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key => write!(
                f,
                "the key is no {PREFIX}<zone>#<kind>#<64 lowercase hexadecimal digits>"
            ),
            Self::Form => write!(
                f,
                "the value is of a form this build does not know: its first line is neither {ENTRY_FORM} \
                 nor {ORIGIN_FORM} in its place"
            ),
            Self::Line(number) => write!(f, "line {number} is not the line of its place"),
            Self::Set(refusal) => write!(f, "the set is no set of one build: {refusal}"),
            Self::Sets(count) => write!(f, "the value holds {count} sets where an entry holds one"),
            Self::Names => f.write_str("the value names another kind, zone or digest than its key"),
        }
    }
}

/// One build's entry: its key, the source revision it recorded and the set it declares (ENTRY-VALUE).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    key: Key,
    revision: Option<String>,
    set: String,
}

impl Entry {
    /// The entry of this build under `key`: the set this build declares, as
    /// [`set_text`](version::set_text) writes it under the key's digest, and `revision` as
    /// [`version::revision`] returns it for the program.
    pub fn declared(key: Key, revision: Option<&'static str>) -> Self {
        let set = version::set_text(&key.digest);
        Self {
            key,
            revision: revision.map(str::to_owned),
            set,
        }
    }

    pub fn key(&self) -> &Key {
        &self.key
    }

    /// The recorded source revision, `None` where the value reads `unrecorded`.
    pub fn revision(&self) -> Option<&str> {
        self.revision.as_deref()
    }

    /// The entry's set as the value holds it: the form line, the digest line and the rows, each ended by a
    /// line feed, a text [`entries`](print::entries) reads as one entry.
    pub fn set(&self) -> &str {
        &self.set
    }

    /// The item's `val`.
    pub fn encode(&self) -> Vec<u8> {
        let revision = self.revision.as_deref().unwrap_or(version::UNRECORDED);
        let (kind, zone) = (&self.key.kind, self.key.zone.0);
        format!(
            "{ENTRY_FORM}\nkind={kind}\nzone={zone}\nrevision={revision}\n{}",
            self.set
        )
        .into_bytes()
    }

    /// The entry that the item `pk` holds as `value`. An accepted value is the one [`Entry::encode`] writes
    /// for the entry returned.
    ///
    /// # Errors
    ///
    /// The first check that fails, in the order key, first line, each further line of the head, the set's
    /// last line feed, the set's lines, the count of sets, and the names.
    pub fn decode(pk: &str, value: &[u8]) -> Result<Self, Refusal> {
        let key = Key::read(pk).ok_or(Refusal::Key)?;
        let text = std::str::from_utf8(value).map_err(|_| Refusal::Form)?;
        let mut rest = text;
        let mut line = |number: usize| {
            let (line, behind) = rest.split_once('\n').ok_or(Refusal::Line(number))?;
            rest = behind;
            Ok(line)
        };
        if line(1).map_err(|_| Refusal::Form)? != ENTRY_FORM {
            return Err(Refusal::Form);
        }
        let kind = line(2)?.strip_prefix("kind=").filter(|kind| is_kind(kind));
        let kind = kind.ok_or(Refusal::Line(2))?;
        let zone = line(3)?.strip_prefix("zone=");
        let zone = zone.and_then(|zone| canonical_number::<u16>(zone.as_bytes()));
        let zone = Zone(zone.ok_or(Refusal::Line(3))?);
        let revision = match line(4)?.strip_prefix("revision=") {
            Some(version::UNRECORDED) => None,
            Some(revision) if version::is_revision(revision) => Some(revision.to_owned()),
            _ => return Err(Refusal::Line(4)),
        };
        let set = rest;
        if !set.ends_with('\n') {
            return Err(Refusal::Line(HEAD_LINES + set.split('\n').count()));
        }
        let sets = print::entries(set).map_err(|refusal| Refusal::Set(placed(refusal)))?;
        let [stated] = sets.as_slice() else {
            return Err(Refusal::Sets(sets.len()));
        };
        if kind != key.kind || zone != key.zone || stated.digest != key.digest {
            return Err(Refusal::Names);
        }
        Ok(Self {
            key,
            revision,
            set: set.to_owned(),
        })
    }
}

/// `refusal` of a set's line as the refusal of that line of the entry's value.
fn placed(refusal: RowRefusal) -> RowRefusal {
    match refusal {
        RowRefusal::Line(number) => RowRefusal::Line(number + HEAD_LINES),
        RowRefusal::Range(number) => RowRefusal::Range(number + HEAD_LINES),
        RowRefusal::Repeated(number) => RowRefusal::Repeated(number + HEAD_LINES),
    }
}

/// A table's origin: the TableId of the table it was made in (ORIGIN).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin(String);

impl Origin {
    /// The origin of the table with `table_id`, `None` for a text that has not the form of one.
    pub fn new(table_id: &str) -> Option<Self> {
        is_table_id(table_id).then(|| Self(table_id.to_owned()))
    }

    pub fn table_id(&self) -> &str {
        &self.0
    }

    /// The item's `val`.
    pub fn encode(&self) -> Vec<u8> {
        format!("{ORIGIN_FORM}\ntable-id={}\n", self.0).into_bytes()
    }

    /// The origin that the item at [`ORIGIN`] holds as `value`.
    ///
    /// # Errors
    ///
    /// [`Refusal::Form`] for another first line or a value that is no text, and [`Refusal::Line`] with 2 for
    /// a second line that states no TableId and with 3 for a byte behind it.
    pub fn decode(value: &[u8]) -> Result<Self, Refusal> {
        let text = std::str::from_utf8(value).map_err(|_| Refusal::Form)?;
        let rest = text.strip_prefix(ORIGIN_FORM).ok_or(Refusal::Form)?;
        let rest = rest.strip_prefix('\n').ok_or(Refusal::Form)?;
        let (stated, behind) = rest.split_once('\n').ok_or(Refusal::Line(2))?;
        let origin = stated.strip_prefix("table-id=").and_then(Self::new);
        let origin = origin.ok_or(Refusal::Line(2))?;
        match behind {
            "" => Ok(origin),
            _ => Err(Refusal::Line(3)),
        }
    }
}
