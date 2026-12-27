//! What a takeover's cycle shares between its commands and its disk: the word of its form, the record that holds
//! each start to one form, the named extents and the blocks written there.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::super::super::cell::commands::Var;
use super::super::super::cell::exercise::{last_start, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::owner::{FORM, Shape};
use super::super::super::cell::state;
use super::super::instants::{earlier, line, recorded};
use crate::storage::IO_UNIT;

/// The short name of the variable that arms the exercise.
pub(crate) const TAKEOVER: &str = "TAKEOVER";
/// The kind of the record that a start's owner lodges with its form: `cell-takeover.<ordinal>`.
const KIND: &str = "takeover";

/// How the successor of a cycle takes the volume. A record holds a form as its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Form {
    /// The former's own host starts again and preempts its own registration.
    #[serde(rename = "self")]
    Own,
    /// The second host of the pair preempts the former.
    #[serde(rename = "foreign")]
    Foreign,
    /// As `Foreign`, and the former writes behind the loss of its registration.
    #[serde(rename = "refused")]
    Refused,
}

impl Form {
    const ALL: [Self; 3] = [Self::Own, Self::Foreign, Self::Refused];

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Own => "self",
            Self::Foreign => "foreign",
            Self::Refused => "refused",
        }
    }

    /// `read` takes the form that `var` names. An unset and an empty variable arm nothing.
    ///
    /// # Errors
    ///
    /// The variable with its value and the three words, for any other value.
    pub(crate) fn read(var: Var<'_>) -> Result<Option<Self>, String> {
        let Some(word) = Reader(var).set(TAKEOVER)?.filter(|word| !word.is_empty()) else {
            return Ok(None);
        };
        let form = Self::ALL.into_iter().find(|form| form.word() == word);
        let words = Self::ALL.map(Self::word).join(", ");
        form.map(Some)
            .ok_or_else(|| Reader::refused(TAKEOVER, &word, &format!("one of {words}")))
    }
}

/// The record of the form a start was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Given {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    takeover: Form,
}

/// `lodged` leaves the record of `given` for the start `ordinal`, and none for a start that was given no form. An
/// entry that stands at the record's name stays, and counts as written where it reads as this start's record.
///
/// # Errors
///
/// The record's name with the kind of the write's failure, or for an entry that is another record.
pub(crate) fn lodged(base: &Base, ordinal: u64, given: Option<Form>) -> Result<(), String> {
    let Some(takeover) = given else {
        return Ok(());
    };
    let record = Given {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        takeover,
    };
    let name = record_name(KIND, ordinal);
    match state::lodged_first(&base.state, &name, line(&record).as_bytes()) {
        Ok(()) => Ok(()),
        Err(error) if state::replaced(&error) => {
            match recorded::<Given>(&base.state, KIND, ordinal, base) {
                Ok(Some(standing)) if standing == record => Ok(()),
                _ => Err(format!("{name} holds another record than this start's")),
            }
        }
        Err(error) => Err(format!("{name}: {:?}", error.kind())),
    }
}

/// `same` holds the start `ordinal` to the form of the start it stands behind ([`earlier`]): the word its record
/// states, or none where that start left no record. The first accepted start of a cycle stands behind none.
///
/// # Errors
///
/// [`earlier`]'s error, the refusal of the earlier start's record, and the variable with both forms where they
/// differ.
pub(crate) fn same(base: &Base, ordinal: u64, given: Option<Form>) -> Result<(), String> {
    let Some((before, _)) = earlier(&base.state, base, ordinal)? else {
        return Ok(());
    };
    let armed = recorded::<Given>(&base.state, KIND, before, base)?.map(|given| given.takeover);
    if armed == given {
        return Ok(());
    }
    let worded = |form: Option<Form>| form.map_or("no form", Form::word);
    Err(format!(
        "{}: start {before} of the cycle was given {}, and a start behind it takes the same: it is given {}",
        Reader::name(TAKEOVER),
        worded(armed),
        worded(given)
    ))
}

/// `next` is [`same`] for the start that `base`'s directory numbers next.
pub(crate) fn next(base: &Base, given: Option<Form>) -> Result<(), String> {
    let last = last_start(&base.state);
    let last = last.map_err(|error| format!("the start history: {:?}", error.kind()))?;
    same(base, last.saturating_add(1), given)
}

/// The count of the named extents, each one [`UNIT`] long.
pub(crate) const EXTENTS: usize = 4;
pub(super) const UNIT: usize = IO_UNIT;
const NAMED_BYTES: u64 = (EXTENTS * UNIT) as u64;

/// The first bytes of the named extents: the [`EXTENTS`] units directly below the owner's byte bound `bound`.
pub(super) fn extents(bound: u64) -> [u64; EXTENTS] {
    let first = bound.saturating_sub(NAMED_BYTES);
    std::array::from_fn(|at| first + (at * UNIT) as u64)
}

/// `shortened` is the shape a start of the form `given` runs over: `shape` with the named extents cut off its
/// end, or `shape` itself for a start that was given no form.
///
/// # Errors
///
/// Where the named extents leave the shape no byte.
pub(crate) fn shortened(shape: Shape, given: Option<Form>) -> Result<Shape, String> {
    if given.is_none() {
        return Ok(shape);
    }
    let bytes = shape
        .bytes
        .checked_sub(NAMED_BYTES)
        .filter(|&bytes| bytes > 0);
    let bytes = bytes.ok_or("the takeover: the named extents fill the owner's bytes")?;
    Ok(Shape { bytes, ..shape })
}

/// What a block written to a named extent is for: a write of the stream, or the bytes the successor verifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Tag {
    Pending,
    Verified,
}

impl Tag {
    const ALL: [Self; 2] = [Self::Pending, Self::Verified];

    fn bytes(self) -> [u8; 8] {
        match self {
            Self::Pending => *b"pending\0",
            Self::Verified => *b"verified",
        }
    }
}

/// A block repeats one word of this many bytes: its tag, its session, its extent's index and its sequence
/// number, eight bytes each and each number little-endian.
const WORD: usize = 32;

/// The content of one named extent. `sequence` numbers the disk's writes of a tenure from 1, so two blocks of
/// one tenure are never equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Block {
    pub(super) tag: Tag,
    pub(super) session: u64,
    pub(super) extent: u64,
    pub(super) sequence: u64,
}

impl Block {
    fn word(&self) -> [u8; WORD] {
        let mut word = [0; WORD];
        word[..8].copy_from_slice(&self.tag.bytes());
        word[8..16].copy_from_slice(&self.session.to_le_bytes());
        word[16..24].copy_from_slice(&self.extent.to_le_bytes());
        word[24..].copy_from_slice(&self.sequence.to_le_bytes());
        word
    }

    fn of(word: &[u8]) -> Option<Self> {
        let number = |at: usize| Some(u64::from_le_bytes(word.get(at..at + 8)?.try_into().ok()?));
        let tag = Tag::ALL
            .into_iter()
            .find(|tag| word.get(..8) == Some(&tag.bytes()[..]))?;
        Some(Self {
            tag,
            session: number(8)?,
            extent: number(16)?,
            sequence: number(24)?,
        })
    }

    pub(super) fn fill(&self, unit: &mut [u8]) {
        let word = self.word();
        for (at, byte) in unit.iter_mut().enumerate() {
            *byte = word[at % WORD];
        }
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        let mut unit = vec![0; UNIT];
        self.fill(&mut unit);
        unit
    }

    /// `differs` is the first byte at which `unit` is not this block, or `None` where every byte is equal.
    pub(super) fn differs(&self, unit: &[u8]) -> Option<Differs> {
        let word = self.word();
        let other = |at: &usize| unit.get(*at) != Some(&word[at % WORD]);
        let offset = (0..UNIT).find(other)?;
        let start = offset - offset % WORD;
        let carried = unit.get(start..start + WORD).and_then(Self::of);
        Some(Differs {
            offset: offset as u64,
            tag: carried.map(|block| block.tag),
            sequence: carried.map(|block| block.sequence),
        })
    }
}

/// Where a named extent differs from its verified block: the first differing byte, and the tag and the sequence
/// number of the word that holds it, each null where that word carries no tag of [`Tag`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Differs {
    pub(super) offset: u64,
    pub(super) tag: Option<Tag>,
    pub(super) sequence: Option<u64>,
}
