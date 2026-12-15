//! `prepare` lays the state directory's host-local record, which a gated open reads in its preflight, once in a
//! cycle.
//!
//! Invariants:
//!
//! - LAID-ONCE: The writer writes only where the local source of the locked state directory reports the record
//!   absent. An `authority` entry that stands at that report, readable or not, stays byte for byte and the
//!   command ends 1. The rule holds among writers that hold the owner lock: the report and the writer's rename
//!   are two calls, and the rename replaces an entry that a writer outside the lock places between them. Run
//!   once a cycle behind the wipe, as the gated guide orders, a later start of the cycle meets the record its
//!   first start met.
//! - WORDS-BEFORE-LOCK: A word that is unset, not UTF-8 or outside its variable's rule ends the command with 2
//!   ahead of the owner lock, as does a caller or a state directory that the cell's rule refuses.
//! - OWN-WRITER: The record reaches the directory through `OwnerLock::persist_local` alone, under the owner lock.
//! - READ-BACK: The command reports a record laid only where the local source of the same lock, behind the
//!   writer's return, reads the record it wrote.

use std::path::{Path, PathBuf};

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::channel::SOCKET;
use super::super::cell::commands::{Var, own_euid, ruled, told};
use super::super::cell::inputs::{Base, Placed, Reader, placed};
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

const INSTANCE_RULE: &str =
    "the owner host's instance ID, i- and 8 or 17 lowercase hexadecimal digits";
const VOLUME_RULE: &str = "the volume's ID, vol- and 1 to 17 lowercase hexadecimal digits";
const ATTACHMENT_RULE: &str =
    "the control-plane attachment ID, 1 to 63 bytes of ASCII letters, digits and -_:./";

/// Why [`laid`] did not report a record laid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unlaid {
    /// The local record's directory check refused the state directory, ahead of any look at the entry.
    Directory(String),
    /// The local source did not report the record absent: it read a record, refused the entry at the record's
    /// name, or could not establish that no entry stands there. The writer was not called.
    Standing(String),
    /// The repository's writer returned an error. The entry may stand where the writer failed behind its rename.
    Unwritten(String),
    /// The writer returned, and the local source then refused the entry or read another record than the one
    /// written. A creation mask that clears an owner bit leaves a mode the source refuses, and a retained
    /// refusal of the record's binding refuses the record. The entry stands.
    Unread(String),
}

/// `laid` writes `record` as the local record of the directory `lock` holds, where that directory holds none,
/// and reads it back through the local source of `lock`.
///
/// # Errors
///
/// `Directory` where the local record's directory check refuses the state directory; `Standing` where the local
/// source reports anything but an absent record, with the directory as it stood; `Unwritten` where
/// `OwnerLock::persist_local` returns an error; `Unread` where the local source, behind the writer's return,
/// refuses the entry or reads another record than `record`.
pub(crate) fn laid(lock: &mut crate::bind::OwnerLock, record: &LocalRecord) -> Result<(), Unlaid> {
    let shown = |error: &dyn std::fmt::Debug| format!("{error:?}");
    (lock.check_authority_directory()).map_err(|refused| Unlaid::Directory(shown(&refused)))?;
    match LocalSource::local(&*lock) {
        Err(Local::Absent) => {}
        Ok(_) => return Err(Unlaid::Standing("a record that reads".to_owned())),
        Err(refused) => return Err(Unlaid::Standing(shown(&refused))),
    }
    (lock.persist_local(record)).map_err(|error| Unlaid::Unwritten(shown(&error)))?;
    match LocalSource::local(&*lock) {
        Ok(read) if &read == record => Ok(()),
        Ok(_) => Err(Unlaid::Unread("another record".to_owned())),
        Err(refused) => Err(Unlaid::Unread(shown(&refused))),
    }
}

/// `record` is the local record of `binding` under `pair`.
pub(crate) fn record(binding: Binding, pair: Pair) -> LocalRecord {
    LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes()))
        .expect("a pair's host ID is nonzero, so the first draw gives the record")
}

/// `inputs` states the case's own variables with their rules: the text a refusal with 2 prints between its
/// reason and the cell's usage text, which names none of the three words.
pub(crate) fn inputs() -> String {
    let [state, instance, volume, attachment] =
        ["STATE", INSTANCE, VOLUME, ATTACHMENT].map(Reader::name);
    format!(
        "prepare reads {state}, the state directory of the text below, and three variables of its own; it \
         reads no other variable of that text:\n  {instance}: {INSTANCE_RULE}\n  {volume}: {VOLUME_RULE}\n  \
         {attachment}: {ATTACHMENT_RULE}\nIts step and its exit statuses stand in the gated guide, \
         hardware_tests/gated/guide.md."
    )
}

fn refused(why: &str) -> i32 {
    usage(&format!("{why}\n{}", inputs()))
}

/// `stated_by` reads the state directory and the record the command lays, under the pair a gated open demands;
/// `placed` classifies the state path's overlap with the cell's device directory.
///
/// # Errors
///
/// The variable's name for a word that is unset or not UTF-8, for a state path the reader refuses and for one
/// whose `owner.sock` path fits no Unix socket address, which a gated start refuses in the same words; the name
/// with its rule for an instance or a volume outside its ID form and for an attachment the record's encoding
/// refuses; `device-directory view <kind>` where the overlap check cannot read the cell's device directory or
/// that directory's parent, for a cause other than an absent entry.
pub(crate) fn stated_by(
    var: Var<'_>,
    placed: Placed<'_>,
) -> Result<(PathBuf, LocalRecord), String> {
    let reader = Reader(var);
    let (state, unread) = reader.state(placed)?;
    if let Some(kind) = unread {
        return Err(format!("device-directory view {kind:?}"));
    }
    if std::os::unix::net::SocketAddr::from_pathname(state.join(SOCKET)).is_err() {
        return Err(Reader::name("STATE"));
    }
    let binding = Binding {
        instance: reader.text(INSTANCE)?,
        volume: reader.text(VOLUME)?,
        attachment: reader.text(ATTACHMENT)?,
    };
    let named = |short: &str, rule: &str| format!("{}: {rule}", Reader::name(short));
    if InstanceId::new(&binding.instance).is_none() {
        return Err(named(INSTANCE, INSTANCE_RULE));
    }
    if VolumeId::new(&binding.volume).is_none() {
        return Err(named(VOLUME, VOLUME_RULE));
    }
    let record = record(binding, demanded());
    // The instance and the volume passed rules at least as narrow as the record's above, so an identifier the
    // record's encoding refuses here is the attachment's.
    (record.encode()).map_err(|_| named(ATTACHMENT, ATTACHMENT_RULE))?;
    Ok((state, record))
}

/// `stated` is [`stated_by`] under the cell's own classifier of the state path.
///
/// # Errors
///
/// As [`stated_by`].
pub(crate) fn stated(var: Var<'_>) -> Result<(PathBuf, LocalRecord), String> {
    stated_by(var, &placed)
}

/// `based` is the `Base` the cell's rule takes for `state`. `ruled` reads `base.state` alone, so the other
/// members are placeholders.
pub(crate) fn based(state: PathBuf) -> Base {
    Base {
        run: String::new(),
        cycle: 0,
        device: PathBuf::new(),
        bytes: 0,
        state,
        limit_s: 0,
        wc_manifest: PathBuf::new(),
        launch: None,
    }
}

/// `locked` lays `record` in `state` under the directory's owner lock, releases the lock and then reports: the
/// line `AUTHORITY` with the binding it laid goes to `out`, and each failure to the error stream. It returns
/// the command's exit status behind its admission:
///
/// - 0 for a record laid, read back and its line printed;
/// - 1 for an owner lock the command cannot take, a state directory the local record's check refuses and a
///   local source that does not report the record absent, each with nothing written; for a write that returned
///   an error, behind which the entry may stand; and for a record that does not read back and a line that did
///   not print, behind which the entry stands.
pub(crate) fn locked(state: &Path, record: &LocalRecord, out: &mut impl std::io::Write) -> i32 {
    let failed = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let mut lock = match OwnerLock::acquire(state) {
        Ok(lock) => lock,
        Err(error) => return failed(format!("the owner lock: {:?}", error.kind())),
    };
    let laid = laid(&mut lock.0, record);
    // The report needs no lock: a reader that stalls on the line holds no other command off the directory.
    drop(lock);
    match laid {
        Ok(()) => {
            let binding = record.binding();
            let line = serde_json::json!({
                "instance": binding.instance,
                "volume": binding.volume,
                "attachment": binding.attachment,
            });
            match tagged(out, "AUTHORITY", &line.to_string()) {
                Ok(()) => 0,
                Err(error) => failed(format!(
                    "standard output: {:?}; the authority record is laid, and a later prepare of the cycle \
                     ends 1 beside it",
                    error.kind()
                )),
            }
        }
        Err(Unlaid::Directory(refused)) => failed(format!("the state directory: {refused}")),
        Err(Unlaid::Standing(found)) => failed(format!(
            "the state directory's authority record does not read as absent ({found}): prepare lays one once \
             in a cycle, behind the wipe"
        )),
        Err(Unlaid::Unwritten(refused)) => failed(format!(
            "the authority record: {refused}; its entry may stand, and the wipe removes it"
        )),
        Err(Unlaid::Unread(found)) => failed(format!(
            "the authority record stands and does not read back as laid ({found}): the wipe removes it"
        )),
    }
}

/// `prepared` lays the record of the three words, under the pair a gated open demands, in the state directory,
/// for the caller `(owner, (euid, host))`: `owner` is the user the cell's rule demands of the state directory.
/// It returns the command's exit status:
///
/// - 2, with the case's inputs and the cell's usage text, for a word the command cannot take, an overlap check
///   that cannot read the cell's device directory, a caller that is not root in the host's PID namespace, or a
///   state directory the cell's rule refuses. These checks run ahead of the owner lock and of any write, beside
///   a standing record as well;
/// - the status of [`locked`] otherwise.
pub(crate) fn prepared(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    out: &mut impl std::io::Write,
) -> i32 {
    let (state, record) = match stated(var) {
        Ok(stated) => stated,
        Err(why) => return refused(&why),
    };
    let base = based(state);
    match ruled(&base, owner, caller) {
        Ok(()) => locked(&base.state, &record, out),
        Err(why) => refused(&why),
    }
}

pub(super) fn prepare_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    prepared(var, caller, &mut Printed)
}
