//! The lab nomination of a standby: the order of the writes by which a lab command, on the second owner host
//! of a lab pair, names that host the standby of its shard and hands its waiting owner the witness of a
//! nomination. Every store write is one of the reconciler's own gated writes, made through the reconciler's
//! functions over the store the caller hands in. The module compiles for tests and under the lab cfg alone
//! and constructs no gate; [`lab_nominate`], under the lab cfg alone, is the one way a binary reaches it.
//!
//! Invariants:
//!
//! - ORDER: one nomination makes, in this order: a read of the shard's record for the host it names owner
//!   (PAIR-BY-LOOKUP, AHEAD-OF-THE-FIRST-WRITE); the standby's attach record
//!   (`Reconciler::record_standby`); the wait for the pair that the standby's own wait enrolls, which the
//!   nomination reads and never writes; a read of the shard's `(g, owner, E)`; the census slot of the
//!   candidate at that target (`Reconciler::reserve`); the designation (`Reconciler::designate`); a second
//!   read of the target; the witness, which names that target and expires [`WITNESS_US`] behind a
//!   reading of the clock its caller gives; and, once the witness expired, the fence of the owner the
//!   target names (FENCE-STATED). The nomination reads nothing of the witness's take: the fence never
//!   starts ahead of the expiry. Behind the fence it looks for the
//!   standby's service.
//! - RECONCILER-WRITES: every store write is the reconciler's, each under the standby gate the caller
//!   passes, and the module calls no write of the store client: the designation is
//!   `Reconciler::designate`, which holds the census slot, the tenure and the enrolled pair to its own
//!   reads. The enrollment is the standby's, under that process's own gate and owner lock
//!   (`enroll_standby` in the standby's wait).
//! - AHEAD-OF-THE-FIRST-WRITE: the nomination ends by name with nothing written where the shard's record
//!   holds another active volume than the standby's, where its owner is not the pair's other host
//!   (PAIR-BY-LOOKUP), where that record leaves no room for two attempts (TWO-ATTEMPTS), and where the
//!   volume's record holds an entry of a third host that no fence
//!   closed, by the takeover's own rule of a host beside it (`VolumeRecord::fenced`): a live attach, or
//!   an entry that is ended with no mark. A takeover refuses beside either, so a nomination that
//!   went on would fence the owner for a standby that refuses in every period.
//! - TWO-ATTEMPTS: a takeover's write takes one attempt of the shard's record and the standby's own
//!   restart a second, so a nomination over a record with room for fewer would end and mark the owner's
//!   entry for a standby whose restart is then turned down. The nomination holds the record to the
//!   bound the planned transfer holds it to (`flip::transferred`), `E` at most `ATTEMPTS_MAX - 2`: at
//!   its first read, ahead of the attach record, and at each read of the target in its loop, ahead of
//!   the reservation. It ends by name otherwise, at the first read with nothing written. A record that
//!   names the standby's host owner is not held to the bound: the takeover's attempt is spent there,
//!   nothing is written on that road, and the restart's one bump is held by the restart's own rule.
//! - ENROLLS-AS-SIGNED: a standby's own record takes the key of its attach entry only with the incarnation
//!   its assignment signs (`OwnerLock::persist_standby`), so a standby whose entry asks another one never
//!   enrolls. The nomination holds the key that entry takes to the incarnation its caller gives, the
//!   assignment's: ahead of the attach record, where it ends by name with nothing written, and at each
//!   read of the wait for the pair, where it ends by name behind the attach record alone.
//! - FENCE-STATED: in the standby's wait the takeover fence's mark of the shard's owner starts a
//!   takeover, and a takeover's first step refuses until that mark stands. The zone loop writes the mark
//!   behind a control plane's detach of the owner's instance, and a lab pair has no such loop, so the
//!   nomination writes the fence through the reconciler's own functions in that loop's order
//!   ([`fenced`]): `Reconciler::deposition` and `Reconciler::end_deposed`, over a listing that names both
//!   instances of the pair; a reading of the clock behind that end's return; two listings, the first
//!   stated behind a wait of the zone loop's settle time, [`DETACH_SETTLE_US`], from that reading and
//!   dated by a reading behind its return, the second stated behind a wait of that settle time from
//!   the first's date and dated by a reading ahead of its request, so a settle time lies between the
//!   first's return and the second's request; and `Reconciler::deposition` again and
//!   `Reconciler::mark_deposed`, whose newest listing is stated anew. The two listings of the mark and
//!   its newest listing are the caller's statement, the standby's configured instance alone. No option
//!   shortens a settle time, and a retry behind a moved target waits both again. A mark that stands is
//!   written no second time: a nomination that finds it follows one that stopped behind its mark, waits
//!   no settle time and writes none, and the mark it found starts the takeover. A nomination that ran
//!   returns which it did with the mark ([`Fence`]): wrote it, found it standing, or wrote none behind a
//!   shard's record that named the standby's host owner. A nomination whose
//!   mark's write ended unknown, or that stops behind its mark, leaves a mark that starts a takeover in
//!   the standby's wait by itself; nothing in this module holds that start, and the word's usage says
//!   what its operator does. A lab build so does not hold the sentence of TAKEOVER-FENCE "so no CAS or
//!   preempt of this takeover precedes the control-plane detach of the predecessor": no detach is asked
//!   of a control plane. The witness stands ahead of the fence: a witness with no mark starts a takeover
//!   that is refused with no write and no device command, by the takeover's first step or by a refusal
//!   of the standby's local record ahead of it, and the mark then starts the takeover, so a run cannot
//!   tell from its records which of the two the standby's wait took first.
//! - STALE-RETRIES: a step that finds another `(g, owner, E)` than the one read ahead of it, a write that
//!   lost its version condition, and a second read that shows another target each start again at the read
//!   of the target, while the store's cycle stands (CYCLE-ENDS). The attach record and the end of the
//!   owner's entry each write the shard's record back
//!   at the version they read, which a standby's own enrollment and an owner's bump raise beside them,
//!   and return `Conflict` where that write lost its condition. Where the store refused a write of the
//!   shard's record in such a call ([`shard_refusals`]), the nomination writes the attach record again, or
//!   starts again at the read of the target behind the end. A `Conflict` of any other cause ends the
//!   nomination (REFUSAL-ENDS). The census slot and the designation follow the record: a reservation
//!   over a slot of the earlier target takes the record's target, and a designation that stands is
//!   written no second time.
//! - REFUSAL-ENDS: every other refusal ends the nomination with that refusal and no further write, the
//!   census's refusal of the candidate among them.
//! - CYCLE-ENDS: the table ties a value to no cycle, so a write whose outcome is unknown and a read that
//!   failed as unavailable each end the store's cycle (`host::cycle`), and a nomination ends with it. A
//!   step can answer with a refusal that a retry follows (STALE-RETRIES) where such a request stood
//!   in it: `Reconciler::end` keeps the volume's read aside and answers `Stale` for a shard's record that
//!   moved ahead of that read's error. The nomination so reads its client's tally by `CycleEnd::of`
//!   ahead of each start of its loop at the read of the target, ahead of each further write of the
//!   attach record and ahead of its return, and ends by name where the tally names an end, with no
//!   request behind that reading. Where the former owner's mark stands by the nomination's own write or
//!   read, the end's line says so: that mark starts the takeover by itself.
//! - PAIR-BY-LOOKUP: the nomination is given the standby and a lookup of an owner host's instance, and
//!   takes the pair's other host from the shard's record: the host that record names owner, with the
//!   instance the lookup gives for it. Where that record names the standby's own host, or a host the
//!   lookup does not know, the nomination ends by name ahead of its first write.
//! - PAIR-HELD: the pair and the volume are those of the first read. Each later read of the target
//!   takes the whole record and ends the nomination by name where its owner is neither that read's
//!   owner nor the standby's host, or where its active volume is another: the fence is written for
//!   the owner whose instance the pair holds and for no other. Each of the fence's two depositions
//!   takes the active volume of its own read of the shard's record, behind the wait for the witness's
//!   expiry and behind the two settle times: [`fenced`] holds that volume to the nomination's ahead of
//!   the end and ahead of the mark, and ends the nomination by name where it is another, with nothing
//!   written by that step. The mark is written for the entry of the owner that the end ended, by its
//!   sequence and its instance: over any other the nomination ends by name with no mark and no
//!   second attempt, as the reconciler refuses a mark for an ended entry that is no longer the host's
//!   latest. The wait for the pair makes
//!   that read of the target at each look, ahead of its pause, so a record that leaves the pair ahead
//!   of the standby's enrollment ends the wait by name. The entries of a third host are read
//!   at the first read alone: the attach record is conditioned on no version of the volume's record
//!   that a later read could pass.
//! - NOTHING-OF-THE-OWNER: a nomination takes no status, record or report of the shard's owner and no
//!   evidence that a host is gone: it tells the reservation that no host is lost. Its writes are the same
//!   beside an owner that serves and beside one whose processes are lost. An owner that serves reads the
//!   end of its attach entry at its next poll and withdraws with no request.
//! - FENCE-ENDS-THE-WITNESSES: behind the fence the nomination writes no further witness: the mark starts
//!   the takeover in the standby's wait whatever witness that wait took. Where a retry finds the shard's
//!   record naming the standby's host owner, the takeover's write committed, and the nomination looks for
//!   the service alone.
//! - CANDIDATE-STATED: no agent of a lab host seals a report, so the candidate report the census reads is
//!   one the nomination states ([`candidate`]): its writer is the standby's host, its recovery gauge shows
//!   one free slot, and every other gauge reads unavailable. It is no observation of a host.
//! - NO-LISTING: the attach record is written with no control plane's listing, so the nomination stands
//!   for the absence of the standby's attachment that `Reconciler::record_standby` leaves to its caller.
//!   On a lab pair the standby's instance holds the attachment from the start, so that absence does not
//!   hold: every record of a lab takeover names it a limit.
//! - ONE-CLOCK: a witness holds its expiry as a reading of the nomination's own boot clock, which the
//!   standby's wait compares with a reading of its own. [`session`] so holds the nomination to the
//!   host's initial time namespace, as the owner and the standby's wait hold themselves
//!   (`time_namespace::check`), ahead of the log's record and of every reading of the clock: a
//!   nomination in another one ends by name with nothing written.
//! - OWN-LOG: the store client of a nomination works under a watermark log of its own, the file
//!   [`NOMINATE_LOG`] of the standby's state directory, which lives for one lab cycle. [`session`] opens
//!   the client over the log that stands and lays a log empty only where none stands, as the store
//!   client asks of a log: a first record ahead of the first open, and only then. A second nomination
//!   of a cycle so reads against what the first read, and a record that reads older than the first
//!   read it is refused. The cycle's reset removes the log's entries among the volume's local records
//!   (`soak::store`), so the first nomination behind a reset lays its own log. Two limits stand. A log
//!   that another hand removed inside a cycle is not told from a cycle's first nomination. And a reset
//!   that was cut behind the log's removal is not told from one that ran to its end. One nomination runs
//!   at a time over a state directory, as its caller owes: a second beside a first writes the log the
//!   first works under, and either can then end on a log error behind whatever it wrote or go on under
//!   marks the other raised. It takes no owner
//!   lock and opens no file of the store session's log, which the standby's owner holds under its lock.

use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use super::cycle::CycleEnd;
use super::time_namespace::{Source, check};
use crate::bind::supervise::WITNESS_US;
use crate::bind::{HeldDirectory, KEPT_ACT, KeptStaging};
use crate::failover::attachments::{InstanceId, Peer, Unlisted};
use crate::failover::bounds::Bounds;
use crate::failover::detect::host::Revalidated;
use crate::failover::identity::Incarnation;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{
    Binding, Listing, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::records::{
    ATTEMPTS_MAX, ERA, Host, ShardRecord, VolumeId, VolumeRecord, attachment_key,
};
use crate::failover::report::{
    BuildIdentity, Detector, Gauge, Headroom, HostReport, HostState, Members, SCHEMA, WriterId,
};
use crate::failover::retire::Target;
use crate::failover::standbys::{Population, Zone};
use crate::failover::zone_loop::config::DETACH_SETTLE_US;
use crate::net::ownership::Shard;
use crate::storage::store::{
    Client, FileLog, Key, RecordClass, Refusal, Store, StoreError, Tallied, WatermarkLog,
};

/// The name of a nomination's watermark log in the standby's state directory (OWN-LOG).
pub(crate) const NOMINATE_LOG: &str = "nominate-watermark";

/// The census of a lab cell: its one zone, and the one slot its one shard takes.
const ZONE: Zone = Zone(1);
const POPULATION: Population = Population { cap: 1 };

/// Whether `name` is an entry of a nomination's watermark log in the state directory, in any ASCII case, as
/// [`log_entry`](super::owner_store::log_entry) reads the store session's.
pub(crate) fn log_entry(name: &[u8]) -> bool {
    super::owner_store::entry_of(name, NOMINATE_LOG)
}

/// The standby a nomination names: its shard, its volume, host and instance, the incarnation its
/// assignment signs, the lookup of an owner host's instance, as the standby's configuration lists it, and
/// the owner's bounds.
#[derive(Clone, Copy)]
pub(crate) struct Standby<'s> {
    pub(crate) shard: Shard,
    pub(crate) holder: Holder,
    pub(crate) incarnation: Incarnation,
    pub(crate) instance: &'s dyn Fn(Host) -> Option<InstanceId>,
    pub(crate) bounds: &'s Bounds,
}

/// What a nomination reads and does beside the store: the standby host's `CLOCK_BOOTTIME` in microseconds,
/// `None` where the clock gives no reading; the wait between two looks; the listing of the volume as the
/// caller states it, the standby's configured instance; the write of a witness for the standby's owner;
/// and whether the standby's record shows a child that serves.
pub(crate) struct Beside<'b> {
    pub(crate) now_us: &'b mut dyn FnMut() -> Option<u64>,
    pub(crate) pause: &'b mut dyn FnMut() -> io::Result<()>,
    pub(crate) listed: &'b mut dyn FnMut() -> Result<Vec<String>, Unlisted>,
    pub(crate) witness: &'b mut dyn FnMut(&Revalidated) -> io::Result<()>,
    pub(crate) serves: &'b mut dyn FnMut() -> io::Result<bool>,
}

/// What a nomination that ran did with the takeover fence's mark of the former owner. The word's report
/// names it by [`Fence::word`] behind `fence=`, so a reader of the report can tell a cycle whose mark
/// this call wrote from one over a mark that stood, which does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fence {
    /// No mark stood at the fence's first read of the volume's record, and the mark's step returned
    /// well. The value says no more: where another writer's mark landed between the two, that step
    /// writes none and the value reads `Written` all the same. One nomination runs at a time over a
    /// state directory and a lab pair has no zone loop, so no other writer of the mark stands.
    Written,
    /// The mark stood at the fence's first read of the volume's record, and this call wrote none.
    Standing,
    /// The shard's record named the standby's host owner, and this call wrote no mark behind that read.
    None,
}

impl Fence {
    /// The value of the report's field `fence`.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Written => "written",
            Self::Standing => "standing",
            Self::None => "none",
        }
    }
}

/// Why a nomination ended short (REFUSAL-ENDS).
#[derive(Debug)]
pub(crate) enum Unnominated {
    /// The attach record's refusal.
    Attach(ReconcileError),
    /// The shard's record names an owner that is not the pair's other host: the standby's own host, or a
    /// host whose instance the lookup does not give.
    Owner(Host),
    /// Behind the first read, the shard's record names an owner that is neither that read's owner nor the
    /// standby's host.
    Moved(Host),
    /// The shard's record holds another active volume than the standby's.
    Volume(VolumeId),
    /// The shard's record, at this `E`, leaves no room for the takeover's attempt and the standby's
    /// restart (TWO-ATTEMPTS).
    Attempts(u32),
    /// The volume's record holds an entry of a host outside the pair that no fence closed.
    Third(Host),
    /// The standby's attach entry takes, or holds, a key of another incarnation than its assignment signs.
    Incarnation,
    /// A read of the volume's record or of the shard's failed.
    Records(StoreError),
    /// The census's refusal of the candidate, or the reservation's store error.
    Census(ReconcileError),
    Designation(ReconcileError),
    /// A refusal of the fence's end or of its mark.
    Fence(ReconcileError),
    /// Ahead of the mark, the owner's ended entry is another than the one this nomination's end ended
    /// (PAIR-HELD). The end is the fence's `Conflict`, under a line of its own, and starts no retry.
    Superseded,
    /// The caller stated no listing of the volume.
    Listing,
    /// The standby host's clock gave no reading, so a witness has no expiry.
    Clock,
    Witness(io::Error),
    /// The wait between two looks, or the look at the standby's record, failed.
    Look(io::Error),
    /// The nomination's client tallied a write of unknown outcome or a read that failed as unavailable,
    /// which ends the store's cycle and the nomination with it (CYCLE-ENDS). `marked` says that the
    /// nomination had written the former owner's mark or found it standing.
    Cycle {
        end: CycleEnd,
        marked: bool,
    },
}

impl std::fmt::Display for Unnominated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Attach(refused) => write!(f, "the standby's attach record: {refused:?}"),
            Self::Owner(owner) => write!(
                f,
                "the shard's record names host {} owner, which is not the other owner host the \
                 configuration lists",
                owner.get()
            ),
            Self::Moved(owner) => write!(
                f,
                "the shard's record came to name host {} owner, a host outside the pair of this \
                 nomination's first read",
                owner.get()
            ),
            Self::Records(error) => write!(f, "the records: {error:?}"),
            Self::Census(refused) => write!(f, "the census slot: {refused:?}"),
            Self::Designation(refused) => write!(f, "the designation: {refused:?}"),
            Self::Volume(active) => write!(
                f,
                "the shard's record holds the active volume {}, which is not this host's",
                active.as_str()
            ),
            Self::Third(third) => write!(
                f,
                "the volume's record holds an entry of host {}, a host outside the pair, that no fence \
                 closed",
                third.get()
            ),
            Self::Attempts(attempts) => write!(
                f,
                "the shard's record holds the attempt counter {attempts}, which leaves no room for the \
                 takeover's attempt and the standby's restart"
            ),
            Self::Fence(refused) => write!(f, "the fence of the former owner: {refused:?}"),
            Self::Superseded => f.write_str(
                "the fence of the former owner: Conflict: the owner's ended entry is no longer the one \
                 this nomination ended, and no mark is written",
            ),
            Self::Incarnation => f.write_str(
                "this host's attach entry enrolls under another incarnation than its assignment signs",
            ),
            Self::Listing => f.write_str("the listing of the volume was not stated"),
            Self::Clock => f.write_str("the boot clock gave no reading"),
            Self::Witness(error) => write!(f, "the witness file: {error}"),
            Self::Look(error) => write!(f, "the look at the standby's record: {error}"),
            Self::Cycle { end, marked } => {
                write!(f, "{end}, and the nomination ends with the store's cycle")?;
                let stands = "; the former owner's mark stands and starts the takeover by itself";
                f.write_str(if *marked { stands } else { "" })
            }
        }
    }
}

/// The candidate report of the standby `holder` (CANDIDATE-STATED): the report the census reads in the
/// place of one a host agent sealed. The census reads its writer's host and, for a candidate whose attach
/// is live, its recovery gauge alone.
fn candidate(holder: &Holder) -> HostReport {
    let unread = Gauge::Unavailable;
    HostReport {
        schema: SCHEMA,
        writer: WriterId {
            host: holder.host,
            boot: [0; 16],
        },
        sequence: 1,
        sealed_at_us: 0,
        host: HostState {
            build: BuildIdentity {
                era: ERA,
                digest: None,
            },
            headroom: Headroom {
                ram: unread,
                cpu_load: unread,
                iops: unread,
                bandwidth: unread,
                attachments: unread,
                workers: unread,
                recovery: Gauge::known(0, 1),
            },
            health: None,
            detector: Detector::UNAVAILABLE,
            producer_missing: Members::Unavailable,
            recovery_io: unread,
            instance: Some(holder.instance),
            entries_refused: None,
            other_version_frames: None,
            other_version_statuses: None,
            unstarted_owners: None,
        },
        entries: Vec::new(),
        second_owners: Vec::new(),
    }
}

/// Whether a shard's record at `attempts` leaves no room for the two attempts behind a nomination, the
/// takeover's write and the standby's own restart, by the bound the planned transfer holds
/// (TWO-ATTEMPTS).
fn spent(attempts: u32) -> bool {
    attempts > ATTEMPTS_MAX.saturating_sub(2)
}

/// Whether `refused` says that the record a step read moved under it (STALE-RETRIES): another
/// `(g, owner, E)` than the step names, or a write that lost its version condition.
fn moved(refused: &ReconcileError) -> bool {
    let lost = ReconcileError::Store(StoreError::Refused(Refusal::Condition));
    matches!(refused, ReconcileError::Stale) || *refused == lost
}

/// The writes of the shard's record that the store refused, as `reconciler`'s client tallied them. The
/// attach record and the end of an entry each write that record once, back at the version they read, and
/// return `Conflict` where that write lost its condition: a `Conflict` of such a call in which this count
/// rose is that loss (STALE-RETRIES), and a `Conflict` of any other cause leaves the count as it was.
fn shard_refusals<S: Store, L: WatermarkLog>(reconciler: &Reconciler<S, L>) -> u64 {
    let (_, tally) = reconciler.store_state();
    tally.get(RecordClass::Shard, Tallied::Refused)
}

/// Ends the nomination where `reconciler`'s client has tallied a request that ends the store's cycle
/// (CYCLE-ENDS). `marked` is whether the former owner's mark stands by this nomination's own write or
/// read.
fn cycle_stands<S: Store, L: WatermarkLog>(
    reconciler: &Reconciler<S, L>,
    marked: bool,
) -> Result<(), Unnominated> {
    let (_, tally) = reconciler.store_state();
    match CycleEnd::of(&tally) {
        Some(end) => Err(Unnominated::Cycle { end, marked }),
        None => Ok(()),
    }
}

/// The clock, the wait and the listing of [`Beside`], as a fence takes them.
type Stated<'f> = (
    &'f mut dyn FnMut() -> Option<u64>,
    &'f mut dyn FnMut() -> io::Result<()>,
    &'f mut dyn FnMut() -> Result<Vec<String>, Unlisted>,
);

/// Writes the takeover fence of the owner that `target` names, for the standby `host` of `shard`, over
/// `peers`, the pair's two hosts with the owner's first (FENCE-STATED): the end of that owner's attach
/// entry, then, behind two listings a settle time apart, its mark. It writes nothing and waits for nothing
/// where the volume's record holds that owner's mark. Returns which of the two it did: [`Fence::Written`]
/// or [`Fence::Standing`].
///
/// # Errors
///
/// [`Unnominated::Fence`] with the refusal of a deposition, of the end or of the mark;
/// [`Unnominated::Superseded`] where the owner's ended entry ahead of the mark is another than the one
/// the end ended;
/// [`Unnominated::Volume`] where a deposition names another active volume than `volume`, ahead of its
/// step's write (PAIR-HELD); and the errors of the volume's read, of the listing, of the clock and of the
/// wait.
fn fenced<S: Store, L: WatermarkLog>(
    gate: &StandbyGate,
    reconciler: &mut Reconciler<S, L>,
    (shard, volume, host): (Shard, VolumeId, Host),
    (target, peers): (Target, &[Peer; 2]),
    (now_us, pause, listed): Stated<'_>,
) -> Result<Fence, Unnominated> {
    let former = target.owner;
    let held = reconciler.read::<VolumeRecord>(Key::Volume(volume));
    let held = held.map_err(Unnominated::Records)?;
    if held.value().deposed(former).is_some() {
        return Ok(Fence::Standing);
    }
    let lookup = peers[0].instance;
    let mut now = || now_us().ok_or(Unnominated::Clock);
    let mut stated = || listed().map_err(|Unlisted| Unnominated::Listing);
    // PAIR-HELD: a deposition takes the active volume of its own read of the shard's record, and the
    // write behind it goes to that volume.
    let deposed = |reconciler: &mut Reconciler<S, L>| {
        let deposed = reconciler.deposition(gate, shard, target, host, former, peers, &[]);
        let deposed = deposed.map_err(Unnominated::Fence)?;
        match deposed.volume() == volume {
            true => Ok(deposed),
            false => Err(Unnominated::Volume(deposed.volume())),
        }
    };
    // The listing of the end names both instances of the pair: each holds its attachment.
    let mut shown = stated()?;
    if !shown.iter().any(|row| row == lookup.as_str()) {
        shown.push(lookup.as_str().to_owned());
    }
    let ending = deposed(reconciler)?;
    // The entry this end ends, with the instance the end binds to an entry that binds none.
    let latest = ending.latest();
    let ended = latest.map(|entry| (entry.seq, entry.instance.unwrap_or(lookup)));
    let end = reconciler.end_deposed(gate, &ending, Some(lookup), peers, &shown, (&[], &[]));
    end.map_err(Unnominated::Fence)?;
    let requested = now()?;
    // The earlier listing is dated by a reading behind its return and the later one by a reading ahead
    // of its request, as the reconciler's `Listing` asks: the two are stated a settle time apart.
    let mut settled = |after: u64, behind: bool| -> Result<(u64, Vec<String>), Unnominated> {
        while now()?.saturating_sub(after) < DETACH_SETTLE_US {
            pause().map_err(Unnominated::Look)?;
        }
        let ahead = now()?;
        let rows = stated()?;
        Ok((if behind { now()? } else { ahead }, rows))
    };
    let first = settled(requested, true)?;
    let second = settled(first.0, false)?;
    let listings = [&first, &second].map(|(at, rows)| Listing {
        at: *at,
        instances: rows,
    });
    let timing = Settle {
        requested,
        settle: DETACH_SETTLE_US,
    };
    let marking = deposed(reconciler)?;
    // The mark is written for the entry this call ended and for no other entry of the owner.
    let bound = marking.ended();
    if bound.map(|bound| (bound.seq(), bound.instance())) != ended {
        return Err(Unnominated::Superseded);
    }
    let marked =
        reconciler.mark_deposed(gate, &marking, peers, &listings, &[], timing, &mut *listed);
    marked.map_err(Unnominated::Fence)?;
    Ok(Fence::Written)
}

/// Nominates `standby` through `reconciler`, under `gate` (ORDER, RECONCILER-WRITES). Returns once
/// `beside.serves` reads the standby's record as one whose newest child serves, with the last witness the
/// nomination wrote, `None` where the shard's record named the standby's host owner ahead of every witness,
/// and with what this call did with the fence's mark ([`Fence`]).
/// The waits for the pair, for the witness's expiry and for the service have no bound of their own:
/// `beside.pause` ends one by its error, and the caller's deadline bounds the call. The fence's two settle
/// times are waited whole.
///
/// # Errors
///
/// [`Unnominated`], with no write behind the step that refused (REFUSAL-ENDS).
pub(crate) fn nominate<S: Store, L: WatermarkLog>(
    gate: &StandbyGate,
    reconciler: &mut Reconciler<S, L>,
    standby: &Standby<'_>,
    beside: Beside<'_>,
) -> Result<(Option<Revalidated>, Fence), Unnominated> {
    let Standby {
        shard,
        holder,
        incarnation,
        instance,
        bounds,
    } = *standby;
    let Beside {
        now_us,
        pause,
        listed,
        witness,
        serves,
    } = beside;
    let (volume, host) = (holder.volume, holder.host);
    // PAIR-BY-LOOKUP, AHEAD-OF-THE-FIRST-WRITE: the pair is the standby and the owner the shard's record
    // names, over this host's volume, with every third host fenced.
    let record = reconciler.read::<ShardRecord>(Key::Shard(shard));
    let record = record.map_err(Unnominated::Records)?;
    let (owner, active) = (record.value().owner, record.value().active);
    if active != volume {
        return Err(Unnominated::Volume(active));
    }
    let listed_owner = instance(owner).filter(|_| owner != host);
    let peers = [
        Peer {
            host: owner,
            instance: listed_owner.ok_or(Unnominated::Owner(owner))?,
        },
        Peer {
            host,
            instance: holder.instance,
        },
    ];
    // TWO-ATTEMPTS, behind the pair's checks: a record that names the standby's host owner ends above.
    if spent(record.value().attempts) {
        return Err(Unnominated::Attempts(record.value().attempts));
    }
    // PAIR-HELD: each later read of the target holds the record to this owner and this volume.
    let target = |reconciler: &mut Reconciler<S, L>| {
        let record = reconciler.read::<ShardRecord>(Key::Shard(shard));
        let record = record.map_err(Unnominated::Records)?;
        let (named, active) = (record.value().owner, record.value().active);
        match (active == volume, named == owner || named == host) {
            (false, _) => Err(Unnominated::Volume(active)),
            (true, false) => Err(Unnominated::Moved(named)),
            (true, true) => Ok(Target::of(record.value())),
        }
    };
    let held = reconciler.read::<VolumeRecord>(Key::Volume(volume));
    let held = held.map_err(Unnominated::Records)?;
    let outside = |event: &&crate::failover::records::AttachmentEvent| {
        event.host != host && event.host != owner && !held.value().fenced(event.host)
    };
    if let Some(third) = held.value().events.iter().find(outside) {
        return Err(Unnominated::Third(third.host));
    }
    // ENROLLS-AS-SIGNED: the key of the standby's attach entry, which the entry `next` numbers where the
    // host holds no live one.
    let enrolls = |held: &VolumeRecord| {
        let key = held.enrollment_key(host);
        let key = key.or_else(|| attachment_key(held.next));
        key.map(|key| key.incarnation()) == Some(incarnation)
    };
    if !enrolls(held.value()) {
        return Err(Unnominated::Incarnation);
    }
    // NO-LISTING: the attach record is written with no listing.
    let binding = Binding {
        instance: holder.instance,
        unbound: &peers,
        listing: None,
        stated: &[],
    };
    loop {
        let before = shard_refusals(reconciler);
        match reconciler.record_standby(gate, shard, volume, host, ERA, bounds, &binding) {
            Ok(_) => break,
            Err(refused) if moved(&refused) => {}
            Err(ReconcileError::Conflict) if shard_refusals(reconciler) > before => {}
            Err(refused) => return Err(Unnominated::Attach(refused)),
        }
        // CYCLE-ENDS: ahead of a further write of the attach record.
        cycle_stands(reconciler, false)?;
    }
    loop {
        let held = reconciler.read::<VolumeRecord>(Key::Volume(volume));
        let held = held.map_err(Unnominated::Records)?;
        if !enrolls(held.value()) {
            return Err(Unnominated::Incarnation);
        }
        if held.value().enrolled(host).is_some() {
            break;
        }
        target(reconciler)?;
        pause().map_err(Unnominated::Look)?;
    }
    let candidate = candidate(&holder);
    let mut last = None;
    loop {
        // CYCLE-ENDS: each start of the loop, behind whichever step sent the nomination back to it.
        cycle_stands(reconciler, false)?;
        let read = target(reconciler)?;
        if read.owner == host {
            // FENCE-ENDS-THE-WITNESSES: the takeover's write committed, and no witness is owed.
            cycle_stands(reconciler, false)?;
            while !serves().map_err(Unnominated::Look)? {
                pause().map_err(Unnominated::Look)?;
            }
            return Ok((last, Fence::None));
        }
        // TWO-ATTEMPTS, behind the branch of a record that names the standby's host owner, which is
        // not held to the bound: the takeover's attempt is spent there and nothing is written.
        if spent(read.attempts) {
            return Err(Unnominated::Attempts(read.attempts));
        }
        let reserved = reconciler.reserve(
            gate,
            &POPULATION,
            bounds,
            ZONE,
            shard,
            read,
            &candidate,
            |_| None,
            |_, _, _| false,
        );
        let slot = match reserved {
            Ok(slot) => slot,
            Err(refused) if moved(&refused) => continue,
            Err(refused) => return Err(Unnominated::Census(refused)),
        };
        match reconciler.designate(gate, &slot, volume) {
            Ok(_) => {}
            Err(refused) if moved(&refused) => continue,
            Err(refused) => return Err(Unnominated::Designation(refused)),
        }
        if target(reconciler)? != read {
            continue;
        }
        let stated = Revalidated {
            shard,
            target: read,
            until_us: now_us()
                .ok_or(Unnominated::Clock)?
                .saturating_add(WITNESS_US),
        };
        witness(&stated).map_err(Unnominated::Witness)?;
        last = Some(stated);
        // The fence waits until the witness expired.
        while now_us().ok_or(Unnominated::Clock)? < stated.until_us {
            pause().map_err(Unnominated::Look)?;
        }
        let named = (shard, volume, host);
        let pair = (read, &peers);
        let before = shard_refusals(reconciler);
        let fence = match fenced(
            gate,
            reconciler,
            named,
            pair,
            (&mut *now_us, &mut *pause, &mut *listed),
        ) {
            Ok(fence) => fence,
            Err(Unnominated::Fence(refused)) if moved(&refused) => continue,
            Err(Unnominated::Fence(ReconcileError::Conflict))
                if shard_refusals(reconciler) > before =>
            {
                continue;
            }
            Err(refused) => return Err(refused),
        };
        // FENCE-ENDS-THE-WITNESSES: the mark starts the takeover in the standby's wait.
        cycle_stands(reconciler, true)?;
        while !serves().map_err(Unnominated::Look)? {
            pause().map_err(Unnominated::Look)?;
        }
        return Ok((last, fence));
    }
}

/// The store client of one nomination over `store`, under the watermark log [`NOMINATE_LOG`] of the state
/// directory `state` (OWN-LOG): the log that stands there, and one this call lays empty only where none
/// stands. It takes no lock. Ahead of its look at the log it holds the process to the host's initial
/// time namespace, read from `time` (ONE-CLOCK).
///
/// # Errors
///
/// Each as the text its caller prints to its operator: the time namespace's refusal, the state
/// directory's open, a staging entry of the
/// log that its sweep kept, and the log's first record or the client's open over the log, a log that
/// does not load among its causes.
pub(crate) fn session<S: Store>(
    state: &Path,
    store: S,
    time: &Source<'_>,
) -> Result<Client<S, FileLog>, String> {
    check(time).map_err(|refused| format!("nominate: the time namespace: {refused}"))?;
    let failed = |error: io::Error| format!("nominate: the watermark log: {error}");
    let directory = HeldDirectory::open(state)
        .map_err(|error| format!("nominate: the state directory: {error}"))?;
    let mut log = FileLog::in_dir(directory.as_fd(), NOMINATE_LOG).map_err(failed)?;
    let (_, kept) = log.swept(directory.as_fd());
    if !kept.is_empty() {
        let kept = KeptStaging::joined(&kept, state, KEPT_ACT);
        return Err(format!("nominate: the watermark log: {kept}"));
    }
    // OWN-LOG: a log that stands is the cycle's, and the client opens over what it holds.
    match log.seed() {
        Ok(()) => {}
        Err(stands) if stands.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(failed(error)),
    }
    Client::open(store, log).map_err(failed)
}

/// [`session`] and [`nominate`] for a lab build's word `nominate`, run on the standby's host beside its
/// waiting owner: the nomination of `holder` over `store`, the store both owner hosts read, under the
/// standby gate its caller built from the host's verified assignment. The witness goes to the witness file
/// of the state directory `state` (`bind::supervise::witnessed`), with its expiry on this host's boot clock,
/// and the fence waits for that expiry.
/// `instance` is the configuration's lookup of an owner host's instance, `plane` the configured listing of
/// the volume, which the fence's listings are stated from, and `looks` holds the wait between two looks and
/// the look at the standby's record, which answers whether its newest child serves. `holder` comes with the
/// incarnation the host's assignment signs (ENROLLS-AS-SIGNED). Returns the last witness the nomination
/// wrote and the word of what this call did with the fence's mark ([`Fence::word`]), as the word's report
/// prints it behind `fence=`.
///
/// # Errors
///
/// Each as the text its caller prints to its operator: those of [`session`], and the nomination's refusal.
#[cfg(kestrike_lab)]
pub fn lab_nominate<S: Store, K: crate::failover::attachments::ControlPlane>(
    gate: &StandbyGate,
    state: &Path,
    store: S,
    (holder, incarnation): (&Holder, Incarnation),
    (instance, plane): (&dyn Fn(Host) -> Option<InstanceId>, &mut K),
    bounds: &Bounds,
    looks: (
        &mut dyn FnMut() -> io::Result<()>,
        &mut dyn FnMut() -> io::Result<bool>,
    ),
) -> Result<(Option<Revalidated>, &'static str), String> {
    use crate::storage::{BootClock, ServingClock};
    let (pause, serves) = looks;
    let mut reconciler = Reconciler::new(session(state, store, &Source::host())?);
    let mut clock = BootClock::default();
    // A reading the clock refuses behind a suspend is acknowledged and taken once more.
    let mut now_us = || {
        clock.now_us().or_else(|| {
            clock.clear_suspend();
            clock.now_us()
        })
    };
    let standby = Standby {
        shard: super::owner_store::shard(),
        holder: *holder,
        incarnation,
        instance,
        bounds,
    };
    let beside = Beside {
        now_us: &mut now_us,
        pause,
        listed: &mut || plane.attachments(&holder.volume),
        witness: &mut |witness| crate::bind::supervise::witnessed(state, witness),
        serves,
    };
    nominate(gate, &mut reconciler, &standby, beside)
        .map(|(witness, fence)| (witness, fence.word()))
        .map_err(|refused| format!("nominate: {refused}"))
}

#[cfg(test)]
#[path = "nominate_tests.rs"]
mod tests;
