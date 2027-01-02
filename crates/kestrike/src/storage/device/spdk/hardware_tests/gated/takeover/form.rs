//! What a takeover's cycle shares between its commands and its owner: the word of its form, the record that holds
//! each start to one form, and the shape of an armed start.

use serde::{Deserialize, Serialize};

use super::super::super::cell::commands::Var;
use super::super::super::cell::exercise::{DISK, entered, last_start, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::owner::{FORM, Opened, Shape};
use super::super::hold::tenures;
use super::super::instants::{lodged_once, recorded};
use super::super::reading::launched;
use crate::storage::IO_UNIT;

/// The short name of the variable that arms the exercise.
pub(crate) const TAKEOVER: &str = "TAKEOVER";
/// The kind of the record that a start's owner lodges with its form: `cell-takeover.<ordinal>`.
const KIND: &str = "takeover";

/// How the successor of a cycle takes the volume. A record holds a form as its word. A tenure runs alike under each
/// form: they differ in the successor's part and in what the former does behind the loss of its registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Form {
    /// The former's own host starts again and preempts its own registration.
    #[serde(rename = "self")]
    Own,
    /// The second host of the pair preempts the former, which tries nothing more as its tenure hands the driver back.
    #[serde(rename = "foreign")]
    Foreign,
    /// The second host preempts the former, which then writes once more to each named extent.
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

    /// Whether the successor of this form is the second host's, which takes over from a former that stays attached: no
    /// detach stands behind the mark that it starts from, so the exercise makes that mark.
    pub(crate) fn made(self) -> bool {
        matches!(self, Self::Foreign | Self::Refused)
    }

    /// Whether the start of this form that takes the volume over may have opened cold: the forms that are named here, and
    /// no other. In `self` that start is the former's own host's restart, whose open the crash exercise's rules judge. In
    /// `foreign` and `refused` it is the second host's, whose fence is asked for whichever way it opened, so that the check
    /// tells a cold open by a finding. A form that is added later is held to a warm open, ahead of the choice of the
    /// fence's road, until its own change names it here.
    pub(crate) fn cold(self) -> bool {
        matches!(self, Self::Own | Self::Foreign | Self::Refused)
    }

    /// What `successor` and the check ask of this form's taking start ([`Taker`]).
    pub(crate) fn taker(self) -> Taker {
        Taker {
            second: self.made(),
            cold: self.cold(),
        }
    }

    /// `read` takes the form that `var` names. An unset and an empty variable arm nothing.
    ///
    /// # Errors
    ///
    /// The variable with its value and the three words, for any other value in UTF-8, and [`Reader::set`]'s error for
    /// a value in another encoding.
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

/// The two answers of a form on the start that takes the volume over: whether it is the second host's (`second`,
/// [`Form::made`]), which chooses the road by which its fence is read, and whether it may have opened cold (`cold`,
/// [`Form::cold`]). `successor` and the check take them as a value, and put the question for a warm open ahead of that
/// choice ([`Taker::warm`]). A form that answers neither, as one that is added later does until it is named, is so held to
/// a warm open on either road.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Taker {
    pub(crate) second: bool,
    pub(crate) cold: bool,
}

impl Taker {
    /// `warm` refuses a cold open of the taking start `ordinal`, which opened as `open` states, for a form that may not
    /// open cold.
    ///
    /// # Errors
    ///
    /// The open record's word, for such a form and a cold open.
    pub(crate) fn warm(self, ordinal: u64, open: Opened) -> Result<(), String> {
        match (self.cold, open) {
            (false, Opened::Cold) => Err(format!(
                "the open record of start {ordinal} says {}: the start that takes the volume over in this form opens warm",
                open.word()
            )),
            _ => Ok(()),
        }
    }
}

/// The record of the form a start was given. `started` is the SHA-256 of that start's own record, since a start
/// behind a wipe that left this record draws the same ordinal again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lodged {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    started: String,
    takeover: Form,
}

/// `lodged` leaves the record of `given` for the start `ordinal`, as [`lodged_once`] writes one, and none for a start
/// that was given no form. The owner's entry calls it under the owner lock and ahead of the tenure record, so an owner
/// that loses the start to another one states no form for it.
///
/// # Errors
///
/// As [`lodged_once`]; for a start record that does not read; and for an entry that stands at the record's name where
/// the start was given no form, which stays.
pub(crate) fn lodged(base: &Base, ordinal: u64, given: Option<Form>) -> Result<(), String> {
    let Some(takeover) = given else {
        return match recorded::<Lodged>(&base.state, KIND, ordinal, base)? {
            None => Ok(()),
            Some(_) => Err(format!(
                "{} stands, and its start is given no form",
                record_name(KIND, ordinal)
            )),
        };
    };
    let started = launched(&base.state, ordinal)
        .ok_or_else(|| format!("{} does not read", record_name("start", ordinal)))?;
    let record = Lodged {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        started,
        takeover,
    };
    lodged_once(&base.state, KIND, (base, ordinal), &record)
}

/// `stated` is the form that the record of the start `ordinal` states, or `None` where no entry stands at its name:
/// a start that was given no form leaves none, and a lost record reads alike.
///
/// # Errors
///
/// [`recorded`]'s refusal, and a record of another start than the one whose start record stands at `ordinal`.
fn stated(base: &Base, ordinal: u64) -> Result<Option<Form>, String> {
    let Some(record) = recorded::<Lodged>(&base.state, KIND, ordinal, base)? else {
        return Ok(None);
    };
    if launched(&base.state, ordinal).as_deref() == Some(record.started.as_str()) {
        return Ok(Some(record.takeover));
    }
    Err(format!(
        "{} states another start record than the one that stands at its ordinal",
        record_name(KIND, ordinal)
    ))
}

/// `same` holds the start `ordinal` to the form of each start below it whose owner entered a tenure ([`tenures`]),
/// whatever became of that start's open, and to a record that stands for `ordinal` itself.
///
/// It reads what the directory holds: where the form record of an armed start is lost, and with it each other record
/// that shows the form, that start reads as one of no form.
///
/// # Errors
///
/// The failure of the owner records' listing, the refusal of an earlier start's tenure or form record, a record of the
/// recording disk beside no form record, and the variable with both forms where they differ.
pub(crate) fn same(base: &Base, ordinal: u64, given: Option<Form>) -> Result<(), String> {
    for before in tenures(&base.state, ordinal)? {
        entered(&base.state, before, base)?;
        held("a start behind it", base, before, given)?;
    }
    match stated(base, ordinal)? {
        Some(own) if Some(own) != given => Err(format!(
            "{}: {} states {}, and its start is given {}",
            Reader::name(TAKEOVER),
            record_name(KIND, ordinal),
            own.word(),
            worded(given)
        )),
        _ => Ok(()),
    }
}

fn worded(form: Option<Form>) -> &'static str {
    form.map_or("no form", Form::word)
}

fn held(by: &str, base: &Base, start: u64, given: Option<Form>) -> Result<(), String> {
    let armed = stated(base, start)?;
    if armed.is_none() {
        undisked(base, start)?;
    }
    if armed == given {
        return Ok(());
    }
    Err(format!(
        "{}: start {start} of the cycle was given {}, and {by} takes the same: it is given {}",
        Reader::name(TAKEOVER),
        worded(armed),
        worded(given)
    ))
}

/// `matched` holds the word of a command to the form of the start `ordinal`, the one that the command asks.
///
/// # Errors
///
/// The refusal of that start's form record, a record of the recording disk beside no form record, and the variable
/// with both forms where they differ.
pub(crate) fn matched(base: &Base, ordinal: u64, given: Option<Form>) -> Result<(), String> {
    held("a command of it", base, ordinal, given)
}

/// `judges` holds the word of a check to the cycle up to its start `ordinal`, the one it judges. A check with a word
/// takes the form of that start alone, as [`matched`] does. A check with none judges by the standing rules, so it takes
/// a cycle of no form: it holds each start that entered a tenure to none, as [`same`] does. So a lost form record of
/// `ordinal` is refused where a record of an earlier start shows a form.
///
/// # Errors
///
/// As [`matched`], and for a check with no word as [`same`].
pub(crate) fn judges(base: &Base, ordinal: u64, given: Option<Form>) -> Result<(), String> {
    if given.is_none() {
        same(base, ordinal, None)?;
    }
    matched(base, ordinal, given)
}

fn last(base: &Base) -> Result<u64, String> {
    last_start(&base.state).map_err(|error| format!("the start history: {:?}", error.kind()))
}

/// `undisked` refuses a record of the recording disk that stands for a start with no form record.
fn undisked(base: &Base, ordinal: u64) -> Result<(), String> {
    for kind in DISK {
        let name = record_name(kind, ordinal);
        match std::fs::symlink_metadata(base.state.join(&name)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{name}: {:?}", error.kind())),
            Ok(_) => {
                let form = record_name(KIND, ordinal);
                return Err(format!("{name} stands with no {form} of its start"));
            }
        }
    }
    Ok(())
}

/// `next` is [`same`] for the start that `base`'s directory numbers next.
///
/// # Errors
///
/// As [`same`], for a start history that does not list, and where no ordinal is left.
pub(crate) fn next(base: &Base, given: Option<Form>) -> Result<(), String> {
    let next = last(base)?
        .checked_add(1)
        .ok_or("the cycle's starts are past u64")?;
    same(base, next, given)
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
