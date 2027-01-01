//! The form of one cycle of the exercise, the record that states it, and the rules that read a cycle of either
//! form by its owner's record: [`unstated`] names a record that carries no judgment, and [`unreached`] a cycle
//! that did not reach its event. `crash::ruled` places both in the order of its rules, with the rule on the
//! cycle's last `reuse`, which stands in `crash.rs` beside the reuse record it reads. So [`unreached`]
//! returning `None` is no whole verdict.
//!
//! Invariants:
//!
//! - FORM-STATED: a judgment of a cycle behind `late` reads the owner's record only where a settle record states
//!   the cycle's form and that record is the one that the settle record's writer took: it answers the ask and
//!   has the digest that the settle record states, and it names no command outstanding where that record states
//!   the form `settled`. The command `settle` writes the settle record in the form it is given. In the cycle of
//!   the form `killed` on a device no `settle` runs: the first tenure's `reuse` takes the owner's record inside
//!   its pass, with a refill in flight, and writes the settle record at the pass's end, only where a call of
//!   that pass ended with an error of the channel, which the kill leaves and which does not show that the kill
//!   was its cause. A hit with other bytes needs no record and fails the cycle without one.
//! - REACHED: a cycle of the form `settled` passes only where its owner counted a late write or a late read
//!   and its serving window stayed open; one of the form `killed` only where the owner's record counts a payload
//!   write or a metadata command outstanding. A cycle that fails prints its `RESULT` also where its form's
//!   precondition is unmet, so a failing `RESULT` does not show that the cycle reached its event. The record is
//!   the one taken at the ask that the settle record names. Behind `settle` the kill is a later command. Behind
//!   the first tenure's `reuse` a later call of the pass that took the record ended with an error of the
//!   channel, a read or a refill. In neither does a record show that the counted write was still outstanding
//!   at the signal.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::super::super::cell::commands::Var;
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::tools::sha256_of;
use super::super::instants::{Record, line, recorded};

/// The short name of the variable that gives `settle` its form, and that `reuse` reads for the word `killed`.
pub(crate) const SETTLE: &str = "SETTLE";

/// The form of one cycle of the exercise, which `settle` is given and `reuse` reads. In `Settled` the late
/// terminals are counted inside the tenure and the kill lands behind them. In `Killed` the exercise sends the
/// kill inside the delay, behind the ask whose record was taken: the one ask of `settle`, or, in the cycle on a
/// device, the ask of the first tenure's `reuse`, which goes on refilling until a call of its pass ends with
/// an error of the channel, as the kill leaves one. Behind
/// `settle` no record of the cycle shows where the signal landed; the reuse record of a pass that ended so
/// lists last the key at whose call the channel ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Form {
    Settled,
    Killed,
}

impl Form {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Settled => "settled",
            Self::Killed => "killed",
        }
    }

    /// `read` takes the form's word from the variable [`SETTLE`] names.
    ///
    /// # Errors
    ///
    /// `read` returns [`Reader::text`]'s error where the variable is unset or holds no UTF-8 text, and the
    /// variable's name for another word than the two.
    pub(crate) fn read(var: Var<'_>) -> Result<Self, String> {
        let word = Reader(var).text(SETTLE)?;
        [Self::Settled, Self::Killed]
            .into_iter()
            .find(|form| form.word() == word)
            .ok_or_else(|| Reader::name(SETTLE))
    }

    /// `given` takes the form's word for a command that reads it only where it is set: `None` for an unset
    /// variable, and [`Form::read`]'s answer for every text.
    ///
    /// # Errors
    ///
    /// `given` returns [`Reader::set`]'s error for a value that is no UTF-8 text, and the variable's name
    /// for another word than the two.
    pub(crate) fn given(var: Var<'_>) -> Result<Option<Self>, String> {
        match Reader(var).set(SETTLE)? {
            None => Ok(None),
            Some(_) => Self::read(var).map(Some),
        }
    }

    /// Whether a `settle` of this form states its form over `record`: in `Settled` only over a record that
    /// names no command outstanding, the one its wait ends at, and in `Killed` over the record of its one ask,
    /// whatever it names outstanding. `settle` holds the record it takes to it and [`unstated`] the record it
    /// reads, so a record that the writer leaves is one the reader refuses. A `reuse` that states the form
    /// `killed` takes less: only a record that names a payload write or a metadata command outstanding.
    pub(crate) fn takes(self, record: &Record) -> bool {
        match self {
            Self::Settled => record.outstanding.total() == 0,
            Self::Killed => true,
        }
    }
}

/// The record `cell-settle.<ordinal>` that states the form of the cycle behind start `ordinal`, which `settle`
/// writes behind that start or, in the form `killed`, that start's own `reuse`: the cycle's form, the number of
/// the ask whose answer the command took as the owner's record, and [`digest`] of that record. `form` is the
/// layout number every record of the cell states, and `settle` is the cycle's form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settled {
    pub(crate) form: u64,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
    pub(crate) settle: Form,
    pub(crate) ask: u64,
    pub(crate) record_sha256: String,
}

impl Settled {
    /// The settle record of start `ordinal`, as [`recorded`] reads it; `None` where no command stated a form
    /// behind it.
    ///
    /// # Errors
    ///
    /// `read` returns [`recorded`]'s refusal of the record.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        recorded(dir, "settle", ordinal, base)
    }
}

/// The digest of an owner's record: the SHA-256, in the hexadecimal text the cell's records state digests in, of
/// the record's line, its members in the order of the type. The command that takes a record states it of that
/// record and `check` holds the record it reads to it, so two records of one ask that differ in a member differ
/// in it.
pub(crate) fn digest(record: &Record) -> String {
    sha256_of(line(record).as_bytes())
}

/// `unstated` names why the owner's record of start `start`, which was armed with `late`, carries no judgment
/// of the cycle, where it carries none: no settle record states the cycle's form, `record` is another than the
/// one that the settle record's writer took, by its ask or by its digest, the settle record states a form that
/// no `settle` states over `record` ([`Form::takes`]: the form `settled` over a record that names a command
/// outstanding), or the owner kept no counts.
pub(crate) fn unstated(start: u64, record: &Record, settled: Option<&Settled>) -> Option<String> {
    let Some(settled) = settled else {
        return Some(format!(
            "start {start} was armed with late and no settle stated the cycle's form"
        ));
    };
    if record.ask != Some(settled.ask) {
        return Some(format!(
            "the record of start {start} answers ask {:?}, and its settle took ask {}",
            record.ask, settled.ask
        ));
    }
    if digest(record) != settled.record_sha256 {
        return Some(format!(
            "the record of start {start} answers ask {} and is another than the one its settle took",
            settled.ask
        ));
    }
    if !settled.settle.takes(record) {
        return Some(format!(
            "the settle record of start {start} states the form {} over a record that names {} commands \
             outstanding, which no settle writes",
            settled.settle.word(),
            record.outstanding.total()
        ));
    }
    (record.late.is_none()).then(|| format!("the owner of start {start} kept no counts"))
}

/// `unreached` names why a cycle behind start `start`, which was armed with `late`, is no result, where it is
/// none: [`unstated`]'s reason, and behind it the form's precondition. In the form `settled`, the record counts
/// 0 late writes and reads together, or it shows
/// the serving window closed since the start. In the form `killed`, the record counts 0 payload writes and 0
/// metadata commands outstanding, whatever it counts of the command table's commands: a read or a reservation
/// command held at the kill changes nothing a recovery reads. The counts of the form `killed` are those of the
/// record at the settle's ask, ahead of the kill; the window reads closed where it closed at any turn since the
/// start, since `check` reads no delay record.
pub(crate) fn unreached(start: u64, record: &Record, settled: Option<&Settled>) -> Option<String> {
    if let Some(why) = unstated(start, record, settled) {
        return Some(why);
    }
    let (settled, late) = (settled?, record.late.as_ref()?);
    let held = &record.outstanding;
    match settled.settle {
        Form::Settled if (late.writes, late.reads) == (0, 0) => Some(format!(
            "the record of start {start} counts 0 late writes and reads"
        )),
        Form::Settled if late.window_closed => Some(format!(
            "the serving window of start {start} closed since the start"
        )),
        Form::Killed if (held.payload_writes, held.metadata_commands) == (0, 0) => Some(format!(
            "the record of start {start} counts 0 payload writes and 0 metadata commands outstanding \
             at the settle's ask, ahead of the kill"
        )),
        Form::Settled | Form::Killed => None,
    }
}
