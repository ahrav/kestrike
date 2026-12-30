//! `prepare` lays the state directory's host-local record, which a gated open reads in its preflight, once in a
//! cycle. For a single-host disk, `prepare` writes the host key and the assignment before the record.
//!
//! Invariants:
//!
//! - LAID-ONCE: [`laid`] writes the record only where two conditions hold: the local source of the locked
//!   state directory reports the record absent, and the record's publish, a rename that replaces no entry,
//!   finds the record's name free. An `authority` entry refuses the first install where it is present at one
//!   of those two looks. Present at the look of [`absent`], readable or not, it stays as it stood, and no
//!   writer is called. Present at the publish, it is neither replaced nor written: the entry and its bytes
//!   are held. Either way the command exits with status 1. An entry that takes the name behind the look and
//!   leaves it ahead of the publish refuses nothing. The rule rests on the rename, whoever else writes the
//!   directory, and it ends at the publish: an entry that another writer removes or replaces behind it is as
//!   that writer left it, and [`relaid`] writes over a standing record. Run
//!   once a cycle behind the wipe, as the gated guide orders, a later start of the cycle meets the record its
//!   first start met, where no other writer changed the directory between. [`assigned`] writes all three
//!   files only when the local source reports `authority` absent under the owner lock, and publishes the
//!   record as [`laid`] does. The rule is the record's alone: `host.key` and `assignment` go through the
//!   replacing form of the record writer, and each of the two writes attempts to replace the entry under its
//!   name. A write that succeeds replaces a regular file or a symbolic link there, the link as the link
//!   itself. A directory is not replaced: the sequence stops as `Unassigned`, with an earlier write of the
//!   two left standing. An entry that stands at the record's publish leaves both other writes as the command
//!   made them: it rolls neither back.
//! - RECORD-LAST: [`assigned`] writes `host.key`, then `assignment`, then the record. If the run stops
//!   between writes, `authority` remains absent. The gated open returns `local`, and the next run writes all
//!   three files. Each holds where no other writer changed the directory between.
//! - WORDS-BEFORE-LOCK: A word that is unset, not UTF-8 or outside its variable's rule ends the command with 2
//!   ahead of the owner lock, as does a caller or a state directory that the cell's rule refuses, and a state
//!   directory the command's hold refuses.
//! - HELD-DIRECTORY: Behind the cell's rule the command opens the state directory once, following no final link,
//!   and takes the owner lock, writes and reads back through that descriptor. Ahead of the lock file the
//!   opened directory passes the rule again, read from the directory itself: its owner and mode, its own path
//!   outside `/run`, ancestors of that path that no other user can write, and the device directory's exclusion;
//!   and the route of the path as configured is read again behind the open, so no other user can write a
//!   directory on it or retarget a link of it. So the directory that takes the lock file and the record is one
//!   the rule's checks passed: a directory the path comes to name behind the open takes no entry, and one it
//!   comes to name between the rule's read and the open is the one opened and checked.
//! - SYNC-LAST: The command syncs, behind those checks and ahead of the lock file, each directory that holds a
//!   name of the opened directory's own path, the link-free path its descriptor gives. It opens each as a
//!   directory and waits on none, so an entry of another kind at such a name refuses the hold and holds no
//!   command. The sync makes the opened directory's own chain of names durable; it reads no link of the path
//!   as configured, which may lead elsewhere by then.
//! - OWN-WRITER: The record's first install reaches the directory through `Mappings::create_bytes_in` alone,
//!   the record writer's create-only form, in the directory the owner lock holds and behind the lock's
//!   directory check. [`relaid`] writes the record through `OwnerLock::persist_local`, and `host.key` and
//!   `assignment` reach the directory through `Mappings::write_private_in`. Each write runs under the
//!   owner lock.
//! - READ-BACK: The command reports a record laid only where the local source of the same lock, behind the
//!   writer's return, reads a record equal to the one it wrote. The read-back compares the record's value
//!   under that lock and promises nothing of the record's name behind the lock's release, where the line
//!   prints. A print that fails does not undo a record already read back.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::super::cell::binding::{Host, OwnerLock, private_state_dir};
use super::super::cell::commands::{Var, own_euid, pinned, ruled, told, usage};
use super::super::cell::inputs::{Base, Placed, Reader, placed};
use super::super::cell::measure::{persisted_by, state_rule, tagged};
use super::super::cell::owner::Overlap;
use super::super::cell::state;
use super::super::cell::tools::Printed;
use crate::bind::{ASSIGNMENT_NAME, AUTHORITY_NAME, HOST_KEY_NAME, Mappings, Taken};
use crate::failover::admission::{AdmissionError, LocalEntry, LocalStep, Unwritten};
use crate::failover::assignment::{Assignment, Content};
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::Pair;
use crate::failover::identity::{Generation, is_az};
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{Reach, VolumeId};
use crate::failover::restart::{Local, LocalSource};

const UNSIGNED: &str = "a lab build of this program alone signs an assignment";

pub(crate) const INSTANCE: &str = "INSTANCE";
pub(crate) const VOLUME: &str = "VOLUME";
pub(crate) const ATTACHMENT: &str = "ATTACHMENT";
pub(crate) const ZONE: &str = "ZONE";

const INSTANCE_RULE: &str =
    "the owner host's instance ID, i- and 8 or 17 lowercase hexadecimal digits";
const VOLUME_RULE: &str = "the volume's ID, vol- and 1 to 17 lowercase hexadecimal digits";
const ATTACHMENT_RULE: &str =
    "the control-plane attachment ID, 1 to 63 bytes of ASCII letters, digits and -_:./";
const ZONE_RULE: &str =
    "the owner host's availability zone, 1 to 63 lowercase letters, digits and -";

/// What a wipe of the state directory waits for, with the one mark it never clears. Each reason of an exit of 1
/// that names a wipe states it in these words, and the gated guide states the same rule for the step `wipe`.
/// A `stop` that ended with 0 freed the device and found no custody mark of its boot; one whose release did not
/// free the device ends with 1 behind its unit's end and keeps the mappings record for its next run, which a
/// wipe would remove under a device still bound. A custody mark of the running boot goes by a reboot, behind
/// which it reads stale, or by the owner of a `start` that makes the proof of a quiet controller, which
/// removes it.
pub(crate) const QUIET: &str = "once no command or owner still uses the state directory and the device of an \
                                earlier cycle is confirmed handed back, by a stop of the cell that ended \
                                with 0 or by a directory that holds no mappings record; a custody mark of \
                                this boot is no wipe's to clear, and the cell answers it with a reboot or \
                                with a start whose owner makes the proof of a quiet controller";

/// Why [`laid`] did not report a record laid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unlaid {
    /// The local record's directory check refused the state directory, ahead of any look at the entry.
    Directory(String),
    /// The record's name did not read as free, at one of two looks. At the look of [`absent`], the local
    /// source read a record, refused the entry at the record's name, or could not determine whether an entry
    /// stands there: an absence that it could not determine reads as `Standing` too. No writer was called. At
    /// the publish of a first install, an entry stood under the name, and the record's write neither replaced
    /// that entry nor wrote its bytes. An entry that took the name behind the look and left it ahead of the
    /// publish refuses nothing.
    Standing(String),
    /// No record was written, or the record's write returned an error that `Standing` does not name. The
    /// lock's directory check refused the state directory ahead of the record's write, or the record did not
    /// encode: behind either, the record's byte writer did not run. Or the repository's writer returned an
    /// error: the entry may stand where the writer failed behind its rename.
    Unwritten(String),
    /// Behind a writer that returned no error, the local source did not read the record written. It reported
    /// the entry absent (`Absent`); its directory check, its lookup or its read of the entry or of a refusal
    /// marker failed (`Unreadable`); the entry decoded as no record (`Invalid`) or as one whose refusal is
    /// retained (`Retained`); or it read a record unequal to the one written. `Invalid`, `Retained` and an
    /// unequal record each show that an entry stood at the read-back; `Absent` and `Unreadable` do not. From
    /// [`relaid`], `Unread` also names a failure of the assignment's verification, and a verified assignment
    /// that is another than the one signed.
    Unread(String),
    /// Signing the assignment or writing `host.key` or `assignment` failed before the record writer ran. A
    /// `host.key` written ahead of a failed `assignment` stands.
    Unassigned(String),
}

/// The assignment fields a signing `prepare` reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Assigned {
    zone: String,
    reach: Reach,
}

impl Assigned {
    pub(crate) fn new(zone: String, reach: Reach) -> Option<Self> {
        is_az(&zone).then_some(Self { zone, reach })
    }

    pub(crate) fn zone(&self) -> &str {
        &self.zone
    }

    /// For a volume, of `Reach::Attached` or `Reach::Shared`, the assignment requests retention with
    /// `delete_on_termination = Some(false)`. For instance reach, the field is `None`.
    pub(crate) fn kept(&self) -> Option<bool> {
        (self.reach != Reach::Instance).then_some(false)
    }

    /// The assignment for `record`'s binding and key incarnation, with format permission for the cycle's
    /// empty medium.
    fn assignment(&self, record: &LocalRecord) -> Assignment {
        let (binding, fixed) = (record.binding(), || "cell".to_owned());
        Assignment {
            id: [1; 16],
            generation: Generation(1),
            issuer: fixed(),
            instance: binding.instance.clone(),
            volume: binding.volume.clone(),
            az: self.zone.clone(),
            shard: fixed(),
            owner: fixed(),
            partition: fixed(),
            color: fixed(),
            attachment: binding.attachment.clone(),
            incarnation: record.pair().key.incarnation(),
            content: Content::Format,
            delete_on_termination: self.kept(),
            rollout: Generation(1),
        }
    }
}

/// `absent` passes when the local record's directory check admits the state directory and the local source
/// reports the record absent.
fn absent(lock: &crate::bind::OwnerLock) -> Result<(), Unlaid> {
    let shown = |error: &dyn std::fmt::Debug| format!("{error:?}");
    (lock.check_authority_directory()).map_err(|refused| Unlaid::Directory(shown(&refused)))?;
    match LocalSource::local(lock) {
        Err(Local::Absent) => Ok(()),
        Ok(_) => Err(Unlaid::Standing("a record that reads".to_owned())),
        Err(refused) => Err(Unlaid::Standing(shown(&refused))),
    }
}

/// `laid` writes `record` as the local record of the directory `lock` holds, where that directory holds none,
/// and reads it back through the local source of `lock`.
///
/// # Errors
///
/// `Directory` where the local record's directory check refuses the state directory; `Standing` where the local
/// source reports anything but an absent record at the look, with the directory as it stood, and where the
/// record's publish finds an entry under the record's name, with that entry neither replaced nor written;
/// `Unwritten` where the directory check refuses the state directory ahead of the record's write, and for
/// every other error of that write; `Unread` where the local source, behind the writer's return, reports the
/// entry absent, fails its directory check or its lookup, refuses the entry or reads another record than
/// `record`.
pub(crate) fn laid(lock: &mut crate::bind::OwnerLock, record: &LocalRecord) -> Result<(), Unlaid> {
    absent(lock)?;
    installed(lock, record)
}

/// `assigned` starts writing only after the directory check succeeds and `LocalSource::local` returns
/// `Err(Local::Absent)`. `assigned` writes `key` as `host.key`, then the assignment that `key` signs for
/// `record`'s binding as `assignment`, then `record`, which it publishes as [`laid`] does, and reads `record`
/// back.
///
/// # Errors
///
/// `assigned` returns `Directory` or `Standing` before any write, where the look refuses. `assigned` returns
/// `Unassigned` if signing the assignment or writing `host.key` or `assignment` fails before the record
/// writer runs, as where a directory stands under one of the two names; a `host.key` written ahead of a
/// failed `assignment` stands. Behind those two writes, `assigned` returns `Unwritten` where the directory
/// check refuses the state directory, with no record written, `Standing` where the record's publish finds an
/// entry under the record's name, and `Unwritten` or `Unread` from the record's write and read-back, each
/// with both other files in place.
pub(crate) fn assigned(
    lock: &mut crate::bind::OwnerLock,
    record: &LocalRecord,
    (signed, key): (&Assigned, &[u8; 32]),
) -> Result<(), Unlaid> {
    absent(lock)?;
    filed(lock, HOST_KEY_NAME, key)?;
    signed_over(lock, record, (signed, key))?;
    installed(lock, record)
}

fn filed(lock: &crate::bind::OwnerLock, name: &str, bytes: &[u8]) -> Result<(), Unlaid> {
    Mappings::write_private_in(lock.directory(), OsStr::new(name), bytes)
        .map_err(|error| Unlaid::Unassigned(format!("{name}: {:?}", error.kind())))
}

#[cfg(any(test, kestrike_lab))]
fn signature(assignment: &Assignment, key: &[u8; 32]) -> Result<Vec<u8>, String> {
    assignment.sign(key).map_err(|error| format!("{error:?}"))
}

#[cfg(not(any(test, kestrike_lab)))]
fn signature(_: &Assignment, _: &[u8; 32]) -> Result<Vec<u8>, String> {
    Err(UNSIGNED.to_owned())
}

/// `signed_over` writes, as `assignment`, the assignment that `key` signs for `record`'s binding. The caller
/// writes the record behind it.
fn signed_over(
    lock: &crate::bind::OwnerLock,
    record: &LocalRecord,
    (signed, key): (&Assigned, &[u8; 32]),
) -> Result<(), Unlaid> {
    let assignment = signature(&signed.assignment(record), key)
        .map_err(|error| Unlaid::Unassigned(format!("{ASSIGNMENT_NAME}: {error:?}")))?;
    filed(lock, ASSIGNMENT_NAME, &assignment)
}

pub(crate) fn standing_key(lock: &crate::bind::OwnerLock) -> Result<[u8; 32], String> {
    let unread = |why: String| format!("{HOST_KEY_NAME}: {why}");
    (lock.verified_assignment()).map_err(|error| format!("the standing assignment: {error:?}"))?;
    let read = state::read_bounded(&lock.directory().anchored(), HOST_KEY_NAME, 32)
        .map_err(|error| unread(format!("{:?}", error.kind())))?;
    read.and_then(|key| key.try_into().ok())
        .ok_or_else(|| unread("no key of 32 bytes stands".to_owned()))
}

pub(crate) fn rewritten(unlaid: &Unlaid) -> String {
    match unlaid {
        Unlaid::Unassigned(why) => format!("the assignment's write: {why}"),
        Unlaid::Unwritten(why) => format!("the host-local record's write: {why}"),
        Unlaid::Unread(why) => format!("a record that does not read back as written: {why}"),
        Unlaid::Directory(_) | Unlaid::Standing(_) => reason(unlaid),
    }
}

#[cfg(test)]
pub(crate) fn relaid(
    lock: &mut crate::bind::OwnerLock,
    record: &LocalRecord,
    (signed, key): (&Assigned, &[u8; 32]),
) -> Result<(), Unlaid> {
    signed_over(lock, record, (signed, key))?;
    written(lock, record)?;
    let unread = |why: String| Unlaid::Unread(format!("{ASSIGNMENT_NAME}: {why}"));
    match lock.verified_assignment() {
        Ok(read) if *read.fields() == signed.assignment(record) => Ok(()),
        Ok(_) => Err(unread("another assignment".to_owned())),
        Err(error) => Err(unread(format!("{error:?}"))),
    }
}

/// `installed` is the record's first install: it publishes `record` under the record's name in the directory
/// `lock` holds, through the record writer's create-only form, and reads it back. The publish is a rename
/// that replaces no entry, so an entry that stands under the name at the publish, having taken it behind the
/// caller's look ([`absent`]), is neither replaced nor written: the entry and its bytes are held. `installed`
/// runs the lock's directory check itself, ahead of the record's encoding and of the write's first step,
/// where `OwnerLock::persist_local` runs it for the replacing write: a directory that passed at the look and
/// that the check refuses behind the caller's other writes takes no record. The check holds the directory at
/// its own reads and promises nothing of a change behind them.
///
/// # Errors
///
/// `Standing` where the publish finds an entry under the record's name. `Unwritten` for a directory the check
/// refuses, for a record that does not encode and for every other error of the write, each in the words
/// `OwnerLock::persist_local` gives it. `Unread` as [`read_back`] gives it.
fn installed(lock: &crate::bind::OwnerLock, record: &LocalRecord) -> Result<(), Unlaid> {
    let unwritten = |error: AdmissionError| Unlaid::Unwritten(format!("{error:?}"));
    (lock.check_authority_directory()).map_err(unwritten)?;
    let bytes =
        (record.encode()).map_err(|refused| unwritten(AdmissionError::RecordCodec(refused)))?;
    match Mappings::create_bytes_in(lock.directory(), OsStr::new(AUTHORITY_NAME), &bytes) {
        Ok(()) => read_back(lock, record),
        Err(taken) if Taken::of(&taken) => Err(Unlaid::Standing(
            "an entry that stood at the publish".to_owned(),
        )),
        Err(error) => Err(unwritten(AdmissionError::DurableWrite(Unwritten {
            entry: LocalEntry::Authority,
            step: LocalStep::Write,
            cause: (&error).into(),
        }))),
    }
}

/// `written` writes `record` through `OwnerLock::persist_local`, whose rename replaces an entry that stands
/// under the record's name, and reads it back.
#[cfg(test)]
pub(crate) fn written(
    lock: &mut crate::bind::OwnerLock,
    record: &LocalRecord,
) -> Result<(), Unlaid> {
    (lock.persist_local(record)).map_err(|error| Unlaid::Unwritten(format!("{error:?}")))?;
    read_back(lock, record)
}

/// READ-BACK: `read_back` passes where the local source of `lock` reads a record equal to `record`, and
/// returns `Unread` where the source reports the entry absent, fails its directory check or its lookup,
/// refuses the entry or reads another record. It compares the record's value under `lock` and promises
/// nothing of the record's name behind the lock's release.
fn read_back(lock: &crate::bind::OwnerLock, record: &LocalRecord) -> Result<(), Unlaid> {
    match LocalSource::local(lock) {
        Ok(read) if &read == record => Ok(()),
        Ok(_) => Err(Unlaid::Unread("another record".to_owned())),
        Err(refused) => Err(Unlaid::Unread(format!("{refused:?}"))),
    }
}

/// The pair a gated open demands of the state directory's host-local record, and issues its reservation commands
/// as: the gate fixture's own pair.
pub(crate) fn demanded() -> Pair {
    crate::storage::gate_fixture::own()
}

/// `record` is the local record of `binding` under `pair`.
pub(crate) fn record(binding: Binding, pair: Pair) -> LocalRecord {
    LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes()))
        .expect("a pair's host ID is nonzero, so the first draw gives the record")
}

/// `inputs` states the case's own variables with their rules: the text a refusal with 2 prints between its
/// reason and the cell's usage text, which names none of the three words.
pub(crate) fn inputs() -> String {
    inputs_for(false)
}

pub(crate) fn inputs_for(single: bool) -> String {
    let [state, instance, volume, attachment] =
        ["STATE", INSTANCE, VOLUME, ATTACHMENT].map(Reader::name);
    let (count, zone) = match single {
        true => ("four", format!("  {}: {ZONE_RULE}\n", Reader::name(ZONE))),
        false => ("three", String::new()),
    };
    format!(
        "prepare reads {state}, the state directory of the text below, and {count} variables of its own; it \
         reads no other variable of that text:\n  {instance}: {INSTANCE_RULE}\n  {volume}: {VOLUME_RULE}\n  \
         {attachment}: {ATTACHMENT_RULE}\n{zone}Its step and its exit statuses stand in the gated guide, \
         hardware_tests/gated/guide.md."
    )
}

fn refused(why: &str, single: bool) -> i32 {
    usage(&format!("{why}\n{}", inputs_for(single)))
}

pub(crate) fn zoned(var: Var<'_>, reach: Reach) -> Result<Assigned, String> {
    let zone = Reader(var).text(ZONE)?;
    Assigned::new(zone, reach).ok_or_else(|| format!("{}: {ZONE_RULE}", Reader::name(ZONE)))
}

fn drawn() -> Option<[u8; 32]> {
    let mut key = [0; 32];
    for half in key.as_chunks_mut::<16>().0 {
        crate::entropy::os_entropy(half).ok()?;
    }
    Some(key)
}

/// `stated_by` reads the state directory and the record the command lays, under the pair a gated open demands;
/// `placed` classifies the state path's overlap with the cell's device directory.
pub(crate) fn stated_by(
    var: Var<'_>,
    placed: Placed<'_>,
) -> Result<(PathBuf, LocalRecord), String> {
    let reader = Reader(var);
    let (state, unread) = reader.state(placed)?;
    if let Some(kind) = unread {
        return Err(format!("device-directory view {kind:?}"));
    }
    Reader::socketed(&state)?;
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

/// `holder_synced` syncs `holder`, a directory that holds a name of the held directory's path. It opens the
/// entry as a directory, follows no link at its name and waits on nothing, so a FIFO, a link or another entry
/// that took the name is refused at once.
///
/// # Errors
///
/// The error of the open, `NotADirectory` for an entry of another kind among them, or of the sync.
pub(crate) fn holder_synced(holder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(holder)?
        .sync_all()
}

/// `held_by` is [`held_synced`] with [`holder_synced`] as the sync of each holder.
///
/// # Errors
///
/// As [`held_synced`].
pub(crate) fn held_by(
    state: &Path,
    owner: u32,
    placed: Placed<'_>,
) -> Result<std::fs::File, String> {
    held_synced(state, owner, placed, &mut holder_synced)
}

/// `held_synced` opens the state directory once and returns the descriptor. [`locked`] takes the owner lock,
/// writes and reads back through it, so each acts in the directory `held_synced` checked, whatever `state`
/// names later. The open follows no final link and waits on nothing.
///
/// The open takes the path as it resolves at that moment, so a last name that another directory took, or a
/// link above it that was retargeted, behind the rule's read leads it to a directory the rule never read. The
/// cell's `start` and `check` hold the directory they open under the open's checks, its owner and mode.
/// `held_synced` applies the whole rule to the opened directory, in this order and each ahead of any sync:
/// its owner and mode; its own path, the link-free one its descriptor gives, outside `/run`, with no ancestor
/// another user can write; the route of `state` as configured, read again, with no directory another user can
/// write and no link another user can retarget; and `placed`, which finds the opened directory apart from the
/// cell's device directory.
///
/// Behind those checks it has `sync` sync each directory that holds a name of the opened directory's own
/// path, which makes that directory's own name durable and writes no entry. The cell's `state_held` syncs
/// ahead of every such check, along the path as configured, through an open that can wait on a FIFO; this
/// function therefore opens and checks by itself and syncs last. The sync follows the opened directory's own
/// chain of names and no link of the path as configured.
pub(crate) fn held_synced(
    state: &Path,
    owner: u32,
    placed: Placed<'_>,
    sync: &mut dyn FnMut(&Path) -> std::io::Result<()>,
) -> Result<std::fs::File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let refusal = |why: String| format!("{}: {why}", Reader::name("STATE"));
    let cause = |error: std::io::Error| refusal(format!("{:?}", error.kind()));
    let private = |route: &Path| {
        private_state_dir(route, owner)
            .map_err(|shared| refusal(format!("{} is writable by another user", shared.display())))
    };
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(state)
        .map_err(cause)?;
    let opened = pinned(&held);
    state_rule(&opened, owner).map_err(refusal)?;
    let own = std::fs::canonicalize(&opened).map_err(cause)?;
    private(&own)?;
    private(state)?;
    match placed(&opened) {
        Overlap::Apart => {}
        Overlap::DeviceUnread(kind) => return Err(format!("device-directory view {kind:?}")),
        Overlap::Overlapping => return Err(Reader::misplaced(state, None)),
        Overlap::StateUnread(kind) => return Err(Reader::misplaced(state, Some(kind))),
    }
    persisted_by(&own, sync).map_err(cause)?;
    Ok(held)
}

/// `unlocked` words an owner lock the command did not take. `WouldBlock` shows a command or an owner that holds
/// the lock, so the words name that holder, send the cell to wait for a command and to ask an owner to end with
/// the cell's `stop`, which asks and does not end an owner that stays, and send it to no wipe: the command `wipe`
/// refuses beside a held lock, and a deletion of the entries by hand beside one takes the lock's name from
/// under its holder, so that the next command locks a new file that does not exclude it.
pub(crate) fn unlocked(kind: std::io::ErrorKind) -> String {
    let holder = match kind {
        std::io::ErrorKind::WouldBlock => {
            ": a command or an owner holds the state directory; wait for the command, or ask the owner to \
             end with the cell's stop, and wipe nothing while it holds"
        }
        _ => "",
    };
    format!("the owner lock: {kind:?}{holder}")
}

/// `reason` words a refusal of [`laid`] for the error stream. A reason that names a wipe states what the wipe
/// waits for and the custody mark it never clears, [`QUIET`].
pub(crate) fn reason(unlaid: &Unlaid) -> String {
    match unlaid {
        Unlaid::Directory(refused) => format!("the state directory: {refused}"),
        Unlaid::Standing(found) => format!(
            "the state directory's authority record does not read as absent ({found}): prepare lays one once \
             in a cycle, behind a wipe, which runs only {QUIET}"
        ),
        Unlaid::Unwritten(refused) => format!(
            "the authority record: {refused}; its entry may stand, and a wipe removes it, only {QUIET}"
        ),
        Unlaid::Unread(found) => format!(
            "the authority record does not read back as laid ({found}); its entry may stand, and a wipe \
             removes it, only {QUIET}"
        ),
        Unlaid::Unassigned(failed) => format!(
            "{failed}: prepare laid no authority record; a wipe removes what the write left, only {QUIET}"
        ),
    }
}

/// `locked` lays `record` in the directory `held` holds, under that directory's owner lock, releases the lock
/// and then reports: the line `AUTHORITY` with the binding it laid goes to `out`, and each failure to the error
/// stream. It takes the lock through the descriptor, so the lock, the write and the read-back are the held
/// directory's, whatever a path names by then. It returns the command's exit status behind its admission:
///
/// - 0 for a record laid, read back and its line printed;
/// - 1 for an owner lock the command cannot take, a state directory the local record's check refuses ahead
///   of the record's write, a local source that does not report the record absent at the look and a publish
///   that finds an entry under the record's name, each with no record written: behind the first three the
///   `authority` entry is as it stood, and behind the last the entry and its bytes are held; for a write
///   that returned another error and a record that does not read back, behind each of which the entry may
///   stand; and for a line that did not print, which undoes no record: the one read back stands, where no
///   other writer changed the directory behind that read. Taking the lock can create `bind.lock`, which
///   stays.
pub(crate) fn locked(
    held: &std::fs::File,
    record: &LocalRecord,
    out: &mut impl std::io::Write,
) -> i32 {
    locked_by(held, (record, None), out)
}

pub(crate) type Signing<'s> = (&'s Assigned, &'s [u8; 32]);

pub(crate) fn locked_by(
    held: &std::fs::File,
    (record, signing): (&LocalRecord, Option<Signing<'_>>),
    out: &mut impl std::io::Write,
) -> i32 {
    let failed = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let mut lock = match OwnerLock::acquire(&pinned(held)) {
        Ok(lock) => lock,
        Err(error) => return failed(unlocked(error.kind())),
    };
    let laid = match signing {
        Some(signing) => assigned(&mut lock.0, record, signing),
        None => laid(&mut lock.0, record),
    };
    // The report needs no lock: a reader that stalls on the line holds no other command off the directory.
    drop(lock);
    match laid {
        Ok(()) => {
            let binding = record.binding();
            let mut line = serde_json::json!({
                "instance": binding.instance,
                "volume": binding.volume,
                "attachment": binding.attachment,
            });
            if let Some((signed, _)) = signing {
                line["zone"] = signed.zone.as_str().into();
                line["delete_on_termination"] = match signed.kept() {
                    Some(false) => "false, stated and not read",
                    _ => "unstated",
                }
                .into();
            }
            match tagged(out, "AUTHORITY", &line.to_string()) {
                Ok(()) => 0,
                Err(error) => failed(format!(
                    "standard output: {:?}; the authority record is laid, and a later prepare of the cycle \
                     ends 1 beside it where no other writer changed the directory between",
                    error.kind()
                )),
            }
        }
        Err(unlaid) => failed(reason(&unlaid)),
    }
}

/// `prepared_by` lays the record of the three words, under the pair a gated open demands, in the state
/// directory, for the caller `(owner, (euid, host))`: `owner` is the user the cell's rule demands of the state
/// directory. `placed` classifies the overlap with the cell's device directory, of the state path as the
/// words give it and then of the directory the hold opened. It returns the command's exit status:
///
/// - 2, with the case's inputs and the cell's usage text, for a word the command cannot take; for an overlap
///   check that cannot read the cell's device directory or that directory's parent, for a cause other than an
///   absent entry; for a caller that is not root, or whose PID namespace does not read as the host's, a lookup
///   that fails included; and for a state directory the cell's rule refuses or [`held_by`] refuses. These
///   checks run ahead of the owner lock and write no entry, beside a standing record as well;
/// - the status of [`locked`] otherwise, over the directory [`held_by`] opened.
pub(crate) fn prepared_by(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    out: &mut impl std::io::Write,
    placed: Placed<'_>,
) -> i32 {
    prepared_as(var, None, caller, out, placed)
}

pub(crate) type Single<'s> = (Reach, &'s dyn Fn() -> Option<[u8; 32]>);

pub(crate) fn prepared_as(
    var: Var<'_>,
    single: Option<Single<'_>>,
    (owner, caller): (u32, (u32, &Host)),
    out: &mut impl std::io::Write,
    placed: Placed<'_>,
) -> i32 {
    let refused = |why: &str| refused(why, single.is_some());
    let (state, record) = match stated_by(var, placed) {
        Ok(stated) => stated,
        Err(why) => return refused(&why),
    };
    let signed = match single.map(|(reach, _)| zoned(var, reach)).transpose() {
        Ok(signed) => signed,
        Err(why) => return refused(&why),
    };
    let base = based(state);
    let held = ruled(&base, owner, caller).and_then(|()| held_by(&base.state, owner, placed));
    let held = match held {
        Ok(held) => held,
        Err(why) => return refused(&why),
    };
    let Some((signed, (_, draw))) = signed.zip(single) else {
        return locked(&held, &record, out);
    };
    match draw() {
        Some(key) => locked_by(&held, (&record, Some((&signed, &key))), out),
        None => {
            told(format_args!(
                "the host key: the entropy source gave no bytes; prepare wrote no file"
            ));
            1
        }
    }
}

/// `prepared` is [`prepared_by`] under the cell's own classifier of the state path.
pub(crate) fn prepared(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    out: &mut impl std::io::Write,
) -> i32 {
    prepared_by(var, caller, out, &placed)
}

pub(crate) fn prepare_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    prepared(var, caller, &mut Printed)
}

/// `prepare_single_command` lays the host key, the assignment and the record of a device of `reach`. A shipped owner
/// of each reach reads all three at its start.
pub(crate) fn prepare_single_command(var: Var<'_>, reach: Reach) -> i32 {
    if !cfg!(any(test, kestrike_lab)) {
        return refused(UNSIGNED, true);
    }
    let caller = (0, (own_euid(), &Host::system()));
    prepared_as(var, Some((reach, &drawn)), caller, &mut Printed, &placed)
}
