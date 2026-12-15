//! `prepare` lays the state directory's host-local record, which a gated open reads in its preflight, once in a
//! cycle.
//!
//! Invariants:
//!
//! - LAID-ONCE: The writer writes only where the local source of the locked state directory reports the record
//!   absent. A standing `authority` entry, readable or not, stays byte for byte and the command ends 1, so a later
//!   start of the cycle meets the record its first start met.
//! - WORDS-BEFORE-LOCK: A word the record cannot hold ends the command with 2 ahead of the owner lock.
//! - OWN-WRITER: The record reaches the directory through `OwnerLock::persist_local` alone, under the owner lock.

use std::path::PathBuf;

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::commands::{self, Var, told};
use super::super::cell::inputs::{Base, Reader, placed};
use super::super::cell::measure::tagged;
use super::super::cell::tools::Printed;
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::Pair;
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::VolumeId;
use crate::failover::restart::{Local, LocalSource};

pub(crate) const INSTANCE: &str = "INSTANCE";
pub(crate) const VOLUME: &str = "VOLUME";
pub(crate) const ATTACHMENT: &str = "ATTACHMENT";

/// Why [`laid`] wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unlaid {
    /// The state directory holds an `authority` entry: a record that reads, or one the local source refuses.
    Standing(String),
    /// The repository's writer refused the record.
    Unwritten(String),
}

/// `laid` writes `record` as the local record of the directory `lock` holds, where that directory holds none.
///
/// # Errors
///
/// `Standing` where the local source reads a record or refuses the entry it finds, with the directory as it stood;
/// `Unwritten` where `OwnerLock::persist_local` refuses the write.
pub(crate) fn laid(lock: &mut crate::bind::OwnerLock, record: &LocalRecord) -> Result<(), Unlaid> {
    match LocalSource::local(&*lock) {
        Err(Local::Absent) => {}
        Ok(_) => return Err(Unlaid::Standing("a record that reads".to_owned())),
        Err(refused) => return Err(Unlaid::Standing(format!("{refused:?}"))),
    }
    (lock.persist_local(record)).map_err(|error| Unlaid::Unwritten(format!("{error:?}")))
}

/// `record` is the local record of `binding` under `pair`, or `None` for a pair whose host ID is zero.
pub(crate) fn record(binding: Binding, pair: Pair) -> Option<LocalRecord> {
    LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes()))
}

/// `stated` reads the state directory and the record the command lays under `pair`.
///
/// # Errors
///
/// The name of the word that is unset, is not UTF-8 or names a value the record cannot hold, with the rule.
fn stated(var: Var<'_>, pair: Pair) -> Result<(PathBuf, LocalRecord), String> {
    let reader = Reader(var);
    let (state, unread) = reader.state(&placed)?;
    if let Some(kind) = unread {
        return Err(format!("device-directory view {kind:?}"));
    }
    let binding = Binding {
        instance: reader.text(INSTANCE)?,
        volume: reader.text(VOLUME)?,
        attachment: reader.text(ATTACHMENT)?,
    };
    let named = |short: &str, rule: &str| format!("{}: {rule}", Reader::name(short));
    if InstanceId::new(&binding.instance).is_none() {
        let rule = "the owner host's instance ID, i- and 8 or 17 lowercase hexadecimal digits";
        return Err(named(INSTANCE, rule));
    }
    if VolumeId::new(&binding.volume).is_none() {
        let rule = "the volume's ID, vol- and 1 to 17 lowercase hexadecimal digits";
        return Err(named(VOLUME, rule));
    }
    let record = record(binding, pair).ok_or("the pair's host ID is zero")?;
    let rule = "the control-plane attachment ID, an identifier of 1 to 63 bytes";
    (record.encode()).map_err(|_| named(ATTACHMENT, rule))?;
    Ok((state, record))
}

/// `prepared` lays the record of the three words under `pair` in the state directory, for the caller
/// `(owner, (euid, host))`, prints the line `AUTHORITY` with the binding it laid to `out`, and returns the
/// command's exit status: 0 for a record laid and its line printed, 1 for a standing record, a lock that is held, a
/// refused write or a line that did not print, and 2 for a word the command cannot take or a state directory the
/// cell's rule refuses.
pub(crate) fn prepared(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    pair: Pair,
    out: &mut impl std::io::Write,
) -> i32 {
    let (state, record) = match stated(var, pair) {
        Ok(stated) => stated,
        Err(why) => return super::commands::usage(&why),
    };
    // `ruled` reads the state path of its `Base` and no other member.
    let base = Base {
        run: String::new(),
        cycle: 0,
        device: PathBuf::new(),
        bytes: 0,
        state,
        limit_s: 0,
        wc_manifest: PathBuf::new(),
        launch: None,
    };
    if let Err(why) = commands::ruled(&base, owner, caller) {
        return super::commands::usage(&why);
    }
    let failed = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let mut lock = match OwnerLock::acquire(&base.state) {
        Ok(lock) => lock,
        Err(error) => return failed(format!("the owner lock: {:?}", error.kind())),
    };
    match laid(&mut lock.0, &record) {
        Ok(()) => {
            let binding = record.binding();
            let line = serde_json::json!({
                "instance": binding.instance,
                "volume": binding.volume,
                "attachment": binding.attachment,
            });
            match tagged(out, "AUTHORITY", &line.to_string()) {
                Ok(()) => 0,
                Err(error) => failed(format!("standard output: {:?}", error.kind())),
            }
        }
        Err(Unlaid::Standing(found)) => failed(format!(
            "the state directory holds an authority record ({found}): prepare lays one once in a cycle, behind \
             the wipe"
        )),
        Err(Unlaid::Unwritten(refused)) => failed(format!("the authority record: {refused}")),
    }
}

pub(super) fn prepare_command(var: Var<'_>) -> i32 {
    let caller = (0, (commands::own_euid(), &Host::system()));
    let pair = crate::storage::gate_fixture::own();
    prepared(var, caller, pair, &mut Printed)
}
