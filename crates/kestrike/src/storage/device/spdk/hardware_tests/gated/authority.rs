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
use super::super::cell::commands::{Var, own_euid, ruled, told};
use super::super::cell::inputs::{Base, Reader, placed};
use super::super::cell::measure::tagged;
use super::super::cell::tools::Printed;
use super::commands::{demanded, usage};
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::Pair;
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::VolumeId;
use crate::failover::restart::{Local, LocalSource};

pub(crate) const INSTANCE: &str = "INSTANCE";
pub(crate) const VOLUME: &str = "VOLUME";
pub(crate) const ATTACHMENT: &str = "ATTACHMENT";

/// Why [`laid`] did not report a record laid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unlaid {
    /// The local record's directory check refused the state directory, ahead of any look at the entry.
    Directory(String),
    /// The local source did not report the record absent: it read a record, or refused what it found at the
    /// record's name.
    Standing(String),
    /// The repository's writer returned an error. The entry may stand where the writer failed behind its rename.
    Unwritten(String),
}

/// `laid` writes `record` as the local record of the directory `lock` holds, where that directory holds none.
///
/// # Errors
///
/// `Directory` where the local record's directory check refuses the state directory; `Standing` where the local
/// source reads a record or refuses the entry it finds, with the directory as it stood; `Unwritten` where
/// `OwnerLock::persist_local` returns an error.
pub(crate) fn laid(lock: &mut crate::bind::OwnerLock, record: &LocalRecord) -> Result<(), Unlaid> {
    let shown = |error: &dyn std::fmt::Debug| format!("{error:?}");
    (lock.check_authority_directory()).map_err(|refused| Unlaid::Directory(shown(&refused)))?;
    match LocalSource::local(&*lock) {
        Err(Local::Absent) => {}
        Ok(_) => return Err(Unlaid::Standing("a record that reads".to_owned())),
        Err(refused) => return Err(Unlaid::Standing(shown(&refused))),
    }
    (lock.persist_local(record)).map_err(|error| Unlaid::Unwritten(shown(&error)))
}

/// `record` is the local record of `binding` under `pair`.
pub(crate) fn record(binding: Binding, pair: Pair) -> LocalRecord {
    LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes()))
        .expect("a pair's host ID is nonzero, so the first draw gives the record")
}

/// `stated` reads the state directory and the record the command lays under `pair`.
///
/// # Errors
///
/// The variable's name for a word that is unset or not UTF-8 and for a state path the reader refuses; the name
/// with its rule for a value the record cannot hold; `device-directory view <kind>` where the cell's device
/// directory does not read.
pub(crate) fn stated(var: Var<'_>, pair: Pair) -> Result<(PathBuf, LocalRecord), String> {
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
    let record = record(binding, pair);
    // The instance and the volume passed rules at least as narrow as the record's above, so an identifier the
    // record's encoding refuses here is the attachment's.
    let rule = "the control-plane attachment ID, 1 to 63 bytes of ASCII letters, digits and -_:./";
    (record.encode()).map_err(|_| named(ATTACHMENT, rule))?;
    Ok((state, record))
}

/// `prepared` lays the record of the three words under `pair` in the state directory, for the caller
/// `(owner, (euid, host))`: `owner` is the user the cell's rule demands of the state directory. It prints the line
/// `AUTHORITY` with the binding it laid to `out`, and returns the command's exit status:
///
/// - 0 for a record laid and its line printed;
/// - 1 for a standing `authority` entry, an owner lock the command cannot take, a state directory the local
///   record's check refuses, a write that returned an error, or a line that did not print;
/// - 2 for a word the command cannot take, a cell device directory that does not read, a caller that is not root
///   in the host's PID namespace, or a state directory the cell's rule refuses.
pub(crate) fn prepared(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    pair: Pair,
    out: &mut impl std::io::Write,
) -> i32 {
    let (state, record) = match stated(var, pair) {
        Ok(stated) => stated,
        Err(why) => return usage(&why),
    };
    // `ruled` reads `base.state` alone.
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
    if let Err(why) = ruled(&base, owner, caller) {
        return usage(&why);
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
        Err(Unlaid::Directory(refused)) => failed(format!("the state directory: {refused}")),
        Err(Unlaid::Standing(found)) => failed(format!(
            "the state directory holds an authority record ({found}): prepare lays one once in a cycle, behind \
             the wipe"
        )),
        Err(Unlaid::Unwritten(refused)) => failed(format!("the authority record: {refused}")),
    }
}

pub(super) fn prepare_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    prepared(var, caller, demanded(), &mut Printed)
}
