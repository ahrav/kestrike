//! What a takeover's cycle shares between its commands and its owner: the word of its form, the record that holds
//! each start to one form, and the shape of an armed start.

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
    held("a start behind it", (before, armed), given)
}

/// `matched` holds the word of a check to the form of the cycle's last start, so no check judges an armed cycle by
/// the standing rules alone.
///
/// # Errors
///
/// As [`same`].
pub(crate) fn matched(base: &Base, given: Option<Form>) -> Result<(), String> {
    let last = last(base)?;
    let armed = recorded::<Given>(&base.state, KIND, last, base)?.map(|given| given.takeover);
    held("its check", (last, armed), given)
}

fn last(base: &Base) -> Result<u64, String> {
    last_start(&base.state).map_err(|error| format!("the start history: {:?}", error.kind()))
}

fn held(by: &str, (start, armed): (u64, Option<Form>), given: Option<Form>) -> Result<(), String> {
    if armed == given {
        return Ok(());
    }
    let worded = |form: Option<Form>| form.map_or("no form", Form::word);
    Err(format!(
        "{}: start {start} of the cycle was given {}, and {by} takes the same: it is given {}",
        Reader::name(TAKEOVER),
        worded(armed),
        worded(given)
    ))
}

/// `next` is [`same`] for the start that `base`'s directory numbers next.
pub(crate) fn next(base: &Base, given: Option<Form>) -> Result<(), String> {
    same(base, last(base)?.saturating_add(1), given)
}

/// The count of the named extents, the units directly below the owner's byte bound. Each is one [`UNIT`] long.
pub(crate) const EXTENTS: usize = 4;
pub(super) const UNIT: usize = IO_UNIT;
pub(super) const NAMED_BYTES: u64 = (EXTENTS * UNIT) as u64;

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
